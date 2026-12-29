//! Pages between spreads: moving, joining and splitting them, and the shuffle and hidden flags.
//!
//! A spread *shuffles* while [`Spread::allow_shuffle`] is on: [`Document::repaginate`] regroups its
//! pages. An *island* doesn't shuffle and holds several pages; a *standalone page* is alone in a
//! spread that doesn't shuffle.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::build::{GuideOwner, MAX_SPREAD_PAGES, lift_items, record_guides, restore_guides, settle_sections};
use crate::{DocError, Document, Guide, Item, ItemId, ItemList, Orientation, Page, PageId, PageOwners, PageSide, Result, Spread, SpreadId};
use designcraft_geom::Affine;

/// Refusal of a change that would leave every spread hidden.
pub(crate) const ONE_VISIBLE: &str = "at least one spread must stay visible";

/// Where [`Document::rearrange`] puts pages. Spread and page indices are those before the move.
#[derive(Clone, Copy)]
enum Slot {
    /// Before spread n (after the last one: the number of spreads).
    Between(usize),
    /// Before page n of a spread that shuffles, which makes room.
    Inside(usize, usize),
    /// Into a spread, before its page n.
    Join(usize, usize),
    /// Nowhere: they are deleted, with the vertical guides over them.
    Gone,
}

/// Objects and guides taken off spreads while their pages change, to go back with their pages.
#[derive(Default)]
struct Lifted {
    /// Placed relative to their page, with their place in the stacking order.
    items: HashMap<PageId, Vec<(usize, Arc<Item>)>>,
    guides: Vec<GuideOwner>,
    count: usize,
}

impl Lifted {
    /// Call in document order: objects that meet on a spread stack in the order they were taken.
    fn take(&mut self, sp: &mut Spread, owners: &PageOwners) {
        record_guides(sp, &mut self.guides);
        let mut items = Vec::new();
        lift_items(sp, owners, &mut items);
        for (page, it) in items {
            self.items.entry(page).or_default().push((self.count, it));
            self.count += 1;
        }
    }

    /// Lay out `spreads`, which hold every page taken, and put the objects and guides back.
    /// Returns the page each spread guide lay over when it was taken.
    fn put(mut self, spreads: &mut [&mut Spread], pair: (PageSide, PageSide)) -> Vec<GuideOwner> {
        for sp in spreads.iter_mut() {
            // The sides decide which way a pair is laid out. `repaginate` gives them to the pages
            // that shuffle.
            if !sp.allow_shuffle
                && let [a, b] = sp.pages.as_mut_slice()
            {
                set_side(a, pair.0);
                set_side(b, pair.1);
            }
            sp.relayout();
            let mut placed = Vec::new();
            for p in &sp.pages {
                for (n, mut it) in self.items.remove(&p.id).unwrap_or_default() {
                    let m = Arc::make_mut(&mut it);
                    m.xf = Affine::translate((p.x, 0.0)) * m.xf;
                    placed.push((n, it));
                }
            }
            placed.sort_by_key(|(n, _)| *n);
            sp.items.extend(placed.into_iter().map(|(_, it)| it));
        }
        if !self.guides.is_empty() {
            restore_guides(spreads, &self.guides);
        }
        self.guides
    }
}

/// Put a page on `side`. A page that crosses the spine keeps its inside and outside margins, so its
/// dragged column guides mirror with them.
pub(crate) fn set_side(p: &mut Page, side: PageSide) {
    if (p.side == PageSide::Left) != (side == PageSide::Left) && p.columns.positions.is_some() {
        p.columns = p.columns.mirrored(p.margin_rect().width());
    }
    p.side = side;
}

/// Whether the binding decides where the pages of `sp` are: a facing page or pair. A longer spread
/// is laid out left to right in either binding, and pages without a side stay as they are.
fn turns_with_binding(sp: &Spread) -> bool {
    sp.pages.len() <= 2 && sp.pages.iter().all(|p| p.side != PageSide::Single)
}

/// Store each vertical spread guide of `sp` on the page it lies over.
fn settle_column_guides(sp: &mut Spread) {
    let mut moves: Vec<(usize, Guide)> = Vec::new();
    for i in 0..sp.pages.len() {
        let Some(p) = sp.pages.get(i) else { continue };
        let over = |g: &Guide| if g.spread && g.orientation == Orientation::Vertical { sp.page_under_guide(i, g.position) } else { i };
        let (own, others): (Vec<Guide>, Vec<Guide>) = p.guides.iter().cloned().partition(|g| over(g) == i);
        moves.extend(others.into_iter().map(|g| (over(&g), g)));
        if let Some(p) = sp.pages.get_mut(i) {
            p.guides = own;
        }
    }
    for (i, g) in moves {
        if let Some(p) = sp.pages.get_mut(i) {
            p.guides.push(g);
        }
    }
}

/// Take the horizontal spread guides off `sp`: they cross every page of it, whichever stores them.
fn take_row_guides(sp: &mut Spread) -> Vec<Guide> {
    let mut rows = Vec::new();
    for p in &mut sp.pages {
        let (taken, own): (Vec<Guide>, Vec<Guide>) =
            std::mem::take(&mut p.guides).into_iter().partition(|g| g.spread && g.orientation == Orientation::Horizontal);
        p.guides = own;
        rows.extend(taken);
    }
    rows
}

/// A [`Document::rearrange`] under way: it is given the spreads in order and builds the new list.
struct Relocation<'a> {
    moving: &'a [usize],
    slot: Slot,
    owners: &'a PageOwners,
    /// Whether a page from a spread that shuffles still does in a spread of its own.
    singles_shuffle: bool,
    /// The spreads that stay in place, those that go between them, and the pages that join one.
    out: Vec<Arc<Spread>>,
    units: Vec<Arc<Spread>>,
    joining: Vec<Page>,
    /// The spread being taken apart is the one the pages join.
    at_home: bool,
    /// Where in `out` they go; none: at the end.
    dest: Option<usize>,
    /// The page of the spread they join that they go before, counting only the pages that stay.
    join_at: usize,
    /// The transition and view rotation of the spread they join.
    head: Head,
    /// What lands between the pages of a hidden spread is hidden with them.
    veiled: bool,
    changed: HashSet<SpreadId>,
    lifted: Lifted,
}

/// A spread's transition and view rotation, which its first page stores.
type Head = (Option<crate::PageTransition>, u8);

fn head_of(sp: &Spread) -> Head {
    sp.pages.first().map_or((None, 0), |p| (p.transition, p.view_rotation))
}

impl<'a> Relocation<'a> {
    fn new(moving: &'a [usize], slot: Slot, owners: &'a PageOwners, singles_shuffle: bool) -> Self {
        Relocation {
            moving,
            slot,
            owners,
            singles_shuffle,
            out: Vec::new(),
            units: Vec::new(),
            joining: Vec::new(),
            at_home: false,
            dest: None,
            join_at: 0,
            head: (None, 0),
            veiled: false,
            changed: HashSet::new(),
            lifted: Lifted::default(),
        }
    }

    /// The next spread of the document, `si`, whose first page is `first`.
    fn spread(&mut self, si: usize, first: usize, sp: Arc<Spread>, new_id: &mut dyn FnMut() -> SpreadId) {
        let goes: Vec<bool> = (0..sp.pages.len()).map(|k| self.moving.binary_search(&first.saturating_add(k)).is_ok()).collect();
        match self.slot {
            Slot::Between(k) if k == si => self.dest = Some(self.out.len()),
            Slot::Inside(k, at) if k == si => return self.open(sp, &goes, at, new_id),
            Slot::Join(k, at) if k == si => return self.join(sp, &goes, at),
            _ => {}
        }
        let joins = matches!(self.slot, Slot::Join(..));
        if !goes.contains(&true) {
            self.out.push(sp);
        } else if !joins && !goes.contains(&false) {
            if !matches!(self.slot, Slot::Gone) {
                self.units.push(sp);
            }
        } else {
            let mut sp = Arc::unwrap_or_clone(sp);
            let stay = self.take_pages(&mut sp, &goes, new_id);
            if !stay.is_empty() {
                sp.pages = stay;
                self.out.push(Arc::new(sp));
            }
        }
    }

    /// Make room before page `at` of a spread that shuffles.
    fn open(&mut self, sp: Arc<Spread>, goes: &[bool], at: usize, new_id: &mut dyn FnMut() -> SpreadId) {
        let mut sp = Arc::unwrap_or_clone(sp);
        self.veiled = sp.hidden;
        let mut stay = self.take_pages(&mut sp, goes, new_id);
        let tail = stay.split_off(goes.iter().take(at).filter(|go| !**go).count());
        let rest = Spread { id: new_id(), pages: tail, items: ItemList::new(), parent: None, allow_shuffle: sp.allow_shuffle, hidden: sp.hidden };
        self.changed.insert(rest.id);
        sp.pages = stay;
        self.push_unless_empty(sp);
        self.dest = Some(self.out.len());
        self.push_unless_empty(rest);
    }

    fn push_unless_empty(&mut self, sp: Spread) {
        if !sp.pages.is_empty() {
            self.out.push(Arc::new(sp));
        }
    }

    /// The spread the pages join, before its page `at`.
    fn join(&mut self, sp: Arc<Spread>, goes: &[bool], at: usize) {
        let mut sp = Arc::unwrap_or_clone(sp);
        self.head = head_of(&sp);
        // No page of a spread that pages join gets a spread of its own.
        self.at_home = true;
        sp.pages = self.take_pages(&mut sp, goes, &mut || SpreadId(0));
        self.at_home = false;
        sp.allow_shuffle = false;
        self.join_at = goes.iter().take(at).filter(|go| !**go).count();
        self.dest = Some(self.out.len());
        self.out.push(Arc::new(sp));
    }

    /// Take the pages marked in `goes` out of `sp`, with its objects and guides, and return those
    /// that stay. `sp` is left without pages.
    fn take_pages(&mut self, sp: &mut Spread, goes: &[bool], new_id: &mut dyn FnMut() -> SpreadId) -> Vec<Page> {
        let (joins, gone) = (matches!(self.slot, Slot::Join(..)), matches!(self.slot, Slot::Gone));
        let island = !sp.allow_shuffle;
        let head = head_of(sp);
        // Horizontal spread guides stay with an island, and each page that leaves it gets its own; pages that join another
        // spread bring them along once.
        let mut rows = if island { take_row_guides(sp) } else { Vec::new() };
        if gone {
            settle_column_guides(sp);
        }
        self.changed.insert(sp.id);
        self.lifted.take(sp, self.owners);
        let joining = self.joining.len();
        let mut stay = Vec::new();
        for (mut p, go) in std::mem::take(&mut sp.pages).into_iter().zip(goes) {
            if !go {
                stay.push(p);
                continue;
            }
            if gone {
                continue;
            }
            if joins {
                self.joining.push(p);
                continue;
            }
            if island {
                (p.transition, p.view_rotation) = head;
                p.guides.extend(rows.iter().cloned());
            }
            let id = new_id();
            self.changed.insert(id);
            let allow_shuffle = !island && self.singles_shuffle;
            self.units.push(Arc::new(Spread { id, pages: vec![p], items: ItemList::new(), parent: None, allow_shuffle, hidden: false }));
        }
        if let Some(p) = stay.first_mut() {
            if island {
                (p.transition, p.view_rotation) = head;
            }
            if let Some(joins) = self.joining.get_mut(joining).filter(|_| !self.at_home) {
                joins.guides.extend(rows.iter().cloned());
            }
            p.guides.append(&mut rows);
        } else if let Some(p) = self.joining.get_mut(joining) {
            // Every page of it joins another spread: its guides go along.
            p.guides.append(&mut rows);
        }
        stay
    }

    /// The spreads of the document after the move, laid out, with every object and guide.
    fn assemble(self, pair: (PageSide, PageSide)) -> Vec<Arc<Spread>> {
        let Relocation { mut out, mut units, joining, dest, join_at, head, veiled, changed, lifted, .. } = self;
        let dest = dest.unwrap_or(out.len()).min(out.len());
        if !joining.is_empty() {
            if let Some(sp) = out.get_mut(dest).map(Arc::make_mut) {
                let at = join_at.min(sp.pages.len());
                sp.pages.splice(at..at, joining);
                if let Some(p) = sp.pages.first_mut() {
                    (p.transition, p.view_rotation) = head;
                }
            }
        } else {
            if veiled {
                units.iter_mut().for_each(|sp| Arc::make_mut(sp).hidden = true);
            }
            out.splice(dest..dest, units);
        }
        let mut open: Vec<&mut Spread> = out.iter_mut().filter(|sp| changed.contains(&sp.id)).map(Arc::make_mut).collect();
        lifted.put(&mut open, pair);
        out
    }
}

fn full(have: usize, more: usize) -> DocError {
    DocError::Invalid(format!(
        "a spread holds at most {MAX_SPREAD_PAGES} pages: this one has {have}, {more} more would make {}",
        have.saturating_add(more)
    ))
}

impl Document {
    fn page_ids(&self) -> Vec<PageId> {
        self.spreads.iter().flat_map(|sp| sp.pages.iter().map(|p| p.id)).collect()
    }

    /// The sides of a pair of pages, in the order the spread lists them.
    fn pair_sides(&self) -> (PageSide, PageSide) {
        match (self.settings.facing_pages, self.settings.right_to_left_binding) {
            (false, _) => (PageSide::Single, PageSide::Single),
            (true, false) => (PageSide::Left, PageSide::Right),
            (true, true) => (PageSide::Right, PageSide::Left),
        }
    }

    /// Bind the document on the other side. The spreads that don't shuffle turn with it, objects and
    /// guides staying with their pages; the others turn when they regroup.
    pub fn set_binding(&mut self, right_to_left: bool, owners: &PageOwners) {
        let was_right_to_left = std::mem::replace(&mut self.settings.right_to_left_binding, right_to_left);
        self.order_parent_pages();
        if was_right_to_left == right_to_left {
            return;
        }
        let pair = if right_to_left { (PageSide::Right, PageSide::Left) } else { (PageSide::Left, PageSide::Right) };
        for sp in self.spreads.iter_mut().filter(|sp| !sp.allow_shuffle && turns_with_binding(sp)) {
            let sp = Arc::make_mut(sp);
            if let [page] = sp.pages.as_mut_slice() {
                set_side(page, page.side.across());
            } else {
                let mut lifted = Lifted::default();
                lifted.take(sp, owners);
                lifted.put(&mut [sp], pair);
            }
        }
    }

    /// The sides page numbers give to the `count` pages from `first` on.
    fn sides_by_number(&self, first: usize, count: usize) -> Vec<PageSide> {
        let (facing, rtl) = (self.settings.facing_pages, self.settings.right_to_left_binding);
        let numbers = self.page_numbers(first.saturating_add(count));
        let side = |n: u32| match facing {
            false => PageSide::Single,
            true if (n % 2 == 1) != rtl => PageSide::Right,
            true => PageSide::Left,
        };
        numbers.into_iter().skip(first).map(side).collect()
    }

    /// Put new pages into spread `si` before its page `pi` and regroup. The new pages can lie under
    /// objects and guides of the spread until then, which stay with the pages they had.
    pub(crate) fn put_pages(&mut self, owners: &PageOwners, si: usize, pi: usize, mut pages: Vec<Page>) {
        let sides = self.sides_by_number(self.first_page_of_spread(si).saturating_add(pi), pages.len());
        let pair = self.pair_sides();
        let Some(sp) = self.spreads.get_mut(si).map(Arc::make_mut) else { return };
        let mut lifted = Lifted::default();
        lifted.take(sp, owners);
        if !sp.allow_shuffle {
            for (p, side) in pages.iter_mut().zip(sides) {
                set_side(p, side);
            }
            // A spread's transition and view rotation are its first page's.
            if pi == 0
                && let (Some(new), Some(old)) = (pages.first_mut(), sp.pages.first())
            {
                (new.transition, new.view_rotation) = (old.transition, old.view_rotation);
            }
        }
        let pi = pi.min(sp.pages.len());
        sp.pages.splice(pi..pi, pages);
        let id = sp.id;
        let guides = lifted.put(&mut [sp], pair);
        self.repaginate_spreads(owners, Some(id), guides);
    }

    /// Put new pages before spread `si`, in spreads of their own, and regroup: standalone pages when
    /// the document's pages don't shuffle.
    pub(crate) fn put_spreads(&mut self, owners: &PageOwners, si: usize, mut pages: Vec<Page>) {
        let si = si.min(self.spreads.len());
        let shuffle = self.settings.shuffle_pages;
        let groups = if shuffle {
            vec![pages]
        } else {
            let sides = self.sides_by_number(self.first_page_of_spread(si), pages.len());
            for (p, side) in pages.iter_mut().zip(sides) {
                set_side(p, side);
            }
            pages.into_iter().map(|p| vec![p]).collect()
        };
        let mut new = Vec::with_capacity(groups.len());
        for pages in groups {
            let mut sp = Spread { id: SpreadId(self.alloc()), pages, items: ItemList::new(), parent: None, allow_shuffle: shuffle, hidden: false };
            sp.relayout();
            new.push(Arc::new(sp));
        }
        self.spreads.splice(si..si, new);
        self.repaginate_owned(owners);
    }

    /// Insert `count` pages into the spread of page `abs`, right after that page or `before` it.
    /// Meant for a spread that doesn't shuffle: one that shuffles regroups.
    pub fn insert_pages_in_spread(&mut self, abs: usize, before: bool, count: usize, parent: Option<SpreadId>) -> Result<Vec<PageId>> {
        let (si, pi) = self.page_loc(abs).ok_or(DocError::NoPage(abs))?;
        let have = self.spreads.get(si).map_or(0, |sp| sp.pages.len());
        if have.saturating_add(count) > MAX_SPREAD_PAGES {
            return Err(full(have, count));
        }
        let step = usize::from(!before);
        let pages = self.make_inserted_pages(abs.saturating_add(step), count, parent);
        let ids = pages.iter().map(|p| p.id).collect();
        self.put_pages(&self.page_owners(), si, pi.saturating_add(step), pages);
        Ok(ids)
    }

    /// Move absolute page `from` so it ends up at index `to` ([`Self::move_pages`]).
    pub fn move_page(&mut self, from: usize, to: usize) -> Result<()> {
        let n = self.page_count();
        if from >= n || to >= n {
            return Err(DocError::NoPage(from.max(to)));
        }
        if from == to {
            return Ok(());
        }
        self.move_pages(&[from], to.saturating_add(usize::from(from < to)))
    }

    /// Move distinct absolute `pages` (preserving their order relative to one another) to the gap
    /// before `insert_at` (`0..=page_count()`; items and guides travel with their pages).
    ///
    /// A spread moved with all its pages stays as it is. A page that leaves others behind in a
    /// spread that doesn't shuffle becomes a standalone page. A gap inside such a spread is
    /// refused: [`Self::pages_to_spread`] adds pages to it.
    pub fn move_pages(&mut self, pages: &[usize], insert_at: usize) -> Result<()> {
        self.move_pages_owned(&self.page_owners(), pages, insert_at)
    }

    /// [`Self::move_pages`] as a step of a command, with the objects' pages before it.
    pub fn move_pages_owned(&mut self, owners: &PageOwners, pages: &[usize], insert_at: usize) -> Result<()> {
        let moving = self.distinct_positions(pages)?;
        if let Some(slot) = self.place_at_gap(&moving, insert_at)? {
            self.relocate(owners, &moving, slot);
        }
        Ok(())
    }

    /// Whether [`Self::move_pages`] of `pages` to `insert_at` would change anything; refused as it
    /// is.
    pub fn moves_pages(&self, pages: &[usize], insert_at: usize) -> Result<bool> {
        let moving = self.distinct_positions(pages)?;
        Ok(self.place_at_gap(&moving, insert_at)?.is_some())
    }

    /// Where the pages `moving` go for the gap before page `insert_at`; none when they are there
    /// already.
    fn place_at_gap(&self, moving: &[usize], insert_at: usize) -> Result<Option<Slot>> {
        if insert_at > self.page_count() {
            return Err(DocError::NoPage(insert_at));
        }
        if self.stays_put(moving, insert_at) {
            return Ok(None);
        }
        let slot = match self.page_loc(insert_at) {
            None => Slot::Between(self.spreads.len()),
            Some((si, 0)) => Slot::Between(si),
            Some((si, pi)) if self.spreads.get(si).is_some_and(|sp| sp.allow_shuffle) => Slot::Inside(si, pi),
            Some(_) => return Err(DocError::Invalid("Can't insert inside a spread that does not shuffle: choose before or after it".into())),
        };
        if let Slot::Inside(si, _) = slot {
            self.keeps_one_visible(moving, si)?;
        }
        Ok(Some(slot))
    }

    /// Refuses pages that go into spread `to`, and are hidden with it, when they are all the
    /// visible ones.
    fn keeps_one_visible(&self, moving: &[usize], to: usize) -> Result<()> {
        let hides = self.spreads.get(to).is_some_and(|sp| sp.hidden);
        if hides && self.visible_pages(None).0.iter().all(|page| moving.binary_search(page).is_ok()) {
            return Err(DocError::Invalid(ONE_VISIBLE.into()));
        }
        Ok(())
    }

    fn stays_put(&self, moving: &[usize], insert_at: usize) -> bool {
        let (Some(&first), Some(&last)) = (moving.first(), moving.last()) else {
            return true;
        };
        if last.saturating_sub(first).saturating_add(1) != moving.len() || !(first..=last.saturating_add(1)).contains(&insert_at) {
            return false;
        }
        // The order stays. Pages at the end of an island still leave it for the gap next to it.
        let leaves_island = match (self.page_loc(first), self.page_loc(last)) {
            (Some((a, _)), Some((b, _))) if a == b => {
                self.spreads.get(a).is_some_and(|sp| !sp.allow_shuffle && sp.pages.len() > moving.len())
                    && self.page_loc(insert_at).is_none_or(|(_, pi)| pi == 0)
            }
            _ => false,
        };
        !leaves_island
    }

    /// Move absolute page `abs` (with the objects on it) to the end of spread `to`, which stops
    /// shuffling (Layout › Pages: spreads of up to 10 pages).
    pub fn page_to_spread(&mut self, abs: usize, to: usize) -> Result<()> {
        let (si, _) = self.page_loc(abs).ok_or(DocError::NoPage(abs))?;
        if si == to {
            return Ok(());
        }
        self.pages_to_spread(&[abs], to, None)
    }

    /// Move distinct absolute `pages`, in document order, into spread `to` before its page `at`
    /// (none: at its end). The spread stops shuffling and keeps its hidden flag. Pages of the
    /// spread itself can be among them.
    pub fn pages_to_spread(&mut self, pages: &[usize], to: usize, at: Option<usize>) -> Result<()> {
        let moving = self.distinct_positions(pages)?;
        if let Some(at) = self.place_in_spread(&moving, to, at)? {
            self.relocate(&self.page_owners(), &moving, Slot::Join(to, at));
        }
        Ok(())
    }

    /// Whether [`Self::pages_to_spread`] of `pages` before page `at` of spread `to` would change
    /// anything; refused as it is.
    pub fn joins_spread(&self, pages: &[usize], to: usize, at: usize) -> Result<bool> {
        let moving = self.distinct_positions(pages)?;
        Ok(self.place_in_spread(&moving, to, Some(at))?.is_some())
    }

    /// The page of spread `to` that the pages `moving` go before; none when they are there already.
    fn place_in_spread(&self, moving: &[usize], to: usize, at: Option<usize>) -> Result<Option<usize>> {
        let Some(sp) = self.spreads.get(to) else { return Err(DocError::Invalid(format!("no spread {to}"))) };
        let have = sp.pages.len();
        let at = at.unwrap_or(have);
        if at > have {
            return Err(DocError::Invalid(format!("no place {at} in a spread of {have} pages")));
        }
        let first = self.first_page_of_spread(to);
        let own = moving.iter().filter(|&&p| p >= first && p < first.saturating_add(have)).count();
        let more = moving.len().saturating_sub(own);
        if have.saturating_add(more) > MAX_SPREAD_PAGES && more > 0 {
            return Err(full(have, more));
        }
        let gap = first.saturating_add(at);
        let in_place = match (moving.first(), moving.last()) {
            (Some(&a), Some(&b)) => more == 0 && b.saturating_sub(a).saturating_add(1) == moving.len() && (a..=b.saturating_add(1)).contains(&gap),
            _ => true,
        };
        if in_place {
            return Ok(None);
        }
        self.keeps_one_visible(moving, to)?;
        Ok(Some(at))
    }

    /// Where the pages `ids` are, in the order given; a page that isn't in the document is left out.
    pub fn page_positions(&self, ids: &[PageId]) -> Vec<usize> {
        let at: HashMap<PageId, usize> = self.page_ids().into_iter().enumerate().map(|(i, id)| (id, i)).collect();
        ids.iter().filter_map(|id| at.get(id).copied()).collect()
    }

    /// Copies of this document's pages, each given as the page copied and the copy's id, grouped as
    /// the pages share spreads here, for [`Self::group_copies`].
    pub fn copy_groups(&self, copies: &[(usize, PageId)]) -> Vec<Vec<(PageId, PageSide)>> {
        let sources: Vec<(usize, PageSide)> =
            self.spreads.iter().enumerate().flat_map(|(si, sp)| sp.pages.iter().map(move |p| (si, p.side))).collect();
        let mut groups: Vec<Vec<(PageId, PageSide)>> = Vec::new();
        let mut last = None;
        for (abs, id) in copies {
            let Some(&(si, side)) = sources.get(*abs) else { continue };
            if last != Some(si) {
                groups.push(Vec::new());
                last = Some(si);
            }
            if let Some(group) = groups.last_mut() {
                group.push((*id, side));
            }
        }
        groups
    }

    /// Give copied pages that got spreads of their own, because the pages here don't shuffle, the
    /// spreads of the pages they copy: each group shares one, and each page takes the side it is
    /// listed with. Pages that shuffle or went into a spread with others stay where they are.
    /// `owners`: the objects' pages before the copies were inserted.
    pub fn group_copies(&mut self, owners: &PageOwners, groups: &[Vec<(PageId, PageSide)>]) {
        let copies: HashMap<PageId, (usize, PageSide)> =
            groups.iter().enumerate().flat_map(|(g, pages)| pages.iter().map(move |(id, side)| (*id, (g, *side)))).collect();
        let alone = |sp: &Spread| match sp.pages.as_slice() {
            [p] if !sp.allow_shuffle => copies.get(&p.id).copied(),
            _ => None,
        };
        if !self.spreads.iter().any(|sp| alone(sp).is_some()) {
            return;
        }
        let pair = self.pair_sides();
        let mut lifted = Lifted::default();
        let mut changed: HashSet<SpreadId> = HashSet::new();
        let mut out: Vec<Arc<Spread>> = Vec::with_capacity(self.spreads.len());
        // The group whose spread is the last of `out`.
        let mut open = None;
        for mut sp in std::mem::take(&mut self.spreads) {
            let Some((group, side)) = alone(&sp) else {
                open = None;
                out.push(sp);
                continue;
            };
            if self.settings.facing_pages
                && side != PageSide::Single
                && let Some(p) = Arc::make_mut(&mut sp).pages.first_mut()
            {
                set_side(p, side);
            }
            if open == Some(group)
                && let Some(home) = out.last_mut().filter(|home| home.pages.len() < MAX_SPREAD_PAGES).map(Arc::make_mut)
            {
                let mut sp = Arc::unwrap_or_clone(sp);
                if changed.insert(home.id) {
                    lifted.take(home, owners);
                }
                lifted.take(&mut sp, owners);
                home.pages.append(&mut sp.pages);
                continue;
            }
            open = Some(group);
            out.push(sp);
        }
        let mut open: Vec<&mut Spread> = out.iter_mut().filter(|sp| changed.contains(&sp.id)).map(Arc::make_mut).collect();
        lifted.put(&mut open, pair);
        self.spreads = out;
        self.repaginate_owned(owners);
    }

    /// Take page `abs` out of its island: it becomes a standalone page right after it, with its
    /// side, objects and guides and the spread's transition and view rotation. Returns its new
    /// index.
    pub fn split_page(&mut self, abs: usize) -> Result<usize> {
        let (si, pi) = self.page_loc(abs).ok_or(DocError::NoPage(abs))?;
        let Some((sp, page)) = self.spreads.get(si).and_then(|sp| Some((sp, sp.pages.get(pi)?))) else { return Err(DocError::NoPage(abs)) };
        let n = abs.saturating_add(1);
        if sp.pages.len() < 2 {
            return Err(DocError::Invalid(format!("page {n} is not in a spread with other pages")));
        }
        if sp.allow_shuffle {
            return Err(DocError::Invalid(format!("page {n} is in a spread that shuffles: turn off Allow Selected Spread to Shuffle first")));
        }
        // The same limit as `split_spread`: a single-sided page picks its parent page by its place.
        if page.side == PageSide::Single {
            return Err(DocError::Invalid(format!("page {n} is single-sided: only facing pages can be split")));
        }
        let id = page.id;
        self.relocate(&self.page_owners(), &[abs], Slot::Between(si.saturating_add(1)));
        Ok(self.page_ids().iter().position(|p| *p == id).unwrap_or(abs))
    }

    /// `pages` sorted, each once; refused when one is past the last page.
    fn distinct_positions(&self, pages: &[usize]) -> Result<Vec<usize>> {
        let n = self.page_count();
        if let Some(&p) = pages.iter().find(|p| **p >= n) {
            return Err(DocError::NoPage(p));
        }
        let mut v = pages.to_vec();
        v.sort_unstable();
        v.dedup();
        Ok(v)
    }

    /// Move the pages `moving` (sorted, distinct, on the document) to `slot` and regroup the pages
    /// that shuffle.
    fn relocate(&mut self, owners: &PageOwners, moving: &[usize], slot: Slot) {
        let before = self.page_ids();
        let stacking = self.stacking();
        self.rearrange(owners, moving, slot);
        self.sections_follow_pages(&before, moving);
        self.repaginate_owned(owners);
        self.restack(&stacking);
    }

    /// The place of every object on the spreads in the stacking order of the document.
    fn stacking(&self) -> HashMap<ItemId, usize> {
        self.spreads.iter().flat_map(|sp| sp.items.iter()).enumerate().map(|(n, it)| (it.id, n)).collect()
    }

    /// Take the pages `moving` out of their spreads and put them at `slot`. The caller moves the
    /// sections, repaginates and restacks.
    fn rearrange(&mut self, owners: &PageOwners, moving: &[usize], slot: Slot) {
        let pair = self.pair_sides();
        let mut work = Relocation::new(moving, slot, owners, self.settings.shuffle_pages);
        let mut first = 0_usize;
        for (si, sp) in std::mem::take(&mut self.spreads).into_iter().enumerate() {
            let next = first.saturating_add(sp.pages.len());
            work.spread(si, first, sp, &mut || SpreadId(self.alloc()));
            first = next;
        }
        self.spreads = work.assemble(pair);
    }

    /// Whether [`Self::delete_pages`] can delete `pages`; the reason when it can't.
    pub fn check_delete_pages(&self, pages: &[usize]) -> Result<()> {
        // The pages it will remove, not the indices it was given: asking for [0, 0, 1, 2] of four
        // pages removes three of them and leaves one, which is allowed.
        let gone: HashSet<usize> = pages.iter().copied().filter(|p| *p < self.page_count()).collect();
        if gone.len() >= self.page_count() {
            return Err(DocError::Invalid("a document needs at least one page".into()));
        }
        let visible = self.visible_pages(None).0;
        if !visible.is_empty() && visible.iter().all(|p| gone.contains(p)) {
            return Err(DocError::Invalid(ONE_VISIBLE.into()));
        }
        Ok(())
    }

    /// Delete absolute pages, with the items on them. A spread that doesn't shuffle keeps its other
    /// pages in their order, its rotation, transition and horizontal guides.
    pub fn delete_pages(&mut self, pages: &[usize]) -> Result<()> {
        self.delete_pages_owned(&self.page_owners(), pages)
    }

    /// [`Self::delete_pages`] as a step of a command, with the objects' pages before it.
    pub fn delete_pages_owned(&mut self, owners: &PageOwners, pages: &[usize]) -> Result<()> {
        self.check_delete_pages(pages)?;
        let n = self.page_count();
        let mut gone: Vec<usize> = pages.iter().copied().filter(|p| *p < n).collect();
        gone.sort_unstable();
        gone.dedup();
        let mut doomed: Vec<ItemId> = Vec::new();
        let mut first = 0_usize;
        for sp in &self.spreads {
            let goes = |it: &Item| owners.page_on(sp, it).is_some_and(|pi| gone.binary_search(&first.saturating_add(pi)).is_ok());
            doomed.extend(sp.items.iter().filter(|it| goes(it)).map(|it| it.id));
            first = first.saturating_add(sp.pages.len());
        }
        for id in doomed {
            let _ = self.remove_item(id);
        }
        let stacking = self.stacking();
        self.rearrange(owners, &gone, Slot::Gone);
        // Sections follow their pages: a section whose first page is deleted starts at the next
        // page left, unless another section already starts there (or no page is left).
        let mut sections = std::mem::take(&mut self.sections);
        for sec in &mut sections {
            sec.start = sec.start.saturating_sub(gone.partition_point(|g| *g < sec.start));
        }
        self.sections = settle_sections(sections, self.page_count());
        self.repaginate_owned(owners);
        self.restack(&stacking);
        Ok(())
    }

    /// Move the section starts after the pages `before` listed changed places, `moving` (indices
    /// in `before`) being the ones moved.
    ///
    /// Each section anchors within its own old span: its first page if that stayed behind,
    /// otherwise its first page that did, otherwise (all its pages moved) its first page. The
    /// anchors are distinct pages, so moving a whole numbered section keeps every section.
    fn sections_follow_pages(&mut self, before: &[PageId], moving: &[usize]) {
        let n = before.len();
        let now: HashMap<PageId, usize> = self.page_ids().into_iter().enumerate().map(|(i, id)| (id, i)).collect();
        let new_place = |i: usize| before.get(i).and_then(|id| now.get(id)).copied();
        let mut sections = std::mem::take(&mut self.sections);
        sections.sort_by_key(|s| s.start);
        let had_zero = sections.first().is_some_and(|s| s.start == 0);
        let starts: Vec<usize> = sections.iter().map(|s| s.start).collect();
        for (idx, sec) in sections.iter_mut().enumerate() {
            let start = sec.start;
            let end = starts.iter().skip(idx).copied().find(|&next| next > start).unwrap_or(n).min(n);
            let anchor = (start..end).find(|i| moving.binary_search(i).is_err()).unwrap_or(start);
            if let Some(place) = new_place(anchor) {
                sec.start = place;
            }
        }
        if had_zero
            && !sections.iter().any(|s| s.start == 0)
            && let Some(first) = sections.first_mut()
        {
            first.start = 0;
        }
        sections.sort_by_key(|s| s.start);
        self.sections = settle_sections(sections, n);
    }

    /// Stack the objects of each spread in the order `stacking` gives them.
    fn restack(&mut self, stacking: &HashMap<ItemId, usize>) {
        let place = |it: &Arc<Item>| stacking.get(&it.id).copied().unwrap_or(usize::MAX);
        for sp in &mut self.spreads {
            if sp.items.iter().is_sorted_by_key(place) {
                continue;
            }
            let sp = Arc::make_mut(sp);
            let mut items: Vec<Arc<Item>> = sp.items.iter().cloned().collect();
            items.sort_by_key(place);
            sp.items = items.into();
        }
    }

    /// Allow Document Pages to Shuffle: whether new spreads shuffle, and every spread with it. On
    /// regroups all pages; off moves nothing. Returns how many spreads hold other pages than before.
    pub fn set_document_shuffle(&mut self, allow: bool) -> usize {
        self.settings.shuffle_pages = allow;
        for sp in self.spreads.iter_mut().filter(|sp| sp.allow_shuffle != allow) {
            Arc::make_mut(sp).allow_shuffle = allow;
        }
        if !allow {
            return 0;
        }
        let pages = |sp: &Spread| sp.pages.iter().map(|p| p.id).collect::<Vec<_>>();
        let before: HashSet<Vec<PageId>> = self.spreads.iter().map(|sp| pages(sp)).collect();
        self.repaginate_if_needed();
        self.spreads.iter().filter(|sp| !before.contains(&pages(sp))).count()
    }

    /// Allow Selected Spread to Shuffle: on regroups the pages, off leaves them where they are.
    pub fn set_spreads_shuffle(&mut self, spreads: &[usize], allow: bool) -> Result<()> {
        if let Some(si) = spreads.iter().find(|si| **si >= self.spreads.len()) {
            return Err(DocError::Invalid(format!("no spread {si}")));
        }
        for si in spreads {
            if let Some(sp) = self.spreads.get_mut(*si).filter(|sp| sp.allow_shuffle != allow) {
                Arc::make_mut(sp).allow_shuffle = allow;
            }
        }
        if allow {
            self.repaginate_if_needed();
        }
        Ok(())
    }

    /// Hide or show spreads. A page left alone in its spread then pairs with the one before or after
    /// it when both shuffle and are hidden, or both visible. Returns the spreads that changed, by
    /// their index before. Refused, with nothing changed, when no spread would stay visible.
    pub fn set_spreads_hidden(&mut self, spreads: &[usize], hidden: bool) -> Result<Vec<usize>> {
        if let Some(si) = spreads.iter().find(|si| **si >= self.spreads.len()) {
            return Err(DocError::Invalid(format!("no spread {si}")));
        }
        let named: HashSet<usize> = spreads.iter().copied().collect();
        let changes = |(si, sp): (usize, &Arc<Spread>)| (named.contains(&si) && sp.hidden != hidden).then_some(si);
        let changed: Vec<usize> = self.spreads.iter().enumerate().filter_map(changes).collect();
        if hidden && !changed.is_empty() && self.spreads.iter().enumerate().all(|(si, sp)| sp.hidden || named.contains(&si)) {
            return Err(DocError::Invalid(ONE_VISIBLE.into()));
        }
        for si in &changed {
            if let Some(sp) = self.spreads.get_mut(*si) {
                Arc::make_mut(sp).hidden = hidden;
            }
        }
        // Hiding a page can bring it together with the hidden page it pairs with, as showing it can
        // with a visible one.
        let lone = |si: &usize| self.spreads.get(*si).is_some_and(|sp| sp.allow_shuffle && sp.pages.len() == 1);
        if self.settings.facing_pages && changed.iter().any(lone) {
            self.repaginate_if_needed();
        }
        Ok(changed)
    }

    /// Hide these pages and no others: a spread that holds more pages is split, and the pages that
    /// shuffle regroup. For copies of pages whose own spread is hidden, which can share a spread
    /// with others where they land. `owners`: the objects' pages before the copies were inserted.
    pub fn hide_pages(&mut self, owners: &PageOwners, pages: &[usize]) {
        let named: HashSet<usize> = pages.iter().copied().collect();
        if named.is_empty() {
            return;
        }
        let pair = self.pair_sides();
        let mut lifted = Lifted::default();
        let mut changed: HashSet<SpreadId> = HashSet::new();
        let mut out: Vec<Arc<Spread>> = Vec::with_capacity(self.spreads.len());
        let mut first = 0_usize;
        for mut sp in std::mem::take(&mut self.spreads) {
            let goes: Vec<bool> = (0..sp.pages.len()).map(|k| named.contains(&first.saturating_add(k))).collect();
            first = first.saturating_add(sp.pages.len());
            if sp.hidden || !goes.contains(&true) {
                out.push(sp);
                continue;
            }
            if !goes.contains(&false) {
                Arc::make_mut(&mut sp).hidden = true;
                out.push(sp);
                continue;
            }
            let mut sp = Arc::unwrap_or_clone(sp);
            lifted.take(&mut sp, owners);
            let mut runs: Vec<Spread> = Vec::new();
            for (p, hidden) in std::mem::take(&mut sp.pages).into_iter().zip(goes) {
                if let Some(run) = runs.last_mut().filter(|run| run.hidden == hidden) {
                    run.pages.push(p);
                    continue;
                }
                let id = SpreadId(self.alloc());
                changed.insert(id);
                runs.push(Spread { id, pages: vec![p], items: ItemList::new(), parent: None, allow_shuffle: sp.allow_shuffle, hidden });
            }
            out.extend(runs.into_iter().map(Arc::new));
        }
        let mut open: Vec<&mut Spread> = out.iter_mut().filter(|sp| changed.contains(&sp.id)).map(Arc::make_mut).collect();
        lifted.put(&mut open, pair);
        self.spreads = out;
        self.repaginate_owned(owners);
    }
}

#[cfg(test)]
mod carry_tests;
#[cfg(test)]
mod tests;
