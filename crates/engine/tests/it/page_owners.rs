//! An object stays with its page through every command that changes pages. Which page that is, and
//! its place there, are worked out here on the layout from before the command.
use std::collections::BTreeSet;
use std::sync::Arc;

use designcraft_doc::{Document, ItemId, Page, PageId, Spread};
use designcraft_engine::Session;
use designcraft_geom::{Point, Rect};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Facing,
    RightToLeft,
    SingleSided,
    /// Pages 2 to 4 share a spread that doesn't shuffle.
    Island,
}

const KINDS: [Kind; 4] = [Kind::Facing, Kind::RightToLeft, Kind::SingleSided, Kind::Island];

/// An object before the command.
struct Placed {
    id: u64,
    what: &'static str,
    page: PageId,
    /// Of its page. Each page has its own width, so a copy of the page is told by it.
    page_width: f64,
    /// Its centre, from the top left corner of its page.
    from: Point,
    /// Its centre from the left edge of the next page to its right, in a gap between two pages.
    from_next: Option<(PageId, f64)>,
    /// Each object has its own height, so a copy of it is told by that.
    height: f64,
    off_pages: bool,
}

fn edges(p: &Page) -> (f64, f64) {
    (p.x, p.x + p.width)
}

/// The page at `x`, else the nearest; the one to the right in the middle of a gap.
fn page_of(sp: &Spread, x: f64) -> &Page {
    let away = |p: &Page| {
        let (left, right) = edges(p);
        if x < left {
            left - x
        } else if x < right {
            -1.0
        } else {
            x - right
        }
    };
    sp.pages.iter().min_by(|a, b| away(a).total_cmp(&away(b)).then(b.x.total_cmp(&a.x))).unwrap()
}

fn off_every_page(sp: &Spread, b: Rect) -> bool {
    sp.pages.iter().all(|p| {
        let r = p.bounds();
        b.x1 <= r.x0 + 1e-6 || b.x0 >= r.x1 - 1e-6 || b.y1 <= r.y0 + 1e-6 || b.y0 >= r.y1 - 1e-6
    })
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn doc(s: &Session) -> &Document {
    &s.doc().unwrap().doc
}

/// Eight pages of different widths. Two spreads hold objects: the one of page 2, with gaps between
/// its pages, and the one of page 6, without.
fn setup(kind: Kind) -> (Session, Vec<Placed>) {
    let mut s = Session::new();
    let binding = if kind == Kind::RightToLeft { "rightToLeft" } else { "leftToRight" };
    let new = json!({"pages": 8, "width": 300, "height": 400, "facingPages": kind != Kind::SingleSided, "binding": binding});
    s.execute("file.new", &new).unwrap();
    if kind == Kind::Island {
        s.execute("layout.pages.toSpread", &json!({"page": 4, "spread": 1})).unwrap();
    }
    s.edit(|d, _| {
        let mut width = 300.0;
        for sp in d.spreads.iter_mut().map(Arc::make_mut) {
            for p in &mut sp.pages {
                p.width = width;
                width += 10.0;
            }
            sp.relayout();
        }
        let (gapped, _) = d.page_loc(1).unwrap();
        let sp = Arc::make_mut(&mut d.spreads[gapped]);
        let mut across: Vec<usize> = (0..sp.pages.len()).collect();
        across.sort_by(|a, b| sp.pages[*a].x.total_cmp(&sp.pages[*b].x));
        for (k, i) in across.into_iter().enumerate() {
            sp.pages[i].x += 200.0 * k as f64;
        }
        Ok(())
    })
    .unwrap();
    let mut placed = Vec::new();
    for abs in [1, 5] {
        let (si, _) = doc(&s).page_loc(abs).unwrap();
        add_objects(&mut s, si, &mut placed);
    }
    (s, placed)
}

fn add_objects(s: &mut Session, si: usize, placed: &mut Vec<Placed>) {
    let sp = doc(s).spreads[si].clone();
    let mut across: Vec<&Page> = sp.pages.iter().collect();
    across.sort_by(|a, b| a.x.total_cmp(&b.x));
    let (left, right) = (edges(across[0]).0, edges(across[across.len() - 1]).1);
    // What, its centre, its width and its top.
    let mut wanted = vec![
        ("left of the spread", left - 50.0, 20.0, 50.0),
        ("right of the spread", right + 50.0, 20.0, 50.0),
        ("above the spread", left + 70.0, 20.0, -100.0),
    ];
    wanted.extend(across.iter().map(|p| ("on a page", p.x + 100.0, 60.0, 200.0)));
    for pair in across.windows(2) {
        let (from, to) = (edges(pair[0]).1, edges(pair[1]).0);
        if to > from {
            wanted.push(("in a gap, nearer to its left", from + 20.0, 20.0, 50.0));
            wanted.push(("in a gap, in its middle", (from + to) / 2.0, 20.0, 50.0));
            wanted.push(("in a gap, nearer to its right", to - 20.0, 20.0, 50.0));
        } else {
            wanted.push(("across the spine", to + 5.0, 130.0, 300.0));
        }
    }
    let mut made = Vec::new();
    let frame = |s: &mut Session, centre: f64, width: f64, top: f64, height: f64| {
        let rect = json!([centre - width / 2.0, top, centre + width / 2.0, top + height]);
        s.execute("frame.create", &json!({"spread": si, "rect": rect})).unwrap()["id"].as_u64().unwrap()
    };
    for (what, centre, width, top) in wanted {
        let height = 20.0 + (placed.len() + made.len()) as f64;
        made.push((frame(s, centre, width, top, height), what));
    }
    // A group made on the leftmost page and moved to the rightmost one.
    let height = 20.0 + (placed.len() + made.len()) as f64;
    let ids = [130.0, 190.0].map(|x| frame(s, left + x, 40.0, 100.0, height));
    let group = s.execute("object.group", &json!({"ids": ids})).unwrap()["id"].as_u64().unwrap();
    s.execute("transform.move", &json!({"ids": [group], "dx": across[across.len() - 1].x - left, "dy": 0})).unwrap();
    made.push((group, "a moved group"));

    let sp = &doc(s).spreads[si];
    for (id, what) in made {
        let b = doc(s).item(ItemId(id)).unwrap().bounds();
        let c = b.center();
        let page = page_of(sp, c.x);
        let next = across.iter().find(|p| p.x > c.x).filter(|_| what.starts_with("in a gap"));
        placed.push(Placed {
            id,
            what,
            page: page.id,
            page_width: page.width,
            from: Point::new(c.x - page.x, c.y),
            from_next: next.map(|p| (p.id, c.x - p.x)),
            height: b.height(),
            off_pages: off_every_page(sp, b),
        });
    }
}

/// An object with bounds `b` on `sp` is at its place on `page`, and off every page if it was, unless
/// a page came to lie on that side of its own.
fn check_place(sp: &Spread, page: &Page, b: Rect, o: &Placed, case: &str) {
    let c = b.center();
    let at = (c.x - page.x, c.y);
    assert!(close(at.0, o.from.x) && close(at.1, o.from.y), "{case}: {} is at {at:?} of its page, was at {:?}", o.what, o.from);
    let beside = |p: &Page| (o.from.x < 0.0 && p.x < page.x) || (o.from.x > page.width && p.x > page.x);
    if o.off_pages && !sp.pages.iter().any(beside) {
        assert!(off_every_page(sp, b), "{case}: {} is on a page", o.what);
    }
}

/// Every object is on the spread of its page and at its place there; those of deleted pages are gone.
fn check_objects(d: &Document, objects: &[Placed], case: &str) {
    for o in objects {
        let home = d.spreads.iter().find_map(|sp| Some((sp, sp.pages.iter().find(|p| p.id == o.page)?)));
        let found = d.spreads.iter().find_map(|sp| Some((sp, sp.items.iter().find(|it| it.id == ItemId(o.id))?)));
        match (home, found) {
            (None, found) => assert!(found.is_none(), "{case}: {} outlived its page", o.what),
            (Some(_), None) => panic!("{case}: {} is gone, its page is not", o.what),
            (Some((sp, page)), Some((on, it))) => {
                assert_eq!(on.id, sp.id, "{case}: {} is on another spread than its page", o.what);
                check_place(sp, page, it.bounds(), o, case);
            }
        }
    }
}

/// Each copy of a page has a copy of each of its objects, and no other page has one. `known` are
/// the pages from before.
fn check_copies(d: &Document, objects: &[Placed], known: &BTreeSet<PageId>, case: &str) {
    for o in objects {
        let pages = d.spreads.iter().flat_map(|sp| sp.pages.iter().map(move |p| (sp, p)));
        let copies: Vec<(&Arc<Spread>, &Page)> = pages.filter(|(_, p)| !known.contains(&p.id) && close(p.width, o.page_width)).collect();
        let items = d.spreads.iter().flat_map(|sp| sp.items.iter().map(move |it| (sp, it)));
        let same = |it: &designcraft_doc::Item| close(it.bounds().height(), o.height) && (known.is_empty() || it.id != ItemId(o.id));
        let found: Vec<_> = items.filter(|(_, it)| same(it)).collect();
        assert_eq!(found.len(), copies.len(), "{case}: copies of {}", o.what);
        for (sp, page) in copies {
            let on = found.iter().find(|(on, _)| on.id == sp.id);
            let (_, it) = on.unwrap_or_else(|| panic!("{case}: a copy of {} is not with its page", o.what));
            check_place(sp, page, it.bounds(), o, case);
        }
    }
}

/// The commands, and whether each copies pages of the document in it.
fn commands(kind: Kind, d: &Document) -> Vec<(&'static str, Value, bool)> {
    let (a, first) = (d.page_loc(1).unwrap().0, 1);
    let n = d.spreads[a].pages.len();
    let b = d.page_loc(5).unwrap().0;
    let mut out = Vec::new();
    for count in [1, 2] {
        out.extend([
            ("layout.pages.insert", json!({"before": 0, "count": count}), false),
            ("layout.pages.insert", json!({"before": first, "count": count}), false),
            ("layout.pages.insert", json!({"after": first, "count": count}), false),
            ("layout.pages.insert", json!({"after": first + n - 1, "count": count}), false),
            ("layout.pages.insert", json!({"before": 5, "count": count}), false),
            ("layout.pages.insert", json!({"after": 5, "count": count, "join": false}), false),
        ]);
    }
    out.extend([
        ("layout.pages.move", json!({"pages": [first], "before": 8}), false),
        ("layout.pages.move", json!({"pages": [first], "before": 0}), false),
        ("layout.pages.move", json!({"pages": [7], "before": first}), false),
        ("layout.pages.move", json!({"pages": [7], "before": first + 1}), false),
        ("layout.pages.move", json!({"pages": [0, 7], "before": 6}), false),
        ("layout.pages.move", json!({"pages": [5, 6], "before": first}), false),
        ("layout.pages.toSpread", json!({"page": first + 1, "spread": b, "at": 0}), false),
        ("layout.pages.toSpread", json!({"page": 8, "spread": a, "at": 0}), false),
        ("layout.pages.toSpread", json!({"page": 8, "spread": a}), false),
        ("layout.pages.delete", json!({"pages": [0]}), false),
        ("layout.pages.delete", json!({"pages": [first]}), false),
        ("layout.pages.delete", json!({"pages": [first + 1, 5]}), false),
        ("layout.pages.delete", json!({"pages": [6]}), false),
        ("layout.pages.copyFromDocument", json!({"document": 1, "pages": [0], "before": first}), false),
        ("layout.pages.duplicateSpread", json!({"spread": a}), true),
        ("layout.pages.duplicateSpread", json!({"spread": a, "to": 0}), true),
        ("layout.pages.duplicateSpread", json!({"spreads": [a, b]}), true),
        ("layout.alternate.duplicate", json!({"layout": 0}), true),
        ("layout.documentShuffle", json!({"allow": true}), false),
        ("layout.documentSetup", json!({"pages": 9}), false),
        ("layout.documentSetup", json!({"pages": 6}), false),
        ("layout.documentSetup", json!({"pages": 10, "facingPages": kind == Kind::SingleSided}), false),
    ]);
    if kind == Kind::Island {
        out.extend((2..=4).map(|page| ("layout.pages.splitPage", json!({"page": page}), false)));
    }
    if kind != Kind::SingleSided {
        out.push(("layout.pages.splitSpread", json!({"spread": a}), false));
    }
    out
}

#[test]
fn objects_stay_with_their_pages_through_every_page_command() {
    for kind in KINDS {
        for shuffle in [true, false] {
            let (mut base, objects) = setup(kind);
            if !shuffle {
                base.execute("layout.documentShuffle", &json!({"allow": false})).unwrap();
            }
            let start = doc(&base).clone();
            let known: BTreeSet<PageId> = start.pages().map(|(_, _, p)| p.id).collect();
            // The document pages are copied from.
            base.execute("file.new", &json!({"pages": 1, "width": 555, "height": 400})).unwrap();
            for (id, params, copies) in commands(kind, &start) {
                let case = format!("{kind:?}, shuffle {shuffle}, {id} {params}");
                base.set_active(0);
                base.edit(|d, _| {
                    *d = start.clone();
                    Ok(())
                })
                .unwrap();
                let done = base.execute(id, &params);
                // A spread that doesn't shuffle has no place for pages moved between two of its own.
                let gap = params["before"].as_u64().and_then(|at| start.page_loc(at as usize));
                if id == "layout.pages.move" && gap.is_some_and(|(si, pi)| pi > 0 && !start.spreads[si].allow_shuffle) {
                    assert!(done.is_err() && *doc(&base) == start, "{case}: not refused, or the document changed");
                    continue;
                }
                done.unwrap_or_else(|e| panic!("{case}: {e}"));
                check_objects(doc(&base), &objects, &case);
                if copies {
                    check_copies(doc(&base), &objects, &known, &case);
                }
            }
        }
    }
}

/// Document Setup regroups the pages, which closes the gaps between them, and then gives them their
/// new width. A spread that doesn't shuffle still has its gaps then: what is in one goes with the
/// next page.
#[test]
fn objects_keep_their_place_when_document_setup_makes_every_page_narrower() {
    for kind in [Kind::Facing, Kind::RightToLeft] {
        for shuffle in [true, false] {
            for params in [json!({"width": 290}), json!({"width": 290, "pages": 10}), json!({"width": 290, "facingPages": false})] {
                let (mut s, objects) = setup(kind);
                if !shuffle {
                    s.execute("layout.documentShuffle", &json!({"allow": false})).unwrap();
                }
                s.execute("layout.documentSetup", &params).unwrap();
                let d = doc(&s);
                let case = format!("{kind:?}, shuffle {shuffle}, {params}");
                assert!(d.pages().all(|(_, _, p)| close(p.width, 290.0)), "{case}");
                let (in_kept_gap, others): (Vec<Placed>, Vec<Placed>) = objects.into_iter().partition(|o| !shuffle && o.from_next.is_some());
                check_objects(d, &others, &case);
                for o in in_kept_gap {
                    let (next, from) = o.from_next.unwrap();
                    let next = d.pages().find(|(_, _, p)| p.id == next).unwrap().2;
                    let now = d.item(ItemId(o.id)).unwrap().bounds().center().x - next.x;
                    assert!(close(now, from), "{case}: {} is at {now} of the next page, was at {from}", o.what);
                }
            }
        }
    }
}

#[test]
fn objects_go_to_another_document_with_their_pages() {
    for kind in KINDS {
        for pages in [json!([1]), json!([2]), json!([1, 2]), json!([2, 5, 6])] {
            for delete in [true, false] {
                let (mut s, objects) = setup(kind);
                s.execute("file.new", &json!({"pages": 1, "width": 555, "height": 400})).unwrap();
                s.set_active(0);
                let params = json!({"pages": pages, "document": 1, "deleteAfterMoving": delete});
                s.execute("layout.pages.moveToDocument", &params).unwrap();
                let case = format!("{kind:?}, {params}");
                check_objects(&s.documents()[0].doc, &objects, &case);
                check_copies(&s.documents()[1].doc, &objects, &BTreeSet::new(), &case);
            }
        }
    }
}

/// The page grows by 80 × 60. Its rule and the anchor move its own objects; every other object keeps
/// its distance from its page, or from the next page when it is in a gap.
#[test]
fn a_resized_page_moves_its_own_objects_only() {
    let (dw, dh) = (80.0, 60.0);
    for kind in KINDS {
        for (rule, anchor, move_by) in [("off", 0, (0.0, 0.0)), ("off", 2, (dw, 0.0)), ("off", 8, (dw, dh)), ("reCenter", 0, (dw / 2.0, dh / 2.0))] {
            for page in [1, 2, 5] {
                let (mut s, objects) = setup(kind);
                let resized = doc(&s).page(page).unwrap().clone();
                s.execute("liquid.pageRule", &json!({"rule": rule, "pages": [page + 1]})).unwrap();
                let size = json!({"pages": [page + 1], "width": resized.width + dw, "height": resized.height + dh, "anchor": anchor});
                s.execute("layout.pageSize", &size).unwrap();
                for o in &objects {
                    let case = format!("{kind:?}, rule {rule}, {size}: {}", o.what);
                    let c = doc(&s).item(ItemId(o.id)).unwrap().bounds().center();
                    let x_of = |id: PageId| doc(&s).pages().find(|(_, _, p)| p.id == id).unwrap().2.x;
                    let by = if o.page == resized.id { move_by } else { (0.0, 0.0) };
                    let (from, want) = match o.from_next.filter(|_| by.0 == 0.0) {
                        Some((next, from)) => (c.x - x_of(next), from),
                        None => (c.x - x_of(o.page), o.from.x + by.0),
                    };
                    assert!(close(from, want), "{case}: {from}, not {want}");
                    assert!(close(c.y, o.from.y + by.1), "{case}: {} down, was {}", c.y, o.from.y);
                }
            }
        }
    }
}

/// With an adjustment, what is on the other pages keeps its place there, what is on the page stays
/// on it, and what is off every page stays off.
#[test]
fn an_adjusted_page_moves_its_own_objects_only() {
    for kind in KINDS {
        for page in [1, 2, 5] {
            let (mut s, objects) = setup(kind);
            let resized = doc(&s).page(page).unwrap().clone();
            let size = json!({"pages": [page + 1], "width": resized.width + 80.0, "height": 460, "adjustLayout": true});
            s.execute("layout.pageSize", &size).unwrap();
            for o in objects.iter().filter(|o| o.what != "across the spine") {
                let case = format!("{kind:?}, {size}: {}", o.what);
                let b = doc(&s).item(ItemId(o.id)).unwrap().bounds();
                let sp = doc(&s).spreads.iter().find(|sp| sp.pages.iter().any(|p| p.id == o.page)).unwrap();
                if o.off_pages {
                    assert!(off_every_page(sp, b), "{case} is on a page");
                } else if o.page == resized.id {
                    assert_eq!(page_of(sp, b.center().x).id, o.page, "{case} is on another page");
                } else {
                    let page = sp.pages.iter().find(|p| p.id == o.page).unwrap();
                    check_place(sp, page, b, o, &case);
                }
            }
        }
    }
}

/// Smart Text Reflow adds pages in several steps. An object beside the page after them doesn't go
/// with the ones that lie under it in between.
#[test]
fn an_object_keeps_its_page_while_text_adds_pages_before_it() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "primaryTextFrame": true})).unwrap();
    let sid = doc(&s).settings.primary_story.unwrap();
    s.execute("layout.pages.insert", &json!({"after": 0, "count": 2})).unwrap();
    let rect = json!([-60.0, 50.0, -40.0, 80.0]);
    let id = ItemId(s.execute("frame.create", &json!({"spread": 1, "rect": rect})).unwrap()["id"].as_u64().unwrap());
    let page = doc(&s).page(1).unwrap().clone();
    let from = doc(&s).item(id).unwrap().bounds().center().x - page.x;
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("text.insert", &json!({"text": "Words keep coming and the page fills up quickly with them. ".repeat(1200)})).unwrap();
    let d = doc(&s);
    assert!(d.page_count() > 7, "pages were added in more than one step");
    let sp = d.spreads.iter().find(|sp| sp.items.iter().any(|it| it.id == id)).unwrap();
    let now = sp.pages.iter().find(|p| p.id == page.id).expect("the object is on the spread of its page");
    assert!(close(d.item(id).unwrap().bounds().center().x - now.x, from));
}
