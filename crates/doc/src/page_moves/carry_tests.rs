use designcraft_geom::Rect;
use proptest::prelude::*;

use super::*;
use crate::build::NewDocument;
use crate::{Section, SpreadRef};

fn v_guide(position: f64, spread: bool) -> Guide {
    Guide { orientation: Orientation::Vertical, position, spread, locked: false, layer: None, liquid: false }
}

/// Six facing pages, 2 to 4 of them an island, with a frame on each page.
fn framed_island() -> (Document, Vec<(ItemId, PageId)>) {
    let mut d = Document::new(&NewDocument { pages: 6, ..Default::default() });
    d.pages_to_spread(&[3], 1, None).unwrap();
    let frames = add_frames(&mut d);
    (d, frames)
}

fn add_frames(d: &mut Document) -> Vec<(ItemId, PageId)> {
    let layer = d.default_layer();
    let mut frames = Vec::new();
    for round in 0..2 {
        for si in 0..d.spreads.len() {
            let places: Vec<(PageId, f64)> = d.spreads[si].pages.iter().map(|p| (p.id, p.x)).collect();
            for (page, x) in places {
                let left = x + 100.0 + f64::from(round) * 20.0;
                let rect = Rect::new(left, 100.0, left + 60.0, 200.0);
                let (id, _) = d.add_text_frame(SpreadRef::Doc(si), rect, layer, "t", Default::default()).unwrap();
                frames.push((id, page));
            }
        }
    }
    frames
}

#[test]
fn deleting_a_page_of_an_island_keeps_the_order_of_the_others() {
    for gone in 1..4 {
        let (mut d, frames) = framed_island();
        let left: Vec<PageId> = (1..4).filter(|i| *i != gone).map(|i| d.page(i).unwrap().id).collect();
        d.delete_pages(&[gone]).unwrap();
        let sp = &d.spreads[1];
        assert_eq!(sp.pages.iter().map(|p| p.id).collect::<Vec<_>>(), left);
        assert!(sp.pages[0].x < sp.pages[1].x, "page {gone} deleted: the pages left swapped places");
        for (item, page) in frames.iter().filter(|(_, p)| left.contains(p)) {
            let abs = d.page_of_item(*item).unwrap();
            assert_eq!(d.page(abs).unwrap().id, *page, "page {gone} deleted: an object changed pages");
        }
    }
}

#[test]
fn deleting_the_first_page_of_an_island_keeps_what_the_spread_stores_on_it() {
    let (mut d, _) = framed_island();
    let row = Guide { orientation: Orientation::Horizontal, position: 70.0, spread: true, locked: false, layer: None, liquid: false };
    let over_second = d.spreads[1].pages[1].x + 30.0;
    let p = &mut Arc::make_mut(&mut d.spreads[1]).pages[0];
    p.view_rotation = 1;
    p.guides.extend([row, v_guide(over_second, true)]);
    d.delete_pages(&[1]).unwrap();
    let sp = &d.spreads[1];
    assert_eq!(sp.pages[0].view_rotation, 1, "the spread's rotation");
    let has = |o: Orientation| sp.pages.iter().flat_map(|p| &p.guides).any(|g| g.spread && g.orientation == o);
    assert!(has(Orientation::Horizontal), "a horizontal spread guide crosses the pages left");
    assert!(has(Orientation::Vertical), "a spread guide over a page that is left");
}

/// An island made without facing pages has single-sided pages. With facing pages on, a page that
/// leaves it, and the one that stays, must stay standalone (rules 11 and 12).
#[test]
fn pages_that_leave_a_single_sided_island_do_not_start_to_shuffle() {
    for document in [true, false] {
        let mut d = Document::new(&NewDocument { pages: 6, facing_pages: false, ..Default::default() });
        if !document {
            d.set_document_shuffle(false);
        }
        d.pages_to_spread(&[2], 1, None).unwrap();
        d.settings.facing_pages = true;
        d.repaginate();
        let island: Vec<PageId> = d.spreads.iter().find(|sp| sp.pages.len() == 2 && !sp.allow_shuffle).unwrap().pages.iter().map(|p| p.id).collect();
        let at = d.page_ids().iter().position(|p| *p == island[1]).unwrap();
        d.move_pages(&[at], at + 1).unwrap();
        for id in island {
            let sp = d.spreads.iter().find(|sp| sp.pages.iter().any(|p| p.id == id)).unwrap();
            assert!(sp.pages.len() == 1 && !sp.allow_shuffle, "shuffle_pages {document}: {} pages, shuffles {}", sp.pages.len(), sp.allow_shuffle);
        }
    }
}

type Step = (u8, u16, usize, usize);

/// A document whose pages differ in size, with objects and guides on every page.
struct Case {
    d: Document,
    /// Two rounds of objects, each with its page.
    frames: Vec<(ItemId, PageId)>,
    /// Each page's width, and the number that sets its spread guide apart.
    size: HashMap<PageId, (f64, usize)>,
}

fn case(widths: &[u16], (facing, rtl, shuffle): (bool, bool, bool), split_at: usize) -> Case {
    let n = widths.len();
    let mut d = Document::new(&NewDocument { pages: n, facing_pages: facing, right_to_left_binding: rtl, ..Default::default() });
    let start = split_at % n;
    d.sections[0].layout = Some("A".into());
    if start > 0 {
        let first = d.sections[0].clone();
        d.sections.push(Section { start, start_number: Some(1), layout: Some("B".into()), ..first });
        d.repaginate();
    }
    let mut size: HashMap<PageId, (f64, usize)> = HashMap::new();
    let mut k = 0;
    for sp in &mut d.spreads {
        let sp = Arc::make_mut(sp);
        for p in &mut sp.pages {
            p.width = 300.0 + f64::from(widths[k] % 500);
            p.height = 400.0 + f64::from(widths[k] % 300);
            size.insert(p.id, (p.width, k));
            k += 1;
        }
        sp.relayout();
        let guides: Vec<Guide> = sp.pages.iter().map(|p| v_guide(p.x + 80.0 + size[&p.id].1 as f64, true)).collect();
        sp.pages[0].guides = guides;
        for p in &mut sp.pages {
            p.guides.push(v_guide(p.x + 40.0, false));
        }
    }
    let frames = add_frames(&mut d);
    d.set_document_shuffle(shuffle);
    Case { d, frames, size }
}

/// Moves, joins, splits or deletes pages. → the result, and the page order asked for.
fn run_step(d: &mut Document, (kind, mask, a, b): Step) -> (Result<()>, Vec<PageId>) {
    let n = d.page_count();
    let ids = d.page_ids();
    let mut pages: Vec<usize> = (0..n).filter(|i| (mask >> (i % 16)) & 1 == 1).collect();
    pages.truncate(4);
    if pages.is_empty() {
        pages.push(a % n);
    }
    let stay = |r: std::ops::Range<usize>| r.filter(|i| !pages.contains(i)).map(|i| ids[i]).collect::<Vec<_>>();
    let moved = |gap: usize| [stay(0..gap), pages.iter().map(|i| ids[*i]).collect(), stay(gap..n)].concat();
    match kind % 4 {
        0 => (d.move_pages(&pages, b % (n + 1)), moved(b % (n + 1))),
        1 => {
            let to = b % d.spreads.len();
            let at = a % (d.spreads[to].pages.len() + 1);
            let gap = d.first_page_of_spread(to) + at;
            (d.pages_to_spread(&pages, to, Some(at)), moved(gap))
        }
        2 => {
            let from = a % n;
            let (si, _) = d.page_loc(from).unwrap();
            let end = d.first_page_of_spread(si) + d.spreads[si].pages.len();
            let mut want = ids.clone();
            let id = want.remove(from);
            want.insert(end - 1, id);
            (d.split_page(from).map(drop), want)
        }
        _ => (d.delete_pages(&pages), stay(0..n)),
    }
}

/// Every object and every guide is at its distance from its own page.
fn check_contents(c: &Case) -> std::result::Result<(), TestCaseError> {
    let d = &c.d;
    prop_assert_eq!(d.spreads.iter().map(|sp| sp.items.len()).sum::<usize>(), c.frames.len());
    for (i, (item, page)) in c.frames.iter().enumerate() {
        let Some(SpreadRef::Doc(si)) = d.find(*item).map(|l| l.spread) else { return Err(TestCaseError::fail("an object is gone")) };
        let Some(p) = d.spreads[si].pages.iter().find(|p| p.id == *page) else {
            return Err(TestCaseError::fail("an object is on another spread than its page"));
        };
        let x = d.item(*item).unwrap().bounds().x0 - p.x;
        let round = f64::from(u8::from(i >= c.frames.len() / 2)) * 20.0;
        prop_assert!((x - 100.0 - round).abs() < 1e-6, "object at {x} of its page");
    }
    for sp in &d.spreads {
        for p in &sp.pages {
            let (width, k) = c.size[&p.id];
            prop_assert_eq!(p.width, width);
            let own: Vec<f64> = p.guides.iter().filter(|g| !g.spread).map(|g| g.position - p.x).collect();
            prop_assert!(own.len() == 1 && (own[0] - 40.0).abs() < 1e-6, "page guides at {own:?}");
            let want = p.x + 80.0 + k as f64;
            let over = sp.pages.iter().flat_map(|q| &q.guides).filter(|g| g.spread && (g.position - want).abs() < 1e-6).count();
            prop_assert_eq!(over, 1, "spread guide of page {}", k);
        }
        let guides = sp.pages.iter().flat_map(|p| &p.guides).filter(|g| g.spread).count();
        prop_assert_eq!(guides, sp.pages.len(), "a spread guide of a page that is gone");
    }
    Ok(())
}

/// Pages of a spread touch and run the way the binding says; objects that shared a spread and
/// still do keep their stacking order; layouts keep their names and start a spread.
fn check_spreads(d: &Document, before: &Document, reversed_pairs: bool) -> std::result::Result<(), TestCaseError> {
    for sp in &d.spreads {
        let mut across: Vec<&Page> = sp.pages.iter().collect();
        if sp.pages.len() == 2 && reversed_pairs {
            across.reverse();
        }
        prop_assert!(across.windows(2).all(|w| (w[0].x + w[0].width - w[1].x).abs() < 1e-6), "page places");
        let now: Vec<ItemId> = sp.items.iter().map(|it| it.id).collect();
        for old in &before.spreads {
            let was: Vec<ItemId> = old.items.iter().map(|it| it.id).filter(|id| now.contains(id)).collect();
            let kept: Vec<ItemId> = now.iter().copied().filter(|id| was.contains(id)).collect();
            prop_assert_eq!(kept, was, "stacking");
        }
    }
    let (ids, left) = (before.page_ids(), d.page_ids());
    for layout in before.layouts() {
        if ids[layout.start..layout.end].iter().any(|id| left.contains(id)) {
            prop_assert!(d.layouts().iter().any(|l| l.name == layout.name), "layout {} gone", layout.name);
        }
    }
    for s in d.sections.iter().filter(|s| s.layout.is_some()) {
        let (si, pi) = d.page_loc(s.start).unwrap();
        prop_assert!(pi == 0 || !d.spreads[si].allow_shuffle, "a layout starts inside a spread that shuffles");
    }
    d.check().map_err(|e| TestCaseError::fail(e.to_string()))
}

proptest! {
    /// Moves, joins, splits and deletes in random order, checked without a model of the spreads:
    /// the page order by plain list surgery, and everything on the pages goes with them. Pages of
    /// different sizes, both bindings, two layouts, shuffling or not. A refusal changes nothing.
    #[test]
    fn page_changes_carry_everything_on_the_pages(
        widths in prop::collection::vec(any::<u16>(), 1..9),
        flags in any::<(bool, bool, bool)>(),
        split_at in 0usize..9,
        steps in prop::collection::vec((any::<u8>(), any::<u16>(), 0usize..64, 0usize..64), 1..7),
    ) {
        let mut c = case(&widths, flags, split_at);
        for step in steps {
            let before = c.d.clone();
            let (done, want) = run_step(&mut c.d, step);
            let failed = |e: TestCaseError| TestCaseError::fail(format!("{e}: {step:?} in (facing, right to left, shuffle) {flags:?}"));
            if done.is_err() {
                prop_assert!(c.d == before, "refusal changed the document: {:?}", step);
                continue;
            }
            prop_assert_eq!(c.d.page_ids(), want.clone(), "order: {:?}", step);
            c.frames.retain(|(_, page)| want.contains(page));
            check_contents(&c).map_err(failed)?;
            check_spreads(&c.d, &before, flags.0 && flags.1).map_err(failed)?;
        }
    }
}
