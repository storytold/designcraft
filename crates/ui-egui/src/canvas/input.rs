use super::caret;
use super::column_guides::{COLUMN_DRAG, ColumnDrag, column_guide_drag};
use super::guides::guide_drag;
use super::hidden;
use super::ime::{finish_pending_ime_delete, ime_event, japanese_input_source, typed_text};
use super::marks::{MEASURE_BG, MEASURE_TEXT};
use super::rulers::zero_point_drag;
use super::scroll::{mods, navigation_space, pan, spring_zoom_input, spring_zoom_mode, wheel_alt};
use super::view::zoom_at;
use super::{
    Clicks, Cursor, DVec2, DesignApp, Item, Mods, Point, PointerEvent, PointerKind, Pos2, Rect, ScreenMode, Stroke, StrokeKind, ToolKey, Xf, json,
    pos2, vec2,
};

/// Whether the pointer this canvas's window last saw is in another of the app's windows: a
/// dialog's or a floating panel's OS window, or the other window of New Window. Every window the
/// integration reports counts, and the floating windows the dock drew in the last pass before it
/// reports them.
pub(super) fn pointer_elsewhere(app: &DesignApp, ctx: &egui::Context) -> bool {
    let mut others = crate::panel_docking::native_viewports(app, ctx);
    others.extend(ctx.input(|i| i.raw.viewports.keys().copied().collect::<Vec<_>>()));
    crate::cursors::pointer_elsewhere(ctx, &others)
}

/// The loaded text cursor's badge beside the system cursor: lines of text, a closed chain
/// (a click threads) or a broken one (a click unthreads). Drawn in code.
pub(super) fn draw_cursor_badge(painter: &egui::Painter, p: Pos2, c: Cursor) {
    if !matches!(c, Cursor::LoadedText | Cursor::ThreadLink | Cursor::Unthread) {
        return;
    }
    let r = Rect::from_min_size(p + vec2(12.0, 12.0), vec2(20.0, 16.0));
    painter.rect_filled(r, 3.0, MEASURE_BG);
    let ink = Stroke::new(1.5, MEASURE_TEXT);
    let c0 = r.center();
    match c {
        Cursor::LoadedText => {
            for (dy, w) in [(-4.0, 12.0), (0.0, 12.0), (4.0, 8.0)] {
                painter.line_segment([pos2(c0.x - 6.0, c0.y + dy), pos2(c0.x - 6.0 + w, c0.y + dy)], ink);
            }
        }
        _ => {
            let gap = if c == Cursor::Unthread { 2.5 } else { -2.0 };
            for side in [-1.0, 1.0] {
                let link = Rect::from_center_size(pos2(c0.x + side * (3.5 + gap / 2.0), c0.y), vec2(9.0, 6.0));
                painter.rect_stroke(link, 3.0, ink, StrokeKind::Middle);
            }
            if c == Cursor::Unthread {
                painter.line_segment([pos2(c0.x + 2.0, c0.y - 6.0), pos2(c0.x - 2.0, c0.y + 6.0)], ink);
            }
        }
    }
}

/// A text field had keyboard focus when this frame began, per window: egui keeps one focus per
/// viewport, so a field focused in the main window must not mute the second window's canvas.
fn field_focused_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique("canvas_field_focused").with(ctx.viewport_id())
}

/// Arrow keys, Tab and Escape belong to the canvas (caret, nudge, tab character, deselect). Without the lock egui moves focus to
/// a neighbouring widget, and the next Space or Return clicks it while typing still reaches the text.
pub(super) const KEYS: egui::EventFilter = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };

/// The keys that a focused control other than a text field takes and that egui's input still holds for the canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ControlKeys {
    /// None: the canvas or nothing has the focus, or the control leaves Space alone.
    #[default]
    None,
    /// Space, for a control of the craft UI. The runtime takes the key presses such a control acts on out of the input,
    /// but not the text a Space press brings with it.
    Space,
    /// For a widget drawn with egui alone: Space and Enter, which click it, and Tab and the arrows, which move the focus
    /// on from it. egui leaves all of them in the input.
    Widget,
}

impl ControlKeys {
    /// The keys of the control that has the focus in the window `ctx` runs.
    fn of_focus(ctx: &egui::Context) -> Self {
        use craft_ui::runtime::{focus, keys};
        let Some(focused) = ctx.memory(|m| m.focused()) else { return Self::None };
        if super::is_canvas(ctx, focused) {
            return Self::None;
        }
        // The runtime keeps a stop for a widget of the app's own too, and leaves the keys of that one in the input (`host`).
        if focus::focused_rec(ctx).is_some_and(|rec| !rec.stop.host) {
            let space = craft_keymap::Chord::new(craft_keymap::Mods::default(), craft_keymap::Key::Space);
            return if keys::focus_holds(ctx, space) { Self::Space } else { Self::None };
        }
        Self::Widget
    }

    /// Whether `event`, which came with `held` down, is a key of the control. A Space press brings the text of the
    /// keyboard's space, which an input method may make a wide one.
    fn take(self, event: &egui::Event, held: egui::Modifiers) -> bool {
        use egui::Key;
        match event {
            egui::Event::Text(text) => self != Self::None && held.is_none() && !text.is_empty() && text.trim().is_empty(),
            egui::Event::Key { key, .. } => {
                let arrow = matches!(key, Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown);
                self == Self::Widget && (arrow || matches!(key, Key::Space | Key::Enter | Key::Tab))
            }
            _ => false,
        }
    }
}

/// The [`ControlKeys`] when this frame began, per window.
fn control_keys_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique("canvas_control_keys").with(ctx.viewport_id())
}

/// Called at the start of each window's pass, before anything that takes keys draws: a control acts on its key, and may
/// give up the focus with it, before the canvas draws.
pub fn begin_window(ctx: &egui::Context) {
    let (field, keys) = (ctx.text_edit_focused(), ControlKeys::of_focus(ctx));
    let (field_id, keys_id) = (field_focused_id(ctx), control_keys_id(ctx));
    ctx.data_mut(|d| {
        d.insert_temp(field_id, field);
        d.insert_temp(keys_id, keys);
    });
}

/// Called before the panels draw. A panel field gives up focus on Enter or Tab while it draws,
/// before the canvas: without this the canvas would take that same key for the text.
pub fn begin_frame(ctx: &egui::Context) {
    begin_window(ctx);
    let now = ctx.input(|i| i.modifiers);
    // The modifiers last frame ended with are the ones this frame's events began with.
    ctx.data_mut(|d| {
        let (_, end) = d.get_temp::<(egui::Modifiers, egui::Modifiers)>(modifiers_id()).unwrap_or((now, now));
        d.insert_temp(modifiers_id(), (end, now));
    });
}

/// (held when this frame's events began, held after them).
fn modifiers_id() -> egui::Id {
    egui::Id::unique("canvas-frame-modifiers")
}

/// Distance (screen pixels) a primary press on the canvas must move before it becomes a drag,
/// matching the tools' 3 px threshold instead of waiting for egui's 6 px `max_click_dist`.
const DRAG_THRESHOLD_PX: f32 = 3.0;

/// Active primary press owned by the canvas: where it went down, the last screen position sent
/// to the tool, and whether it has crossed into a drag.
#[derive(Clone, Copy, Debug)]
struct CanvasPress {
    origin: Pos2,
    last: Pos2,
    dragging: bool,
}

/// The open canvas context menu a right-click asked for: what it is for, where the click was, the last pass that
/// asked for it or showed it, and whether a right-click asked for it in that pass. The framework menu's open state is
/// this request: it is there while the menu is open.
#[derive(Clone, Copy, Debug)]
struct MenuRequest {
    kind: crate::menus::ContextMenu,
    at: Pos2,
    pass: u64,
    fresh: bool,
}

/// The id of the canvas context menu in split-view pane `pane`, and of its request.
fn context_menu_id(pane: u8) -> egui::Id {
    egui::Id::unique(("canvas_context_menu", pane))
}

/// Was a canvas context menu open (in either pane of this window) when this frame began?
/// Pane 0 shows its menu, which a click or Escape may close, before pane 1 handles input; that
/// click or key still belongs to the menu. Menus are per window (viewport), and so is input.
/// A request no pass showed since the last one (the canvas is gone) is no open menu.
pub fn context_menu_open(ctx: &egui::Context) -> bool {
    let pass = ctx.cumulative_pass_nr();
    let key = egui::Id::unique("canvas_context_menu_open").with(ctx.viewport_id());
    if let Some((p, open)) = ctx.data(|d| d.get_temp::<(u64, bool)>(key))
        && p == pass
    {
        return open;
    }
    let open = (0..2).any(|pane| ctx.data(|d| d.get_temp::<MenuRequest>(context_menu_id(pane))).is_some_and(|req| req.pass + 1 >= pass));
    ctx.data_mut(|d| d.insert_temp(key, (pass, open)));
    open
}

/// Shows the framework context menu a right-click asked for, at the click, until it closes (a row ran, Escape, a press
/// outside). A right-click while the menu is open closes it in that pass (it was a press outside the menu), so the new
/// request stays and the menu opens again in the next pass, where the new click was.
pub(super) fn context_menu(app: &mut DesignApp, ui: &mut egui::Ui, resp: &egui::Response) {
    let id = context_menu_id(app.pane);
    let Some(req) = ui.data(|d| d.get_temp::<MenuRequest>(id)) else { return };
    let mut open = true;
    let place = crate::menus::ContextPlace { id, opener: resp, at: req.at };
    // Only the drawn run of the canvas shows the menu (`canvas::show` returns early from the dock's measuring runs), so
    // this pass says whether it stays.
    crate::menus::context_menu(app, ui, req.kind, &place, &mut open);
    let pass = ui.ctx().cumulative_pass_nr();
    if open || req.fresh {
        ui.data_mut(|d| d.insert_temp(id, MenuRequest { pass, fresh: false, ..req }));
    } else {
        ui.data_mut(|d| d.remove::<MenuRequest>(id));
    }
    if !open && req.fresh {
        ui.ctx().request_repaint();
    }
}

/// Prepares a right-click at canvas point `p`: picks the menu and the selection it acts on.
/// - Typing: a click in a text frame places the caret there as a left click would, except
///   inside the selected text, which stays selected; elsewhere the text is left as it is.
/// - On an object: it is selected first unless it already is, as the Selection tool would.
/// - On nothing: the selection stays.
fn context_target(app: &mut DesignApp, p: Point, zoom: f64) -> crate::menus::ContextMenu {
    use crate::menus::ContextMenu;
    if app.session.wants_text() {
        // As the Type tool's click finds the frame: an empty unfilled frame counts by its area.
        let text_frame =
            hit_point_at(app, p, zoom).filter(|(id, _)| app.session.active().and_then(|st| st.doc.item(*id)).is_some_and(Item::is_text_frame));
        if let Some((id, sp)) = text_frame {
            // A press in the selected text keeps it for dragging; end that press without a move.
            if app.run("text.placeCaret", json!({"frame": id.0, "point": [sp.x, sp.y]})).is_ok_and(|r| r["dragging"] == json!(true)) {
                let _ = app.run("text.release", json!({"frame": id.0, "point": [sp.x, sp.y], "moved": true}));
            }
            crate::menus::prepare_spelling_context(app);
        } else {
            // Not on text: the caret may be anywhere, off screen too.
            app.spelling_context = None;
        }
        return ContextMenu::Text;
    }
    let Some((id, _)) = pick_at(app, p, zoom) else { return ContextMenu::Canvas };
    let direct = app.session.tool_id() == "directSelection";
    let Some((target, selected)) = app.session.active().map(|st| {
        let target = if direct { id } else { st.doc.top_level_of(id).unwrap_or(id) };
        (target, st.selection.contains(target))
    }) else {
        return ContextMenu::Canvas;
    };
    if !selected {
        let _ = app.run("selection.set", json!({"ids": [target.0], "content": direct}));
    }
    ContextMenu::Object
}

/// The frontmost item a selection click at canvas point `p` picks, as the Selection tool does,
/// and that point in its spread.
fn pick_at(app: &DesignApp, p: Point, zoom: f64) -> Option<(designcraft_doc::ItemId, Point)> {
    let st = app.session.active()?;
    let tol = 4.0 / zoom.max(1e-6);
    let (sr, sp) = st.canvas_layout().spread_containing(p, tol)?;
    let id = st.doc.pick_stack(sr, sp, tol, &st.selection.items).next()?;
    Some((id, sp))
}

/// [`item_at`] with the point in spread space.
fn hit_point_at(app: &DesignApp, p: Point, zoom: f64) -> Option<(designcraft_doc::ItemId, Point)> {
    let st = app.session.active()?;
    let tol = 4.0 / zoom.max(1e-6);
    let (sr, sp) = st.canvas_layout().spread_containing(p, tol)?;
    let id = st.doc.hit_stack(sr, sp, tol).next()?;
    Some((id, sp))
}

/// The frontmost item under canvas point `p` for putting something into it, hit as the tools do
/// for that: an empty closed shape counts by its whole area.
fn item_at(app: &DesignApp, p: Point, zoom: f64) -> Option<designcraft_doc::ItemId> {
    hit_point_at(app, p, zoom).map(|(id, _)| id)
}

/// The frame under a pointer over the canvas that takes a graphic (empty, holding a graphic, or
/// holding only graphics pasted into it): a graphic dropped there fills it instead of becoming a
/// new object. `None` when the pointer isn't over the canvas or over such a frame, for a locked
/// frame, which a drop never replaces, and for a line or any path that encloses no area, which
/// would become a zero-height image frame (#2290), as the place cursor skips them.
pub fn drop_frame(app: &DesignApp, screen: Option<Pos2>) -> Option<designcraft_doc::ItemId> {
    let rect = app.canvas_rect?;
    let pos = screen.filter(|p| rect.contains(*p))?;
    let v = app.view()?;
    let id = item_at(app, Xf::new(rect, v).to_canvas(pos), v.zoom)?;
    let it = app.session.active()?.doc.item(id)?;
    (!it.locked && it.path.encloses_area() && it.takes_graphic()).then_some(id)
}

/// Wheel, pinch and Alt/Ctrl/Cmd + wheel over the canvas: zoom at the pointer, else scroll.
fn wheel_navigate(app: &mut DesignApp, ui: &egui::Ui, resp: &egui::Response, xf: &Xf) {
    let alt = wheel_alt(ui);
    if resp.hovered() {
        let (scroll, zoom_delta, m, hover) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers, i.pointer.hover_pos()));
        if let Some(hp) = hover {
            if zoom_delta != 1.0 {
                zoom_at(app, hp, zoom_delta as f64);
            } else if m.command && scroll.y != 0.0 {
                zoom_at(app, hp, (1.0 + scroll.y as f64 * 0.003).clamp(0.5, 2.0));
            } else if alt && scroll != egui::Vec2::ZERO {
                // Alt + wheel zooms by as much as Ctrl/Cmd + wheel, which egui turns into `zoom_delta`.
                let speed = ui.ctx().options(|o| o.input_options.scroll_zoom_speed);
                zoom_at(app, hp, (speed * (scroll.x + scroll.y)).exp() as f64);
            } else if scroll != egui::Vec2::ZERO
                && let Some(v) = app.view_mut()
            {
                let scroll = xf.unrotate_delta(scroll);
                v.origin = Point::new(v.origin.x - scroll.x as f64 / v.zoom, v.origin.y - scroll.y as f64 / v.zoom);
            }
        }
    }
}

/// In a pass's events: where the primary button was released before the pass's first primary press, if it was, and
/// whether it is released again after the last one.
pub(super) fn primary_release_before_press(events: &[egui::Event]) -> (Option<Pos2>, bool) {
    let primary: Vec<(bool, Pos2)> = events
        .iter()
        .filter_map(|event| match event {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, .. } => Some((*pressed, *pos)),
            _ => None,
        })
        .collect();
    let Some(first_press) = primary.iter().position(|(pressed, _)| *pressed) else { return (None, false) };
    let before = primary[..first_press].iter().rev().find(|(pressed, _)| !pressed).map(|(_, at)| *at);
    let last_press = primary.iter().rposition(|(pressed, _)| *pressed).unwrap_or(first_press);
    let after = primary[last_press + 1..].iter().any(|(pressed, _)| !pressed);
    (before, after)
}

/// Where the primary button was last released in `events` (after its last primary press, if any).
pub(super) fn primary_release_pos(events: &[egui::Event]) -> Option<Pos2> {
    events
        .iter()
        .rev()
        .map_while(|event| match event {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, .. } => Some(Some(*pos)),
            egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: true, .. } => None,
            _ => Some(None),
        })
        .find_map(|pos| pos)
        .filter(|pos| pos.is_finite())
}

/// Where the primary button went down this pass, if egui no longer holds the press origin. A pointer that left (or whose
/// last event was malformed, which the input hook turns into `PointerGone`) ends the gesture: an earlier press of the pass
/// is not recovered past it, so a later release cannot complete it.
pub(super) fn recent_primary_press(ui: &egui::Ui) -> Option<Pos2> {
    ui.input(|i| {
        i.events
            .iter()
            .rev()
            .map_while(|event| match event {
                egui::Event::PointerGone => None,
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => Some(Some(*pos)),
                _ => Some(None),
            })
            .find_map(|pos| pos)
            .filter(|pos| pos.is_finite())
    })
}

/// Power Zoom: whether a press held still with the Hand tool (`active`) has now lasted half a
/// second. Keeps the hold's state under `hold_id`, and clears it when the hold ends.
fn power_zoom_fires(ui: &egui::Ui, hold_id: egui::Id, active: bool, latest: Option<Pos2>) -> bool {
    if !active {
        ui.data_mut(|d| d.remove::<(f64, bool)>(hold_id));
        return false;
    }
    let (now, origin_pos) = ui.input(|i| (i.time, i.pointer.press_origin()));
    let (start, fired): (f64, bool) = ui.data(|d| d.get_temp(hold_id)).unwrap_or((now, false));
    let still = origin_pos.zip(latest).is_some_and(|(o, l)| (o - l).length() < 3.0);
    if !fired && still && now - start >= 0.5 {
        ui.data_mut(|d| d.insert_temp(hold_id, (start, true)));
        return true;
    }
    ui.data_mut(|d| d.insert_temp(hold_id, (start, fired)));
    if !fired {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
    false
}

/// The zero point, ruler guide and column guide drags; whether one took this pass.
fn ruler_drags(app: &mut DesignApp, ui: &mut egui::Ui, resp: &egui::Response, rect: Rect, xf: &Xf, space: bool, menu_open: bool) -> bool {
    // The zero point and ruler guides need the rulers (hidden while the view is rotated).
    if !space && !menu_open && xf.rot == 0 && zero_point_drag(app, ui, resp, rect, xf) {
        return true;
    }
    // Hidden or locked guides can't stay selected.
    if (!app.ui.guides || app.ui.guides_locked) && app.session.active().is_some_and(|st| !st.selection.guides.is_empty()) {
        let _ = app.run("guide.deselect", json!({}));
    }
    if !space && !menu_open && xf.rot == 0 && guide_drag(app, ui, resp, rect, xf) {
        return true;
    }
    if !space && !menu_open && xf.rot == 0 && column_guide_drag(app, ui, resp, rect, xf) {
        return true;
    }
    false
}

/// Hand-tool panning (Space-drag, middle drag, or Alt held at a text press); whether it took this pass.
fn hand_pan(app: &mut DesignApp, ui: &mut egui::Ui, resp: &egui::Response, xf: &Xf, space: bool, wants_text: bool, menu_open: bool) -> bool {
    let tool_drag: bool = ui.data(|d| d.get_temp(egui::Id::unique(("canvas_pointer_down", app.pane)))).unwrap_or(false);
    let hand = space && !ui.input(|i| i.modifiers.command);
    if !tool_drag && ((hand && resp.dragged()) || resp.dragged_by(egui::PointerButton::Middle)) {
        let d = xf.unrotate_delta(resp.drag_delta());
        if let Some(v) = app.view_mut() {
            v.origin = Point::new(v.origin.x - d.x as f64 / v.zoom, v.origin.y - d.y as f64 / v.zoom);
        }
        return true;
    }
    // Editing text (Space types a space): Alt held at the press gives the Hand tool until the
    // button is released, and the caret stays. Alt pressed later in a text drag copies the text.
    let alt_hand_id = egui::Id::unique(("canvas_alt_hand", app.pane));
    let mut alt_hand: bool = ui.data(|d| d.get_temp(alt_hand_id)).unwrap_or(false);
    let (press, alt, primary_down) = ui.input(|i| (i.pointer.primary_pressed(), i.modifiers.alt, i.pointer.primary_down()));
    if press && alt && wants_text && !tool_drag && !menu_open && resp.hovered() {
        alt_hand = true;
    }
    if alt_hand {
        if resp.dragged() {
            pan(app, xf, resp.drag_delta());
        }
        ui.data_mut(|d| d.insert_temp(alt_hand_id, primary_down));
        return true;
    }
    false
}

/// A release ends the press run's last click; remembers where and when for the next press.
/// A press that became a drag is not a click, even if released within `max_click_dist` of where
/// it started, so the next press counts from one.
fn note_release(ui: &egui::Ui, clicks_id: egui::Id, latest: Option<Pos2>, now: f64, dragged: bool) {
    if let Some(c) = ui.data(|d| d.get_temp::<Clicks>(clicks_id)) {
        let pos = latest.unwrap_or(c.pos);
        let next = if dragged {
            Clicks { at: now, pos, n: 0 }
        } else {
            let dist = ui.ctx().options(|o| o.input_options.max_click_dist);
            release_clicks(c, pos, now, dist)
        };
        ui.data_mut(|d| d.insert_temp(clicks_id, next));
    }
}

/// Text typed with no composition: into the story the caret is in now. Text an automation step
/// injected is what the script sent: no key was pressed, so the input method the user has
/// selected says nothing about it.
fn insert_typed(app: &mut DesignApp, t: &str, shift: bool) {
    let injected = app.synthetic_injected && app.injected_events.iter().any(|e| matches!(e, egui::Event::Text(sent) if sent == t));
    let japanese = !injected && app.input_source.as_deref().is_some_and(japanese_input_source);
    let _ = app.run("text.insert", json!({"text": typed_text(t, japanese, shift)}));
}

/// Typing, IME input, a paste or a key press restarts the caret's blink.
fn restart_caret_blink(ctx: &egui::Context, e: &egui::Event) {
    if matches!(e, egui::Event::Text(_) | egui::Event::Ime(_) | egui::Event::Paste(_) | egui::Event::Key { pressed: true, .. }) {
        caret::reset(ctx);
    }
}

/// A new primary press over the canvas targets the page it is on and selects it in the Pages panel,
/// before the tool sees it, so an object is still where it is pressed. The Hand and Zoom tools only
/// move the view.
fn target_press(app: &mut DesignApp, ui: &egui::Ui, resp: &egui::Response, rect: Rect, xf: &Xf) {
    let tool = app.session.tool_id();
    if !ui.input(|i| i.pointer.primary_pressed()) || !resp.hovered() || matches!(tool, "hand" | "zoom") {
        return;
    }
    let at = ui.input(|i| i.pointer.press_origin()).or_else(|| recent_primary_press(ui));
    let Some(at) = at.filter(|p| if xf.rot == 0 { rect.contains(*p) } else { resp.rect.contains(*p) }) else { return };
    let p = xf.to_canvas(at);
    let picked = if matches!(tool, "selection" | "directSelection" | "freeTransform") { pick_at(app, p, xf.zoom).map(|(id, _)| id) } else { None };
    if super::view::target_pressed_page(app, p, picked) {
        crate::panels::pages::select_current(app);
    }
}

/// Give an open menu priority, then handle wheel/zoom/pan, spring Zoom, guide drags and primary pointer routing.
pub(super) fn handle_input(app: &mut DesignApp, ui: &mut egui::Ui, resp: &egui::Response, rect: Rect) {
    // A selection change made by a menu command or a forwarded key is announced here, ahead of
    // every gate below, so a focused panel field does not hold it back.
    if let Some(before) = app.ui.table_announce_from.take() {
        announce_table_move(app, ui.ctx(), before);
    }
    // While a context menu is open (in either pane), the click that closes it and the keys go to the menu.
    let menu_open = context_menu_open(ui.ctx());
    let Some(v) = app.view().copied() else { return };
    let xf = Xf::new(rect, &v);
    let wants_text = app.session.wants_text();
    let space = navigation_space(app, ui.ctx());
    wheel_navigate(app, ui, resp, &xf);
    let zoom = spring_zoom_mode(app, ui.ctx(), space);
    if spring_zoom_input(app, ui, resp, &xf, zoom) {
        return;
    }
    // Space-drag = hand (unless a tool drag is under way: then Space is a modifier, e.g. Live
    // Distribute while resizing). Middle-drag pans too, with any tool; tools only
    // see the primary button.
    // A column guide drag keeps the pointer until the button is up, whatever Space or a menu does
    // meanwhile.
    if ui.data(|d| d.get_temp::<ColumnDrag>(egui::Id::unique((COLUMN_DRAG, app.pane)))).is_some() && column_guide_drag(app, ui, resp, rect, &xf) {
        return;
    }
    if hand_pan(app, ui, resp, &xf, space, wants_text, menu_open) {
        return;
    }
    if ruler_drags(app, ui, resp, rect, &xf, space, menu_open) {
        return;
    }
    if !space && !menu_open {
        target_press(app, ui, resp, rect, &xf);
    }
    if super::table_cursor::handle(app, ui, resp, rect, &xf) {
        return;
    }
    let m = ui.input(|i| mods(i, space));
    let vi = app.view_info();
    let pos = |p: Pos2| xf.to_canvas(p);
    let mut events: Vec<PointerEvent> = Vec::new();
    let down_id = egui::Id::unique(("canvas_pointer_down", app.pane));
    let press_id = egui::Id::unique(("canvas_pointer_press", app.pane));
    let mut down: bool = ui.data(|d| d.get_temp(down_id)).unwrap_or(false);
    let mut press: Option<CanvasPress> = if down { ui.data(|d| d.get_temp(press_id)) } else { None };
    let clicks_id = egui::Id::unique(("canvas_clicks", app.pane));
    let (pressed, released, origin, latest, now) =
        ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.press_origin(), i.pointer.latest_pos(), i.time));
    // A complete click can arrive in one pass: release clears egui's held origin.
    // Recover the actual primary press position, preserving the origin for held gestures.
    let origin = origin.or_else(|| recent_primary_press(ui));
    let in_view = |o: Pos2| if xf.rot == 0 { rect.contains(o) } else { resp.rect.contains(o) };
    let push_drag = |events: &mut Vec<PointerEvent>, press: &mut Option<CanvasPress>, p: Pos2, egui_dragged: bool| {
        if !p.is_finite() {
            return;
        }
        let Some(st) = press.as_mut() else { return };
        if !st.dragging && (egui_dragged || (p - st.origin).length() >= DRAG_THRESHOLD_PX) {
            st.dragging = true;
        }
        if st.dragging && p != st.last {
            events.push(PointerEvent { kind: PointerKind::Drag, pos: pos(p), mods: m, clicks: 1 });
            st.last = p;
        }
    };
    // The craft UI runtime gives a pass at most one press, as its last pointer event, so the pass that carries a new
    // press can also carry the release of the press held from an earlier pass, before it. That release ends the held
    // press first, at its own position: the tool sees one press and its release, then the next press.
    let mut released = released;
    if down
        && pressed
        && let (Some(at), after) = ui.input(|i| primary_release_before_press(&i.events))
    {
        let at = if at.is_finite() { at } else { latest.unwrap_or(rect.center()) };
        push_drag(&mut events, &mut press, at, false);
        note_release(ui, clicks_id, Some(at), now, press.is_some_and(|st| st.dragging));
        events.push(PointerEvent { kind: PointerKind::Up, pos: pos(at), mods: m, clicks: 1 });
        down = false;
        press = None;
        released = after;
    }
    if pressed
        && !space
        && !menu_open
        && let Some(o) = origin.filter(|o| in_view(*o) && resp.hovered())
    {
        // Count presses in a row here: egui reports double and triple clicks only on release and
        // stops at three, but a press must know (word, line, paragraph, story).
        let (delay, dist) = ui.ctx().options(|o| (o.input_options.max_double_click_delay, o.input_options.max_click_dist));
        let n = press_count(ui.data(|d| d.get_temp(clicks_id)), o, now, delay, dist);
        ui.data_mut(|d| d.insert_temp(clicks_id, Clicks { at: f64::NEG_INFINITY, pos: o, n }));
        caret::reset(ui.ctx());
        events.push(PointerEvent { kind: PointerKind::Down, pos: pos(o), mods: m, clicks: n });
        down = true;
        press = Some(CanvasPress { origin: o, last: o, dragging: false });
    }
    let drag_pos = if released { ui.input(|i| primary_release_pos(&i.events)).or(latest) } else { latest };
    // Deliver drags from the tools' 3 px threshold instead of waiting for egui's 6 px
    // `max_click_dist` (and flush pre-release motion up to the release position without pulling
    // in movement that arrived after the release).
    if down && let Some(p) = drag_pos {
        if press.is_some() {
            push_drag(&mut events, &mut press, p, resp.dragged());
        } else if resp.dragged() && resp.drag_delta() != egui::Vec2::ZERO {
            events.push(PointerEvent { kind: PointerKind::Drag, pos: pos(p), mods: m, clicks: 1 });
        }
    }
    // Power Zoom: holding the Hand tool still for half a second turns the press into one.
    let hold_id = egui::Id::unique(("canvas_hold", app.pane));
    if power_zoom_fires(ui, hold_id, down && !released && app.session.tool_id() == "hand" && !m.alt, latest) {
        let p = pos(latest.unwrap_or(rect.center()));
        events.push(PointerEvent { kind: PointerKind::Up, pos: p, mods: m, clicks: 1 });
        events.push(PointerEvent { kind: PointerKind::Down, pos: p, mods: Mods { alt: true, ..m }, clicks: 1 });
    }
    if down && released {
        note_release(ui, clicks_id, drag_pos, now, press.is_some_and(|st| st.dragging));
        let p = drag_pos.unwrap_or(rect.center());
        events.push(PointerEvent { kind: PointerKind::Up, pos: pos(p), mods: m, clicks: 1 });
        down = false;
        press = None;
    } else if !down && let Some(p) = resp.hover_pos() {
        events.push(PointerEvent { kind: PointerKind::Move, pos: pos(p), mods: m, clicks: 1 });
    }
    ui.data_mut(|d| {
        d.insert_temp(down_id, down);
        if let Some(st) = press.filter(|_| down) {
            d.insert_temp(press_id, st);
        } else {
            d.remove::<CanvasPress>(press_id);
        }
    });
    for e in events {
        // A committed table gesture says what it changed.
        use designcraft_engine::cmd::table::{TableGesture, duplicated_tracks, selected_table_size};
        let up = e.kind == PointerKind::Up;
        let size_before = if up { selected_table_size(&app.session) } else { None };
        app.session.committed_table_gesture = None;
        // A press starts to act on the selection; the rest of the gesture goes on with it.
        let result =
            if e.kind == PointerKind::Down { hidden::action(app, "", |app| app.session.pointer(&e, vi)) } else { app.session.pointer(&e, vi) };
        let committed = app.session.committed_table_gesture.take().filter(|_| up);
        let gesture = committed.or_else(|| if up { duplicated_tracks(size_before, selected_table_size(&app.session)) } else { None });
        if let Err(err) = result {
            let err = err.to_string();
            // A press on a repeated header or footer row is refused away from the keyboard focus:
            // the status line says why, and so does the live region.
            match app.session.repeated_row_at(e.pos, vi.zoom).filter(|text| *text == err) {
                Some(text) => {
                    let text = crate::i18n::tr(&app.ui.language, text).to_string();
                    app.status_announced(text);
                }
                None => app.status(err),
            }
        } else if let Some(g) = gesture
            && app.session.active().is_some_and(|st| st.interaction.is_none())
        {
            let (msg, n) = match g {
                TableGesture::Tracks { column, change } => {
                    let n = change.unsigned_abs();
                    let msg = match (change > 0, column, n == 1) {
                        (true, false, true) => "Added 1 row",
                        (true, false, false) => "Added {n} rows",
                        (true, true, true) => "Added 1 column",
                        (true, true, false) => "Added {n} columns",
                        (false, false, true) => "Removed 1 row",
                        (false, false, false) => "Removed {n} rows",
                        (false, true, true) => "Removed 1 column",
                        (false, true, false) => "Removed {n} columns",
                    };
                    (msg, n)
                }
                TableGesture::ResizedTable => ("Resized table", 0),
                TableGesture::Duplicated { column, n } => (
                    match (column, n == 1) {
                        (true, true) => "Duplicated 1 column",
                        (true, false) => "Duplicated {n} columns",
                        (false, true) => "Duplicated 1 row",
                        (false, false) => "Duplicated {n} rows",
                    },
                    n,
                ),
            };
            let text = crate::i18n::tr(&app.ui.language, msg).replace("{n}", &n.to_string());
            craft_ui_widgets::contract::announce(ui.ctx(), text, craft_ui_widgets::contract::Politeness::Polite);
        }
    }
    app.after_engine();
    // Right-click: tools only see the primary button, so it starts no gesture; it opens the menu.
    if resp.secondary_clicked()
        && !down
        && !space
        && app.ui.screen_mode != ScreenMode::Presentation
        && let Some(o) = resp.interact_pointer_pos().filter(|o| in_view(*o))
    {
        let kind = context_target(app, xf.to_canvas(o), xf.zoom);
        let pass = ui.ctx().cumulative_pass_nr();
        ui.data_mut(|d| d.insert_temp(context_menu_id(app.pane), MenuRequest { kind, at: o, pass, fresh: true }));
        ui.ctx().request_repaint();
    }
    if resp.clicked() || resp.drag_started() {
        resp.request_focus();
    }
    ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, KEYS));
    // Keyboard for the active tool. A field focused when the frame began keeps this frame's keys.
    let field_id = field_focused_id(ui.ctx());
    let field = ui.ctx().text_edit_focused() || ui.data(|d| d.get_temp::<bool>(field_id)).unwrap_or(false);
    let panel_cell = crate::panels::special_characters::cell_has_focus(ui.ctx());
    if menu_open || modal_open(app) || (field && !resp.has_focus()) || panel_cell || !keyboard_pane(app) {
        return;
    }
    canvas_events(app, ui, wants_text, vi);
    finish_pending_ime_delete(app, ui.ctx());
    let _ = DVec2::ZERO;
}

/// One pass's keyboard events for the canvas: the input method, typing, the clipboard and the active tool's keys.
fn canvas_events(app: &mut DesignApp, ui: &egui::Ui, wants_text: bool, vi: designcraft_engine::ViewInfo) {
    // Keys of a frame that began composing are the IME's too (a Backspace that empties the marked
    // text must not delete the character before it).
    let composing_at_start = app.session.tool_composing();
    let evs = ui.input(|i| i.events.clone());
    // The modifiers held at each event: they may be released later in the same frame. Shift+Space
    // needs them, and so does Paste in Place natively, where egui-winit sends a ⌘+V chord as a
    // paste without its key press (the web also gets the key press, and the shortcut table has
    // already run the command).
    let mut held =
        ui.data(|d| d.get_temp::<(egui::Modifiers, egui::Modifiers)>(modifiers_id())).map_or_else(|| ui.input(|i| i.modifiers), |(start, _)| start);
    let control_keys_id = control_keys_id(ui.ctx());
    let control_keys = ui.data(|d| d.get_temp::<ControlKeys>(control_keys_id)).unwrap_or_default();
    for e in evs {
        if let egui::Event::ModifiersChanged(m) = &e {
            held = *m;
        }
        if control_keys.take(&e, held) {
            continue;
        }
        restart_caret_blink(ui.ctx(), &e);
        #[cfg(not(target_arch = "wasm32"))]
        let chord = if matches!(e, egui::Event::Paste(_)) { crate::menus::paste_chord_command(app, held) } else { None };
        let composing = composing_at_start || app.session.tool_composing();
        match e {
            egui::Event::Ime(ime) if wants_text => ime_event(app, ui.ctx(), ime, vi),
            // Keys the IME passes through come as text only while nothing is marked.
            egui::Event::Text(t) if wants_text && !composing => insert_typed(app, &t, held.shift),
            // The IME owns the keyboard until it commits: no typing, clipboard or editing keys.
            egui::Event::Text(_)
            | egui::Event::Paste(_)
            | egui::Event::PasteImage(_)
            | egui::Event::Copy
            | egui::Event::Cut
            | egui::Event::Key { .. }
                if composing => {}
            #[cfg(not(target_arch = "wasm32"))]
            egui::Event::Paste(t) if chord.is_some() => {
                if let Some(id) = chord
                    && crate::menus::enabled(app, id)
                {
                    if id == "edit.pasteInPlace" && wants_text && !t.is_empty() {
                        let _ = app.run_clipboard_paste_event(id, json!({"text": t}));
                    } else {
                        let params = if wants_text && !t.is_empty() { json!({"text": t}) } else { serde_json::Value::Null };
                        crate::menus::activate(app, id, &params);
                    }
                }
            }
            egui::Event::Paste(t) if wants_text => {
                // Formatted when the system clipboard still holds what was copied here;
                // Shift (⇧⌘V) pastes without formatting.
                let plain = ui.input(|i| i.modifiers.shift);
                let id = if plain { "edit.pasteWithoutFormatting" } else { "edit.paste" };
                let _ = app.run(id, json!({"text": t}));
            }
            // A clipboard image with no text (a screenshot, an image copied in a browser).
            egui::Event::PasteImage(image) => {
                let _ = app.paste_clipboard_image(crate::ClipboardImage::from_color_image(&image));
            }
            egui::Event::Copy | egui::Event::Cut if wants_text => {
                // `run` puts the copied text on the system clipboard.
                let id = if matches!(e, egui::Event::Cut) { "edit.cut" } else { "edit.copy" };
                let _ = app.run(id, json!({}));
            }
            // Without a native menu bar the copy and paste keys arrive only as these events.
            egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) if !app.native_menu => {
                let (id, params) = match e {
                    egui::Event::Copy => ("edit.copy", serde_json::Value::Null),
                    egui::Event::Cut => ("edit.cut", serde_json::Value::Null),
                    egui::Event::Paste(t) => ("edit.paste", json!({"text": t})),
                    _ => continue,
                };
                if crate::menus::enabled(app, id) {
                    crate::menus::activate(app, id, &params);
                }
            }
            egui::Event::Key { key, pressed: true, modifiers, .. } => {
                let before = table_selection(app);
                tool_key(app, key, modifiers, vi);
                announce_table_move(app, ui.ctx(), before);
            }
            _ => {}
        }
    }
}

/// The text and cell selection, for comparing before and after a key or a command, with the
/// document they belong to: a selection in another document is no table move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TableSelection {
    doc: Option<(u64, u64)>,
    text: Option<designcraft_doc::TextSel>,
    cells: Option<designcraft_doc::TableSel>,
}

pub(crate) fn table_selection(app: &DesignApp) -> TableSelection {
    app.session.doc().map_or(TableSelection { doc: None, text: None, cells: None }, |d| TableSelection {
        doc: Some((d.uid, d.identity_epoch)),
        text: d.selection.text,
        cells: d.selection.cells,
    })
}

/// Keeps the selection from before a change made away from the canvas's key handling, so the
/// canvas announces it on its next frame. A kept selection from another document gives way, so
/// a document switch followed by a change in the new document still announces that change.
pub(crate) fn announce_table_change_later(app: &mut DesignApp, before: TableSelection) {
    if table_selection(app) != before {
        match &mut app.ui.table_announce_from {
            Some(kept) if kept.doc == before.doc => {}
            slot => *slot = Some(before),
        }
    }
}

/// Says where a key moved the selection in a table, through the window's polite live region:
/// the new cell range, a selected table, the new cell, or the caret leaving the table.
fn announce_table_move(app: &DesignApp, ctx: &egui::Context, before: TableSelection) {
    let after = table_selection(app);
    if after == before || after.doc != before.doc {
        return;
    }
    let Ok(d) = app.session.doc() else { return };
    let lang = &app.ui.language;
    let table_cell = |t: Option<designcraft_doc::TextSel>| t.and_then(|t| t.cell).filter(|c| c.footnote_id().is_none());
    // A text range in a story (not a cell) that takes in a table's anchor character.
    let covers_table = |t: Option<designcraft_doc::TextSel>| {
        t.filter(|t| t.cell.is_none() && !t.is_caret())
            .and_then(|t| d.doc.story(t.story).and_then(|s| s.text.get(t.range())))
            .is_some_and(|r| r.contains(designcraft_doc::TABLE_ANCHOR))
    };
    let text = if let Some(sel) = after.cells.filter(|_| after.cells != before.cells) {
        let n = d.doc.story(sel.story).and_then(|s| s.find_table(sel.table)).map_or(0, |t| t.selected_owners(sel.range).len());
        if n == 1 {
            crate::i18n::tr(lang, "1 cell selected").to_owned()
        } else {
            crate::i18n::tr(lang, "{n} cells selected").replace("{n}", &n.to_string())
        }
    } else if covers_table(after.text) && !covers_table(before.text) {
        crate::i18n::tr(lang, "Table selected").to_owned()
    } else if let Some(c) =
        table_cell(after.text).filter(|c| table_cell(before.text) != Some(*c) || (before.cells.is_some() && after.cells.is_none()))
    {
        crate::i18n::tr(lang, "Row {r}, column {c}").replace("{r}", &(c.row + 1).to_string()).replace("{c}", &(c.col + 1).to_string())
    } else if table_cell(before.text).is_some() && after.text.is_some_and(|t| t.cell.is_none()) {
        crate::i18n::tr(lang, "Before table").to_owned()
    } else {
        return;
    };
    craft_ui_widgets::contract::announce(ctx, text, craft_ui_widgets::contract::Politeness::Polite);
}

/// A key for the active tool (caret movement, nudging, Backspace); Escape it leaves alone
/// deselects.
pub(super) fn tool_key(app: &mut DesignApp, key: egui::Key, modifiers: egui::Modifiers, vi: designcraft_engine::ViewInfo) {
    let k = match key {
        egui::Key::ArrowLeft => ToolKey::Left,
        egui::Key::ArrowRight => ToolKey::Right,
        egui::Key::ArrowUp => ToolKey::Up,
        egui::Key::ArrowDown => ToolKey::Down,
        egui::Key::Enter => ToolKey::Enter,
        egui::Key::Escape => ToolKey::Escape,
        egui::Key::Backspace => ToolKey::Backspace,
        egui::Key::Delete => ToolKey::Delete,
        egui::Key::Tab => ToolKey::Tab,
        egui::Key::Home => ToolKey::Home,
        egui::Key::End => ToolKey::End,
        egui::Key::PageUp => ToolKey::PageUp,
        egui::Key::PageDown => ToolKey::PageDown,
        _ => return,
    };
    let m = Mods { shift: modifiers.shift, alt: modifiers.alt, cmd: modifiers.command, ctrl: modifiers.ctrl, space: false };
    hidden::action(app, "", |app| {
        // An Escape the tool did not take deselects, as everywhere else, only with no gesture in progress.
        let busy = app.session.tool_busy();
        let handled = app.session.tool_key(k, m, vi).unwrap_or(false);
        if !handled && k == ToolKey::Escape && !busy {
            let _ = app.run("edit.deselectAll", json!({}));
        }
        app.after_engine();
    });
}

/// The keys a floating panel's own OS window left over once the shortcuts took theirs: the
/// clipboard and the active tool's keys, as the canvas handles them while no text is edited.
/// `modifiers` are those held in that window; egui-winit sends ⌘C, ⌘X and ⌘V as `Copy`, `Cut`
/// and `Paste` without their key press.
pub(crate) fn forwarded_keys(app: &mut DesignApp, events: Vec<egui::Event>, modifiers: egui::Modifiers) {
    // Presentation is for viewing: the canvas takes no keys there.
    if !keyboard_pane(app)
        || modal_open(app)
        || app.session.wants_text()
        || app.session.tool_composing()
        || app.ui.screen_mode == ScreenMode::Presentation
    {
        return;
    }
    let vi = app.view_info();
    for e in events {
        #[cfg(not(target_arch = "wasm32"))]
        let chord = if matches!(e, egui::Event::Paste(_)) { crate::menus::paste_chord_command(app, modifiers) } else { None };
        // The web keeps floating panels in the page, so nothing is forwarded there.
        #[cfg(target_arch = "wasm32")]
        let chord: Option<&str> = {
            let _ = modifiers;
            None
        };
        let (id, params) = match (e, chord) {
            (egui::Event::Paste(_), Some(id)) => (id, serde_json::Value::Null),
            (egui::Event::Copy, _) if !app.native_menu => ("edit.copy", serde_json::Value::Null),
            (egui::Event::Cut, _) if !app.native_menu => ("edit.cut", serde_json::Value::Null),
            (egui::Event::Paste(t), _) if !app.native_menu => ("edit.paste", json!({"text": t})),
            (egui::Event::PasteImage(image), _) => {
                let _ = app.paste_clipboard_image(crate::ClipboardImage::from_color_image(&image));
                continue;
            }
            (egui::Event::Key { key, pressed: true, modifiers, .. }, _) => {
                let before = table_selection(app);
                tool_key(app, key, modifiers, vi);
                announce_table_change_later(app, before);
                continue;
            }
            _ => continue,
        };
        if crate::menus::enabled(app, id) {
            crate::menus::activate(app, id, &params);
        }
    }
}

/// A dialog or Quick Apply has the keyboard. The canvas keeps egui's focus behind a modal, and it
/// runs before the modal draws, so it must not also act on the Esc or Return that closes it.
pub(super) fn modal_open(app: &DesignApp) -> bool {
    app.ui.dialog.is_some() || app.ui.palette.is_some() || app.hidden_spreads.alert_open()
}

/// Does the current pane take the keyboard? Both panes (split, or the second window) see the same
/// events, so typing, tool keys, the clipboard and the input method serve only the focused pane.
pub(super) fn keyboard_pane(app: &DesignApp) -> bool {
    app.pane == app.focus_pane
}

/// The count of a press at `pos` at time `now`: one more than the last press when it comes within
/// the double-click delay of the last release and near where that release was, else 1.
pub(super) fn press_count(last: Option<Clicks>, pos: Pos2, now: f64, delay: f64, dist: f32) -> u8 {
    match last {
        Some(c) if now - c.at <= delay && (pos - c.pos).length() <= dist => c.n.saturating_add(1),
        _ => 1,
    }
}

/// The record a release at `pos` leaves: a release away from its press ended a drag, which is
/// not a click, so the next press counts from one.
pub(super) fn release_clicks(press: Clicks, pos: Pos2, now: f64, dist: f32) -> Clicks {
    let n = if (pos - press.pos).length() <= dist { press.n } else { 0 };
    Clicks { at: now, pos, n }
}
