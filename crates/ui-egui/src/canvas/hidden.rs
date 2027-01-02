//! Spreads hidden by Hide Spread, in a window: whether each view lays them out (View › Show Hidden
//! Spreads), how the views and the selection follow a change of what is laid out, and the alert when
//! an action goes to a page of one that isn't.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use designcraft_doc::{ItemId, PageId, Selection, SpreadId, TextSel};
use designcraft_engine::{Destination, DocState};

use super::view::{
    centred_origin, fit, go_through_history, go_to_destination, go_to_spread_rect, page_ids, show_page, slot_near_centre, went_to_selection,
};
use super::{CanvasLayout, DRect, DVec2, DesignApp, Document, Point, Rect, ScreenMode, SpreadRef, SpreadSlot, Value, View, json};
use crate::i18n::tr;

/// What sets the second pane's view key apart from the first's (`DesignApp::view_key`).
const SECOND_PANE: u64 = 1 << 63;

/// The window's part in hidden spreads. Session state, never saved.
#[derive(Default)]
pub(crate) struct HiddenSpreads {
    /// The views, keyed as `DesignApp::views`, with Show Hidden Spreads on.
    shown: HashSet<u64>,
    /// What each document's views were last laid out from, by document uid.
    laid: HashMap<u64, Laid>,
    alert: Option<Alert>,
    /// The alert's answer is being carried out.
    answering: bool,
    /// How many alerts were raised.
    raised: u64,
    /// The selections from before the action being carried out ([`action`]).
    acting: Option<Before>,
    /// The selection automation last made in each document, by document uid: it may reach a hidden spread.
    automated: HashMap<u64, Selection>,
    /// The caret Cancel gave back, by document uid, until the view has taken note of it ([`caret_came_back`]).
    given_back: Option<(u64, TextSel)>,
}

/// What is picked in the Pages panel: its pages and its parent.
type PanelPick = (Option<crate::state::PagesSelection>, Option<(u64, SpreadId)>);

fn panel_pick(app: &DesignApp) -> PanelPick {
    (app.ui.pages_selection.clone(), app.ui.pages_selected_parent)
}

/// Whether both pick the same pages and parent, also when the panel has checked one against a later revision.
fn same_pick(a: &PanelPick, b: &PanelPick) -> bool {
    let pages = |pick: &PanelPick| pick.0.as_ref().map(|sel| (sel.uid, sel.pages.clone()));
    pages(a) == pages(b) && a.1 == b.1
}

/// A document's selection before an action and after it.
struct Replaced {
    uid: u64,
    /// Where the document lay before the action: an edit moves it.
    doc: usize,
    before: Selection,
    after: Selection,
}

/// Every document's selection as it is before an action, and what is picked in the Pages panel.
pub(crate) struct Before(Vec<(u64, usize, Selection)>, PanelPick);

impl Before {
    pub(crate) fn of(app: &DesignApp) -> Self {
        let selections = app.session.documents().iter().map(|st| (st.uid, Arc::as_ptr(&st.doc) as usize, st.selection.clone()));
        Before(selections.collect(), panel_pick(app))
    }

    /// What `st`'s selection replaced, if the action changed it.
    fn replaced(&self, st: &DocState) -> Option<Replaced> {
        let (uid, doc, before) = self.0.iter().find(|(uid, ..)| *uid == st.uid)?;
        (*before != st.selection).then(|| Replaced { uid: *uid, doc: *doc, before: before.clone(), after: st.selection.clone() })
    }
}

impl HiddenSpreads {
    pub(crate) fn alert_open(&self) -> bool {
        self.alert.is_some()
    }

    /// Document `uid`'s views were moved to its layout as it is now: later changes count from there.
    pub(super) fn forget(&mut self, uid: u64) {
        self.laid.remove(&uid);
    }
}

/// What a [`Laid`] was worked out from.
#[derive(Clone, Copy, PartialEq)]
struct Source {
    doc: usize,
    revision: u64,
    pasteboard_revision: u64,
    editing_parents: bool,
    presenting: bool,
    /// Show Hidden Spreads in the first and the second pane.
    shown: (bool, bool),
}

impl Source {
    fn of(app: &DesignApp, st: &DocState) -> Self {
        Source {
            doc: Arc::as_ptr(&st.doc) as usize,
            revision: st.revision,
            pasteboard_revision: st.pasteboard_revision,
            editing_parents: st.editing_parents,
            presenting: app.ui.screen_mode == ScreenMode::Presentation,
            shown: (app.hidden_spreads.shown.contains(&st.uid), app.hidden_spreads.shown.contains(&(st.uid ^ SECOND_PANE))),
        }
    }

    fn shows(&self, second: bool) -> bool {
        if second { self.shown.1 } else { self.shown.0 }
    }

    /// Presentation never shows hidden spreads.
    fn lays_out(&self, second: bool) -> bool {
        self.shows(second) && !self.presenting
    }
}

/// A document spread as it was laid out. Its pages tell which spread it is later: regrouping pages
/// gives their spreads new ids.
#[derive(Clone, PartialEq)]
struct LaidSpread {
    id: SpreadId,
    hidden: bool,
    shuffles: bool,
    pages: Vec<PageId>,
    /// The bounds of its pages, on the spread.
    bounds: Vec<DRect>,
}

impl LaidSpread {
    /// As [`designcraft_doc::Spread::page_at_x`], which says what page a view is on.
    fn page_at_x(&self, x: f64) -> Option<usize> {
        let away = |r: &DRect| if x >= r.x0 && x < r.x1 { -1.0 } else { (r.x0 - x).max(x - r.x1) };
        self.bounds.iter().enumerate().min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b)).then(b.x0.total_cmp(&a.x0))).map(|(k, _)| k)
    }
}

/// A document's spreads as its views laid them out.
struct Laid {
    from: Source,
    /// The document spreads in order.
    spreads: Vec<LaidSpread>,
    /// With the hidden spreads.
    all: Arc<CanvasLayout>,
    /// Without them.
    visible: Arc<CanvasLayout>,
}

impl Laid {
    fn of(st: &DocState, from: Source) -> Self {
        let laid = |sp: &designcraft_doc::Spread| LaidSpread {
            id: sp.id,
            hidden: sp.hidden,
            shuffles: sp.allow_shuffle,
            pages: sp.pages.iter().map(|p| p.id).collect(),
            bounds: sp.pages.iter().map(|p| p.bounds()).collect(),
        };
        let spreads: Vec<LaidSpread> = st.doc.spreads.iter().map(|sp| laid(sp)).collect();
        let all = st.canvas_layout_with(false, true);
        let visible = if spreads.iter().any(|sp| sp.hidden) { st.canvas_layout_visible() } else { all.clone() };
        Laid { from, spreads, all, visible }
    }

    fn layout(&self, hidden: bool) -> &CanvasLayout {
        if hidden { &self.all } else { &self.visible }
    }

    /// The spreads with a page that was in `old` too and turned hidden (or, with `hidden` false,
    /// visible).
    fn turned(&self, old: &Laid, hidden: bool) -> Vec<SpreadId> {
        if self.spreads == old.spreads {
            return Vec::new();
        }
        let was: HashMap<PageId, bool> = old.spreads.iter().flat_map(|sp| sp.pages.iter().map(|page| (*page, sp.hidden))).collect();
        let turned = |sp: &&LaidSpread| sp.hidden == hidden && sp.pages.iter().any(|page| was.get(page).is_some_and(|was| *was != hidden));
        self.spreads.iter().filter(turned).map(|sp| sp.id).collect()
    }

    /// Whether a whole spread of `old` turned hidden (or visible), not only pages that joined a
    /// hidden spread or left one. Pages that shuffle and keep their order did neither: they turned
    /// where they are, and pair with others for it.
    fn whole_turned(&self, old: &Laid, hidden: bool) -> bool {
        let now: HashMap<PageId, &LaidSpread> = self.spreads.iter().flat_map(|sp| sp.pages.iter().map(move |page| (*page, sp))).collect();
        let order = |laid: &Laid| laid.spreads.iter().flat_map(|sp| sp.pages.clone()).collect::<Vec<_>>();
        let in_place = order(self) == order(old);
        let joined = |sp: &LaidSpread| old.spreads.iter().any(|was| was.hidden == hidden && was.pages.iter().any(|page| sp.pages.contains(page)));
        old.spreads.iter().filter(|sp| sp.hidden != hidden).any(|was| {
            let left: Vec<&LaidSpread> = was.pages.iter().filter_map(|page| now.get(page).copied()).collect();
            if in_place && was.shuffles && left.iter().any(|sp| sp.shuffles && sp.hidden == hidden) {
                return true;
            }
            !left.is_empty() && left.iter().all(|sp| sp.hidden == hidden && !(hidden && joined(sp)))
        })
    }
}

/// Whether Show Hidden Spreads is on in the current view.
pub(crate) fn shows_hidden_spreads(app: &DesignApp) -> bool {
    app.view_key().is_some_and(|key| app.hidden_spreads.shown.contains(&key))
}

/// Whether the view `key` lays hidden spreads out.
pub(crate) fn lays_out(app: &DesignApp, key: u64) -> bool {
    app.hidden_spreads.shown.contains(&key) && app.ui.screen_mode != ScreenMode::Presentation
}

/// Lay the active document out as the current view shows it.
pub(crate) fn sync(app: &mut DesignApp) {
    let Some(key) = app.view_key() else { return };
    let lay = lays_out(app, key);
    if app.session.active().is_some_and(|st| st.lay_out_hidden != lay)
        && let Some(st) = app.session.active_mut()
    {
        st.lay_out_hidden = lay;
    }
}

/// [`sync`], and when the active document's spreads were hidden or unhidden since the last call (by
/// any command, undo included) or a view began or stopped showing hidden ones: keep the views on
/// what they showed, deselect what went out of sight and say what happened.
pub(crate) fn settle(app: &mut DesignApp) {
    sync(app);
    let Some(st) = app.session.active() else { return };
    let uid = st.uid;
    let from = Source::of(app, st);
    if app.hidden_spreads.laid.get(&uid).is_some_and(|l| l.from == from) {
        return;
    }
    let new = Laid::of(st, from);
    match app.hidden_spreads.laid.remove(&uid) {
        Some(old) => follow(app, uid, &old, &new),
        None => {
            let open: HashSet<u64> = app.session.documents().iter().map(|d| d.uid).collect();
            app.hidden_spreads.laid.retain(|uid, _| open.contains(uid));
            app.hidden_spreads.shown.retain(|key| open.contains(&(key & !SECOND_PANE)));
        }
    }
    app.hidden_spreads.laid.insert(uid, new);
}

/// Once a pass: [`settle`], and [`deselect_unseen`] for what changed without an [`action`].
pub(crate) fn settle_pass(app: &mut DesignApp) {
    settle(app);
    deselect_unseen(app);
}

/// Carry out one action from the window: a command, a tool's key or press, or several commands that belong together, as
/// when a row selects its object and then goes to it. Every way for a person to act on the selection goes through here.
/// No object no view shows is selected when it starts or when it ends, so none can be edited or deleted unseen. Within
/// it, one may be: that is what the alert then asks about. An alert still open belongs to an earlier action and closes,
/// as with Cancel. `id` is the command, if it is one.
pub(crate) fn action<R>(app: &mut DesignApp, id: &str, act: impl FnOnce(&mut DesignApp) -> R) -> R {
    if within(app) {
        return act(app);
    }
    cancel_alert(app);
    settle(app);
    // Input that automation sends through the window still acts on what automation selected.
    if !app.control_input_frame.load(std::sync::atomic::Ordering::Relaxed)
        && let Some(uid) = app.session.active().map(|st| st.uid)
    {
        app.hidden_spreads.automated.remove(&uid);
    }
    deselect_unseen(app);
    app.hidden_spreads.acting = Some(Before::of(app));
    let done = act(app);
    app.hidden_spreads.acting = None;
    if deselect_unseen(app) && matches!(id, "selection.set" | "selection.toggle") && app.session.active().is_some_and(|st| st.selection.is_empty()) {
        let said = tr(&app.ui.language, UNSEEN_SAID).to_string();
        app.status_announced(said);
    }
    done
}

/// Whether what runs now is part of an [`action`], of what the window does [`unattended`], of the alert's answer or of an
/// automation call.
fn within(app: &DesignApp) -> bool {
    app.in_control || app.hidden_spreads.answering || app.hidden_spreads.acting.is_some()
}

/// Carry out what the window finishes by itself some time after it was asked for: a save that waited for its linked files,
/// links found near the document, a file read in the background, a preview whose control was let go. No person acts then,
/// so an open alert goes on asking and what automation selected stays. Only what this puts out of sight is deselected.
pub(crate) fn unattended<R>(app: &mut DesignApp, act: impl FnOnce(&mut DesignApp) -> R) -> R {
    if within(app) {
        return act(app);
    }
    app.hidden_spreads.acting = Some(Before::of(app));
    let done = act(app);
    let before = app.hidden_spreads.acting.take();
    // The document as this leaves it is still the one the alert asks about: Cancel gives the selection back.
    if let Some(Before(before, _)) = before
        && let Some(replaced) = app.hidden_spreads.alert.as_mut().and_then(|alert| alert.replaced.as_mut())
        && before.iter().any(|(uid, doc, _)| (*uid, *doc) == (replaced.uid, replaced.doc))
        && let Some(st) = app.session.documents().iter().find(|st| st.uid == replaced.uid)
    {
        replaced.doc = Arc::as_ptr(&st.doc) as usize;
    }
    deselect_unseen(app);
    done
}

/// Deselect the objects and guides on spreads no view of the document shows. While the alert asks, the selection waits
/// for the answer, and what automation selected stays until a person acts in the document. The caret stays, since text
/// runs on through hidden spreads. Returns whether the selection changed.
fn deselect_unseen(app: &mut DesignApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    let hidden = &app.hidden_spreads;
    let asked = hidden.alert.as_ref().is_some_and(|alert| alert.uid == st.uid);
    let automated = hidden.automated.get(&st.uid).is_some_and(|made| *made == st.selection);
    if st.selection == Selection::default()
        || asked
        || automated
        || app.in_control
        || hidden.answering
        || hidden.acting.is_some()
        || shown_somewhere(app, st.uid)
    {
        return false;
    }
    let (uid, unseen) = (st.uid, hidden_ids(&st.doc));
    app.session.deselect_on_spreads(uid, &unseen, false)
}

/// Whether any of the objects `ids` is on a hidden spread that isn't shown.
pub(crate) fn any_unseen(app: &DesignApp, ids: &[ItemId]) -> bool {
    let Some(st) = app.session.active().filter(|st| !shown_somewhere(app, st.uid)) else { return false };
    let mut unseen = st.doc.spreads.iter().filter(|sp| sp.hidden).peekable();
    if unseen.peek().is_none() {
        return false;
    }
    let ids: HashSet<ItemId> = ids.iter().copied().collect();
    let mut found = false;
    unseen.flat_map(|sp| &sp.items).for_each(|item| item.walk(&mut |it| found |= ids.contains(&it.id)));
    found
}

/// Whether Show Hidden Spreads is on in a view of document `uid`.
fn shown_somewhere(app: &DesignApp, uid: u64) -> bool {
    [uid, uid ^ SECOND_PANE].iter().any(|key| app.hidden_spreads.shown.contains(key))
}

fn hidden_ids(doc: &Document) -> Vec<SpreadId> {
    doc.spreads.iter().filter(|sp| sp.hidden).map(|sp| sp.id).collect()
}

/// After an automation call: the selections it made stay, also on hidden spreads.
pub(crate) fn note_automated(app: &mut DesignApp, before: &Before) {
    let made: Vec<(u64, Selection)> = app
        .session
        .documents()
        .iter()
        .filter(|st| before.0.iter().all(|(uid, _, before)| *uid != st.uid || *before != st.selection))
        .map(|st| (st.uid, st.selection.clone()))
        .collect();
    app.hidden_spreads.automated.extend(made);
    let open: HashSet<u64> = app.session.documents().iter().map(|st| st.uid).collect();
    app.hidden_spreads.automated.retain(|uid, _| open.contains(uid));
}

const HIDDEN_SAID: &str = "Spread hidden. View > Show Hidden Spreads shows it.";
const UNSEEN_SAID: &str = "The object is on a hidden spread. View > Show Hidden Spreads shows it.";

fn follow(app: &mut DesignApp, uid: u64, old: &Laid, new: &Laid) {
    let (hidden, unhidden) = (new.turned(old, true), new.turned(old, false));
    let same_views = (old.from.shown, old.from.presenting) == (new.from.shown, new.from.presenting);
    if hidden.is_empty() && unhidden.is_empty() && same_views {
        return;
    }
    // The views show the parents then, which don't move.
    if !old.from.editing_parents && !new.from.editing_parents {
        for second in [false, true] {
            move_views(app, uid, second, old, new);
        }
    }
    let second = app.focus_pane == 1;
    let shows = new.from.shows(second);
    if !shows {
        let gone: Vec<SpreadId> =
            if old.from.shows(second) { new.spreads.iter().filter(|sp| sp.hidden).map(|sp| sp.id).collect() } else { hidden.clone() };
        deselect(app, &gone);
    }
    let said = match (new.whole_turned(old, true), new.whole_turned(old, false)) {
        (true, _) if shows => "Spread hidden",
        (true, _) => HIDDEN_SAID,
        (false, true) => "Spread shown",
        (false, false) => return,
    };
    let said = tr(&app.ui.language, said).to_string();
    app.status_announced(said);
}

/// Move a pane's view of document `uid`, and the one Presentation will give back to it, from `old`
/// to `new`.
fn move_views(app: &mut DesignApp, uid: u64, second: bool, old: &Laid, new: &Laid) {
    let key = if second { uid ^ SECOND_PANE } else { uid };
    let Some(rect) = pane_rect(app, second) else { return };
    let target = app.page_targets.get(&key).map(|t| t.page);
    if let Some(v) = app.views.get_mut(&key)
        && let Some(origin) = followed(v, rect, target, (old, old.from.lays_out(second)), (new, new.from.lays_out(second)))
    {
        v.origin = origin;
    }
    if let Some((kept, v)) = app.ui.presentation_view.as_mut()
        && *kept == key
        && let Some(origin) = followed(v, rect, target, (old, old.from.shows(second)), (new, new.from.shows(second)))
    {
        v.origin = origin;
    }
}

/// The canvas rect of a pane; the current pane's for one that hasn't been drawn.
fn pane_rect(app: &DesignApp, second: bool) -> Option<Rect> {
    app.pane_canvas_rect(u8::from(second)).or(app.canvas_rect)
}

/// The origin that keeps `view` on its current page when the layout goes from `old` to `new` (each
/// with its hidden spreads laid out or not): of the spread in the middle, `target` when it is a page
/// of it, else the page at the view's centre, and the others from the nearest on when that one is
/// gone. A spread that lost its place gives way to the next one laid out, else to the last before
/// it. `None` when the spread was deleted.
fn followed(view: &View, rect: Rect, target: Option<PageId>, old: (&Laid, bool), new: (&Laid, bool)) -> Option<Point> {
    let (before, after) = (old.0.layout(old.1), new.0.layout(new.1));
    let slot = before.slots.get(slot_near_centre(view, rect, before)?)?;
    let SpreadRef::Doc(si) = slot.spread else { return None };
    let was = old.0.spreads.get(si)?;
    // The first of its pages that is still there, and where it is.
    let half = (rect.width() as f64 / 2.0 / view.zoom, rect.height() as f64 / 2.0 / view.zoom);
    let centre = slot.to_spread(Point::new(view.origin.x + half.0, view.origin.y + half.1));
    let current = was.pages.iter().position(|p| Some(*p) == target).or_else(|| was.page_at_x(centre.x));
    let away = |k: usize| {
        let gap = |r: &DRect| {
            let (dx, dy) = ((r.x0 - centre.x).max(centre.x - r.x1).max(0.0), (r.y0 - centre.y).max(centre.y - r.y1).max(0.0));
            dx.hypot(dy)
        };
        if Some(k) == current { -1.0 } else { was.bounds.get(k).map_or(f64::INFINITY, gap) }
    };
    let mut nearest: Vec<usize> = (0..was.pages.len()).collect();
    let left = |k: usize| was.bounds.get(k).map_or(f64::NEG_INFINITY, |r| r.x0);
    nearest.sort_by(|a, b| away(*a).total_cmp(&away(*b)).then(left(*b).total_cmp(&left(*a))));
    let (k, at, pi) = nearest.into_iter().find_map(|k| {
        let page = was.pages.get(k)?;
        new.0.spreads.iter().enumerate().find_map(|(at, sp)| Some((k, at, sp.pages.iter().position(|p| p == page)?)))
    })?;
    if let Some(now) = after.slot(SpreadRef::Doc(at)) {
        let place = |slot: &SpreadSlot, bounds: &DRect| slot.xf.transform_rect_bbox(*bounds).origin();
        let delta = place(now, new.0.spreads.get(at)?.bounds.get(pi)?) - place(slot, was.bounds.get(k)?);
        return (delta.x.is_finite() && delta.y.is_finite()).then(|| view.origin + delta);
    }
    let next = after.slots.iter().find(|s| matches!(s.spread, SpreadRef::Doc(i) if i > at)).or(after.slots.last())?;
    Some(centred_origin(view, rect, next.bounds.center()))
}

/// The view a second pane opens with on a document it hasn't shown: the first pane's, to be fitted.
pub(crate) fn second_pane_view(app: &DesignApp) -> Option<View> {
    let st = app.session.active()?;
    let mut v = app.views.get(&st.uid).copied()?;
    v.fitted = false;
    let from = Source::of(app, st);
    if from.lays_out(false) != from.lays_out(true) && !st.editing_parents {
        let laid = Laid::of(st, from);
        let target = app.page_targets.get(&st.uid).map(|t| t.page);
        let (old, new) = ((&laid, from.lays_out(false)), (&laid, from.lays_out(true)));
        if let Some(origin) = pane_rect(app, false).and_then(|rect| followed(&v, rect, target, old, new)) {
            v.origin = origin;
        }
    }
    Some(v)
}

/// The second pane closed: the next one starts with Show Hidden Spreads off.
pub(crate) fn second_pane_closed(app: &mut DesignApp) {
    app.hidden_spreads.shown.retain(|key| key & SECOND_PANE == 0);
    settle(app);
}

/// Presentation ended, and the view `key` is about to be given back as it was kept.
pub(crate) fn presentation_ended(app: &mut DesignApp, key: u64) {
    settle(app);
    let uid = key & !SECOND_PANE;
    // Another document is active: this one's views are counted from anew when it shows again.
    if app.session.active().is_none_or(|st| st.uid != uid) {
        app.hidden_spreads.forget(uid);
    }
}

/// `view.showHiddenSpreads`: → whether the current view shows them now.
pub(crate) fn show_hidden_spreads(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let on = match p.get("show") {
        None | Some(Value::Null) => !shows_hidden_spreads(app),
        Some(Value::Bool(on)) => *on,
        Some(other) => return Err(format!("view.showHiddenSpreads: `show` must be true or false, not {other}")),
    };
    let key = app.view_key().ok_or("no document")?;
    settle(app);
    if on {
        app.hidden_spreads.shown.insert(key);
    } else {
        app.hidden_spreads.shown.remove(&key);
    }
    settle(app);
    if on && [HIDDEN_SAID, UNSEEN_SAID].iter().any(|said| app.ui.status == tr(&app.ui.language, said)) {
        app.status("");
    }
    Ok(json!(on))
}

/// Deselect what is on the spreads `gone`, which the view doesn't show, the caret included.
fn deselect(app: &mut DesignApp, gone: &[SpreadId]) {
    let Some(uid) = app.session.active().map(|st| st.uid).filter(|_| !gone.is_empty()) else { return };
    let caret = caret_on(app, gone);
    app.session.deselect_on_spreads(uid, gone, caret);
}

/// Whether the text selection's moving end is on one of `spreads`.
fn caret_on(app: &mut DesignApp, spreads: &[SpreadId]) -> bool {
    let caret = caret_place(app).map(|(r, _)| r);
    caret.zip(app.session.active()).and_then(|(r, st)| st.doc.spread(r)).is_some_and(|sp| spreads.contains(&sp.id))
}

/// The spread the text selection's moving end is on, laid out or not, and that end's middle in the
/// spread's coordinates.
fn caret_place(app: &mut DesignApp) -> Option<(SpreadRef, Point)> {
    app.session.active()?.selection.text?;
    let info = app.view_info();
    let lay = std::mem::replace(&mut app.session.active_mut()?.lay_out_hidden, true);
    let caret = app.session.text_caret(info);
    let st = app.session.active_mut()?;
    let layout = st.canvas_layout();
    st.lay_out_hidden = lay;
    let (top, bottom) = caret?;
    layout.spread_at(top.lerp(bottom, 0.5))
}

/// Where the selection is, on whichever spread: the caret, else the first selected object's bounds
/// in its spread's coordinates.
fn selection_place(app: &mut DesignApp) -> Option<(SpreadRef, DRect)> {
    if let Some((r, p)) = caret_place(app) {
        return Some((r, DRect::from_center_size(p, (1.0, 1.0))));
    }
    let st = app.session.active()?;
    let id = *st.selection.items.first()?;
    let loc = st.doc.find(id)?;
    Some((loc.spread, st.doc.parent_xf(&loc).transform_rect_bbox(st.doc.item(id)?.bounds())))
}

/// Whether page `abs` is on a hidden spread the current view doesn't lay out.
pub(crate) fn out_of_sight(app: &mut DesignApp, abs: usize) -> bool {
    sync(app);
    app.session.active().is_some_and(|st| !st.lay_out_hidden && spread_of_page(&st.doc, abs).is_some_and(|sp| sp.hidden))
}

fn spread_of_page(doc: &Document, abs: usize) -> Option<&designcraft_doc::Spread> {
    let (si, _) = doc.page_loc(abs)?;
    doc.spreads.get(si).map(|sp| &**sp)
}

/// The document page at `r`'s middle on spread `spread`.
fn page_at(doc: &Document, spread: SpreadRef, r: DRect) -> Option<usize> {
    let SpreadRef::Doc(si) = spread else { return None };
    Some(doc.first_page_of_spread(si) + doc.spreads.get(si)?.page_at_x(r.center().x).unwrap_or(0))
}

/// What the action the alert stopped was going to show.
pub(super) enum Goal {
    Page {
        select: bool,
    },
    /// A rectangle on the page's spread.
    Rect(DRect),
    FitSelection,
    /// What a command just selected.
    Selection,
    /// Go Back or Go Forward.
    History(isize),
}

struct Alert {
    uid: u64,
    page: PageId,
    /// Where the page starts on its spread: unhiding can pair it with another page and move it.
    x: f64,
    goal: Goal,
    /// What else the action does once the page is in view.
    next: Option<fn(&mut DesignApp)>,
    /// What the stopped action picked in the Pages panel on its way: what was picked before and after, if that changed.
    picked: Option<(PanelPick, PanelPick)>,
    /// The selection the stopped action replaced on its way, if it did.
    replaced: Option<Replaced>,
    serial: u64,
    announced: bool,
    /// Cancel has had the focus.
    focused: bool,
}

/// Whether an action on its way to page `abs` stops here, because the page is on a hidden spread
/// that isn't shown: the alert then asks, and goes on to `goal`. Under control nobody could answer
/// it, so the status line says why instead.
pub(super) fn stops(app: &mut DesignApp, abs: usize, goal: Goal) -> bool {
    if !out_of_sight(app, abs) {
        return false;
    }
    if app.in_control {
        let said = alert_body(app, abs);
        app.status_announced(said);
        return true;
    }
    // One alert per action: its first stop is what it was going to. Another action has closed the one before, and what the window
    // finishes by itself leaves it open.
    if app.hidden_spreads.alert.is_some() {
        return true;
    }
    let serial = app.hidden_spreads.raised.wrapping_add(1);
    let alert = app.session.active().and_then(|st| {
        let acting = app.hidden_spreads.acting.as_ref();
        let replaced = acting.and_then(|before| before.replaced(st));
        let picked = acting.map(|before| (before.1.clone(), panel_pick(app))).filter(|(before, after)| !same_pick(before, after));
        let page = st.doc.page(abs)?;
        Some(Alert { uid: st.uid, page: page.id, x: page.x, goal, next: None, picked, replaced, serial, announced: false, focused: false })
    });
    app.hidden_spreads.raised = serial;
    app.hidden_spreads.alert = alert;
    true
}

/// The action that the alert stopped goes on with `next` once the answer has brought its page into view.
pub(crate) fn after_answer(app: &mut DesignApp, next: fn(&mut DesignApp)) {
    if let Some(alert) = app.hidden_spreads.alert.as_mut() {
        alert.next = Some(next);
    }
}

/// [`stops`] for a rectangle on `spread`.
pub(super) fn stops_at_rect(app: &mut DesignApp, spread: SpreadRef, r: DRect) -> bool {
    let page = app.session.active().and_then(|st| page_at(&st.doc, spread, r));
    page.is_some_and(|abs| stops(app, abs, Goal::Rect(r)))
}

/// [`stops`] for a selection none of which is laid out.
pub(super) fn stops_at_selection(app: &mut DesignApp, goal: Goal) -> bool {
    let layout = app.session.layout();
    let in_sight =
        app.session.active().is_some_and(|st| st.selection.items.iter().any(|id| st.doc.find(*id).is_some_and(|l| layout.slot(l.spread).is_some())));
    if in_sight {
        return false;
    }
    let Some((spread, r)) = selection_place(app) else { return false };
    let page = app.session.active().and_then(|st| page_at(&st.doc, spread, r));
    page.is_some_and(|abs| stops(app, abs, goal))
}

/// The engine commands that go to something by selecting it.
const SELECTING_JUMPS: &[&str] = &["find.next", "find.nextObject", "footnote.goToReference", "hyperlink.goToSource", "links.goTo"];

/// After command `id`: the parent it went to something on is the current one. From the window, what it went to and
/// selected may be on a hidden spread.
pub(crate) fn after_jump(app: &mut DesignApp, id: &str, result: &Value) {
    let found = result.get("found").is_none_or(|f| *f != Value::Bool(false)) && !(result.is_null() && id.starts_with("find."));
    if !found || !SELECTING_JUMPS.contains(&id) {
        return;
    }
    if !app.in_control {
        stops_at_selection(app, Goal::Selection);
    }
    let caret = caret_place(app).map(|(spread, _)| spread);
    went_to_selection(app, caret);
}

fn alert_body(app: &DesignApp, abs: usize) -> String {
    tr(&app.ui.language, "Page {name} is on a hidden spread.").replace("{name}", &app.session.page_label(abs))
}

/// The two ways to a page on a hidden spread.
#[derive(Clone, Copy)]
enum Reveal {
    Show,
    Unhide,
}

/// Shows the spread that holds `page` now: its id can have changed since the alert opened.
fn reveal(app: &mut DesignApp, how: Reveal, page: PageId) -> Result<(), String> {
    match how {
        Reveal::Show => {
            show_hidden_spreads(app, &json!({"show": true}))?;
            // Presentation leaves hidden spreads out whatever the view shows.
            if app.ui.screen_mode == ScreenMode::Presentation {
                app.run("view.togglePresentation", json!({}))?;
            }
        }
        Reveal::Unhide => {
            let at = app.session.active().and_then(|st| st.doc.spreads.iter().position(|sp| sp.pages.iter().any(|p| p.id == page)));
            let si = at.ok_or("no such spread")?;
            app.run("layout.spreadVisibility", json!({"spreads": [si], "hidden": false}))?;
        }
    }
    Ok(())
}

/// Do what the alert's button asked, then go where the stopped action was going. Whether that worked.
fn go_on(app: &mut DesignApp, alert: &Alert, how: Reveal) -> bool {
    if let Err(e) = reveal(app, how, alert.page) {
        app.status_announced(e);
        return false;
    }
    let place = app.session.active().and_then(|st| {
        let page = page_ids(&st.doc).iter().position(|id| *id == alert.page)?;
        Some((page, SpreadRef::Doc(st.doc.page_loc(page)?.0), st.doc.page(page)?.x))
    });
    let Some((page, spread, x)) = place else { return false };
    match alert.goal {
        Goal::Page { select } => super::view::show_page_with_selection(app, page, select),
        Goal::Rect(r) => go_to_spread_rect(app, spread, r + DVec2::new(x - alert.x, 0.0)),
        Goal::FitSelection => {
            if let Some(rect) = app.canvas_rect {
                fit(app, rect, "selection");
            }
        }
        Goal::Selection => {
            if let Some((r, b)) = selection_place(app) {
                go_to_spread_rect(app, r, b);
            }
        }
        Goal::History(step) => go_through_history(app, step),
    }
    true
}

/// The alert closed. Every way out of it ends here.
fn end(app: &mut DesignApp, alert: &Alert) {
    if let Some(replaced) = &alert.replaced {
        put_back(app, alert.page, replaced);
    }
    if let Some((before, after)) = &alert.picked {
        let page = app.session.active().filter(|st| st.uid == alert.uid).and_then(|st| page_ids(&st.doc).iter().position(|id| *id == alert.page));
        if page.is_some_and(|abs| out_of_sight(app, abs)) && same_pick(&panel_pick(app), after) {
            (app.ui.pages_selection, app.ui.pages_selected_parent) = before.clone();
        }
    }
    deselect_unseen(app);
}

/// Deselects what the action the alert stopped, on its way to `page`, selected and no view shows. When that
/// was all of it, the selection from before the action comes back, unless the document has changed since.
fn put_back(app: &mut DesignApp, page: PageId, replaced: &Replaced) {
    let uid = replaced.uid;
    let Some(st) = app.session.documents().iter().find(|st| st.uid == uid) else { return };
    if st.selection != replaced.after || shown_somewhere(app, uid) {
        return;
    }
    let unchanged = Arc::as_ptr(&st.doc) as usize == replaced.doc;
    let hidden = hidden_ids(&st.doc);
    let caret = if app.session.active().is_some_and(|st| st.uid == uid) {
        caret_on(app, &hidden)
    } else {
        // Another document became active, and the caret of this one can't be laid out: it was on the page's spread.
        st.selection.text.is_some() && st.doc.spreads.iter().any(|sp| sp.hidden && sp.pages.iter().any(|p| p.id == page))
    };
    let left =
        app.session.deselect_on_spreads(uid, &hidden, caret) && app.session.documents().iter().any(|st| st.uid == uid && st.selection.is_empty());
    if left && unchanged {
        app.session.give_back_selection(uid, replaced.before.clone());
        let caret = app.session.documents().iter().find(|st| st.uid == uid).and_then(|st| st.selection.text);
        app.hidden_spreads.given_back = caret.map(|caret| (uid, TextSel { anchor: caret.focus, ..caret }));
    }
}

/// Whether `caret`, new to the pane with the keyboard, is the one Cancel gave back: the view then stays where it is.
pub(super) fn caret_came_back(app: &mut DesignApp, caret: Option<TextSel>) -> bool {
    let Some(uid) = app.session.active().map(|st| st.uid).filter(|_| super::input::keyboard_pane(app)) else { return false };
    let back = app.hidden_spreads.given_back.take();
    back.is_some_and(|(of, back)| of == uid && caret == Some(back))
}

/// Why automation can't go to page `abs`, when it is on a hidden spread that isn't shown. A window
/// action gets the alert instead.
pub(crate) fn refusal(app: &mut DesignApp, abs: usize) -> Option<String> {
    (app.in_control && out_of_sight(app, abs))
        .then(|| format!("view.goToPage: page {} is on a hidden spread; pass reveal: \"show\" or \"unhide\"", abs.saturating_add(1)))
}

/// `view.goToPage`: go to the page (or parent) `page` names, first making a hidden page's spread
/// visible as `reveal` says; without `page`, open the dialog.
pub(crate) fn go_to_page_command(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let how = match p.get("reveal") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_str() {
            Some("show") => Some(Reveal::Show),
            Some("unhide") => Some(Reveal::Unhide),
            _ => return Err(format!("view.goToPage: reveal must be \"show\" or \"unhide\", not {v}")),
        },
    };
    let (abs, name) = match p.get("page") {
        Some(page @ Value::Number(_)) => {
            let count = app.session.active().map_or(0, |d| d.doc.page_count());
            (Some(crate::control::page_position(page, count)?), None)
        }
        Some(Value::String(s)) => match app.session.resolve_destination(s) {
            Some(Destination::Page(abs)) => (Some(abs), Some(s)),
            _ => (None, Some(s)),
        },
        _ => {
            app.ui.dialog = Some(crate::dialogs::Dialog::new("goToPage", json!({})));
            return Ok(Value::Null);
        }
    };
    let covered = |app: &mut DesignApp, how: Reveal, abs: usize| match how {
        Reveal::Show => out_of_sight(app, abs),
        // Also when the view shows it.
        Reveal::Unhide => app.session.active().is_some_and(|st| spread_of_page(&st.doc, abs).is_some_and(|sp| sp.hidden)),
    };
    if let (Some(how), Some(abs)) = (how, abs)
        && covered(app, how, abs)
        && let Some(page) = app.session.active().and_then(|st| st.doc.page(abs)).map(|page| page.id)
    {
        reveal(app, how, page)?;
    }
    if let Some(name) = name {
        return go_to_destination(app, name);
    }
    let Some(abs) = abs else { return Ok(Value::Null) };
    if let Some(e) = refusal(app, abs) {
        return Err(e);
    }
    show_page(app, abs);
    Ok(json!({"page": abs + 1}))
}

/// Escape on the alert.
pub(crate) fn cancel_alert(app: &mut DesignApp) {
    if let Some(alert) = app.hidden_spreads.alert.take() {
        end(app, &alert);
    }
}

/// The alert, while it asks. It closes by itself when its page can be shown or is gone.
pub(crate) fn show_alert(app: &mut DesignApp, ctx: &egui::Context) {
    use craft_ui_panels::dialog::Dialog;
    use craft_ui_widgets::buttons::Button;
    use craft_ui_widgets::contract::{Bind, Politeness, Props as _, Show as _, ShowContainer as _, announce};
    use craft_ui_widgets::display::Text;
    use craft_ui_widgets::runtime::focus::Initial;

    let Some(mut alert) = app.hidden_spreads.alert.take() else { return };
    let page = app.session.active().filter(|st| st.uid == alert.uid).and_then(|st| page_ids(&st.doc).iter().position(|id| *id == alert.page));
    let Some(page) = page.filter(|abs| out_of_sight(app, *abs)) else { return end(app, &alert) };
    let title = tr(&app.ui.language, "Spread is hidden").to_string();
    let body = alert_body(app, page);
    if !std::mem::replace(&mut alert.announced, true) {
        announce(ctx, format!("{title}. {body}"), Politeness::Assertive);
    }
    let answers = [("Show Hidden Spreads", Some(Reveal::Show)), ("Unhide Spread", Some(Reveal::Unhide)), ("Cancel", None)]
        .map(|(label, answer)| (tr(&app.ui.language, label).to_string(), label, answer));
    let mut picked: Option<Option<Reveal>> = None;
    let mut focused = alert.focused;
    let area = egui::Id::unique("designcraft_hidden_spread_alert").with(alert.serial);
    let shown = egui::Area::new(area).order(egui::Order::Foreground).show(ctx, |ui| {
        // The buttons stand in the footer's own content, not as its `buttons`: their order is the Tab order asked for on
        // every platform, and Cancel is the default although it is the last.
        Dialog::new(title.clone())
            .opened(Bind::given(true))
            .initial_focus(Initial::Keep)
            .close_on_enter(false)
            .message_line()
            .footer(|ui, _| {
                let measuring = ui.is_sizing_pass() || craft_ui_widgets::runtime::measure::active(ui.ctx());
                ui.horizontal(|ui| {
                    for (label, salt, answer) in &answers {
                        let button = Button::new(label.clone()).id_salt(*salt).show(ui);
                        if button.clicked() {
                            picked = Some(*answer);
                        }
                        // The dialog may take a pass to let the focus in.
                        if answer.is_none() && !focused && !measuring {
                            focused = button.response.has_focus();
                            if !focused {
                                button.response.request_focus();
                            }
                        }
                    }
                });
            })
            .show(ui, |ui, _| {
                Text::new(body.clone()).show(ui);
            })
            .output
    });
    alert.focused = focused;
    match picked {
        Some(Some(how)) => {
            app.hidden_spreads.answering = true;
            let there = go_on(app, &alert, how);
            app.hidden_spreads.answering = false;
            end(app, &alert);
            if let Some(next) = alert.next.filter(|_| there) {
                next(app);
            }
        }
        None if shown.inner.closed.is_none() => app.hidden_spreads.alert = Some(alert),
        _ => end(app, &alert),
    }
}
