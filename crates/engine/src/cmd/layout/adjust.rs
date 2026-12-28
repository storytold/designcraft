//! Adjust Layout: objects and ruler guides follow a change of their page's size, bleed, margins or
//! columns.
//!
//! A command takes a [`LayoutSnapshot`], changes the pages and calls [`adjust_layout`] in the same
//! edit. [`lines`] says where a page's lines went, [`place`] puts objects there; page rules that
//! place objects themselves use the same helpers.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use designcraft_doc::{AutoSize, Document, Guide, Item, ItemId, Orientation, PageId, PageSide, SpreadRef, StoryId};
use designcraft_geom::{Affine, Rect, Vec2};

use super::{Result, bad};

pub(crate) mod lines;
mod options;
pub(crate) mod place;

#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod tests;

pub(crate) use options::{AdjustOptions, Adjusted, FontBasis};
pub(super) use options::{adjust_options, adjusts_layout, parse_bool_param, with_report};

use lines::{AxisMap, AxisRule, Line, LineKind, Near, PageAxis, SAME, Side, Span, on_page_edge};
use place::{Held, Placement, clear_of, keeps_proportions, transform_item, visible_extent};

/// Position and size changes smaller than this, in points, are not reported; see [`noticeable`].
const NOTICEABLE: f64 = 1e-4;

/// How near a line, in points, an edge must be to keep to it.
const SNAP_ZONE: f64 = 3.0;

/// One page's place and lines, in spread coordinates.
#[derive(Clone, Debug)]
pub(crate) struct PageBox {
    spread: SpreadRef,
    id: PageId,
    bounds: Rect,
    margin: Rect,
    bleed: Rect,
    columns: Vec<(f64, f64)>,
    guide_positions: Vec<f64>,
}

impl PageBox {
    fn x(&self) -> PageAxis {
        PageAxis {
            page: (self.bounds.x0, self.bounds.x1),
            bleed: (self.bleed.x0, self.bleed.x1),
            margin: (self.margin.x0, self.margin.x1),
            columns: self.columns.clone(),
        }
    }

    fn y(&self) -> PageAxis {
        PageAxis {
            page: (self.bounds.y0, self.bounds.y1),
            bleed: (self.bleed.y0, self.bleed.y1),
            margin: (self.margin.y0, self.margin.y1),
            columns: Vec::new(),
        }
    }

    /// Whether `other` has its lines at the same places on the page, wherever the page is.
    fn same_lines(&self, other: &PageBox) -> bool {
        let by = other.bounds.origin() - self.bounds.origin();
        let same = |a: f64, b: f64| (a - b).abs() <= SAME;
        let same_rect = |a: Rect, b: Rect| {
            let a = a + by;
            same(a.x0, b.x0) && same(a.y0, b.y0) && same(a.x1, b.x1) && same(a.y1, b.y1)
        };
        same_rect(self.bounds, other.bounds)
            && same_rect(self.margin, other.margin)
            && same_rect(self.bleed, other.bleed)
            && self.columns.len() == other.columns.len()
            && self.columns.iter().zip(&other.columns).all(|(a, b)| same(a.0 + by.x, b.0) && same(a.1 + by.x, b.1))
    }
}

/// Every page of the document and its parents, by spread.
pub(crate) fn margin_boxes(d: &Document) -> Vec<PageBox> {
    let [top, bottom, inside, outside] = d.settings.bleed.map(|v| v.max(0.0));
    d.spread_refs()
        .filter_map(|r| d.spread(r).map(|sp| (r, sp)))
        .flat_map(|(r, sp)| {
            sp.pages.iter().map(move |pg| {
                let bounds = pg.bounds();
                let (left, right) = if pg.side == PageSide::Left { (outside, inside) } else { (inside, outside) };
                PageBox {
                    spread: r,
                    id: pg.id,
                    bounds,
                    margin: pg.margin_rect(),
                    bleed: Rect::new(bounds.x0 - left, bounds.y0 - top, bounds.x1 + right, bounds.y1 + bottom),
                    columns: pg.column_rects().iter().map(|c| (c.x0, c.x1)).collect(),
                    guide_positions: pg.guides.iter().map(|g| g.position).collect(),
                }
            })
        })
        .collect()
}

/// Groups page boxes by spread, keeping the pages' order.
fn by_spread(pages: &[PageBox]) -> HashMap<SpreadRef, Vec<&PageBox>> {
    let mut out: HashMap<SpreadRef, Vec<&PageBox>> = HashMap::new();
    for pb in pages {
        out.entry(pb.spread).or_default().push(pb);
    }
    out
}

/// Picks the page on a spread that owns horizontal coordinate `x`, matching `Spread::page_at_x`:
/// half-open page bounds `[x0, x1)`, falling back to the nearest page bounds on the pasteboard and
/// in a gap, the ones to the right in the middle of it.
fn page_for_x<'a>(pages: &[&'a PageBox], x: f64) -> Option<&'a PageBox> {
    let away = |p: &PageBox| (p.bounds.x0 - x).max(x - p.bounds.x1).max(0.0);
    pages
        .iter()
        .copied()
        .find(|p| x >= p.bounds.x0 && x < p.bounds.x1)
        .or_else(|| pages.iter().copied().min_by(|a, b| away(a).total_cmp(&away(b)).then(b.bounds.x0.total_cmp(&a.bounds.x0))))
}

/// Each top-level item with the page its centre is on, or is nearest to.
pub(crate) fn assign_items(d: &Document, before: &[PageBox]) -> Vec<(PageId, ItemId)> {
    let pages = by_spread(before);
    let mut assigned = Vec::new();
    for r in d.spread_refs() {
        let (Some(sp), Some(pages)) = (d.spread(r), pages.get(&r)) else { continue };
        for it in &sp.items {
            if let Some(page) = page_for_x(pages, it.bounds().center().x) {
                assigned.push((page.id, it.id));
            }
        }
    }
    assigned
}

/// The pages and where their objects are, taken before a command changes the pages.
pub(crate) struct LayoutSnapshot {
    doc: Document,
    pages: Vec<PageBox>,
    items: HashMap<ItemId, Placed>,
}

struct Placed {
    page: PageId,
    /// Off every page and its bleed.
    pasteboard: bool,
    /// The translation of the object's transform: the difference later is how far the page
    /// change itself has carried the object.
    at: Vec2,
}

impl LayoutSnapshot {
    /// The document as it is.
    pub fn take(d: &Document) -> LayoutSnapshot {
        let pages = margin_boxes(d);
        let page_of: HashMap<ItemId, PageId> = assign_items(d, &pages).into_iter().map(|(page, id)| (id, page)).collect();
        let boxes = by_spread(&pages);
        let mut items = HashMap::new();
        for r in d.spread_refs() {
            let (Some(sp), Some(boxes)) = (d.spread(r), boxes.get(&r)) else { continue };
            for it in &sp.items {
                let Some(&page) = page_of.get(&it.id) else { continue };
                let extent = visible_extent(it);
                let pasteboard = !boxes.iter().any(|p| reaches(extent, p.bleed));
                items.insert(it.id, Placed { page, pasteboard, at: it.xf.translation() });
            }
        }
        LayoutSnapshot { doc: d.clone(), pages, items }
    }

    /// Whether [`adjust_layout`] moves this page's objects. A resize must not run the page's rule
    /// or anchor for them then.
    pub fn adjusts(&self, page: PageId) -> bool {
        self.pages.iter().any(|p| p.id == page)
    }

    /// Whether `id` is on the pasteboard beside a page this adjusts. A resize leaves it where it is;
    /// [`adjust_layout`] then takes a hidden one along with its page.
    pub fn leaves_on_pasteboard(&self, id: ItemId) -> bool {
        self.items.get(&id).is_some_and(|p| p.pasteboard)
    }
}

/// Whether an object shares an area with `area`; a line without a width also when it lies on its
/// edge.
fn reaches(b: Rect, area: Rect) -> bool {
    let along = |lo: f64, hi: f64, from: f64, to: f64| {
        if hi - lo <= SAME { hi >= from - SAME && lo <= to + SAME } else { lo < to - SAME && hi > from + SAME }
    };
    along(b.x0, b.x1, area.x0, area.x1) && along(b.y0, b.y1, area.y0, area.y1)
}

/// A page before and after the change.
struct PageChange<'a> {
    old: &'a PageBox,
    new: &'a PageBox,
    x: AxisMap,
    y: AxisMap,
    /// Its lines are at other places on it.
    changed: bool,
}

impl PageChange<'_> {
    /// How far the page itself moved.
    fn shift(&self) -> Vec2 {
        self.new.bounds.origin() - self.old.bounds.origin()
    }
}

type Pages<'a> = HashMap<PageId, PageChange<'a>>;

/// Ruler guides near which edges on a page keep to: upright ones, then level ones.
type GuideLines = HashMap<PageId, (Vec<Line>, Vec<Line>)>;

/// Move and resize the objects and ruler guides of every page that changed since `before`, by the
/// rules in `opts`. Refused when margins that left a box on a page no longer do.
pub(crate) fn adjust_layout(id: &str, d: &mut Document, before: &LayoutSnapshot, opts: &AdjustOptions) -> Result<Adjusted> {
    let after = margin_boxes(d);
    let after_by_id: HashMap<PageId, &PageBox> = after.iter().map(|p| (p.id, p)).collect();
    let mut report = Adjusted::default();
    let mut pages: Pages<'_> = HashMap::new();
    for old in &before.pages {
        let Some(&new) = after_by_id.get(&old.id) else { continue };
        let changed = !old.same_lines(new);
        let (x, y) = match (AxisMap::new(&old.x(), &new.x()), AxisMap::new(&old.y(), &new.y())) {
            (Some(x), Some(y)) => (x, y),
            _ if changed => return Err(bad(id, "margins must fit within the page size")),
            _ => (AxisMap::moved(new.bounds.x0 - old.bounds.x0), AxisMap::moved(new.bounds.y0 - old.bounds.y0)),
        };
        report.pages += usize::from(changed);
        pages.insert(old.id, PageChange { old, new, x, y, changed });
    }
    let held = Held::new(d, opts.ignore_locks);
    let guides = adjust_guides(d, &before.pages, &pages, opts, &mut report);
    let spreads = by_spread(&before.pages);
    let spreads_now = by_spread(&after);
    let mut frames: BTreeMap<StoryId, Vec<(ItemId, f64)>> = BTreeMap::new();
    // The objects placed, with the page and bounds each had.
    let mut placed_from: HashMap<ItemId, (PageId, Rect)> = HashMap::new();
    let refs: Vec<SpreadRef> = d.spread_refs().collect();
    for r in refs {
        let Some(sp) = d.spread(r) else { continue };
        let mut moves = Vec::new();
        for (i, it) in sp.items.iter().enumerate() {
            let Some(placed) = before.items.get(&it.id) else { continue };
            let Some(page) = pages.get(&placed.page) else { continue };
            let carried = it.xf.translation() - placed.at;
            let follow = Affine::translate(page.shift() - carried);
            if placed.pasteboard {
                // A hidden one goes with its page like any hidden object; `clear_pasteboard` sees to
                // the others.
                if held.hides(it) {
                    moves.push((i, follow, follow));
                }
                continue;
            }
            if opts.adjust_font_size {
                let scale = opts.font_basis.scale(page.old, page.new);
                super::margins::collect_story_frames(it, &held, scale, &mut frames);
            }
            let from = it.bounds() - carried;
            let neighbours = spreads.get(&page.old.spread).map(Vec::as_slice).unwrap_or_default();
            let edges = [(from.x0, Side::Low), (from.x1, Side::High)].map(|(x, side)| page_under(x, side, page, neighbours, &pages));
            let beside = spreads_now.get(&page.new.spread).map(Vec::as_slice).unwrap_or_default();
            let refill = refilled(from, page, neighbours, &pages, beside);
            // A change of any page an edge lies over moves that edge, whichever page has the centre,
            // and so does a page between them that pushes the pages apart.
            let changed = page.changed || edges.iter().any(|p| p.changed) || pushed_apart(from, page, edges, neighbours, &pages) || refill.is_some();
            if !changed || held.holds(it) {
                if changed {
                    report.kept_hidden += usize::from(held.hides(it));
                    report.kept_locked += usize::from(!held.hides(it));
                }
                moves.push((i, follow, follow));
                continue;
            }
            report.kept_locked += locked_members(it, &held);
            let mut place = placement(from, page, edges, &guides);
            if let Some((lo, hi)) = refill {
                place.x = Span { lo, hi, held: (true, true) };
            }
            let m = place.transform(from, keeps_proportions(it));
            if !m.is_finite() {
                moves.push((i, follow, follow));
                continue;
            }
            placed_from.insert(it.id, (placed.page, from));
            moves.push((i, m * Affine::translate(-carried), follow));
        }
        apply_moves(d, r, moves, &held);
    }
    if opts.adjust_font_size {
        report.scaled_text = super::margins::scale_stories(d, frames, opts.font_limits, &held);
    }
    // These passes run after the edit too. Here they let the report, and what has to leave the
    // pasteboard, go by the sizes objects end up with.
    crate::cmd::flex::sync(d);
    let auto_sized = crate::autosize::candidates(d, Some(&before.doc));
    crate::autosize::fit(d, auto_sized);
    count_changes(d, &placed_from, &pages, &mut report);
    clear_pasteboard(d, before, &pages, &held, &mut report);
    Ok(report)
}

/// Moves objects of spread `r`, by index: each by its first transform, and what is locked in it by
/// the second.
fn apply_moves(d: &mut Document, r: SpreadRef, mut moves: Vec<(usize, Affine, Affine)>, held: &Held) {
    moves.retain(|(_, m, follow)| *m != Affine::IDENTITY || *follow != Affine::IDENTITY);
    if moves.is_empty() {
        return;
    }
    let Some(sp) = d.spread_mut(r) else { return };
    for (i, m, follow) in moves {
        let Some(it) = sp.items.get_mut(i) else { continue };
        let it = Arc::make_mut(it);
        if m == follow {
            it.xf = m * it.xf;
        } else {
            transform_item(it, m, follow, held);
        }
    }
}

/// Counts the placed objects that are now of another size, or elsewhere on their page.
fn count_changes(d: &Document, placed_from: &HashMap<ItemId, (PageId, Rect)>, pages: &Pages<'_>, report: &mut Adjusted) {
    for it in d.spreads.iter().chain(&d.parents).flat_map(|sp| &sp.items) {
        let Some((page, from)) = placed_from.get(&it.id) else { continue };
        let Some(page) = pages.get(page) else { continue };
        let to = it.bounds();
        let least = noticeable(it);
        let moved = (to.origin() - page.new.bounds.origin()) - (from.origin() - page.old.bounds.origin());
        if (to.width() - from.width()).abs().max((to.height() - from.height()).abs()) > least {
            report.resized += 1;
        } else if moved.x.abs().max(moved.y.abs()) > least {
            report.moved += 1;
        }
    }
}

/// How much an object's size or place must change to count, in points. Auto-size leaves a frame that
/// is nearly as large as its text, so a frame set again can come out that much off its old size.
fn noticeable(it: &Item) -> f64 {
    let mut stack = vec![it];
    while let Some(it) = stack.pop() {
        if it.text_frame().is_some_and(|t| t.options.auto_size != AutoSize::Off) {
            return crate::autosize::EPS;
        }
        stack.extend(it.children().iter().map(Arc::as_ref));
    }
    NOTICEABLE
}

fn locked_members(it: &Item, held: &Held) -> usize {
    let mut n = 0;
    let mut stack: Vec<&Item> = it.children().iter().map(Arc::as_ref).collect();
    while let Some(it) = stack.pop() {
        if held.locks(it) {
            n += 1;
        } else {
            stack.extend(it.children().iter().map(Arc::as_ref));
        }
    }
    n
}

/// The page an upright edge at `x` of an object of `page` goes by. An edge over another page of the
/// spread keeps to that page's lines, so a picture across both pages goes on filling them, as long
/// as the pages stay together. An edge on an edge of its own page is not over the next page, though
/// a rounded page size can put it there by a hair. The page of the left edge, the object's own and
/// that of the right edge stand in this order before and after; an edge whose page would break it,
/// as when two pages change places, goes by the object's own page.
fn page_under<'a>(x: f64, side: Side, page: &'a PageChange<'a>, neighbours: &[&PageBox], pages: &'a Pages<'a>) -> &'a PageChange<'a> {
    let (own, bleed) = (page.old.bounds, page.old.bleed);
    if on_page_edge(x, own.x0) || on_page_edge(x, own.x1) || (x >= bleed.x0 - SAME && x <= bleed.x1 + SAME) {
        return page;
    }
    let other = page_at_edge(neighbours, x, side).and_then(|p| pages.get(&p.id));
    let in_order = |p: &&PageChange<'_>| {
        let (old, new) = (p.old.bounds.x0 - page.old.bounds.x0, p.new.bounds.x0 - page.new.bounds.x0);
        if side == Side::Low { old <= 0.0 && new <= 0.0 } else { old >= 0.0 && new >= 0.0 }
    };
    other.filter(|p| p.new.spread == page.new.spread).filter(in_order).unwrap_or(page)
}

/// Whether a changed page under an object moved the pages of its edges away from its own.
fn pushed_apart(from: Rect, page: &PageChange<'_>, edges: [&PageChange<'_>; 2], neighbours: &[&PageBox], pages: &Pages<'_>) -> bool {
    let under = |p: &&&PageBox| p.bounds.x0 < from.x1 && p.bounds.x1 > from.x0;
    edges.iter().any(|p| (p.shift() - page.shift()).hypot() > SAME)
        && neighbours.iter().filter(under).any(|p| pages.get(&p.id).is_some_and(|p| p.changed))
}

/// The left and right edge of an object that filled a run of pages side by side, or them and the
/// bleed beside them, when those pages now stand in another order or on more than one spread: it
/// goes on filling the ones on its own page's spread. `beside` are all the pages of that spread now.
fn refilled(from: Rect, page: &PageChange<'_>, neighbours: &[&PageBox], pages: &Pages<'_>, beside: &[&PageBox]) -> Option<(f64, f64)> {
    let mut run: Vec<&PageChange<'_>> = neighbours.iter().filter_map(|p| pages.get(&p.id)).collect();
    run.sort_by(|a, b| a.old.bounds.x0.total_cmp(&b.old.bounds.x0));
    let first = run.iter().position(|p| on_page_edge(from.x0, p.old.bounds.x0));
    let last = run.iter().rposition(|p| on_page_edge(from.x1, p.old.bounds.x1));
    // Only the outer pages have a bleed that isn't over another page.
    let bleeds_low = first.is_none() && run.first().is_some_and(|p| on_page_edge(from.x0, p.old.bleed.x0));
    let bleeds_high = last.is_none() && run.last().is_some_and(|p| on_page_edge(from.x1, p.old.bleed.x1));
    let first = if bleeds_low { 0 } else { first? };
    let last = if bleeds_high { run.len() - 1 } else { last? };
    let run = run.get(first..=last)?;
    let stay: Vec<&PageChange<'_>> = run.iter().copied().filter(|p| p.new.spread == page.new.spread).collect();
    if stay.len() == run.len() && stay.iter().map(|p| p.new.bounds.x0).is_sorted() {
        return None;
    }
    let left = stay.iter().min_by(|a, b| a.new.bounds.x0.total_cmp(&b.new.bounds.x0))?.new;
    let right = stay.iter().max_by(|a, b| a.new.bounds.x0.total_cmp(&b.new.bounds.x0))?.new;
    let (old_left, old_right) = (run.first()?.old, run.last()?.old);
    // The same holds for the pages as they are now: with another page beyond, the page edge it is.
    let opens_low = beside.iter().all(|p| p.bounds.x0 >= left.bounds.x0);
    let opens_high = beside.iter().all(|p| p.bounds.x0 <= right.bounds.x0);
    let was_lo = if bleeds_low { old_left.bleed.x0 } else { old_left.bounds.x0 };
    let was_hi = if bleeds_high { old_right.bleed.x1 } else { old_right.bounds.x1 };
    let lo = if bleeds_low && opens_low { left.bleed.x0 } else { left.bounds.x0 };
    let hi = if bleeds_high && opens_high { right.bleed.x1 } else { right.bounds.x1 };
    Some((from.x0 + (lo - was_lo), from.x1 + (hi - was_hi)))
}

/// The page an edge of an object is over, or the nearest one. Where two pages touch, it is the one
/// on the object's side: a right edge is on the left page and a left edge on the right one.
fn page_at_edge<'a>(pages: &[&'a PageBox], x: f64, side: Side) -> Option<&'a PageBox> {
    let ends = pages.iter().copied().find(|p| on_page_edge(x, p.bounds.x1));
    let starts = pages.iter().copied().find(|p| on_page_edge(x, p.bounds.x0));
    match (ends, starts) {
        (Some(left), Some(right)) if on_page_edge(left.bounds.x1, right.bounds.x0) => Some(if side == Side::High { left } else { right }),
        _ => page_for_x(pages, x),
    }
}

/// Where an object of `page` with bounds `from` goes; `edges` are the pages its left and right
/// edges go by.
fn placement(from: Rect, page: &PageChange<'_>, edges: [&PageChange<'_>; 2], guides: &GuideLines) -> Placement {
    let (low, _) = near(edges[0], guides);
    let (high, _) = near(edges[1], guides);
    let (_, level) = near(page, guides);
    Placement {
        x: AxisRule { low, high, zone: SNAP_ZONE }.place(from.x0, from.x1),
        y: AxisRule { low: level, high: level, zone: SNAP_ZONE }.place(from.y0, from.y1),
    }
}

/// What edges on a page keep to, along x and along y.
fn near<'a>(page: &'a PageChange<'_>, guides: &'a GuideLines) -> (Near<'a>, Near<'a>) {
    let (upright, level) = guides.get(&page.old.id).map_or((&[][..], &[][..]), |g| (g.0.as_slice(), g.1.as_slice()));
    (Near { map: &page.x, guides: upright }, Near { map: &page.y, guides: level })
}

/// Move the pasteboard objects a page or its bleed has reached off it, by the shortest way. A
/// locked one goes too; a hidden one is left where its page took it.
fn clear_pasteboard(d: &mut Document, before: &LayoutSnapshot, pages: &Pages<'_>, held: &Held, report: &mut Adjusted) {
    // Per spread, whether it holds a page from before the change, and its pages with their bleed.
    let mut areas: HashMap<SpreadRef, (bool, Vec<Rect>)> = HashMap::new();
    for p in margin_boxes(d) {
        let (known, rects) = areas.entry(p.spread).or_default();
        *known |= pages.contains_key(&p.id);
        rects.push(p.bleed);
    }
    let refs: Vec<SpreadRef> = d.spread_refs().collect();
    for r in refs {
        let Some((true, rects)) = areas.get(&r) else { continue };
        let Some(sp) = d.spread(r) else { continue };
        let on_pasteboard = |it: &Item| before.items.get(&it.id).is_some_and(|p| p.pasteboard) && !held.hides(it);
        let moves: Vec<(usize, Vec2)> = sp
            .items
            .iter()
            .enumerate()
            .filter(|(_, it)| on_pasteboard(it))
            .map(|(i, it)| (i, clear_of(visible_extent(it), rects)))
            .filter(|(_, by)| *by != Vec2::ZERO)
            .collect();
        if moves.is_empty() {
            continue;
        }
        report.pasteboard_cleared += moves.len();
        let Some(sp) = d.spread_mut(r) else { continue };
        for (i, by) in moves {
            if let Some(it) = sp.items.get_mut(i) {
                let it = Arc::make_mut(it);
                it.xf = Affine::translate(by) * it.xf;
            }
        }
    }
}

/// Where guide `index` of page `stored` was before the change. Relayout and repagination already
/// carried upright guides along (`Page::move_to`, `Spread::relayout`): a page guide with its own
/// page, a spread guide with the page it lay over. `together`: the spread still holds the same
/// pages, `siblings`, so the guides are stored where they were.
fn guide_before(
    g: &Guide,
    index: usize,
    stored: &PageChange<'_>,
    together: bool,
    old_pages: &[&PageBox],
    siblings: &[PageId],
    pages: &Pages<'_>,
) -> f64 {
    if g.orientation != Orientation::Vertical {
        return g.position;
    }
    let with_its_page = g.position - stored.shift().x;
    if !g.spread {
        return with_its_page;
    }
    if together {
        return stored.old.guide_positions.get(index).copied().unwrap_or(with_its_page);
    }
    // The page it lay over is the one (the storing page first) that, taken back by its own shift,
    // still has the guide over it.
    let others = siblings.iter().copied().filter(|id| *id != stored.old.id);
    std::iter::once(stored.old.id)
        .chain(others)
        .find_map(|id| {
            let was = g.position - pages.get(&id)?.shift().x;
            (page_for_x(old_pages, was)?.id == id).then_some(was)
        })
        .unwrap_or(with_its_page)
}

/// Moves the ruler guides with their pages' lines, and returns where every guide was and is, by the
/// page whose objects can keep to it.
fn adjust_guides(d: &mut Document, before: &[PageBox], pages: &Pages<'_>, opts: &AdjustOptions, report: &mut Adjusted) -> GuideLines {
    // Hidden guides move like visible ones.
    let locked_layers: Vec<designcraft_doc::LayerId> =
        if opts.ignore_locks { Vec::new() } else { d.layers.iter().filter(|l| l.locked || l.lock_guides).map(|l| l.id).collect() };
    let stays = |g: &Guide| !opts.ignore_locks && (g.locked || g.layer.is_some_and(|l| locked_layers.contains(&l)));
    let spreads = by_spread(before);
    let mut lines = GuideLines::new();
    let refs: Vec<SpreadRef> = d.spread_refs().collect();
    for r in refs {
        let Some(sp) = d.spread(r) else { continue };
        let siblings: Vec<PageId> = sp.pages.iter().map(|p| p.id).collect();
        let mut moves = Vec::new();
        for (pi, pg) in sp.pages.iter().enumerate() {
            let Some(stored) = pages.get(&pg.id) else { continue };
            let old_pages = spreads.get(&stored.old.spread).map(Vec::as_slice).unwrap_or_default();
            // The original indices still identify the guides when repagination kept the same
            // pages together. If pages separated, the guides can have changed storage.
            let together = stored.old.guide_positions.len() == pg.guides.len()
                && old_pages.len() == siblings.len()
                && old_pages.iter().all(|p| siblings.contains(&p.id));
            for (gi, g) in pg.guides.iter().enumerate() {
                let upright = g.orientation == Orientation::Vertical;
                let was = guide_before(g, gi, stored, together, old_pages, &siblings, pages);
                if !was.is_finite() {
                    continue;
                }
                let over = if g.spread && upright { page_for_x(old_pages, was).and_then(|p| pages.get(&p.id)) } else { Some(stored) };
                let owner = over.unwrap_or(stored);
                let (shift, map) = if upright { (owner.shift().x, &owner.x) } else { (owner.shift().y, &owner.y) };
                let now = if stays(g) { was + shift } else { map.guide_at(was) };
                if !now.is_finite() {
                    continue;
                }
                if (now - was - shift).abs() > NOTICEABLE {
                    report.guides_moved += 1;
                }
                if now != g.position {
                    moves.push((pi, gi, now));
                }
                let line = Line { kind: LineKind::RulerGuide, side: None, old: was, new: now };
                if upright {
                    lines.entry(owner.old.id).or_default().0.push(line);
                } else if g.spread {
                    for p in old_pages {
                        lines.entry(p.id).or_default().1.push(line);
                    }
                } else {
                    lines.entry(owner.old.id).or_default().1.push(line);
                }
            }
        }
        if moves.is_empty() {
            continue;
        }
        let Some(sp) = d.spread_mut(r) else { continue };
        for (pi, gi, now) in moves {
            if let Some(g) = sp.pages.get_mut(pi).and_then(|p| p.guides.get_mut(gi)) {
                g.position = now;
            }
        }
    }
    lines
}
