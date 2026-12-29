//! Where pages dragged in the Pages panel land: in a gap between two spreads, between the pages of a spread that
//! shuffles, or on a spread that doesn't, which they join.

use craft_ui_widgets::contract::{DropMark, DropOperation, DropTarget};
use craft_ui_widgets::runtime::drag;
use designcraft_doc::{Document, SpreadId};
use egui::{Pos2, Rect, pos2};
use serde_json::json;

use super::PageDrag;
use super::moved::settle_moved;
use crate::DesignApp;

/// How far round a spread's thumbnails a drop is still on the spread. Less than half of what a side by side cell leaves
/// at each side of them, so that the gap beside it stays in reach.
const ONTO: f32 = 3.0;
/// How far from the thumbnails the mark lies at either end of a spread, for pages that go into it.
pub(super) const BESIDE: f32 = 2.0;

/// A resolved drop in the Pages panel. Pages are 0-based absolute indices.
pub(super) enum PageDrop {
    /// Moves or copies `pages` to the gap before page `insert_at` (`0..=page_count`).
    Reorder { pages: Vec<usize>, insert_at: usize, copy: bool },
    /// Adds `pages` to spread `spread`, which doesn't shuffle, before its page `at`.
    Join { pages: Vec<usize>, spread: usize, at: usize },
    /// Applies a parent to `target`, or to `pages` when it is one of them.
    ApplyParent { parent: Option<SpreadId>, pages: Vec<usize>, target: usize },
}

/// Whether the active drag is a single-page spread that Alt-drop can duplicate at any insertion slot.
pub(super) fn single_spread_copyable(ctx: &egui::Context, doc: &Document) -> bool {
    drag::active::<PageDrag>(ctx).is_some_and(|dragged| match &*dragged {
        PageDrag::Pages(pages) => match pages.as_slice() {
            [page] => own_spread(doc, *page).is_some(),
            _ => false,
        },
        PageDrag::Parent { .. } => false,
    })
}

/// The spread of page `abs`, when that is its only page.
fn own_spread(doc: &Document, abs: usize) -> Option<usize> {
    let (si, _) = doc.page_loc(abs)?;
    doc.spreads.get(si).filter(|sp| sp.pages.len() == 1).map(|_| si)
}

/// The place a pointer over a spread picks.
struct Slot {
    /// The gap between its thumbnails, counted from the left, where the mark shows.
    gap: usize,
    /// The same place in the spread's page list.
    place: usize,
    /// On the spread, whose pages the dropped ones join.
    onto: bool,
}

/// Drop target covering one spread row: resolves a pointer position to a [`Slot`] and marks it with a line, close to the
/// thumbnails for pages that go into the spread, further off for those that go before or after one that doesn't shuffle.
///
/// On a spread that doesn't shuffle, the thumbnails and [`ONTO`] around them are the spread's own; everywhere else in
/// the row is the gap before it or after it.
pub(super) struct SpreadDropTarget<'a> {
    pub(super) doc: &'a Document,
    pub(super) si: usize,
    pub(super) first: usize,
    /// Visual left-to-right pages `(abs, rect)` on this spread.
    pub(super) slots: Vec<(usize, Rect)>,
    /// The thumbnails run from right to left.
    pub(super) rtl_spread: bool,
    /// Each spread has a row of its own; else they lie side by side, in document order from the left.
    pub(super) stacked: bool,
    pub(super) row: Rect,
    /// The x of the gaps before and after the spread, from the left.
    pub(super) gaps: (f32, f32),
    pub(super) clip: Rect,
    pub(super) copyable: bool,
}

impl SpreadDropTarget<'_> {
    fn thumbs(&self) -> Rect {
        self.slots.iter().fold(Rect::NOTHING, |all, (_, r)| all.union(*r))
    }

    /// Between the gaps from the left and the places in the page list, either way.
    fn mirrored(&self, n: usize) -> usize {
        if self.rtl_spread { self.slots.len().saturating_sub(n) } else { n }
    }

    fn slot_at(&self, at: Pos2) -> Slot {
        let end = self.slots.len();
        let gap = self.slots.iter().position(|(_, r)| at.x < r.center().x).unwrap_or(end);
        let between = |gap: usize, onto: bool| Slot { gap, place: self.mirrored(gap), onto };
        if self.doc.spreads.get(self.si).is_none_or(|sp| sp.allow_shuffle) {
            return between(gap, false);
        }
        let thumbs = self.thumbs();
        if thumbs.expand(ONTO).contains(at) {
            return between(gap, true);
        }
        let before = Slot { gap: self.mirrored(0), place: 0, onto: false };
        let after = Slot { gap: self.mirrored(end), place: end, onto: false };
        if !self.stacked {
            // The spreads next to it are at its left and its right, whichever way its own pages run.
            if at.x < thumbs.center().x { Slot { gap: 0, ..before } } else { Slot { gap: end, ..after } }
        } else if at.y < thumbs.min.y {
            before
        } else if at.y > thumbs.max.y {
            after
        } else {
            between(if at.x < thumbs.center().x { 0 } else { end }, false)
        }
    }

    /// The mark of `slot`. None where it is scrolled out of view.
    fn mark_at(&self, slot: &Slot) -> Option<DropMark> {
        let k = slot.gap;
        // Between a spread that doesn't shuffle and its neighbour, unless its thumbnail there is out of view too.
        let apart = !slot.onto && self.doc.spreads.get(self.si).is_some_and(|sp| !sp.allow_shuffle);
        let in_view = |edge: f32, gap: f32| {
            let view = self.clip.x_range().shrink(1.0);
            (apart && view.contains(edge)).then(|| view.clamp(gap))
        };
        let (x, y_top, y_bot) = if k == 0 {
            let (_, r) = self.slots.first()?;
            (in_view(r.min.x, self.gaps.0).unwrap_or((r.min.x - BESIDE).max(self.row.min.x + 1.0)), r.min.y, r.max.y)
        } else if let Some((_, r)) = (k >= self.slots.len()).then(|| self.slots.last()).flatten() {
            (in_view(r.max.x, self.gaps.1).unwrap_or((r.max.x + BESIDE).min(self.row.max.x - 1.0)), r.min.y, r.max.y)
        } else if let (Some((_, left)), Some((_, right))) = (k.checked_sub(1).and_then(|i| self.slots.get(i)), self.slots.get(k)) {
            ((left.max.x + right.min.x) * 0.5, left.min.y.min(right.min.y), left.max.y.max(right.max.y))
        } else {
            return None;
        };
        let y0 = (y_top - 2.0).max(self.clip.min.y);
        let y1 = (y_bot + 2.0).min(self.clip.max.y);
        (x >= self.clip.min.x && x <= self.clip.max.x && y1 > y0).then(|| DropMark::line(pos2(x, y0), pos2(x, y1)))
    }
}

impl DropTarget<PageDrag> for SpreadDropTarget<'_> {
    type Drop = (PageDrop, DropMark);

    fn accept(&self, payload: &PageDrag, at: Pos2, op: DropOperation) -> Option<Self::Drop> {
        let PageDrag::Pages(pages) = payload else {
            return None;
        };
        let copy = op == DropOperation::Copy;
        if pages.is_empty() || self.slots.is_empty() || (copy && !self.copyable) {
            return None;
        }
        let slot = self.slot_at(at);
        let Slot { gap, place, onto } = slot;
        if onto && !copy {
            if !self.doc.joins_spread(pages, self.si, place).unwrap_or(false) {
                return None;
            }
            return Some((PageDrop::Join { pages: pages.clone(), spread: self.si, at: place }, self.mark_at(&slot)?));
        }
        // A copy is a spread of its own, which goes before or after a spread that doesn't shuffle, never into it.
        if onto && gap > 0 && gap < self.slots.len() {
            return None;
        }
        let slot = Slot { onto: false, ..slot };
        let insert_at = self.first.saturating_add(place);
        if !copy && !self.doc.moves_pages(pages, insert_at).unwrap_or(false) {
            return None;
        }
        Some((PageDrop::Reorder { pages: pages.clone(), insert_at, copy }, self.mark_at(&slot)?))
    }

    fn mark(&self, (_, mark): &Self::Drop) -> DropMark {
        *mark
    }
}

/// Drop target for the empty space below the last spread, placing dragged page(s) at the end of the document.
pub(super) struct TrailingDropTarget<'a> {
    pub(super) doc: &'a Document,
    pub(super) line: (f32, f32, f32),
    pub(super) copyable: bool,
}

impl DropTarget<PageDrag> for TrailingDropTarget<'_> {
    type Drop = PageDrop;

    fn accept(&self, payload: &PageDrag, _: Pos2, op: DropOperation) -> Option<Self::Drop> {
        let PageDrag::Pages(pages) = payload else {
            return None;
        };
        let copy = op == DropOperation::Copy;
        let insert_at = self.doc.page_count();
        let taken = if copy { self.copyable } else { self.doc.moves_pages(pages, insert_at).unwrap_or(false) };
        (taken && !pages.is_empty()).then(|| PageDrop::Reorder { pages: pages.clone(), insert_at, copy })
    }

    fn mark(&self, _: &Self::Drop) -> DropMark {
        DropMark::line(pos2(self.line.0, self.line.1), pos2(self.line.0, self.line.2))
    }
}

/// Applies a resolved drop, in one undo step: pages go to their place (Alt copies a page that is a spread of its own
/// there), parents apply.
pub(super) fn apply_drop(app: &mut DesignApp, doc: &Document, drop: Option<PageDrop>) {
    match drop {
        Some(PageDrop::Reorder { pages, insert_at, copy: true }) => {
            let [page] = pages.as_slice() else { return };
            let Some(si) = own_spread(doc, *page) else { return };
            let params = if insert_at == doc.page_count() { json!({"spread": si, "atEnd": true}) } else { json!({"spread": si, "to": insert_at}) };
            let _ = app.run("layout.pages.duplicateSpread", params);
        }
        Some(PageDrop::Reorder { pages, insert_at, copy: false }) => {
            let final_place = |from: usize| insert_at.saturating_sub(usize::from(from < insert_at));
            let params = match pages.as_slice() {
                // A page that leaves its spread for the gap next to it keeps its place, which `to` can't ask for.
                [from] if final_place(*from) != *from => json!({"from": from, "to": final_place(*from)}),
                _ => json!({"pages": pages, "before": insert_at}),
            };
            if app.run("layout.pages.move", params).is_ok() {
                settle_moved(app, doc, &pages);
            }
        }
        Some(PageDrop::Join { pages, spread, at }) => {
            let numbers: Vec<usize> = pages.iter().map(|page| page.saturating_add(1)).collect();
            if app.run("layout.pages.toSpread", json!({"pages": numbers, "spread": spread, "at": at})).is_ok() {
                settle_moved(app, doc, &pages);
            }
        }
        Some(PageDrop::ApplyParent { parent, pages, target }) => {
            let target_pages = if pages.len() > 1 && pages.contains(&target) { pages } else { vec![target] };
            let _ = app.run("layout.pages.applyParent", json!({"pages": target_pages, "parent": parent.map(|id| id.0)}));
        }
        None => {}
    }
}
