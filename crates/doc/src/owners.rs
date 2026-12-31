//! The page each object belongs to while a command changes the pages.
//!
//! An object keeps its distance from its page, so on a layout that a command is still changing it
//! can lie over a page that isn't its own: one left of page 2 lies over the page inserted before
//! page 2. A command that lays pages out more than once therefore records the owners first and
//! hands them to each step.

use std::collections::HashMap;

use crate::{Document, Item, ItemId, PageId, Spread, SpreadRef};

/// The page of each top-level object on the document's spreads, by [`Spread::page_at_x`] on the
/// layout they were recorded from ([`Document::page_owners`]).
#[derive(Clone, Debug, Default)]
pub struct PageOwners(HashMap<ItemId, PageId>);

impl PageOwners {
    /// Record the page of an object made since. One that isn't recorded is on the page it lies
    /// over at the time.
    pub fn record(&mut self, item: ItemId, page: PageId) {
        self.0.insert(item, page);
    }

    /// The page of `it`, an object of `sp`, as an index in `sp`.
    pub fn page_on(&self, sp: &Spread, it: &Item) -> Option<usize> {
        let recorded = self.0.get(&it.id).and_then(|id| sp.pages.iter().position(|p| p.id == *id));
        recorded.or_else(|| sp.page_at_x(it.bounds().center().x))
    }

    /// The absolute page of a top-level object; of one inside another, [`Document::page_of_item`].
    pub fn page_of_item(&self, d: &Document, id: ItemId) -> Option<usize> {
        let top = d.find(id).and_then(|loc| {
            let SpreadRef::Doc(si) = loc.spread else { return None };
            let sp = d.spreads.get(si)?;
            let it = sp.items.iter().find(|it| it.id == id)?;
            Some(d.first_page_of_spread(si).saturating_add(self.page_on(sp, it)?))
        });
        top.or_else(|| d.page_of_item(id))
    }
}

impl Document {
    /// The page each object is on now, for a command that is about to change the pages.
    pub fn page_owners(&self) -> PageOwners {
        let on = |sp: &Spread, it: &Item| Some((it.id, sp.pages.get(sp.page_at_x(it.bounds().center().x)?)?.id));
        PageOwners(self.spreads.iter().flat_map(|sp| sp.items.iter().filter_map(move |it| on(sp, it))).collect())
    }
}
