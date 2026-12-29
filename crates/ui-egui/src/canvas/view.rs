use super::hidden::{self, Goal};
use super::{CanvasLayout, DRect, DVec2, DesignApp, Document, Point, Pos2, Rect, SpreadRef, SpreadSlot, Value, View, Xf};

/// Fit the current spread (or page) in the canvas.
pub fn fit(app: &mut DesignApp, rect: Rect, what: &str) {
    let Some(st) = app.session.active() else { return };
    let layout = st.canvas_layout();
    let cur = current_slot(app, &layout).unwrap_or(0);
    let Some(slot) = layout.slots.get(cur) else { return };
    let mut b = slot.bounds;
    let mut to = None;
    if what == "page"
        && let Some(sp) = st.doc.spread(slot.spread)
    {
        let pi = current_spread_page(app).filter(|(sr, _)| *sr == slot.spread).map_or(0, |(_, pi)| pi);
        if let Some(pg) = sp.pages.get(pi) {
            b = slot.xf.transform_rect_bbox(pg.bounds());
        }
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
        let Some(u) = sel.into_iter().reduce(|a, b| a.union(b)) else {
            if !st.selection.items.is_empty() {
                hidden::stops_at_selection(app, Goal::FitSelection);
            }
            return;
        };
        b = u.inflate(u.width().max(u.height()) * 0.05 + 1.0, u.width().max(u.height()) * 0.05 + 1.0);
        to = selected_spread(st, &layout);
    }
    fit_bounds(app, rect, b);
    if let Some(sr) = to {
        went_to(app, sr);
    }
}

/// The spread of the first selected object that is on one `layout` holds.
fn selected_spread(st: &designcraft_engine::DocState, layout: &CanvasLayout) -> Option<SpreadRef> {
    st.selection.items.iter().find_map(|id| layout.slot(st.doc.find(*id)?.spread)).map(|s| s.spread)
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
    went_to(app, r);
}

/// Index of the slot of the targeted page, else of the slot nearest the view centre.
pub fn current_slot(app: &DesignApp, layout: &CanvasLayout) -> Option<usize> {
    held_target(app, layout).map(|h| h.slot).or_else(|| middle_slot(app, layout))
}

/// Index of the slot in the middle of the view, whichever page is current: what measures the canvas
/// as it is seen goes by it (the rulers, the zero point, a guide's readout). The first one while the
/// view has never been placed.
pub(super) fn middle_slot(app: &DesignApp, layout: &CanvasLayout) -> Option<usize> {
    let (view, rect) = (app.view()?, app.canvas_rect?);
    if *view == View::default() {
        // A new document's view points nowhere in particular yet: it opens on the first spread.
        return Some(0);
    }
    slot_near_centre(view, rect, layout)
}

/// Where a target that still holds is in a layout.
struct Held {
    slot: usize,
    /// The page's index in its spread.
    page: usize,
    /// Its spread is the one nearest the view centre.
    in_middle: bool,
}

/// The targeted page, while it holds: as long as the view shows part of it, and its spread is in the
/// middle or the view has not gone to another spread since the page was targeted. A press on a page
/// away from the middle so keeps its target, and scrolling on gives it up. A page picked in the
/// panel holds wherever the view is, and so does the parent page the Page tool selected, which comes
/// first.
fn held_target(app: &DesignApp, layout: &CanvasLayout) -> Option<Held> {
    let st = app.session.active()?;
    let doc = &st.doc;
    let (view, rect) = (app.view()?, app.canvas_rect?);
    let near = layout.slots.get(middle_slot(app, layout)?)?;
    if let Some((sr @ SpreadRef::Parent(_), page)) = layout.selected_page(doc, &st.selection) {
        let slot = layout.slots.iter().position(|s| s.spread == sr)?;
        return Some(Held { slot, page, in_middle: near.spread == sr });
    }
    let target = app.page_targets.get(&app.view_key()?)?;
    let (i, slot, pi) = layout.slots.iter().enumerate().find_map(|(i, slot)| {
        let pi = doc.spread(slot.spread)?.pages.iter().position(|p| p.id == target.page)?;
        Some((i, slot, pi))
    })?;
    let in_middle = near.spread == slot.spread;
    let unmoved = || doc.spread(near.spread).is_some_and(|sp| sp.id == target.centre);
    let seen = || {
        let Some(page) = doc.spread(slot.spread).and_then(|sp| sp.pages.get(pi)) else { return false };
        part_in_view(view, rect, slot.xf.transform_rect_bbox(page.bounds())).is_some()
    };
    (target.kept || (seen() && (in_middle || unmoved()))).then_some(Held { slot: i, page: pi, in_middle })
}

/// The part of canvas rectangle `b` that `view` shows. `rect` is the unrotated view, as `Xf::new`
/// takes it, so its sides are already those of a view turned by a quarter.
fn part_in_view(view: &View, rect: Rect, b: DRect) -> Option<DRect> {
    let (w, h) = (rect.width() as f64 / view.zoom, rect.height() as f64 / view.zoom);
    let o = view.origin;
    let part = DRect::new(b.x0.max(o.x), b.y0.max(o.y), b.x1.min(o.x + w), b.y1.min(o.y + h));
    (part.x1 > part.x0 && part.y1 > part.y0).then_some(part)
}

/// The absolute index of the targeted document page, while it holds.
pub(crate) fn targeted_page(app: &DesignApp) -> Option<usize> {
    held_target(app, &app.session.active()?.canvas_layout())?;
    current_page(app)
}

/// Make page `page` (of the document, or of a parent while parents are edited) the target of the
/// view as it stands. Call it after moving the view.
pub(crate) fn target_page(app: &mut DesignApp, page: designcraft_doc::PageId) {
    let Some((key, st)) = app.view_key().zip(app.session.active()) else { return };
    let layout = st.canvas_layout();
    let near = middle_slot(app, &layout).and_then(|i| layout.slots.get(i));
    let Some(centre) = near.and_then(|s| st.doc.spread(s.spread)).map(|sp| sp.id) else { return };
    app.page_targets.insert(key, crate::state::PageTarget { page, centre, kept: false });
}

/// Without a target the page under the view centre is the current one.
fn clear_target(app: &mut DesignApp) {
    if let Some(key) = app.view_key() {
        app.page_targets.remove(&key);
    }
}

/// Once a pass, after the canvas took its input: drops a target the view has left, so that
/// scrolling back doesn't bring it back, and notes that the view has reached the target's spread.
pub(super) fn settle_target(app: &mut DesignApp) {
    let Some((key, st)) = app.view_key().zip(app.session.active()) else { return };
    let layout = st.canvas_layout();
    let held = held_target(app, &layout).and_then(|h| {
        let sp = st.doc.spread(layout.slots.get(h.slot)?.spread)?;
        Some((sp.id, sp.pages.get(h.page)?.id, h.in_middle))
    });
    match held {
        // Not the page the Page tool selected instead: the target gives way to it.
        Some((spread, page, in_middle)) if app.page_targets.get(&key).is_some_and(|t| t.page == page) => {
            if let Some(target) = app.page_targets.get_mut(&key).filter(|_| in_middle) {
                target.centre = spread;
            }
        }
        _ => clear_target(app),
    }
    crate::panels::pages::follow_parent(app);
}

/// The view went to spread `sr` by a command or a press. A parent it went to is the current one, so
/// a page of another that the Page tool holds selected is let go, and its row is selected. With
/// this, [`current_parent`] is the one answer to which parent is current: the page box, the row, the
/// steps, what is announced and every command read it. Scrolling and zooming go nowhere.
fn took_parent(app: &mut DesignApp, sr: SpreadRef) {
    let SpreadRef::Parent(i) = sr else { return };
    let Some(st) = app.session.active_mut() else { return };
    let Some(id) = st.doc.parents.get(i).map(|p| p.id) else { return };
    if st.selection.parent_page.is_some_and(|(selected, _)| selected != id) {
        st.selection.parent_page = None;
        st.bump_revision();
    }
    crate::panels::pages::select_parent_row(app, id);
}

/// The view went to something on spread `sr`, and no page of it in particular. A parent is the current
/// one then, also when what the view went to left another in the middle. One the view shows no page
/// of changes nothing: which parent is current goes by what is in view.
fn went_to(app: &mut DesignApp, sr: SpreadRef) {
    let SpreadRef::Parent(parent) = sr else {
        clear_target(app);
        return;
    };
    let page = app.session.active().and_then(|st| {
        let layout = st.canvas_layout();
        let slot = layout.slot(sr)?;
        let page = st.doc.spread(sr)?.pages.get(page_across(app, slot)?)?;
        let shown = part_in_view(app.view()?, app.canvas_rect?, slot.xf.transform_rect_bbox(page.bounds())).is_some();
        let in_middle = middle_slot(app, &layout).and_then(|i| layout.slots.get(i)).is_some_and(|near| near.spread == sr);
        Some((page.id, shown || in_middle))
    });
    if page.is_some_and(|(_, in_view)| !in_view) {
        return;
    }
    clear_target(app);
    took_parent(app, sr);
    if let Some((page, _)) = page
        && current_parent(app) != Some(parent)
    {
        target_page(app, page);
    }
}

/// A command went to the selection, or to the caret, on `caret`: the parent that is on is the current
/// one if the view, which stays, shows it.
pub(super) fn went_to_selection(app: &mut DesignApp, caret: Option<SpreadRef>) {
    let Some(st) = app.session.active() else { return };
    let on = caret.or_else(|| selected_spread(st, &st.canvas_layout()));
    if let Some(sr @ SpreadRef::Parent(_)) = on
        && current_spread(app) != Some(sr)
    {
        went_to(app, sr);
    }
}

/// Parent `id` was picked in the Pages panel: while parents are edited it is the current one, though
/// the view stays.
pub(crate) fn keep_parent(app: &mut DesignApp, id: designcraft_doc::SpreadId) {
    let Some(st) = app.session.active().filter(|st| st.editing_parents) else { return };
    let Some((i, sp)) = st.doc.parents.iter().enumerate().find(|(_, p)| p.id == id) else { return };
    // The page the Page tool holds on that parent stays the one.
    let held = st.selection.parent_page.filter(|(parent, _)| *parent == id).map_or(0, |(_, pi)| pi);
    let page = sp.pages.get(held).or(sp.pages.first()).map(|p| p.id);
    took_parent(app, SpreadRef::Parent(i));
    if let Some(page) = page {
        target_page(app, page);
        if let Some(target) = app.view_key().and_then(|k| app.page_targets.get_mut(&k)) {
            target.kept = true;
        }
    }
}

/// A press at canvas point `p` targets the page it is on: with a selection tool on an object, the
/// page under the centre of the object's bounds; on the pasteboard, the nearest page of its spread.
/// Whether there is one.
pub(super) fn target_pressed_page(app: &mut DesignApp, p: Point, picked: Option<designcraft_doc::ItemId>) -> bool {
    let Some(st) = app.session.active() else { return false };
    let Some((sr, at)) = st.canvas_layout().spread_containing(p, 0.0) else { return false };
    let x = picked.and_then(|id| st.doc.item(id)).map_or(at.x, |it| it.bounds().center().x);
    let page = st.doc.spread(sr).and_then(|sp| sp.pages.get(sp.page_at_x(x)?)).map(|pg| pg.id);
    let Some(page) = page else { return false };
    target_page(app, page);
    took_parent(app, sr);
    true
}

/// Index of the slot nearest the centre of `view` shown in a canvas of size `r`.
pub(super) fn slot_near_centre(v: &View, r: Rect, layout: &CanvasLayout) -> Option<usize> {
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
/// than with `old` (its pasteboard bounds before): move each pane's view by how far the spread nearest its centre
/// moved, so it keeps showing the same part of the document.
pub fn keep_views_in_place(app: &mut DesignApp, uid: u64, old: &designcraft_engine::PasteboardBounds) {
    for pane in 0..2u8 {
        let key = if pane == 1 { uid ^ (1 << 63) } else { uid };
        let Some((view, rect)) = app.views.get(&key).zip(app.pane_canvas_rect(pane)) else { continue };
        let Some(st) = app.session.documents().iter().find(|d| d.uid == uid) else { return };
        let lay = hidden::lays_out(app, key);
        let old = CanvasLayout::with_extents(&st.doc, st.editing_parents, Some(old), lay);
        let new = st.canvas_layout_with(st.editing_parents, lay);
        let Some(before) = slot_near_centre(view, rect, &old).and_then(|i| old.slots.get(i)) else { continue };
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
    app.hidden_spreads.forget(uid);
}

/// Keep the views in place where the engine refreshed pasteboards (a switch or a close of a document)
/// or spreads were hidden or unhidden.
pub fn apply_view_shifts(app: &mut DesignApp) {
    hidden::sync(app);
    for (uid, old) in std::mem::take(&mut app.session.view_shifts) {
        keep_views_in_place(app, uid, &old);
    }
    hidden::settle(app);
}

/// The targeted page's spread, else the one under the view centre (a parent spread while parents
/// are edited).
pub fn current_spread(app: &DesignApp) -> Option<SpreadRef> {
    let st = app.session.active()?;
    let layout = st.canvas_layout();
    Some(layout.slots.get(current_slot(app, &layout)?)?.spread)
}

/// The current spread and the point, in its coordinates, that stands for the middle of the view:
/// that middle, but with a target only while it is on the targeted page. Else it is the middle of
/// what the view shows of that page, or of the page when it shows none.
pub fn view_centre(app: &DesignApp) -> Option<(SpreadRef, Point)> {
    let st = app.session.active()?;
    let layout = st.canvas_layout();
    let v = app.view()?;
    let r = app.canvas_rect?;
    let c = Point::new(v.origin.x + r.width() as f64 / 2.0 / v.zoom, v.origin.y + r.height() as f64 / 2.0 / v.zoom);
    let slot = layout.slots.get(current_slot(app, &layout)?)?;
    let c = match held_target(app, &layout) {
        Some(h) => {
            let page = slot.xf.transform_rect_bbox(st.doc.spread(slot.spread)?.pages.get(h.page)?.bounds());
            if page.contains(c) { c } else { part_in_view(v, r, page).unwrap_or(page).center() }
        }
        None => c,
    };
    Some((slot.spread, slot.to_spread(c)))
}

/// Where a file dropped on the window lands: the spread under the pointer and that point in its
/// coordinates, or [`view_centre`] when the pointer isn't over the canvas.
pub fn drop_point(app: &DesignApp, screen: Option<Pos2>) -> Option<(SpreadRef, Point)> {
    let rect = app.canvas_rect?;
    let Some(pos) = screen.filter(|p| rect.contains(*p)) else { return view_centre(app) };
    let st = app.session.active()?;
    st.canvas_layout().spread_at(Xf::new(rect, app.view()?).to_canvas(pos))
}

/// The absolute index of the targeted page, else of the page under the view centre.
pub fn current_page(app: &DesignApp) -> Option<usize> {
    let (SpreadRef::Doc(si), pi) = current_spread_page(app)? else { return None };
    Some(app.session.active()?.doc.first_page_of_spread(si) + pi)
}

/// The Page tool selection, or the current page, without crossing canvas modes.
pub fn page_target(app: &DesignApp) -> Option<(SpreadRef, usize)> {
    let st = app.session.active()?;
    let selected = st.canvas_layout().selected_page(&st.doc, &st.selection);
    selected.or_else(|| current_spread_page(app))
}

/// The spread (document or parent) of the targeted page, else the one under the view centre, and
/// the page index within it: where commands that act "on the page I am working on" should go.
pub fn current_spread_page(app: &DesignApp) -> Option<(SpreadRef, usize)> {
    let st = app.session.active()?;
    let layout = st.canvas_layout();
    if let Some(h) = held_target(app, &layout) {
        return Some((layout.slots.get(h.slot)?.spread, h.page));
    }
    let slot = layout.slots.get(current_slot(app, &layout)?)?;
    Some((slot.spread, page_across(app, slot)?))
}

/// The page of the spread in `slot` that is nearest the view centre from side to side.
fn page_across(app: &DesignApp, slot: &SpreadSlot) -> Option<usize> {
    let (v, r) = (app.view()?, app.canvas_rect?);
    let c = slot.to_spread(Point::new(v.origin.x + r.width() as f64 / 2.0 / v.zoom, slot.bounds.center().y));
    Some(app.session.active()?.doc.spread(slot.spread)?.page_at_x(c.x).unwrap_or(0))
}

/// The page (document or parent) the view shows most of, whichever page is current. Of pages it shows as much of, the
/// current one, else the one nearest the view centre. `None` while no page is in view or the view was never placed.
fn page_most_in_view(app: &DesignApp) -> Option<(SpreadRef, usize)> {
    let (st, rect) = (app.session.active()?, app.canvas_rect?);
    let view = app.view().filter(|v| **v != View::default())?;
    let layout = st.canvas_layout();
    let centre = Xf::new(rect, view).to_canvas(rect.center());
    let mut shown = Vec::new();
    for slot in &layout.slots {
        for (pi, page) in st.doc.spread(slot.spread)?.pages.iter().enumerate() {
            let bounds = slot.xf.transform_rect_bbox(page.bounds());
            if let Some(part) = part_in_view(view, rect, bounds) {
                shown.push(((slot.spread, pi), part.area(), (bounds.center() - centre).hypot()));
            }
        }
    }
    // Pages of one spread differ by rounding alone when both are wholly in view.
    let most = shown.iter().map(|(_, area, _)| *area).fold(0.0, f64::max) * 0.99;
    shown.retain(|(_, area, _)| *area >= most);
    let current = current_spread_page(app).filter(|current| shown.iter().any(|(page, ..)| page == current));
    current.or_else(|| shown.iter().min_by(|a, b| a.2.total_cmp(&b.2)).map(|(page, ..)| *page))
}

/// While parents are edited, the current parent (index in `doc.parents`) and its page: what is shown
/// as current and what commands act on ([`took_parent`]).
pub fn current_parent_page(app: &DesignApp) -> Option<(usize, usize)> {
    // `page_target` finds the Page tool's page before the canvas has a size, too.
    let (SpreadRef::Parent(si), pi) = page_target(app)? else { return None };
    Some((si, pi))
}

/// The parent of [`current_parent_page`].
pub fn current_parent(app: &DesignApp) -> Option<usize> {
    current_parent_page(app).map(|(i, _)| i)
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

    /// The entry the view shows most of: [`Self::current`] can be a page at its edge that was clicked.
    pub(crate) fn most_in_view(&self, app: &DesignApp) -> usize {
        match (page_most_in_view(app), app.session.active()) {
            (Some((SpreadRef::Doc(si), pi)), Some(st)) => st.doc.first_page_of_spread(si) + pi,
            (Some((SpreadRef::Parent(i), _)), _) => self.pages + i,
            _ => self.current,
        }
    }

    /// What names each entry in Go to Page: its name, or `+n` for a page after another of the same name.
    pub(crate) fn texts(&self) -> Vec<String> {
        let mut taken = std::collections::HashSet::new();
        let text = |(at, name): (usize, &String)| {
            if taken.insert(name.trim().to_lowercase()) || at >= self.pages { name.clone() } else { format!("+{}", at + 1) }
        };
        self.names.iter().enumerate().map(text).collect()
    }

    /// Where entry `i` leads.
    pub(crate) fn destination(&self, i: usize) -> Option<designcraft_engine::Destination> {
        use designcraft_engine::Destination;
        if i < self.pages { Some(Destination::Page(i)) } else { self.parents.get(i - self.pages).copied().map(Destination::Parent) }
    }

    /// The entry `text` leads to, as Go to Page reads it.
    pub(crate) fn entry_of(&self, app: &DesignApp, text: &str) -> Option<usize> {
        use designcraft_engine::Destination;
        match app.session.resolve_destination(text)? {
            Destination::Page(abs) => Some(abs),
            Destination::Parent(id) => self.parents.iter().position(|parent| *parent == id).map(|at| self.pages + at),
        }
    }
}

pub fn page_box(app: &DesignApp) -> Option<PageBox> {
    let st = app.session.active()?;
    let pages = st.doc.page_count();
    let mut names: Vec<String> = (0..pages).map(|i| app.session.page_label(i)).collect();
    names.extend(st.doc.parents.iter().map(|p| p.parent.as_ref().map(|i| i.label()).unwrap_or_default()));
    let current = match current_parent(app) {
        Some(pi) => pages + pi,
        None => current_page(app).unwrap_or(0).min(pages.saturating_sub(1)),
    };
    Some(PageBox { names, current, pages, parents: st.doc.parents.iter().map(|p| p.id).collect() })
}

/// Shows entry `i` of `b`: a page (leaving the parents, if they are shown) or a parent.
pub fn page_box_go(app: &mut DesignApp, b: &PageBox, i: usize) {
    if i < b.pages {
        show_page(app, i);
    } else if let Some(id) = b.parents.get(i - b.pages) {
        show_parent(app, *id);
    }
}

/// [`go_to_page`], leaving the parents first if they are shown.
pub fn show_page(app: &mut DesignApp, abs: usize) {
    hidden::action(app, "", |app| show_page_in_action(app, abs));
}

fn show_page_in_action(app: &mut DesignApp, abs: usize) {
    if hidden::stops(app, abs, Goal::Page) {
        return;
    }
    if app.session.active().is_some_and(|st| st.editing_parents) {
        let _ = app.run("layout.parents.edit", serde_json::json!({"on": false}));
        // Fit the page's spread first, then centre the page.
        let spread = app.session.active().and_then(|st| st.doc.page_loc(abs)).map(|(si, _)| SpreadRef::Doc(si));
        if let Some(r) = spread {
            show_spread(app, r);
        }
    }
    go_to_page(app, abs);
}

/// Show parent `id` for editing, fitted in the view, its first page the target. Its label.
pub fn show_parent(app: &mut DesignApp, id: designcraft_doc::SpreadId) -> Option<String> {
    app.run("layout.parents.edit", serde_json::json!({"on": true, "parent": id.0})).ok()?;
    let (first, label) = parent_page_and_label(app, id)?;
    if let Some(page) = first {
        target_page(app, page);
    }
    Some(label)
}

fn parent_page_and_label(app: &DesignApp, id: designcraft_doc::SpreadId) -> Option<(Option<designcraft_doc::PageId>, String)> {
    let doc = &app.session.active()?.doc;
    let sp = doc.parents.get(doc.parent_index(id)?)?;
    Some((sp.pages.first().map(|p| p.id), sp.parent.as_ref()?.label()))
}

/// Go to what `text` names, as Go to Page reads it: a page, or a parent, which opens for editing.
/// → {page} (1-based position) or {parent} (id). A page on a hidden spread is refused to automation;
/// from the window it raises the alert.
pub fn go_to_destination(app: &mut DesignApp, text: &str) -> Result<Value, String> {
    if let Some(destination) = app.session.resolve_destination(text) {
        return go_to(app, destination);
    }
    let shown: String = text.chars().take(40).collect();
    Err(crate::i18n::tr(&app.ui.language, "No page or parent \"{text}\"").replace("{text}", &shown))
}

/// [`go_to_destination`] for a `destination` already known.
pub(crate) fn go_to(app: &mut DesignApp, destination: designcraft_engine::Destination) -> Result<Value, String> {
    use designcraft_engine::Destination;
    match destination {
        Destination::Page(abs) => {
            if let Some(e) = hidden::refusal(app, abs) {
                return Err(e);
            }
            show_page(app, abs);
            Ok(serde_json::json!({"page": abs + 1}))
        }
        Destination::Parent(id) => {
            if let Some(label) = show_parent(app, id) {
                let said = crate::i18n::tr(&app.ui.language, "Editing parent {label}").replace("{label}", &label);
                app.status_announced(said);
            }
            Ok(serde_json::json!({"parent": id.0}))
        }
    }
}

/// The steps of Layout › First, Previous, Next and Last Page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageStep {
    First,
    Previous,
    Next,
    Last,
}

/// Where the page steps are: the current page of how many, or the current parent of how many while
/// parents are edited. `None` without a document.
fn step_position(app: &DesignApp) -> Option<(usize, usize)> {
    let st = app.session.active()?;
    Some(if st.editing_parents {
        (current_parent(app).unwrap_or(0), st.doc.parents.len())
    } else {
        (current_page(app).unwrap_or(0), st.doc.page_count())
    })
}

/// The pages (or parents, while they are edited) the steps stop at, in order: not those on hidden
/// spreads the view leaves out.
fn step_stops(app: &DesignApp) -> Vec<usize> {
    let Some(st) = app.session.active() else { return Vec::new() };
    if st.editing_parents {
        (0..st.doc.parents.len()).collect()
    } else if st.lay_out_hidden {
        (0..st.doc.page_count()).collect()
    } else {
        st.doc.visible_pages(None).0
    }
}

/// Whether the page steps are at the first and at the last page they stop at. `None` when there is
/// none.
pub fn step_ends(app: &DesignApp) -> Option<(bool, bool)> {
    let (cur, _) = step_position(app)?;
    let stops = step_stops(app);
    Some((cur <= *stops.first()?, cur >= *stops.last()?))
}

/// Take `step` (zoom kept), stopping at the ends, and target the page it reaches: a document page,
/// or a parent's first page while parents are edited. What was reached, to be announced.
pub fn step_page(app: &mut DesignApp, step: PageStep) -> Option<String> {
    let (cur, count) = step_position(app)?;
    let stops = step_stops(app);
    let (first, last) = (*stops.first()?, *stops.last()?);
    let to = match step {
        PageStep::First => first,
        PageStep::Previous => stops.iter().rev().copied().find(|p| *p < cur).unwrap_or(first),
        PageStep::Next => stops.iter().copied().find(|p| *p > cur).unwrap_or(last),
        PageStep::Last => last,
    };
    if app.session.active()?.editing_parents {
        let id = app.session.active()?.doc.parents.get(to)?.id;
        let (page, label) = parent_page_and_label(app, id)?;
        // A page the Page tool holds gives way, also another one of the same parent.
        if let Some(st) = app.session.active_mut().filter(|st| st.selection.parent_page.is_some_and(|held| held != (id, 0))) {
            st.selection.parent_page = None;
            st.bump_revision();
        }
        centre_spread_page(app, SpreadRef::Parent(to), 0);
        took_parent(app, SpreadRef::Parent(to));
        if let Some(page) = page {
            target_page(app, page);
        }
        return Some(crate::i18n::tr(&app.ui.language, "Parent {label}").replace("{label}", &label));
    }
    go_to_page(app, to);
    let text = crate::i18n::tr(&app.ui.language, "Page {label} of {count}").replace("{count}", &count.to_string());
    Some(text.replace("{label}", &app.session.page_label(to)))
}

/// Scroll so absolute page `abs` is centred (keeps zoom), and target it. A jump Go Back can return
/// from. For a page on a hidden spread the view stays and the alert opens instead.
///
/// This and the other jumps are actions of their own ([`hidden::action`]) unless they are part of one.
pub fn go_to_page(app: &mut DesignApp, abs: usize) {
    hidden::action(app, "", |app| {
        if hidden::stops(app, abs, Goal::Page) {
            return;
        }
        note_jump(app, false);
        centre_page(app, abs);
        note_jump(app, true);
    });
}

fn centre_page(app: &mut DesignApp, abs: usize) {
    let Some(st) = app.session.active() else { return };
    let layout = st.canvas_layout_for(false);
    let Some(pr) = layout.page_rect(&st.doc, abs) else { return };
    let page = st.doc.page(abs).map(|p| p.id);
    centre_on(app, pr.center());
    if let Some(page) = page {
        target_page(app, page);
    }
}

/// Scroll so page `pi` of spread `sr`, as the canvas lays it out now, is centred (keeps zoom).
fn centre_spread_page(app: &mut DesignApp, sr: SpreadRef, pi: usize) {
    let Some(st) = app.session.active() else { return };
    let bounds = st.doc.spread(sr).and_then(|sp| sp.pages.get(pi)).map(|p| p.bounds());
    let Some(b) = st.canvas_layout().slot(sr).zip(bounds).map(|(s, b)| s.xf.transform_rect_bbox(b)) else { return };
    centre_on(app, b.center());
}

/// Scroll so canvas point `c` is in the middle of the view (keeps zoom).
fn centre_on(app: &mut DesignApp, c: Point) {
    let Some(rect) = app.canvas_rect else { return };
    if let Some(v) = app.view_mut() {
        v.origin = centred_origin(v, rect, c);
    }
}

/// The origin that puts canvas point `c` in the middle of `view`, shown in a canvas of size `rect`.
pub(super) fn centred_origin(view: &View, rect: Rect, c: Point) -> Point {
    Point::new(c.x - rect.width() as f64 / 2.0 / view.zoom, c.y - rect.height() as f64 / 2.0 / view.zoom)
}

/// Scroll so `r`, a rectangle on spread `spread` as the canvas lays it out now, is in the middle of
/// the view from top to bottom, and from side to side when no part of it is in view across (keeps
/// zoom). A jump Go Back can return from. On a hidden spread, as [`go_to_page`].
pub fn go_to_spread_rect(app: &mut DesignApp, spread: SpreadRef, r: DRect) {
    hidden::action(app, "", |app| {
        if hidden::stops_at_rect(app, spread, r) {
            return;
        }
        note_jump(app, false);
        centre_spread_rect(app, spread, r);
        note_jump(app, true);
    });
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
    went_to(app, spread);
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
    // A caret that Cancel gave back is where it was, and so is the view.
    if hidden::caret_came_back(app, now.2) {
        return;
    }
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
    let off = (dx != 0.0 || dy != 0.0) && dx.is_finite() && dy.is_finite() && v.zoom > 0.0;
    if let Some(v) = app.view_mut().filter(|_| off) {
        v.origin = Point::new(v.origin.x + f64::from(dx) / v.zoom, v.origin.y + f64::from(dy) / v.zoom);
    }
    // The parent the caret went to is the current one, in view already or not.
    let on = app.session.active().filter(|st| st.editing_parents).and_then(|st| st.canvas_layout().spread_at(top));
    if on.is_some_and(|(sr, _)| current_spread(app) != Some(sr)) {
        target_pressed_page(app, top, None);
    }
}

/// The document's pages by id, in page order.
pub(super) fn page_ids(doc: &Document) -> Vec<designcraft_doc::ids::PageId> {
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
    hidden::action(app, "", |app| history_step(app, step));
}

fn history_step(app: &mut DesignApp, step: isize) {
    if !app.view().is_some_and(|v| v.fitted) {
        return;
    }
    note_jump(app, false);
    let Some(ids) = app.session.active().filter(|st| !st.editing_parents).map(|st| page_ids(&st.doc)) else { return };
    let to = app.page_history().cloned().and_then(|mut h| h.go(step, |id| ids.contains(&id)));
    if let Some(abs) = to.and_then(|(to, _)| ids.iter().position(|id| *id == to))
        && hidden::stops(app, abs, Goal::History(step))
    {
        return;
    }
    let Some((id, offset)) = app.page_history_mut().and_then(|h| h.go(step, |id| ids.contains(&id))) else { return };
    let Some(st) = app.session.active() else { return };
    let Some(pr) = ids.iter().position(|p| *p == id).and_then(|abs| st.canvas_layout_for(false).page_rect(&st.doc, abs)) else { return };
    centre_on(app, pr.center() + offset);
    target_page(app, id);
}

/// Presentation: `spread`, else the current one, centred and as large as `rect` allows.
pub(super) fn present_fit(app: &mut DesignApp, rect: Rect, spread: Option<SpreadRef>) {
    let Some(st) = app.session.active() else { return };
    let layout = st.canvas_layout();
    let slot = spread.and_then(|sr| layout.slot(sr)).or_else(|| layout.slots.get(current_slot(app, &layout)?));
    let Some(b) = slot.map(|s| s.bounds) else { return };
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
    hidden::action(app, "", |app| {
        // At the first or last spread only the view moves, within the spread: no jump for Go Back.
        let jump = spread_step(app, delta).is_some_and(|(cur, to)| cur != to);
        if jump {
            note_jump(app, false);
        }
        centre_spread(app, delta);
        if jump {
            note_jump(app, true);
        }
    });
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
    let Some((sr, b)) = layout.slots.get(to).map(|s| (s.spread, s.bounds)) else { return };
    centre_on(app, b.center());
    went_to(app, sr);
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
    // Power Zoom (Hand tool, Alt-press): zoom out to the spread in the middle of the view, aim a
    // view-sized rectangle, zoom back in where it was released.
    if let Some(phase) = p.get("powerZoom").and_then(Value::as_str) {
        let at = p.get("at").and_then(Value::as_array).map(|a| Point::new(a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0)));
        match phase {
            "start" => {
                if let (Some(v), Some(rect)) = (app.view().copied(), app.canvas_rect) {
                    let centre = Xf::new(rect, &v).to_canvas(rect.center());
                    app.power_zoom = Some((v.zoom, at.unwrap_or(centre)));
                    let middle = app.session.active().map(|st| st.canvas_layout()).and_then(|layout| {
                        let slot = layout.slots.get(slot_near_centre(&v, rect, &layout)?)?;
                        Some(slot.bounds)
                    });
                    if let Some(bounds) = middle {
                        fit_bounds(app, rect, bounds);
                    }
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
