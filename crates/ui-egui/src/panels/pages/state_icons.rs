//! The small icons beside a spread's thumbnails, which tell what its pages use, and the crossed eye over those of a
//! hidden spread.
//!
//! An icon more is a [`StateIcon`] with its place in [`StateIcon::ALL`], the [`PageState`] field it reads and, if
//! Panel Options can turn it off, the [`PanelOptions`] field for that; the matches below then ask for its words and its drawing.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use designcraft_doc::{Document, Item, LayerId, Page, Spread, SpreadId, SpreadRef};
use egui::{Color32, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};

use super::PanelOptions;
use crate::theme::Tokens;

/// What a page's icons tell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct PageState {
    /// An object on the page, or a parent object it shows, uses transparency.
    pub transparency: bool,
    /// The page's spread has a page transition.
    pub transition: bool,
    /// The page's spread is rotated on screen.
    pub rotated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StateIcon {
    Transparency,
    Transition,
    Rotated,
}

/// The icons a page or a spread has, by slot.
pub(super) type Slots = [bool; StateIcon::ALL.len()];

impl StateIcon {
    /// Every icon, in slot order: the first is the topmost.
    pub(super) const ALL: [StateIcon; 3] = [StateIcon::Transparency, StateIcon::Transition, StateIcon::Rotated];

    fn applies(self, state: PageState) -> bool {
        match self {
            StateIcon::Transparency => state.transparency,
            StateIcon::Transition => state.transition,
            StateIcon::Rotated => state.rotated,
        }
    }

    /// Whether Panel Options › Icons has it on.
    fn wanted(self, opts: &PanelOptions) -> bool {
        match self {
            StateIcon::Transparency => opts.icon_transparency,
            StateIcon::Transition => opts.icon_transition,
            StateIcon::Rotated => opts.icon_rotated,
        }
    }

    /// What it tells, in the thumbnail's accessible state.
    pub(super) fn words(self) -> &'static str {
        match self {
            StateIcon::Transparency => "uses transparency",
            StateIcon::Transition => "has a page transition",
            StateIcon::Rotated => "rotated spread",
        }
    }

    fn paint(self, painter: &egui::Painter, rect: Rect, ink: Color32) {
        let line = Stroke::new(1.0, ink);
        let c = rect.center();
        match self {
            // A checkerboard.
            StateIcon::Transparency => {
                painter.rect_filled(Rect::from_min_max(rect.min, c), 0.0, ink);
                painter.rect_filled(Rect::from_min_max(c, rect.max), 0.0, ink);
                painter.rect_stroke(rect, 0.0, Stroke::new(0.5, ink), StrokeKind::Inside);
            }
            // A page half wiped along its diagonal.
            StateIcon::Transition => {
                painter.add(Shape::convex_polygon(vec![rect.left_top(), rect.right_bottom(), rect.left_bottom()], ink, Stroke::NONE));
                painter.rect_stroke(rect, 0.0, Stroke::new(0.5, ink), StrokeKind::Inside);
            }
            // Three quarters of a turn, with an arrowhead at its end.
            StateIcon::Rotated => {
                let r = rect.width() * 0.36;
                let on_circle = |turn: f32| c + r * Vec2::angled(turn * std::f32::consts::TAU);
                painter.add(Shape::line((0..=9).map(|n| on_circle(n as f32 / 12.0)).collect(), line));
                let tip = on_circle(0.75);
                let head = rect.width() * 0.28;
                let points = vec![tip + vec2(head, 0.0), tip + vec2(-head * 0.3, head), tip + vec2(-head * 0.3, -head)];
                painter.add(Shape::convex_polygon(points, ink, Stroke::NONE));
            }
        }
    }
}

/// The icons shown for `state` with the panel's options.
fn slots(state: PageState, opts: &PanelOptions) -> Slots {
    StateIcon::ALL.map(|icon| icon.applies(state) && icon.wanted(opts))
}

/// The icons any of `pages` has: those of their spread.
pub(super) fn any(pages: &[Slots]) -> Slots {
    std::array::from_fn(|at| pages.iter().any(|slots| slots[at]))
}

/// The smallest and the largest icon.
const SIDE_MIN: f32 = 5.0;
const SIDE_MAX: f32 = 9.0;
/// Between a spread's thumbnails and its icons.
const BESIDE: f32 = 2.0;
/// The room the icons take beside a spread.
pub(super) const COLUMN_W: f32 = BESIDE + SIDE_MAX;

/// Where the icons beside `thumbs` go: a column at their right, from their top down, with a place for every icon, so one
/// never moves when another comes or goes. They get smaller, then lie over the thumbnails, where there is no room before
/// `end`.
pub(super) fn column(thumbs: Rect, end: f32) -> Rect {
    let rows = StateIcon::ALL.len() as f32;
    let side = (thumbs.height() / rows).min(end - thumbs.max.x - BESIDE).clamp(SIDE_MIN, SIDE_MAX);
    Rect::from_min_size(pos2((thumbs.max.x + BESIDE).min(end - side), thumbs.min.y), vec2(side, side * rows))
}

/// Paints `slots` in their `column`, on a ground that keeps them clear of a picture under it.
pub(super) fn paint_slots(painter: &egui::Painter, column: Rect, slots: Slots, t: &Tokens) {
    let side = column.width();
    for (at, icon) in StateIcon::ALL.into_iter().enumerate().filter(|(at, _)| slots[*at]) {
        let slot = Rect::from_min_size(column.min + vec2(0.0, side * at as f32), Vec2::splat(side));
        painter.rect_filled(slot, 0.0, t.panel);
        icon.paint(painter, slot.shrink(1.0), t.icon);
    }
}

/// The size of the crossed eye over the thumbnails of a hidden spread, `thumbs_h` high.
pub(super) fn eye_size(thumbs_h: f32) -> Vec2 {
    Vec2::splat((thumbs_h * 0.4).clamp(10.0, 20.0))
}

/// Paints the crossed eye in `rect`.
pub(super) fn paint_crossed_eye(painter: &egui::Painter, rect: Rect, t: &Tokens) {
    let c = rect.center();
    painter.circle_filled(c, rect.width() * 0.5, t.panel);
    let eye = rect.shrink(rect.width() * 0.14);
    let half = vec2(eye.width() * 0.5, eye.height() * 0.32);
    let on_lid = |turn: f32| c + half * Vec2::angled(turn * std::f32::consts::TAU);
    painter.add(Shape::closed_line((0..24).map(|n| on_lid(n as f32 / 24.0)).collect(), Stroke::new(1.0, t.icon)));
    painter.circle_filled(c, eye.width() * 0.14, t.icon);
    painter.line_segment([eye.left_bottom(), eye.right_top()], Stroke::new(1.25, t.icon));
}

/// The state of each page of `sr`.
///
/// A document page uses transparency through its own items (those that are on it by [`Spread::page_at_x`] and
/// reach the page) and the parent items it shows; a parent page through its own items only. A spread's transition and
/// rotation are its first page's, and every page of the spread has them; parents have none.
pub(super) fn page_states(doc: &Document, sr: SpreadRef) -> Vec<PageState> {
    let Some(sp) = doc.spread(sr) else { return Vec::new() };
    let is_parent = matches!(sr, SpreadRef::Parent(_));
    let lead = sp.pages.first().filter(|_| !is_parent);
    let mut states = vec![
        PageState {
            transparency: false,
            transition: lead.is_some_and(|p| p.transition.is_some()),
            rotated: lead.is_some_and(|p| p.view_rotation != 0)
        };
        sp.pages.len()
    ];
    for item in sp.items.iter().filter(|item| shows_transparency(doc, item)) {
        let bounds = item.bounds();
        let at = sp.page_at_x(bounds.center().x).filter(|at| sp.pages.get(*at).is_some_and(|p| reaches(p, bounds)));
        if let Some(at) = at {
            states[at].transparency = true;
        }
    }
    if !is_parent {
        for (at, page) in sp.pages.iter().enumerate().filter(|(_, p)| p.parent.is_some()) {
            states[at].transparency |= doc.shown_parent_items(sr, at).iter().any(|shown| {
                let bounds = shown.item.bounds();
                shows_transparency(doc, shown.item)
                    && reaches(page, designcraft_geom::Rect::new(bounds.x0 + shown.dx, bounds.y0, bounds.x1 + shown.dx, bounds.y1))
            });
        }
    }
    states
}

/// Whether `item`, at the top level of its spread, draws and involves transparency. The layer of a top-level item decides
/// for everything grouped in it, as in rendering.
fn shows_transparency(doc: &Document, item: &Item) -> bool {
    doc.layer(item.layer).is_some_and(|l| l.visible) && draws_transparency(item)
}

fn draws_transparency(item: &Item) -> bool {
    !item.hidden && (item.is_transparent_itself() || item.shown_children().any(|child| draws_transparency(child)))
}

/// Whether a box touches the page: off it, on the pasteboard, an item is no page's.
fn reaches(page: &Page, bounds: designcraft_geom::Rect) -> bool {
    bounds.x1 >= page.x && bounds.x0 <= page.x + page.width && bounds.y1 >= 0.0 && bounds.y0 <= page.height
}

/// The states of the spreads the panel has drawn, of the document it shows. A spread's are computed again when the
/// spread, a parent it draws from or the visible layers change.
#[derive(Default)]
struct Cache {
    /// The document's uid and revision.
    doc: (u64, u64),
    visible: Vec<LayerId>,
    spreads: HashMap<SpreadId, Held>,
}

struct Held {
    /// The spread and every parent it draws from. Held, so that no other spread can take the address of one of them.
    from: Vec<Arc<Spread>>,
    states: Arc<[PageState]>,
}

impl Cache {
    fn states(&mut self, doc: &Document, version: (u64, u64), sr: SpreadRef) -> Arc<[PageState]> {
        let visible: Vec<LayerId> = doc.layers.iter().filter(|l| l.visible).map(|l| l.id).collect();
        if self.doc.0 != version.0 || self.visible != visible {
            self.spreads.clear();
            self.visible = visible;
        } else if self.doc != version {
            let here: HashSet<SpreadId> = doc.spreads.iter().chain(&doc.parents).map(|s| s.id).collect();
            self.spreads.retain(|id, _| here.contains(id));
        }
        self.doc = version;
        let from = sources(doc, sr);
        let Some(id) = from.first().map(|s| s.id) else { return Arc::default() };
        if let Some(held) = self.spreads.get(&id)
            && held.from.len() == from.len()
            && held.from.iter().zip(&from).all(|(a, b)| Arc::ptr_eq(a, b))
        {
            return held.states.clone();
        }
        let states: Arc<[PageState]> = page_states(doc, sr).into();
        self.spreads.insert(id, Held { from, states: states.clone() });
        states
    }
}

/// The spreads the states of `sr` are read from: itself, then, for a document spread, its pages' parents and their bases.
fn sources(doc: &Document, sr: SpreadRef) -> Vec<Arc<Spread>> {
    match sr {
        SpreadRef::Parent(i) => doc.parents.get(i).cloned().into_iter().collect(),
        SpreadRef::Doc(i) => {
            let Some(sp) = doc.spreads.get(i) else { return Vec::new() };
            let applied: HashSet<usize> = sp.pages.iter().filter_map(|p| doc.parent_index(p.parent?)).collect();
            let mut parents: Vec<usize> = applied.into_iter().flat_map(|pi| doc.parent_chain(pi)).collect();
            parents.sort_unstable();
            parents.dedup();
            std::iter::once(sp.clone()).chain(parents.into_iter().filter_map(|pi| doc.parents.get(pi).cloned())).collect()
        }
    }
}

type Shared = Arc<Mutex<Cache>>;

fn cache_id() -> egui::Id {
    egui::Id::unique("pages_state_icons")
}

/// [`page_states`] of `sr` in the document of `version` (its uid and revision), computed only when it can have changed.
fn states(ctx: &egui::Context, doc: &Document, version: (u64, u64), sr: SpreadRef) -> Arc<[PageState]> {
    let cache = ctx.data_mut(|d| d.get_temp_mut_or_default::<Shared>(cache_id()).clone());
    let mut cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
    cache.states(doc, version, sr)
}

/// The icons each page of `sr` has with the panel's options.
pub(super) fn shown(ctx: &egui::Context, doc: &Document, version: (u64, u64), sr: SpreadRef, opts: &PanelOptions) -> Vec<Slots> {
    states(ctx, doc, version, sr).iter().map(|state| slots(*state, opts)).collect()
}

/// Lets go of the states of a document that has closed.
pub(super) fn forget(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove_temp::<Shared>(cache_id()));
}

#[cfg(test)]
mod tests {
    use designcraft_doc::build::NewDocument;
    use designcraft_doc::{ItemId, Shape};
    use designcraft_geom::{Rect, shapes};

    use super::*;

    /// Pages 1, 2–3, 4–5…, all with parent A; a spread's left page starts at x 0 and its right page a page width on.
    fn document(pages: usize) -> Document {
        Document::new(&NewDocument { pages, ..Default::default() })
    }

    /// Adds a half transparent box whose top left corner is at `(x, y)`.
    fn add_translucent(d: &mut Document, sr: SpreadRef, (x, y): (f64, f64)) {
        let path = shapes::rectangle(Rect::new(x, y, x + 40.0, y + 40.0));
        let mut item = Item::new(ItemId(d.alloc()), d.default_layer(), Shape::Rectangle, path);
        item.opacity = 0.5;
        d.insert_item(sr, item, None).unwrap();
    }

    fn transparent(d: &Document, sr: SpreadRef) -> Vec<bool> {
        page_states(d, sr).iter().map(|s| s.transparency).collect()
    }

    /// The document's second spread: pages 2 and 3.
    const PAIR: SpreadRef = SpreadRef::Doc(1);

    #[test]
    fn a_translucent_item_is_only_the_page_its_centre_is_on_and_only_while_its_layer_shows() {
        let mut d = document(3);
        let right = d.spreads[1].pages[1].x;
        let height = d.spreads[1].pages[0].height;
        for pasteboard in [(-200.0, 50.0), (right * 2.0 + 100.0, 50.0), (50.0, -100.0), (50.0, height + 60.0)] {
            add_translucent(&mut d, PAIR, pasteboard);
        }
        assert_eq!(transparent(&d, PAIR), [false, false], "the pasteboard is no page");
        // Its left edge is on page 2, its centre on page 3.
        add_translucent(&mut d, PAIR, (right - 10.0, 50.0));
        assert_eq!(transparent(&d, PAIR), [false, true]);
        d.layers[0].visible = false;
        assert_eq!(transparent(&d, PAIR), [false, false], "a hidden layer");
    }

    #[test]
    fn a_hidden_object_in_a_group_doesnt_count() {
        let mut d = document(3);
        add_translucent(&mut d, PAIR, (50.0, 50.0));
        let mut child = (*d.spreads[1].items[0]).clone();
        let group = child.id;
        child.id = ItemId(d.alloc());
        d.item_mut(group).map(|it| {
            it.opacity = 1.0;
            it.shape = Shape::Group;
            it.content = designcraft_doc::Content::Group { items: vec![Arc::new(child)] };
        });
        assert_eq!(transparent(&d, PAIR), [true, false]);
        Arc::make_mut(&mut d.item_mut(group).unwrap().children_mut().unwrap()[0]).hidden = true;
        assert_eq!(transparent(&d, PAIR), [false, false]);
    }

    #[test]
    fn a_parents_translucent_item_counts_on_the_pages_that_show_it() {
        let mut d = document(3);
        add_translucent(&mut d, SpreadRef::Parent(0), (50.0, 50.0));
        assert_eq!(transparent(&d, PAIR), [true, false], "it is on the parent's left page");
        // Page 2 takes a parent based on that one.
        let base = d.parents[0].id;
        let b = d.add_parent("B", "Parent", 1, 0.0, designcraft_doc::Margins::uniform(36.0));
        Arc::make_mut(&mut d.parents[1]).parent.as_mut().unwrap().based_on = Some(base);
        d.apply_parent(&[1], Some(b)).unwrap();
        assert_eq!(transparent(&d, PAIR), [true, false], "through the parent it is based on");
        assert_eq!(transparent(&d, SpreadRef::Parent(1)), [false, false], "a parent answers for its own items");
        Arc::make_mut(&mut d.spreads[1]).pages[0].show_parent_items = false;
        assert_eq!(transparent(&d, PAIR), [false, false], "the page hides its parent's items");
    }

    #[test]
    fn a_held_state_is_kept_until_something_it_is_read_from_changes() {
        let mut d = document(5);
        let base = d.parents[0].id;
        let b = d.add_parent("B", "Parent", 1, 0.0, designcraft_doc::Margins::uniform(36.0));
        Arc::make_mut(&mut d.parents[1]).parent.as_mut().unwrap().based_on = Some(base);
        d.apply_parent(&[1, 2], Some(b)).unwrap();
        let mut cache = Cache::default();
        let before = cache.states(&d, (1, 1), PAIR);
        cache.states(&d, (1, 1), SpreadRef::Doc(2));

        add_translucent(&mut d, SpreadRef::Doc(2), (50.0, 50.0));
        assert!(Arc::ptr_eq(&before, &cache.states(&d, (1, 2), PAIR)), "another spread's edit computes nothing here");
        add_translucent(&mut d, SpreadRef::Parent(0), (50.0, 50.0));
        assert!(cache.states(&d, (1, 3), PAIR)[0].transparency, "an edit to the parent its parent is based on shows");
        d.layers[0].visible = false;
        assert!(!cache.states(&d, (1, 4), PAIR)[0].transparency, "hiding the layer shows");

        cache.states(&d, (1, 4), SpreadRef::Doc(2));
        d.spreads.pop();
        cache.states(&d, (1, 5), PAIR);
        assert_eq!(cache.spreads.len(), 1, "a deleted spread is let go");
    }
}
