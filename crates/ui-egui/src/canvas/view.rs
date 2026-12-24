use super::{CanvasLayout, DRect, DVec2, DesignApp, Document, Point, Pos2, Rect, SpreadRef, Value, View, Xf};

/// Fit the current spread (or page) in the canvas.
pub fn fit(app: &mut DesignApp, rect: Rect, what: &str) {
    let Some(st) = app.session.active() else { return };
    let layout = st.canvas_layout();
    let cur = current_slot(app, &layout).unwrap_or(0);
    let Some(slot) = layout.slots.get(cur) else { return };
    let mut b = slot.bounds;
    if what == "page"
        && let Some(sp) = st.doc.spread(slot.spread)
    {
        let center = app.view().map(|v| v.origin.x + rect.width() as f64 / 2.0 / v.zoom).unwrap_or(0.0);
        let c = slot.to_spread(Point::new(center, slot.bounds.center().y));
        let pi = sp.page_at_x(c.x).unwrap_or(0);
        b = slot.xf.transform_rect_bbox(sp.pages[pi].bounds());
    }
    if what == "all" {
        b = layout.slots.iter().map(|s| s.bounds).reduce(|a, b| a.union(b)).unwrap_or(b);
    }
    if what == "selection" {
        // Fit Selection in Window: the selected objects (on their spread's slot).
        let sel: Vec<designcraft_geom::Rect> = st
            .selection
            .items
            .iter()
            .filter_map(|id| {
                let loc = st.doc.find(*id)?;
                let slot = layout.slots.iter().find(|s| s.spread == loc.spread)?;
                Some(slot.xf.transform_rect_bbox(st.doc.item(*id)?.bounds()))
            })
            .collect();
        let Some(u) = sel.into_iter().reduce(|a, b| a.union(b)) else { return };
        b = u.inflate(u.width().max(u.height()) * 0.05 + 1.0, u.width().max(u.height()) * 0.05 + 1.0);
    }
    fit_bounds(app, rect, b);
}

/// Zoom and scroll so canvas rectangle `b` fills the canvas `rect`.
fn fit_bounds(app: &mut DesignApp, rect: Rect, b: DRect) {
    let pad = 40.0;
    let zoom =
        ((rect.width() as f64 - 2.0 * pad) / b.width().max(1e-6)).min((rect.height() as f64 - 2.0 * pad) / b.height().max(1e-6)).clamp(0.05, 40.0);
    let origin = Point::new(b.center().x - rect.width() as f64 / 2.0 / zoom, b.center().y - rect.height() as f64 / 2.0 / zoom);
    if let Some(v) = app.view_mut() {
        *v = View { zoom, origin, fitted: true, rotation: v.rotation };
    }
}

/// Fit spread `r` (a document or parent spread on the canvas as it is laid out now) in the canvas.
/// Before the canvas has a size, the next frame fits whatever spread is current.
pub fn show_spread(app: &mut DesignApp, r: SpreadRef) {
    let Some(st) = app.session.active() else { return };
    let Some(b) = st.canvas_layout().slot(r).map(|s| s.bounds) else { return };
    match app.canvas_rect {
        Some(rect) => fit_bounds(app, rect, b),
        None => {
            if let Some(v) = app.view_mut() {
                v.fitted = false;
            }
        }
    }
}

/// Shows object `id` when it is on the other kind of page than the view: a parent page while the
/// document pages show, or a document page while the parent pages do. Parent editing switches,
/// with the selection and the search's place kept ([`designcraft_engine::Session::edit_parents_keeping_find`]),
/// and the object is centred, zoomed out only when it doesn't fit. On its own kind of page nothing
/// is done: there the view follows the caret ([`follow_caret`]), which a switch of parent editing
/// does not move.
pub fn show_item_across_parents(app: &mut DesignApp, id: designcraft_doc::ItemId) {
    let Some(st) = app.session.active() else { return };
    let Some(loc) = st.doc.find(id) else { return };
    let on_parent = matches!(loc.spread, SpreadRef::Parent(_));
    if st.editing_parents == on_parent {
        return;
    }
    if let Err(e) = app.session.edit_parents_keeping_find(on_parent) {
        app.status(e.to_string());
        return;
    }
    app.after_engine();
    let b = {
        let Some(st) = app.session.active() else { return };
        let layout = st.canvas_layout();
        let (Some(slot), Some(it)) = (layout.slot(loc.spread), st.doc.item_at(&loc)) else { return };
        slot.xf.transform_rect_bbox(st.doc.parent_xf(&loc).transform_rect_bbox(it.bounds()))
    };
    let Some(rect) = app.canvas_rect else { return };
    // No leave point for Go Back: the view left behind is a place in the other pages' layout, and
    // read against this one it would name a page the view never showed.
    let fits = app.view().is_some_and(|v| b.width() * v.zoom <= rect.width() as f64 - 80.0 && b.height() * v.zoom <= rect.height() as f64 - 80.0);
    if fits {
        if let Some(v) = app.view_mut() {
            v.origin = Point::new(b.center().x - rect.width() as f64 / 2.0 / v.zoom, b.center().y - rect.height() as f64 / 2.0 / v.zoom);
        }
    } else {
        fit_bounds(app, rect, b);
    }
    note_jump(app, true);
}

/// Index of the slot nearest the view centre; the first one while the view has never been placed.
pub fn current_slot(app: &DesignApp, layout: &CanvasLayout) -> Option<usize> {
    let (view, rect) = (app.view()?, app.canvas_rect?);
    if *view == View::default() {
        // A new document's view points nowhere in particular yet: it opens on the first spread.
        return Some(0);
    }
    slot_near_centre(view, rect, layout)
}

/// Index of the slot nearest the centre of `view` shown in a canvas of size `r`.
fn slot_near_centre(v: &View, r: Rect, layout: &CanvasLayout) -> Option<usize> {
    let c = Point::new(v.origin.x + r.width() as f64 / 2.0 / v.zoom, v.origin.y + r.height() as f64 / 2.0 / v.zoom);
    let dist = |pb: DRect| {
        if c.y < pb.y0 {
            pb.y0 - c.y
        } else if c.y > pb.y1 {
            c.y - pb.y1
        } else {
            0.0
        }
    };
    layout
        .slots
        .iter()
        .enumerate()
        .min_by(|a, b| {
            dist(a.1.pasteboard)
                .total_cmp(&dist(b.1.pasteboard))
                .then_with(|| (a.1.bounds.center().y - c.y).abs().total_cmp(&(b.1.bounds.center().y - c.y).abs()))
        })
        .map(|(i, _)| i)
}

/// Document `uid` has had its pasteboards refreshed, so its spreads may sit elsewhere on the canvas
/// than in `old` (its layout before): move each pane's view by how far the spread nearest its centre
/// moved, so it keeps showing the same part of the document.
pub fn keep_views_in_place(app: &mut DesignApp, uid: u64, old: &CanvasLayout) {
    let Some(new) = app.session.documents().iter().find(|d| d.uid == uid).map(|d| d.canvas_layout()) else { return };
    for pane in 0..2u8 {
        let key = if pane == 1 { uid ^ (1 << 63) } else { uid };
        let rect = if app.pane == pane { app.canvas_rect } else { app.other_pane.as_ref().and_then(|o| o.1) };
        let Some((view, rect)) = app.views.get(&key).zip(rect) else { continue };
        let Some(before) = slot_near_centre(view, rect, old).and_then(|i| old.slots.get(i)) else { continue };
        let Some(after) = new.slot(before.spread) else { continue };
        let delta = after.bounds.origin() - before.bounds.origin();
        if delta.x == 0.0 && delta.y == 0.0 || !delta.x.is_finite() || !delta.y.is_finite() {
            continue;
        }
        if let Some(v) = app.views.get_mut(&key) {
            v.origin += delta;
        }
        if let Some((pk, pv)) = app.ui.presentation_view.as_mut()
            && *pk == key
        {
            pv.origin += delta;
        }
    }
}

/// Keep the views of documents the engine refreshed pasteboards of (a switch or a close) in place.
pub fn apply_view_shifts(app: &mut DesignApp) {
    for (uid, old) in std::mem::take(&mut app.session.view_shifts) {
        keep_views_in_place(app, uid, &old);
    }
}

/// The spread under the view centre (a parent spread while parents are edited).
pub fn current_spread(app: &DesignApp) -> Option<SpreadRef> {
    let st = app.session.active()?;
    let layout = st.canvas_layout();
    Some(layout.slots.get(current_slot(app, &layout)?)?.spread)
}

/// The spread nearest the view centre and the centre in that spread's coordinates.
pub fn view_centre(app: &DesignApp) -> Option<(SpreadRef, Point)> {
    let st = app.session.active()?;
    let layout = st.canvas_layout();
    let slot = layout.slots.get(current_slot(app, &layout)?)?;
    let v = app.view()?;
    let r = app.canvas_rect?;
    let c = Point::new(v.origin.x + r.width() as f64 / 2.0 / v.zoom, v.origin.y + r.height() as f64 / 2.0 / v.zoom);
    Some((slot.spread, slot.to_spread(c)))
}

/// Where a file dropped on the window lands: the spread under the pointer, or under the view
/// centre when the pointer isn't over the canvas, and that point in spread coordinates.
pub fn drop_point(app: &DesignApp, screen: Option<Pos2>) -> Option<(SpreadRef, Point)> {
    let rect = app.canvas_rect?;
    let Some(pos) = screen.filter(|p| rect.contains(*p)) else { return view_centre(app) };
    let st = app.session.active()?;
    st.canvas_layout().spread_at(Xf::new(rect, app.view()?).to_canvas(pos))
}

/// Absolute page index under the view centre.
pub fn current_page(app: &DesignApp) -> Option<usize> {
    let st = app.session.active()?;
    let layout = st.canvas_layout();
    let i = current_slot(app, &layout)?;
    let slot = layout.slots.get(i)?;
    let SpreadRef::Doc(si) = slot.spread else { return None };
    let v = app.view()?;
    let r = app.canvas_rect?;
    let c = slot.to_spread(Point::new(v.origin.x + r.width() as f64 / 2.0 / v.zoom, slot.bounds.center().y));
    let pi = st.doc.spreads[si].page_at_x(c.x).unwrap_or(0);
    Some(st.doc.first_page_of_spread(si) + pi)
}

/// The Page tool selection, or the page in view, without crossing canvas modes.
pub fn page_target(app: &DesignApp) -> Option<(SpreadRef, usize)> {
    let st = app.session.active()?;
    let selected = st.canvas_layout().selected_page(&st.doc, &st.selection);
    if st.editing_parents && st.selection.parent_page.is_some() {
        return selected;
    }
    selected.or_else(|| current_spread_page(app))
}

/// The spread (document or parent) under the view centre and the page index within it: where
/// commands that act "on the page I am working on" should go.
pub fn current_spread_page(app: &DesignApp) -> Option<(SpreadRef, usize)> {
    let st = app.session.active()?;
    let layout = st.canvas_layout();
    let i = current_slot(app, &layout)?;
    let slot = layout.slots.get(i)?;
    let v = app.view()?;
    let r = app.canvas_rect?;
    let c = slot.to_spread(Point::new(v.origin.x + r.width() as f64 / 2.0 / v.zoom, slot.bounds.center().y));
    let pg = st.doc.spread(slot.spread)?.page_at_x(c.x).unwrap_or(0);
    Some((slot.spread, pg))
}

/// The selected parent page, or the parent page under the view centre.
pub fn current_parent_page(app: &DesignApp) -> Option<(usize, usize)> {
    let (SpreadRef::Parent(si), pi) = page_target(app)? else { return None };
    Some((si, pi))
}

/// The page box's entries (the status bar's, and Properties › Page), as InDesign's: the
/// document's pages by name, then the parents by label ("A-Parent").
pub struct PageBox {
    pub names: Vec<String>,
    /// The entry in view: the parent shown while parents are edited, else the page.
    pub current: usize,
    /// How many of `names` are pages; the parents follow.
    pub pages: usize,
    parents: Vec<designcraft_doc::SpreadId>,
}

impl PageBox {
    /// The name of the entry in view ("3", "A-Parent").
    pub fn current_name(&self) -> &str {
        self.names.get(self.current).map_or("", String::as_str)
    }
}

pub fn page_box(app: &DesignApp) -> Option<PageBox> {
    let st = app.session.active()?;
    let pages = st.doc.page_count();
    let mut names: Vec<String> = (0..pages).map(|i| app.session.page_label(i)).collect();
    names.extend(st.doc.parents.iter().map(|p| p.parent.as_ref().map(|i| i.label()).unwrap_or_default()));
    let current = match current_parent_page(app) {
        Some((pi, _)) => pages + pi,
        None => current_page(app).unwrap_or(0).min(pages.saturating_sub(1)),
    };
    Some(PageBox { names, current, pages, parents: st.doc.parents.iter().map(|p| p.id).collect() })
}

/// Shows entry `i` of `b`: a page (leaving the parents, if they are shown) or a parent.
pub fn page_box_go(app: &mut DesignApp, b: &PageBox, i: usize) {
    if i < b.pages {
        if app.session.active().is_some_and(|st| st.editing_parents) {
            let _ = app.run("layout.parents.edit", serde_json::json!({"on": false}));
            // Fit the page's spread first, then centre the page: a later refit would centre the
            // spread, and the page box would then show its other page.
            let spread = app.session.active().and_then(|st| st.doc.page_loc(i)).map(|(si, _)| SpreadRef::Doc(si));
            if let Some(r) = spread {
                show_spread(app, r);
            }
        }
        go_to_page(app, i);
    } else if let Some(id) = b.parents.get(i - b.pages) {
        let _ = app.run("layout.parents.edit", serde_json::json!({"parent": id.0}));
    }
}

/// Scroll so absolute page `abs` is centred (keeps zoom). A jump Go Back can return from.
pub fn go_to_page(app: &mut DesignApp, abs: usize) {
    note_jump(app, false);
    centre_page(app, abs);
    note_jump(app, true);
}

fn centre_page(app: &mut DesignApp, abs: usize) {
    let Some(st) = app.session.active() else { return };
    let layout = st.canvas_layout_for(false);
    let Some(pr) = layout.page_rect(&st.doc, abs) else { return };
    let Some(rect) = app.canvas_rect else { return };
    if let Some(v) = app.view_mut() {
        v.origin = Point::new(pr.center().x - rect.width() as f64 / 2.0 / v.zoom, pr.center().y - rect.height() as f64 / 2.0 / v.zoom);
    }
}

/// Scroll so `r`, a rectangle on spread `spread` as the canvas lays it out now, is in the middle of
/// the view from top to bottom, and from side to side when no part of it is in view across (keeps
/// zoom). A jump Go Back can return from.
pub fn go_to_spread_rect(app: &mut DesignApp, spread: SpreadRef, r: DRect) {
    note_jump(app, false);
    centre_spread_rect(app, spread, r);
    note_jump(app, true);
}

fn centre_spread_rect(app: &mut DesignApp, spread: SpreadRef, r: DRect) {
    let Some(st) = app.session.active() else { return };
    let layout = st.canvas_layout();
    let Some(b) = layout.slot(spread).map(|s| s.xf.transform_rect_bbox(r)) else { return };
    let Some(rect) = app.canvas_rect else { return };
    if let Some(v) = app.view_mut() {
        let (w, h) = (rect.width() as f64 / v.zoom, rect.height() as f64 / v.zoom);
        let x = if b.x1 > v.origin.x && b.x0 < v.origin.x + w { v.origin.x } else { b.center().x - w / 2.0 };
        v.origin = Point::new(x, b.center().y - h / 2.0);
    }
}

/// Screen points kept between the caret and the edge of the view when the view follows it.
const CARET_MARGIN: f32 = 8.0;

/// Keep the caret in sight. When it has moved (typing, the arrow keys, a command that takes it into a
/// note, undo) to where its line isn't wholly in view, scroll just enough to show the whole line (as
/// InDesign does), keeping zoom. Scrolling by hand doesn't move the caret, so it never pulls the view
/// back; nor does showing another document. `rect` is the unrotated view, as `Xf::new` takes it.
pub(crate) fn follow_caret(app: &mut DesignApp, ctx: &egui::Context, rect: Rect) {
    let Some(st) = app.session.active() else { return };
    // Where the caret is, not the whole selection: Select All moves only the anchor, and the caret
    // that did not move keeps the view where it is.
    let caret = st.selection.text.map(|t| designcraft_doc::TextSel { anchor: t.focus, ..t });
    let now = (st.uid, st.editing_parents, caret);
    let key = egui::Id::unique("canvas-caret-seen").with(app.pane);
    let seen = ctx.data(|d| d.get_temp::<(u64, bool, Option<designcraft_doc::TextSel>)>(key));
    if seen == Some(now) {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(key, now));
    // A document (or its parent pages) just shown keeps its view. In a split, only the pane with the
    // keyboard follows the caret; the other keeps its place, and having recorded the caret, it
    // doesn't jump when it takes the keyboard.
    if seen.is_none_or(|(uid, parents, _)| (uid, parents) != (now.0, now.1)) || now.2.is_none() || !super::input::keyboard_pane(app) {
        return;
    }
    let Some(v) = app.view().copied().filter(|v| v.fitted) else { return };
    let Some((top, bottom)) = app.session.text_caret(app.view_info()) else { return };
    let xf = Xf::new(rect, &v);
    let (a, b) = (xf.unrotate(xf.to_screen(top)), xf.unrotate(xf.to_screen(bottom)));
    let area = rect.shrink(CARET_MARGIN);
    // How far the line's ends stand outside the area along one axis; a line longer than the area
    // shows from its start.
    let shift = |lo: f32, hi: f32, min: f32, max: f32| {
        if lo < min || hi - lo > max - min {
            lo - min
        } else if hi > max {
            hi - max
        } else {
            0.0
        }
    };
    let dx = shift(a.x.min(b.x), a.x.max(b.x), area.min.x, area.max.x);
    let dy = shift(a.y.min(b.y), a.y.max(b.y), area.min.y, area.max.y);
    if (dx == 0.0 && dy == 0.0) || !dx.is_finite() || !dy.is_finite() || v.zoom <= 0.0 {
        return;
    }
    if let Some(v) = app.view_mut() {
        v.origin = Point::new(v.origin.x + f64::from(dx) / v.zoom, v.origin.y + f64::from(dy) / v.zoom);
    }
}

/// The document's pages by id, in page order.
fn page_ids(doc: &Document) -> Vec<designcraft_doc::ids::PageId> {
    doc.spreads.iter().flat_map(|s| s.pages.iter().map(|p| p.id)).collect()
}

/// The page in view and the view centre's offset from that page's centre. Parent pages have none,
/// nor has a view still waiting to be fitted (leaving parent pages for a document page).
pub(crate) fn page_in_view(app: &DesignApp) -> Option<(designcraft_doc::ids::PageId, DVec2)> {
    let st = app.session.active().filter(|st| !st.editing_parents)?;
    let (v, r) = (app.view().filter(|v| v.fitted)?, app.canvas_rect?);
    let abs = current_page(app)?;
    let id = st.doc.page(abs)?.id;
    let pr = st.canvas_layout_for(false).page_rect(&st.doc, abs)?;
    let c = Point::new(v.origin.x + r.width() as f64 / 2.0 / v.zoom, v.origin.y + r.height() as f64 / 2.0 / v.zoom);
    Some((id, c - pr.center()))
}

/// Layout ▸ Go Back / Go Forward record jumps (Go to Page, the page and spread commands, the Pages
/// panel), not scrolling: where the view is when a jump starts, and where the jump took it.
fn note_jump(app: &mut DesignApp, to: bool) {
    let Some((id, offset)) = page_in_view(app) else { return };
    if let Some(h) = app.page_history_mut() {
        if to { h.visit(id, offset) } else { h.leave(id, offset) }
    }
}

/// Whether Layout ▸ Go Back (`step` < 0) or Go Forward has a page to go to from the view as it is.
pub fn can_go_through_history(app: &DesignApp, step: isize) -> bool {
    let Some(st) = app.session.active().filter(|st| !st.editing_parents) else { return false };
    // A view still waiting to be fitted is refitted next frame, which would replace the destination.
    if !app.view().is_some_and(|v| v.fitted) {
        return false;
    }
    let ids = page_ids(&st.doc);
    let Some(mut h) = app.page_history().cloned() else { return false };
    if let Some((id, offset)) = page_in_view(app) {
        h.leave(id, offset);
    }
    h.can_go(step, |id| ids.contains(&id))
}

/// Layout ▸ Go Back (`step` < 0) or Go Forward: show the page viewed before or after this one, where
/// the view was on it (zoom kept).
pub fn go_through_history(app: &mut DesignApp, step: isize) {
    if !app.view().is_some_and(|v| v.fitted) {
        return;
    }
    note_jump(app, false);
    let Some(ids) = app.session.active().filter(|st| !st.editing_parents).map(|st| page_ids(&st.doc)) else { return };
    let Some((id, offset)) = app.page_history_mut().and_then(|h| h.go(step, |id| ids.contains(&id))) else { return };
    let Some(st) = app.session.active() else { return };
    let Some(pr) = ids.iter().position(|p| *p == id).and_then(|abs| st.canvas_layout_for(false).page_rect(&st.doc, abs)) else { return };
    let Some(rect) = app.canvas_rect else { return };
    let c = pr.center() + offset;
    if let Some(v) = app.view_mut() {
        v.origin = Point::new(c.x - rect.width() as f64 / 2.0 / v.zoom, c.y - rect.height() as f64 / 2.0 / v.zoom);
    }
}

/// Presentation: the spread in view, centred and as large as `rect` allows.
pub(super) fn present_fit(app: &mut DesignApp, rect: Rect) {
    let Some(st) = app.session.active() else { return };
    let layout = st.canvas_layout();
    let Some(b) = current_slot(app, &layout).and_then(|i| layout.slots.get(i)).map(|s| s.bounds) else { return };
    if b.width() <= 0.0 || b.height() <= 0.0 {
        return;
    }
    let zoom = (rect.width() as f64 / b.width()).min(rect.height() as f64 / b.height()).clamp(0.05, 40.0);
    let origin = Point::new(b.center().x - rect.width() as f64 / 2.0 / zoom, b.center().y - rect.height() as f64 / 2.0 / zoom);
    if let Some(v) = app.view_mut() {
        v.zoom = zoom;
        v.origin = origin;
    }
}

/// Centre the spread `delta` spreads after (or before) the one in view (keeps zoom); stops at the
/// first and last spread. Parent spreads while they are being edited.
pub fn step_spread(app: &mut DesignApp, delta: isize) {
    // At the first or last spread only the view moves, within the spread: no jump for Go Back.
    let jump = spread_step(app, delta).is_some_and(|(cur, to)| cur != to);
    if jump {
        note_jump(app, false);
    }
    centre_spread(app, delta);
    if jump {
        note_jump(app, true);
    }
}

/// The slot in view and the one `delta` spreads after (or before) it, stopping at the ends.
fn spread_step(app: &DesignApp, delta: isize) -> Option<(usize, usize)> {
    let st = app.session.active()?;
    let layout = st.canvas_layout();
    let cur = current_slot(app, &layout)?;
    Some((cur, cur.saturating_add_signed(delta).min(layout.slots.len().saturating_sub(1))))
}

fn centre_spread(app: &mut DesignApp, delta: isize) {
    let Some((_, to)) = spread_step(app, delta) else { return };
    let Some(st) = app.session.active() else { return };
    let layout = st.canvas_layout();
    let Some(b) = layout.slots.get(to).map(|s| s.bounds) else { return };
    let Some(rect) = app.canvas_rect else { return };
    if let Some(v) = app.view_mut() {
        v.origin = Point::new(b.center().x - rect.width() as f64 / 2.0 / v.zoom, b.center().y - rect.height() as f64 / 2.0 / v.zoom);
    }
}

pub fn zoom_at(app: &mut DesignApp, screen: Pos2, factor: f64) {
    let Some(rect) = app.canvas_rect else { return };
    let Some(v) = app.view_mut() else { return };
    let xf = Xf::new(rect, v);
    let c = xf.to_canvas(screen);
    let screen = xf.unrotate(screen);
    let nz = (v.zoom * factor).clamp(0.05, 40.0);
    v.zoom = nz;
    v.origin = Point::new(c.x - (screen.x - rect.min.x) as f64 / nz, c.y - (screen.y - rect.min.y) as f64 / nz);
}

pub fn set_zoom(app: &mut DesignApp, z: f64) {
    let Some(rect) = app.canvas_rect else { return };
    let cur = app.view().map(|v| v.zoom).unwrap_or(1.0);
    zoom_at(app, rect.center(), z / cur);
}

pub fn apply_view_request(app: &mut DesignApp, p: &Value) {
    if let Some(r) = p.get("showSpread").and_then(|v| serde_json::from_value::<SpreadRef>(v.clone()).ok()) {
        show_spread(app, r);
    }
    // Power Zoom (Hand tool, Alt-press): zoom out to the spread, aim a view-sized rectangle, zoom
    // back in where it was released.
    if let Some(phase) = p.get("powerZoom").and_then(Value::as_str) {
        let at = p.get("at").and_then(Value::as_array).map(|a| Point::new(a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0)));
        match phase {
            "start" => {
                if let (Some(v), Some(rect)) = (app.view().copied(), app.canvas_rect) {
                    let centre = Xf::new(rect, &v).to_canvas(rect.center());
                    app.power_zoom = Some((v.zoom, at.unwrap_or(centre)));
                    fit(app, rect, "spread");
                }
            }
            "move" => {
                if let (Some(pz), Some(a)) = (&mut app.power_zoom, at) {
                    pz.1 = a;
                }
            }
            _ => {
                if let (Some((z, c)), Some(rect)) = (app.power_zoom.take(), app.canvas_rect)
                    && let Some(v) = app.view_mut()
                {
                    let c = at.unwrap_or(c);
                    v.zoom = z;
                    v.origin = Point::new(c.x - rect.width() as f64 / 2.0 / z, c.y - rect.height() as f64 / 2.0 / z);
                }
            }
        }
    }
    if let Some(d) = p.get("pan").and_then(Value::as_array) {
        let (dx, dy) = (d.first().and_then(Value::as_f64).unwrap_or(0.0), d.get(1).and_then(Value::as_f64).unwrap_or(0.0));
        if let Some(v) = app.view_mut() {
            v.origin = Point::new(v.origin.x - dx / v.zoom, v.origin.y - dy / v.zoom);
        }
    }
    if let (Some(a), Some(rect)) = (p.get("zoomAt").and_then(Value::as_array), app.canvas_rect)
        && let Some(v) = app.view()
    {
        let c = Point::new(a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0));
        let xf = Xf::new(rect, v);
        let s = xf.to_screen(c);
        zoom_at(app, s, p.get("factor").and_then(Value::as_f64).unwrap_or(2.0));
    }
}
