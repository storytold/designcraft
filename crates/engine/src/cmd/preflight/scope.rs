//! Which objects a preflight looks at: the layers, and whether nonprinting objects and objects on
//! the pasteboard count.

use std::collections::{BTreeSet, HashMap, HashSet};

use designcraft_compose::Cache;
use designcraft_doc::{Document, Item, ItemId, Spread, SpreadRef};
use designcraft_geom::{Affine, Rect, Shape as _};
use designcraft_pdf::{drawn_children, item_exported};
use serde::{Deserialize, Serialize};

use super::objects::{Object, walk_objects};
use super::rules::scales;
use super::{Issue, drawn, registration};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Layers {
    #[default]
    All,
    Visible,
    VisibleAndPrintable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope {
    pub layers: Layers,
    /// Objects that are nonprinting or hidden, states of a multi-state object that don't show, and
    /// parent page objects on pages that all hide them.
    pub non_printing: bool,
    /// Objects that touch no page of their spread; one against the edge of a page touches it. An object
    /// in [Registration] is reported wherever the export prints it, in the bleed and by its arrowheads,
    /// shadows and glows too.
    pub pasteboard: bool,
}

impl Default for Scope {
    fn default() -> Self {
        Self::ALL
    }
}

impl Scope {
    /// Every object.
    pub const ALL: Scope = Scope { layers: Layers::All, non_printing: true, pasteboard: true };

    fn skips_layer(self, d: &Document, it: &Item) -> bool {
        let Some(layer) = d.layer(it.layer) else { return false };
        match self.layers {
            Layers::All => false,
            Layers::Visible => !layer.visible,
            Layers::VisibleAndPrintable => !(layer.visible && layer.printable),
        }
    }
}

/// Drops the issues of objects outside `scope`. Issues that name no object stay, and so do those of
/// [Registration]: they are of what the export draws, which its rule has tested as the export does.
pub(super) fn retain(d: &Document, cache: &Cache, scope: Scope, issues: &mut Vec<Issue>) {
    let stays = |i: &Issue| i.item.is_none() || i.kind == registration::KIND;
    if scope == Scope::ALL || issues.iter().all(stays) {
        return;
    }
    let inside = objects(d, cache, scope);
    let unshown = if scope.non_printing { HashSet::new() } else { nonprinting_in_text(d) };
    issues.retain(|i| stays(i) || i.item.map(ItemId).is_none_or(|id| inside.get(&id).copied().unwrap_or_else(|| !unshown.contains(&id))));
}

/// Every object a page or parent page holds or shows in its text, and whether it is in `scope`. One
/// inside a group, a frame or the text of a frame that is outside is outside too. Objects that don't
/// print are the nonprinting ones, those that are hidden, and the states of a multi-state object
/// that don't show.
fn objects(d: &Document, cache: &Cache, scope: Scope) -> HashMap<ItemId, bool> {
    let mut out = HashMap::new();
    let mut undrawn = HashSet::new();
    let hidden = if scope.non_printing { BTreeSet::new() } else { hidden_parent_pages(d) };
    walk_objects(d, cache, &mut |placed| {
        let Object::Item(it) = placed.object else { return };
        let inside = match placed.within {
            Some(outer) => out.get(&outer).copied().unwrap_or(true),
            None => !scope.skips_layer(d, it) && !on_hidden_parent(d, placed.spread, it, &hidden),
        };
        let prints = scope.non_printing || (item_exported(it) && !undrawn.contains(&it.id));
        if !scope.non_printing && !it.children().is_empty() {
            let drawn: HashSet<ItemId> = drawn_children(it).map(|c| c.id).collect();
            undrawn.extend(it.children().iter().map(|c| c.id).filter(|id| !drawn.contains(id)));
        }
        // One in text is where its line is, on the page its frame touches.
        let on_page = || placed.in_text || d.spread(placed.spread).is_none_or(|sp| touches_page(sp, it, placed.parent));
        out.insert(it.id, inside && prints && (scope.pasteboard || on_page()));
    });
    out
}

/// Whether `it`, on a parent page, is on one of `hidden`.
fn on_hidden_parent(d: &Document, spread: SpreadRef, it: &Item, hidden: &BTreeSet<(usize, usize)>) -> bool {
    let SpreadRef::Parent(pi) = spread else { return false };
    let page = d.spread(spread).and_then(|sp| sp.page_at_x(it.bounds().center().x)).unwrap_or(0);
    hidden.contains(&(pi, page))
}

/// Points: transforms and unit conversions round.
const SAME: f64 = 1e-6;

/// Whether the object, its stroke included, reaches a page of its spread or lies against its edge:
/// a line along the edge prints half its width.
fn touches_page(sp: &Spread, it: &Item, parent: Affine) -> bool {
    let b = with_stroke(it, parent).inflate(SAME, SAME);
    sp.pages.iter().map(designcraft_doc::Page::bounds).any(|p| b.x1 >= p.x0 && b.x0 <= p.x1 && b.y1 >= p.y0 && b.y0 <= p.y1)
}

/// The bounds of the object with its stroke, in the space `parent` takes it to; of a group, which draws
/// none itself, those of its objects.
pub(super) fn with_stroke(it: &Item, parent: Affine) -> Rect {
    if !drawn::paints_itself(it) {
        let objects = it.children().iter().map(|c| with_stroke(c, parent * it.xf));
        return objects.reduce(|a, b| a.union(b)).unwrap_or_default();
    }
    let reach = (it.stroke_outset() * scales(parent * it.xf).1).max(0.0);
    parent.transform_rect_bbox(it.bounds()).inflate(reach, reach)
}

/// The bounds of what the export paints for the object without its effects: its path, its stroke and its
/// arrowheads, or a group's objects.
pub(super) fn body(it: &Item, parent: Affine) -> Rect {
    extent(it, parent, false)
}

/// [`body`] with the shadows and glows of the object, of its fill, stroke, text and graphic, and of what is in
/// a group, as far as the renderer draws them.
pub(super) fn painted(it: &Item, parent: Affine) -> Rect {
    extent(it, parent, true)
}

fn extent(it: &Item, parent: Affine, effects: bool) -> Rect {
    let xf = parent * it.xf;
    let body = if drawn::paints_itself(it) {
        arrowheads(it, xf).fold(with_stroke(it, parent), |a, b| a.union(b))
    } else {
        it.children().iter().map(|c| extent(c, xf, effects)).reduce(|a, b| a.union(b)).unwrap_or_default()
    };
    let grow = if effects { designcraft_render::effect_outset_through(it, xf) } else { 0.0 };
    body.inflate(grow, grow)
}

/// The bounds of each arrowhead of the object's stroke. They are many times as wide as the stroke.
fn arrowheads(it: &Item, xf: Affine) -> impl Iterator<Item = Rect> {
    let drawn = (!it.stroke.is_none()).then(|| designcraft_doc::arrow::apply(&it.path.to_bezpath(), &it.stroke, it.path.is_closed())).flatten();
    drawn.into_iter().flat_map(|(_, heads)| heads).map(move |head| {
        let line = head.outline.unwrap_or(0.0) / 2.0 * scales(xf).1;
        (xf * head.path).bounding_box().inflate(line, line)
    })
}

/// Whether `bounds` reach a page of `sp` or its bleed: the export draws no more.
pub(super) fn reaches_output(d: &Document, sp: &Spread, bounds: Rect) -> bool {
    let bleed = sp.bleed_rect(d.settings.bleed);
    sp.pages.iter().map(designcraft_doc::Page::bounds).chain(bleed).any(|area| overlap(bounds, area))
}

/// Whether an object with bounds `a` is on `page`, one of a spread's pages side by side: against its top
/// or bottom edge counts, against the side only does not, as that is the next page's edge too.
pub(super) fn is_on(a: Rect, page: Rect) -> bool {
    a.x1 > page.x0 && a.x0 < page.x1 && a.y1 >= page.y0 - SAME && a.y0 <= page.y1 + SAME
}

/// Whether `a` reaches into `page`. A line, whose bounds have no height or no width, does too.
fn overlap(a: Rect, page: Rect) -> bool {
    a.x1 > page.x0 && a.x0 < page.x1 && a.y1 > page.y0 && a.y0 < page.y1
}

/// The parent pages (parent spread, page of it) whose objects no page shows because every page
/// based on them hides parent items. A parent page no page is based on is not among them.
fn hidden_parent_pages(d: &Document) -> BTreeSet<(usize, usize)> {
    let (mut shown, mut hidden) = (BTreeSet::new(), BTreeSet::new());
    for (si, sp) in d.spreads.iter().enumerate() {
        for (pi, page) in sp.pages.iter().enumerate() {
            let on = if page.show_parent_items { &mut shown } else { &mut hidden };
            on.extend(d.shown_parent_pages(SpreadRef::Doc(si), pi));
        }
    }
    hidden.difference(&shown).copied().collect()
}

/// The objects in text that are nonprinting or hidden, with what is in them: for the objects of text no frame shows,
/// which the walk doesn't come by.
fn nonprinting_in_text(d: &Document) -> HashSet<ItemId> {
    let mut out = HashSet::new();
    for (_, it) in d.anchored_items().into_iter().filter(|(_, it)| !item_exported(it)) {
        it.walk(&mut |inner| {
            out.insert(inner.id);
        });
    }
    out
}
