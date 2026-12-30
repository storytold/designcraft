use std::collections::BTreeSet;

use designcraft_geom::Rect;
use proptest::prelude::*;

use super::*;
use crate::build::NewDocument;
use crate::{Section, SpreadRef};

/// One spread of the model: page ids and flags.
#[derive(Clone, Debug, PartialEq)]
struct Sp {
    pages: Vec<PageId>,
    shuffle: bool,
    hidden: bool,
}

/// A document reduced to what page moves are about, worked out from page ids alone.
#[derive(Clone, Debug, PartialEq)]
struct Model {
    spreads: Vec<Sp>,
    /// First page and start number of each section, in page order.
    sections: Vec<(usize, Option<u32>)>,
    shuffle_pages: bool,
    facing: bool,
    rtl: bool,
}

impl Model {
    fn of(d: &Document) -> Model {
        let sp = |sp: &Arc<Spread>| Sp { pages: sp.pages.iter().map(|p| p.id).collect(), shuffle: sp.allow_shuffle, hidden: sp.hidden };
        Model {
            spreads: d.spreads.iter().map(sp).collect(),
            sections: d.sections.iter().map(|s| (s.start, s.start_number)).collect(),
            shuffle_pages: d.settings.shuffle_pages,
            facing: d.settings.facing_pages,
            rtl: d.settings.right_to_left_binding,
        }
    }

    fn ids(&self) -> Vec<PageId> {
        self.spreads.iter().flat_map(|sp| sp.pages.clone()).collect()
    }

    /// The spread of page `abs` and its place in it; past the last page, the end of the list.
    fn loc(&self, abs: usize) -> (usize, usize) {
        let mut left = abs;
        for (si, sp) in self.spreads.iter().enumerate() {
            if left < sp.pages.len() {
                return (si, left);
            }
            left -= sp.pages.len();
        }
        (self.spreads.len(), 0)
    }

    fn some_visible(&self) -> bool {
        self.spreads.iter().any(|sp| !sp.hidden)
    }

    /// Regroup what shuffles: each spread that doesn't stays whole, and so does the line between
    /// hidden and visible pages.
    fn regroup(mut self) -> Model {
        self.spreads.retain(|sp| !sp.pages.is_empty());
        let mut out: Vec<Sp> = Vec::new();
        let (mut abs, mut number) = (0, 0);
        // The page before may still take a partner: it opened a spread, on the side spreads open.
        let mut open = false;
        for sp in &self.spreads {
            if !sp.shuffle {
                out.push(sp.clone());
                open = false;
            }
            for id in &sp.pages {
                number = self.sections.iter().find(|s| s.0 == abs).and_then(|s| s.1).unwrap_or(number + 1);
                abs += 1;
                if !sp.shuffle {
                    continue;
                }
                // Even pages open a spread, whichever way it is bound.
                let opens = number % 2 == 0;
                match out.last_mut() {
                    Some(last) if self.facing && open && !opens && last.hidden == sp.hidden => last.pages.push(*id),
                    _ => out.push(Sp { pages: vec![*id], ..sp.clone() }),
                }
                open = opens;
            }
        }
        self.spreads = out;
        self
    }

    /// Sections after pages `moved` changed places: on the first page of each old span that
    /// stayed, or on its first page when all of them moved. The one that opened the document still
    /// does when no other opens it.
    fn reanchor(&mut self, old: &Model, moved: &BTreeSet<usize>) {
        let (was, now) = (old.ids(), self.ids());
        let ends = old.sections.iter().skip(1).map(|s| s.0).chain([was.len()]);
        self.sections = old
            .sections
            .iter()
            .zip(ends)
            .map(|(&(start, number), end)| {
                let page = was[(start..end).find(|p| !moved.contains(p)).unwrap_or(start)];
                (now.iter().position(|id| *id == page).unwrap(), number)
            })
            .collect();
        if self.sections.iter().all(|s| s.0 > 0) {
            self.sections[0].0 = 0;
        }
        self.sections.sort_by_key(|s| s.0);
    }

    /// `None`: refused.
    fn moved(&self, moving: &BTreeSet<usize>, at: usize) -> Option<Model> {
        let ids = self.ids();
        let goes = |id: &PageId| moving.iter().any(|m| ids[*m] == *id);
        let (gs, gp) = self.loc(at);
        // Order kept, nothing to do, unless an end of an island steps out of it.
        let staying_order: Vec<PageId> = {
            let mut v: Vec<PageId> = ids[..at].iter().filter(|id| !goes(id)).copied().collect();
            v.extend(ids.iter().filter(|id| goes(id)));
            v.extend(ids[at..].iter().filter(|id| !goes(id)));
            v
        };
        if staying_order == ids {
            let homes: BTreeSet<usize> = moving.iter().map(|m| self.loc(*m).0).collect();
            let one = homes.iter().next().map(|s| &self.spreads[*s]);
            let steps_out = homes.len() == 1 && gp == 0 && one.is_some_and(|sp| !sp.shuffle && sp.pages.len() > moving.len());
            if !steps_out {
                return Some(self.clone());
            }
        }
        if gp > 0 && !self.spreads[gs].shuffle {
            return None;
        }
        let single = |id: &PageId, shuffle, hidden| Sp { pages: vec![*id], shuffle, hidden };
        let mut units = Vec::new();
        for (si, sp) in self.spreads.iter().enumerate() {
            let taken: Vec<PageId> = sp.pages.iter().filter(|id| goes(id)).copied().collect();
            if taken == sp.pages && !(si == gs && gp > 0) {
                units.push(sp.clone());
            } else {
                units.extend(taken.iter().map(|id| single(id, sp.shuffle && self.shuffle_pages, false)));
            }
        }
        if gp > 0 && self.spreads[gs].hidden {
            units.iter_mut().for_each(|sp| sp.hidden = true);
        }
        let mut m = self.clone();
        m.spreads.clear();
        for (si, sp) in self.spreads.iter().enumerate() {
            let part = |range: &[PageId]| Sp { pages: range.iter().filter(|id| !goes(id)).copied().collect(), ..sp.clone() };
            if si == gs {
                m.spreads.push(part(&sp.pages[..gp]));
                m.spreads.append(&mut units);
                m.spreads.push(part(&sp.pages[gp..]));
            } else {
                m.spreads.push(part(&sp.pages));
            }
        }
        m.spreads.append(&mut units);
        m.spreads.retain(|sp| !sp.pages.is_empty());
        m.reanchor(self, moving);
        (m.some_visible() || !self.some_visible()).then(|| m.regroup())
    }

    fn joined(&self, moving: &BTreeSet<usize>, to: usize, at: usize) -> Option<Model> {
        let ids = self.ids();
        let goes = |id: &PageId| moving.iter().any(|m| ids[*m] == *id);
        let stay = |pages: &[PageId]| pages.iter().filter(|id| !goes(id)).copied().collect::<Vec<_>>();
        let target = &self.spreads[to];
        let mut pages = stay(&target.pages[..at]);
        pages.extend(ids.iter().filter(|id| goes(id)));
        pages.extend(stay(&target.pages[at..]));
        if pages == target.pages {
            return Some(self.clone());
        }
        if pages.len() > 10 {
            return None;
        }
        let mut m = self.clone();
        for sp in &mut m.spreads {
            sp.pages = stay(&sp.pages);
        }
        m.spreads[to] = Sp { pages, shuffle: false, hidden: target.hidden };
        m.spreads.retain(|sp| !sp.pages.is_empty());
        m.reanchor(self, moving);
        (m.some_visible() || !self.some_visible()).then(|| m.regroup())
    }

    fn split(&self, abs: usize) -> Option<Model> {
        let (si, pi) = self.loc(abs);
        let sp = &self.spreads[si];
        if !self.facing || sp.shuffle || sp.pages.len() < 2 {
            return None;
        }
        let mut m = self.clone();
        let id = m.spreads[si].pages.remove(pi);
        m.spreads.insert(si + 1, Sp { pages: vec![id], shuffle: false, hidden: false });
        m.reanchor(self, &BTreeSet::from([abs]));
        Some(m.regroup())
    }

    /// New pages `new` at position `at`: `inside` spread and place, or between spreads.
    fn inserted(&self, at: usize, new: &[PageId], inside: Option<(usize, usize)>) -> Model {
        let mut m = self.clone();
        for s in m.sections.iter_mut().filter(|s| s.0 > 0 && s.0 >= at) {
            s.0 += new.len();
        }
        if let Some((si, pi)) = inside {
            m.spreads[si].pages.splice(pi..pi, new.iter().copied());
        } else {
            let si = self.loc(at).0;
            let shuffle = self.shuffle_pages;
            let groups: Vec<&[PageId]> = if shuffle { vec![new] } else { new.chunks(1).collect() };
            m.spreads.splice(si..si, groups.into_iter().map(|g| Sp { pages: g.to_vec(), shuffle, hidden: false }));
        }
        m.regroup()
    }
}

/// Each page's frame and guide, as distances from the page: they travel with it.
fn content(d: &Document, frames: &[(ItemId, PageId)]) -> std::result::Result<(), String> {
    for (item, page) in frames {
        let Some(SpreadRef::Doc(si)) = d.find(*item).map(|loc| loc.spread) else { return Err(format!("{item:?} is gone")) };
        let Some(p) = d.spreads[si].pages.iter().find(|p| p.id == *page) else { return Err(format!("{item:?} left {page:?}")) };
        let x = d.item(*item).unwrap().bounds().x0 - p.x;
        let guide = p.guides[0].position - p.x;
        if (x - 100.0).abs() > 1e-6 || (guide - 50.0).abs() > 1e-6 || p.guides.len() != 1 {
            return Err(format!("{page:?}: frame at {x}, guides {:?}", p.guides));
        }
    }
    for sp in &d.spreads {
        let mut xs: Vec<(f64, f64)> = sp.pages.iter().map(|p| (p.x, p.width)).collect();
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        if xs.windows(2).any(|w| (w[0].0 + w[0].1 - w[1].0).abs() > 1e-6) {
            return Err(format!("pages overlap or leave a gap: {xs:?}"));
        }
    }
    d.check().map_err(|e| e.to_string())
}

/// A step: what to do, a set of pages or spreads, two places and a switch, all taken modulo what
/// the document has.
type Step = (u8, u16, usize, usize, bool);

/// Run one step on the document and on the model. The model's `None` is a refusal.
fn step(d: &mut Document, m: &Model, (kind, mask, a, b, on): Step) -> (Result<()>, Option<Model>) {
    let n = d.page_count();
    let picked = |count: usize| (0..count).filter(|i| (mask >> (i % 16)) & 1 == 1).collect::<BTreeSet<_>>();
    let mut pages = picked(n);
    pages.insert(a % n);
    // Unsorted and with a repeat, as a caller may pass them.
    let list: Vec<usize> = pages.iter().rev().copied().chain([a % n]).collect();
    let count = d.spreads.len();
    match kind {
        0 => (d.move_pages(&list, b % (n + 1)), m.moved(&pages, b % (n + 1))),
        1 => {
            let (from, to) = (a % n, b % n);
            let want = if from == to { Some(m.clone()) } else { m.moved(&BTreeSet::from([from]), to + usize::from(from < to)) };
            (d.move_page(from, to), want)
        }
        2 => {
            // Few pages, so the limit of a spread is not all this meets.
            let few: BTreeSet<usize> = pages.iter().take(3).copied().collect();
            let to = b % count;
            let at = usize::from(mask) % (d.spreads[to].pages.len() + 1);
            let list: Vec<usize> = few.iter().rev().copied().collect();
            (d.pages_to_spread(&list, to, Some(at)), m.joined(&few, to, at))
        }
        3 => (d.split_page(a % n).map(drop), m.split(a % n)),
        4 => {
            let (after, k) = (a % n, b % 3 + 1);
            let (si, pi) = m.loc(after + 1);
            let sp = m.spreads.get(si).filter(|_| pi > 0);
            let over = sp.is_some_and(|sp| !sp.shuffle && sp.pages.len() + k > 10);
            let at = if over { after + 1 - pi + m.spreads[si].pages.len() } else { after + 1 };
            let new = d.insert_pages(Some(after), k, None).unwrap();
            (Ok(()), Some(m.inserted(at, &new, (pi > 0 && !over).then_some((si, pi)))))
        }
        5 => {
            let (abs, k) = (a % n, b % 3 + 1);
            let (si, pi) = m.loc(abs);
            let more = usize::from(!on);
            match d.insert_pages_in_spread(abs, on, k, None) {
                Ok(new) => (Ok(()), (m.spreads[si].pages.len() + k <= 10).then(|| m.inserted(abs + more, &new, Some((si, pi + more))))),
                Err(e) => (Err(e), (m.spreads[si].pages.len() + k <= 10).then(|| m.clone())),
            }
        }
        6 => {
            d.set_document_shuffle(on);
            let mut want = m.clone();
            want.shuffle_pages = on;
            want.spreads.iter_mut().for_each(|sp| sp.shuffle = on);
            (Ok(()), Some(want.regroup()))
        }
        7 => {
            let mut want = m.clone();
            want.spreads[a % count].shuffle = on;
            (d.set_spreads_shuffle(&[a % count], on), Some(want.regroup()))
        }
        _ => {
            let which = picked(count);
            let mut want = m.clone();
            which.iter().for_each(|si| want.spreads[*si].hidden = on);
            let list: Vec<usize> = which.into_iter().collect();
            (d.set_spreads_hidden(&list, on).map(drop), want.some_visible().then(|| want.regroup()))
        }
    }
}

/// A new document with a frame and a guide on each page, and each frame's page. `section` starts a
/// second section, where the document has that page.
fn furnished(pages: usize, facing: bool, rtl: bool, section: Option<(usize, Option<u32>)>) -> (Document, Vec<(ItemId, PageId)>) {
    let mut d = Document::new(&NewDocument { pages, facing_pages: facing, right_to_left_binding: rtl, ..Default::default() });
    if let Some((start, start_number)) = section.filter(|s| s.0 < pages) {
        let first = d.sections[0].clone();
        d.sections.push(Section { start, start_number, ..first });
        d.repaginate();
    }
    let layer = d.default_layer();
    let mut frames = Vec::new();
    for si in 0..d.spreads.len() {
        let places: Vec<(PageId, f64)> = d.spreads[si].pages.iter().map(|p| (p.id, p.x)).collect();
        for (page, x) in places {
            let rect = Rect::new(x + 100.0, 100.0, x + 200.0, 200.0);
            let (id, _) = d.add_text_frame(SpreadRef::Doc(si), rect, layer, "t", Default::default()).unwrap();
            frames.push((id, page));
        }
        for p in &mut Arc::make_mut(&mut d.spreads[si]).pages {
            let position = p.x + 50.0;
            p.guides.push(Guide { orientation: Orientation::Vertical, position, spread: false, locked: false, layer: None, liquid: false });
        }
    }
    (d, frames)
}

/// Run `steps` on the document and on the model: page order, each spread's pages and flags and the
/// sections come out as the model says, every frame and guide stays on its page, and a refusal
/// changes nothing.
fn follow_the_model(d: &mut Document, frames: &[(ItemId, PageId)], steps: &[Step]) -> std::result::Result<(), TestCaseError> {
    for s in steps {
        let (before, was) = (Model::of(d), (d.spreads.clone(), d.next_id));
        let (done, want) = step(d, &before, *s);
        match (&done, want) {
            (Ok(()), Some(want)) => prop_assert_eq!(Model::of(d), want, "{:?} on {:?}", s, before),
            (Err(_), None) => {
                prop_assert_eq!(&Model::of(d), &before);
                prop_assert!(d.spreads == was.0 && d.next_id == was.1, "refused {:?} changed the document", s);
            }
            (_, want) => return Err(TestCaseError::fail(format!("{s:?} on {before:?}: {done:?}, expected {want:?}"))),
        }
        prop_assert_eq!(content(d, frames), Ok(()), "{:?} on {:?}", s, before);
    }
    Ok(())
}

/// The step that hides or shows spreads.
const VISIBILITY: u8 = 8;

proptest! {
    /// Random runs of moves, joins, splits, inserts and flag changes, a third of them hiding or
    /// showing spreads.
    #[test]
    fn page_changes_follow_the_model(
        pages in 1usize..10,
        facing in any::<bool>(),
        rtl in any::<bool>(),
        section in prop::option::of((1usize..9, prop::option::of(1u32..5))),
        steps in prop::collection::vec((0..VISIBILITY + 4, any::<u16>(), 0usize..64, 0usize..64, any::<bool>()), 1..9),
    ) {
        let (mut d, frames) = furnished(pages, facing, rtl, section);
        follow_the_model(&mut d, &frames, &steps)?;
    }

    /// Hiding and showing spreads of a document where any pages are hidden, so that many have lost
    /// their pair, and where some spreads don't shuffle.
    #[test]
    fn hiding_and_showing_regroups_with_both_neighbours(
        pages in 1usize..12,
        rtl in any::<bool>(),
        section in prop::option::of((1usize..9, prop::option::of(1u32..5))),
        (off, islands, visible) in (any::<u16>(), prop::option::of(any::<u16>()), 0usize..12),
        steps in prop::collection::vec((any::<u16>(), any::<bool>()), 1..4),
    ) {
        let (mut d, frames) = furnished(pages, true, rtl, section);
        let picked = |mask: u16, count: usize| (0..count).filter(move |i| (mask >> i) & 1 == 1);
        let islands: Vec<usize> = picked(islands.unwrap_or(0), d.spreads.len()).collect();
        d.set_spreads_shuffle(&islands, false).unwrap();
        // One page stays visible.
        let off: Vec<usize> = picked(off, pages).filter(|page| *page != visible % pages).collect();
        d.hide_pages(&d.page_owners(), &off);
        prop_assert_eq!(d.hidden_pages(), off);
        prop_assert_eq!(Model::of(&d).regroup(), Model::of(&d), "hide_pages leaves pages apart");
        let steps: Vec<Step> = steps.into_iter().map(|(mask, on)| (VISIBILITY, mask, 0, 0, on)).collect();
        follow_the_model(&mut d, &frames, &steps)?;
    }
}

/// Page 10, visible, between hidden pages after a move: hidden too, it pairs with the next one.
#[test]
fn a_page_hidden_beside_a_hidden_page_pairs_with_it() {
    let (mut d, frames) = furnished(8, true, false, None);
    let steps = [(VISIBILITY, 54676, 0, 0, true), (0, 20262, 0, 0, false), (VISIBILITY, 48220, 0, 0, true)];
    follow_the_model(&mut d, &frames, &steps).unwrap();
    // Pages 1 | 2-3 | 4-5, one of the last two hidden before the other, then both shown at once.
    for first in [3, 4] {
        let mut d = Document::new(&NewDocument { pages: 5, ..Default::default() });
        let sizes = |d: &Document| d.spreads.iter().map(|sp| sp.pages.len()).collect::<Vec<_>>();
        d.hide_pages(&d.page_owners(), &[first]);
        assert_eq!(sizes(&d), [1, 2, 1, 1]);
        let apart = d.clone();
        d.set_spreads_hidden(&[2, 3], true).unwrap();
        assert_eq!((sizes(&d), d.hidden_pages()), (vec![1, 2, 2], vec![3, 4]), "page {} hidden first", first + 1);
        d.set_spreads_hidden(&[2], false).unwrap();
        assert_eq!((sizes(&d), d.hidden_pages()), (vec![1, 2, 2], vec![]));
        let mut d = apart;
        d.set_spreads_hidden(&[first - 1], false).unwrap();
        assert_eq!((sizes(&d), d.hidden_pages()), (vec![1, 2, 2], vec![]));
    }
}

/// The first section's first page left behind ends up after the second section: the first section
/// still opens the document, and the second keeps its place on the page it moved with.
#[test]
fn the_section_that_opens_the_document_still_does_after_a_move() {
    let mut d = Document::new(&NewDocument { pages: 8, facing_pages: false, ..Default::default() });
    d.sections[0].start_number = Some(1);
    let second = Section { start: 6, start_number: None, ..d.sections[0].clone() };
    d.sections.push(second);
    let (moving, model) = (BTreeSet::from([0, 2, 3, 6, 7]), Model::of(&d));
    d.move_pages(&[0, 2, 3, 6, 7], 0).unwrap();
    assert_eq!(Model::of(&d).sections, [(0, Some(1)), (3, None)]);
    assert_eq!(Some(Model::of(&d)), model.moved(&moving, 0));
}

/// Six facing pages, 2 to 4 of them an island.
fn island() -> Document {
    let mut d = Document::new(&NewDocument { pages: 6, ..Default::default() });
    d.page_to_spread(3, 1).unwrap();
    d
}

/// The spread's transition, rotation and horizontal guides are stored on its first page. When that
/// page leaves, both the island and the page keep them.
#[test]
fn splitting_the_first_page_off_an_island_keeps_what_the_spread_stores_on_it() {
    let mut d = island();
    let guide = Guide { orientation: Orientation::Horizontal, position: 70.0, spread: true, locked: false, layer: None, liquid: false };
    let p = &mut Arc::make_mut(&mut d.spreads[1]).pages[0];
    p.view_rotation = 1;
    p.guides.push(guide.clone());
    let (id, side) = (p.id, p.side);
    let at = d.split_page(1).unwrap();
    assert_eq!((d.page(at).unwrap().id, d.page(at).unwrap().side), (id, side));
    assert_eq!(d.spreads[1].pages.len(), 2);
    for si in [1, 2] {
        let first = &d.spreads[si].pages[0];
        assert_eq!(first.view_rotation, 1, "spread {si}");
        assert_eq!(first.guides, std::slice::from_ref(&guide), "spread {si}");
    }
}

/// Pages of an island that join another spread bring its horizontal guides there once, and the island keeps them.
#[test]
fn pages_joining_another_spread_bring_the_horizontal_guides_of_their_island() {
    let mut d = island();
    let guide = Guide { orientation: Orientation::Horizontal, position: 70.0, spread: true, locked: false, layer: None, liquid: false };
    Arc::make_mut(&mut d.spreads[1]).pages[0].guides.push(guide);
    let rows = |d: &Document, si: usize| d.spreads[si].pages.iter().map(|p| p.guides.len()).sum::<usize>();
    for moving in [&[1][..], &[2], &[1, 3]] {
        let mut d = d.clone();
        d.pages_to_spread(moving, 2, None).unwrap();
        assert_eq!((rows(&d, 1), rows(&d, 2)), (1, 1), "{moving:?}");
    }
    d.pages_to_spread(&[1], 1, Some(3)).unwrap();
    assert_eq!(rows(&d, 1), 1, "a page that changes places in its spread");
}

#[test]
fn split_page_says_why_it_refuses() {
    let mut d = island();
    let why = |d: &mut Document, page: usize| d.split_page(page).unwrap_err().to_string();
    assert!(why(&mut d, 0).contains("page 1 is not in a spread with other pages"));
    d.set_spreads_shuffle(&[1], true).unwrap();
    assert!(why(&mut d, 1).contains("shuffles"));
    let mut d = Document::new(&NewDocument { pages: 3, facing_pages: false, ..Default::default() });
    d.page_to_spread(2, 1).unwrap();
    assert!(why(&mut d, 1).contains("page 2 is single-sided: only facing pages can be split"));
}

/// Two standalone pages dropped next to each other become an island, and no flag comes back on
/// (issue #1920).
#[test]
fn standalone_pages_join_without_shuffling_again() {
    let mut d = Document::new(&NewDocument { pages: 2, ..Default::default() });
    d.set_document_shuffle(false);
    d.pages_to_spread(&[1], 0, Some(1)).unwrap();
    assert_eq!(d.spreads.len(), 1);
    assert!(!d.spreads[0].allow_shuffle && !d.settings.shuffle_pages);
}

#[test]
fn deleting_the_last_visible_pages_is_refused() {
    let mut d = Document::new(&NewDocument { pages: 5, ..Default::default() });
    d.set_spreads_hidden(&[1, 2], true).unwrap();
    let before = d.spreads.clone();
    assert!(d.delete_pages(&[0]).unwrap_err().to_string().contains(ONE_VISIBLE));
    assert!(d.set_spreads_hidden(&[0], true).is_err());
    assert_eq!(d.spreads, before);
    d.delete_pages(&[1, 2]).unwrap();
    assert_eq!(d.spreads.iter().map(|sp| sp.hidden).collect::<Vec<_>>(), [false, true]);
}

#[test]
fn hiding_single_pages_leaves_the_others_visible() {
    for facing in [true, false] {
        let mut d = Document::new(&NewDocument { pages: 7, facing_pages: facing, ..Default::default() });
        d.set_spreads_shuffle(&[1], false).unwrap();
        let ids = d.page_ids();
        d.hide_pages(&d.page_owners(), &[1, 4, 5]);
        assert_eq!(d.page_ids(), ids);
        assert_eq!(d.hidden_pages(), [1, 4, 5], "facing {facing}");
        d.check().unwrap();
    }
}

/// Pages that go into a hidden spread are hidden with it, so the last visible ones can't: neither as
/// a join nor as a move between the pages of one that shuffles.
#[test]
fn the_last_visible_pages_cannot_go_into_a_hidden_spread() {
    // Pages 1 | 2-3 | 4-5, with 2-3 hidden.
    let mut d = Document::new(&NewDocument { pages: 5, ..Default::default() });
    d.set_spreads_hidden(&[1], true).unwrap();
    let before = d.clone();
    let all_visible = [0, 3, 4];
    assert!(d.moves_pages(&all_visible, 2).is_err() && d.joins_spread(&all_visible, 1, 1).is_err());
    for refusal in [d.move_pages(&all_visible, 2), d.pages_to_spread(&all_visible, 1, None)] {
        assert!(refusal.unwrap_err().to_string().contains(ONE_VISIBLE));
    }
    assert!(d == before, "a refusal changes nothing");
    // One page fewer leaves something to export, and moving past the hidden spread hides nothing.
    d.move_pages(&all_visible, 0).unwrap();
    assert_eq!(d.visible_pages(None).0.len(), 3);
    let mut d = before.clone();
    d.move_pages(&[0, 3], 2).unwrap();
    assert_eq!((d.visible_pages(None).0.len(), d.hidden_pages().len()), (1, 4));
    let mut d = before;
    d.pages_to_spread(&[0, 3], 1, None).unwrap();
    assert_eq!((d.visible_pages(None).0.len(), d.hidden_pages().len()), (1, 4));
}
