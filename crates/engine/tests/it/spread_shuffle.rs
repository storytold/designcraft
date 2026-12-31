//! Islands, standalone pages, the document's shuffle setting and hidden spreads, through the
//! commands. What each page change does to spreads is tested against a model in designcraft-doc.
use designcraft_doc::{ItemId, PageId};
use designcraft_engine::Session;
use serde_json::{Value, json};

fn session(pages: usize) -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": pages})).unwrap();
    s
}

fn ids(s: &Session) -> Vec<PageId> {
    s.doc().unwrap().doc.pages().map(|(_, _, p)| p.id).collect()
}

/// (pages, shuffles, hidden) of each spread, as `document.inspect` reports them.
fn spreads(s: &mut Session) -> Vec<(usize, bool, bool)> {
    let d = s.execute("document.inspect", &json!({})).unwrap();
    let flag = |sp: &Value, key: &str| sp[key].as_bool().unwrap();
    d["spreads"].as_array().unwrap().iter().map(|sp| (sp["pages"].as_array().unwrap().len(), flag(sp, "shuffle"), flag(sp, "hidden"))).collect()
}

/// The command fails with `why` and leaves the document and its undo steps alone.
fn refused(s: &mut Session, id: &str, params: Value, why: &str) {
    let (doc, steps) = (s.doc().unwrap().doc.clone(), s.doc().unwrap().history.undo.len());
    let e = s.execute(id, &params).unwrap_err().to_string();
    assert!(e.contains(why), "{id} {params}: {e}");
    assert!(*doc == *s.doc().unwrap().doc, "{id} {params} changed the document");
    assert_eq!(s.doc().unwrap().history.undo.len(), steps, "{id} {params}: undo step");
}

#[test]
fn inserted_pages_join_an_island_up_to_ten_pages() {
    let mut s = session(6);
    s.execute("layout.spreadShuffle", &json!({"pages": [2], "allow": false})).unwrap();
    s.execute("layout.pages.insert", &json!({"after": 1, "count": 2})).unwrap();
    assert_eq!(spreads(&mut s)[..2], [(1, true, false), (4, false, false)]);
    // Next to its last page too, but not with `join` off.
    s.execute("layout.pages.insert", &json!({"after": 4})).unwrap();
    assert_eq!(spreads(&mut s)[1].0, 5);
    s.execute("layout.pages.insert", &json!({"after": 2, "join": false})).unwrap();
    assert_eq!(spreads(&mut s)[1].0, 5);
    assert_eq!(s.doc().unwrap().doc.page_count(), 10);
    s.execute("layout.pages.insert", &json!({"before": 1, "count": 5})).unwrap();
    assert_eq!(spreads(&mut s)[1], (10, false, false));
    refused(&mut s, "layout.pages.insert", json!({"after": 1}), "a spread holds at most 10 pages: this one has 10, 1 more would make 11");
}

#[test]
fn pages_added_while_the_document_does_not_shuffle_stand_alone() {
    let mut s = session(5);
    s.execute("layout.pages.toSpread", &json!({"page": 4, "spread": 1})).unwrap();
    let before = spreads(&mut s);
    s.execute("layout.documentShuffle", &json!({"allow": false})).unwrap();
    assert_eq!(spreads(&mut s).iter().map(|sp| sp.0).collect::<Vec<_>>(), before.iter().map(|sp| sp.0).collect::<Vec<_>>(), "nothing moves");
    s.execute("layout.pages.insert", &json!({})).unwrap();
    s.execute("layout.documentSetup", &json!({"pages": 8})).unwrap();
    let now = spreads(&mut s);
    assert!(now.iter().all(|sp| !sp.1), "{now:?}");
    assert_eq!(now[before.len()..], [(1, false, false); 3]);
    // A copied spread stays one spread.
    s.execute("layout.pages.duplicateSpread", &json!({"spread": 1, "atEnd": true})).unwrap();
    assert_eq!(spreads(&mut s).last(), Some(&(3, false, false)));
    // Facing pages off and on regroup the lone pages; none of them starts to shuffle.
    for facing in [false, true] {
        s.execute("layout.documentSetup", &json!({"facingPages": facing})).unwrap();
        assert!(spreads(&mut s).iter().all(|sp| !sp.1), "facing {facing}");
    }
    let r = s.execute("layout.documentShuffle", &json!({"allow": true})).unwrap();
    assert!(r["regrouped"].as_u64().unwrap() > 0);
    let now = spreads(&mut s);
    assert!(now.iter().all(|sp| sp.1 && sp.0 <= 2), "{now:?}");
}

#[test]
fn hiding_keeps_one_spread_visible_and_counts_what_changed() {
    let mut s = session(3);
    let r = s.execute("layout.spreadVisibility", &json!({"pages": [2, 3], "hidden": true})).unwrap();
    assert_eq!((&r["changed"], &r["visible"], &r["hidden"]), (&json!(1), &json!(1), &json!([1])));
    let steps = s.doc().unwrap().history.undo.len();
    let r = s.execute("layout.spreadVisibility", &json!({"spreads": [1], "hidden": true})).unwrap();
    assert_eq!(r["changed"], 0);
    assert_eq!(s.doc().unwrap().history.undo.len(), steps, "no step without a change");
    let last = "at least one spread must stay visible";
    refused(&mut s, "layout.spreadVisibility", json!({"spreads": [0, 1], "hidden": true}), last);
    refused(&mut s, "layout.pages.delete", json!({"pages": [0]}), last);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(spreads(&mut s).iter().all(|sp| !sp.2));
}

#[test]
fn malformed_page_and_spread_lists_are_refused() {
    let mut s = session(6);
    s.execute("layout.spreadShuffle", &json!({"spread": 1, "allow": false})).unwrap();
    for list in [json!([0]), json!([7]), json!([-1]), json!([1.5]), json!(["2"]), json!([]), json!(2), json!([u64::MAX])] {
        refused(&mut s, "layout.spreadVisibility", json!({"pages": list, "hidden": true}), "layout.spreadVisibility");
        refused(&mut s, "layout.spreadShuffle", json!({"pages": list, "allow": false}), "layout.spreadShuffle");
        refused(&mut s, "layout.pages.toSpread", json!({"pages": list, "spread": 1}), "layout.pages.toSpread");
    }
    refused(&mut s, "layout.pages.toSpread", json!({"pages": [1], "spread": 1, "at": 3}), "no place 3");
    refused(&mut s, "layout.pages.toSpread", json!({"pages": [1], "spread": 2}), "shuffles");
    refused(&mut s, "layout.pages.move", json!({"pages": [0], "before": 2}), "Can't insert inside a spread that does not shuffle");
    refused(&mut s, "layout.pages.splitPage", json!({"page": 1}), "page 1 is not in a spread with other pages");
    // A page named twice is one page, and the target's own pages can be among them.
    s.execute("layout.pages.toSpread", &json!({"pages": [6, 1, 6, 2], "spread": 1, "at": 2})).unwrap();
    assert!(spreads(&mut s).contains(&(4, false, false)));
}

/// Page 1 holds the primary frame and is the first of an 8-page island; the text needs more
/// pages than the island takes. They go after the island, and so must their frames.
#[test]
fn smart_text_reflow_past_a_full_island_leaves_the_pages_there_alone() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "primaryTextFrame": true})).unwrap();
    let sid = s.doc().unwrap().doc.settings.primary_story.unwrap();
    s.execute("layout.documentShuffle", &json!({"allow": false})).unwrap();
    s.execute("layout.pages.insert", &json!({"after": 0, "count": 7})).unwrap();
    let old = ids(&s);
    assert_eq!((old.len(), s.doc().unwrap().doc.spreads.len()), (8, 1));
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("text.insert", &json!({"text": "Words keep coming and the page fills up quickly with them. ".repeat(250)})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    assert!(d.page_count() > 8, "pages were added");
    let story = d.story(sid).unwrap();
    for f in story.frames.iter().skip(1) {
        let page = d.page(d.page_of_item(*f).unwrap()).unwrap().id;
        assert!(!old.contains(&page), "a frame landed on a page the document already had");
    }
}

/// Three pages copied into a 9-page island: whatever does not fit goes after it, in order.
#[test]
fn pages_copied_into_a_nearly_full_island_keep_their_order() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
    s.edit(|d, _| {
        for (abs, w) in [301.0, 302.0, 303.0].into_iter().enumerate() {
            let (si, pi) = d.page_loc(abs).unwrap();
            std::sync::Arc::make_mut(&mut d.spreads[si]).pages[pi].width = w;
        }
        Ok(())
    })
    .unwrap();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
    s.execute("layout.spreadShuffle", &json!({"spread": 0, "allow": false})).unwrap();
    s.execute("layout.pages.insert", &json!({"after": 0, "count": 8})).unwrap();
    s.execute("layout.pages.copyFromDocument", &json!({"document": 0, "pages": "all", "before": 5})).unwrap();
    let d = &s.doc().unwrap().doc;
    let copies: Vec<(usize, f64)> = d.pages().map(|(abs, _, p)| (abs, p.width)).filter(|(_, w)| (300.5..304.0).contains(w)).collect();
    assert_eq!(copies.iter().map(|(_, w)| *w).collect::<Vec<_>>(), [301.0, 302.0, 303.0]);
    assert!(copies.windows(2).all(|w| w[0].0 + 1 == w[1].0), "the copies stay together: {copies:?}");
}

/// A copied layout keeps its pages together when the document's pages don't shuffle.
#[test]
fn an_alternate_layout_keeps_its_spreads_when_pages_do_not_shuffle() {
    let mut s = session(5);
    s.execute("layout.documentShuffle", &json!({"allow": false})).unwrap();
    s.execute("layout.createAlternate", &json!({"width": 500, "height": 700})).unwrap();
    let sizes: Vec<usize> = s.doc().unwrap().doc.spreads.iter().map(|sp| sp.pages.len()).collect();
    assert_eq!(sizes, [1, 2, 2, 1, 2, 2]);
}

/// The delete half is refused, so the copy half must not have happened.
#[test]
fn moving_the_last_visible_pages_to_a_document_changes_neither() {
    let mut s = session(3);
    s.execute("layout.spreadVisibility", &json!({"pages": [2], "hidden": true})).unwrap();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.set_active(0);
    assert!(s.execute("layout.pages.moveToDocument", &json!({"pages": [0], "document": 1})).is_err());
    assert_eq!((s.documents()[0].doc.page_count(), s.documents()[1].doc.page_count()), (3, 1));
}

fn two_frames_one_hidden(lay_out_hidden: bool) -> (Session, u64, u64) {
    let mut s = session(3);
    let mut frame =
        |spread: usize| s.execute("frame.create", &json!({"spread": spread, "rect": [50, 50, 150, 150]})).unwrap()["id"].as_u64().unwrap();
    let (shown, hidden) = (frame(0), frame(1));
    s.execute("layout.spreadVisibility", &json!({"spreads": [1], "hidden": true})).unwrap();
    s.execute("edit.deselectAll", &json!({})).unwrap();
    s.windowed = true;
    s.doc_mut().unwrap().lay_out_hidden = lay_out_hidden;
    (s, shown, hidden)
}

/// With Show Hidden Spreads off, Select All then Delete must not delete what nobody sees.
#[test]
fn select_all_leaves_out_hidden_spreads_the_view_does_not_show() {
    let layer = |s: &Session| s.doc().unwrap().doc.default_layer().0;
    for on_layer in [false, true] {
        let (mut s, shown, hidden) = two_frames_one_hidden(false);
        let id = layer(&s);
        let (command, params) = if on_layer { ("layer.selectItems", json!({"id": id})) } else { ("edit.selectAll", json!({})) };
        s.execute(command, &params).unwrap();
        assert_eq!(s.doc().unwrap().selection.items, [ItemId(shown)], "layer {on_layer}");
        assert!(s.doc().unwrap().doc.item(ItemId(hidden)).is_some());
    }
}

#[test]
fn select_all_reaches_hidden_spreads_the_view_shows_and_all_without_a_window() {
    for windowed in [true, false] {
        let (mut s, ..) = two_frames_one_hidden(windowed);
        s.windowed = windowed;
        s.execute("edit.selectAll", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().selection.items.len(), 2, "windowed {windowed}");
    }
}

/// Before the first page of a spread that doesn't shuffle is a place in it; the start of the
/// document, as the Insert Pages dialog asks for it, isn't.
#[test]
fn pages_before_the_first_page_join_its_spread_and_pages_at_the_start_do_not() {
    let mut s = session(2);
    s.execute("layout.documentShuffle", &json!({"allow": false})).unwrap();
    s.execute("layout.pages.insert", &json!({"before": 0})).unwrap();
    assert_eq!(spreads(&mut s)[0].0, 2);
    s.execute("layout.pages.insert", &json!({"before": 0, "join": false})).unwrap();
    assert_eq!(spreads(&mut s).iter().map(|sp| sp.0).collect::<Vec<_>>(), [1, 2, 1]);
}

/// Splitting a hidden spread is no request to show it.
#[test]
fn splitting_a_hidden_spread_keeps_its_pages_hidden() {
    let mut s = session(5);
    s.execute("layout.spreadVisibility", &json!({"pages": [2], "hidden": true})).unwrap();
    s.execute("layout.pages.splitSpread", &json!({"page": 2})).unwrap();
    assert_eq!(s.doc().unwrap().doc.hidden_pages(), [1, 2]);
}

/// Three spreads with random gaps between their pages, as an imported file can have, and objects
/// on the pages, in the gaps and beside them; a second document; and the pages to take there.
/// An object is told apart by its height.
fn gapped(case: u64) -> (Session, Vec<usize>) {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64.wrapping_mul(case + 1);
    let mut pick = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let binding = if pick(2) == 0 { "leftToRight" } else { "rightToLeft" };
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 5, "width": 300, "height": 400, "binding": binding})).unwrap();
    if pick(2) == 0 {
        s.execute("layout.pages.toSpread", &json!({"page": 4, "spread": 1})).unwrap();
    }
    let gaps: Vec<f64> = (0..3).map(|_| pick(300) as f64).collect();
    s.edit(|d, _| {
        for sp in &mut d.spreads {
            let sp = std::sync::Arc::make_mut(sp);
            let mut across: Vec<usize> = (0..sp.pages.len()).collect();
            across.sort_by(|a, b| sp.pages[*a].x.total_cmp(&sp.pages[*b].x));
            let mut shift = 0.0;
            for (gap, i) in gaps.iter().zip(across) {
                sp.pages[i].x += shift;
                shift += gap;
            }
        }
        Ok(())
    })
    .unwrap();
    let spreads = s.doc().unwrap().doc.spreads.len() as u64;
    for height in 20..32 {
        let left = pick(1500) as f64 - 200.0;
        s.execute("frame.create", &json!({"spread": pick(spreads), "rect": [left, 10.0, left + 30.0, 10 + height]})).unwrap();
    }
    let count = 1 + pick(3);
    let pages: std::collections::BTreeSet<usize> = (0..count).map(|_| pick(5) as usize).collect();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.set_active(0);
    (s, pages.into_iter().collect())
}

/// Pages moved to another document take exactly the objects that are on them along; pages copied
/// there take a copy of the same ones.
#[test]
fn objects_in_page_gaps_go_with_one_page_to_another_document() {
    let heights = |d: &designcraft_doc::Document, on: &dyn Fn(usize) -> bool| {
        let items = d.spreads.iter().flat_map(|sp| sp.items.iter()).filter(|it| on(d.page_of_item(it.id).unwrap()));
        let mut v: Vec<u64> = items.map(|it| it.bounds().height().round() as u64).collect();
        v.sort_unstable();
        v
    };
    let every = |_: usize| true;
    let all: Vec<u64> = (20..32).collect();
    for case in 0..40 {
        for delete in [true, false] {
            let (mut s, pages) = gapped(case);
            let taken = heights(&s.documents()[0].doc, &|page| pages.contains(&page));
            let left = heights(&s.documents()[0].doc, &|page| !pages.contains(&page));
            let params = json!({"pages": pages, "document": 1, "deleteAfterMoving": delete});
            s.execute("layout.pages.moveToDocument", &params).unwrap();
            assert_eq!(heights(&s.documents()[1].doc, &every), taken, "case {case}, pages {pages:?}, delete {delete}");
            let here = heights(&s.documents()[0].doc, &every);
            assert_eq!(here, if delete { left } else { all.clone() }, "case {case}, pages {pages:?}, delete {delete}");
        }
    }
}

/// The page nearer to a gap has what is in it.
#[test]
fn an_object_in_a_gap_survives_a_move_to_another_document() {
    let mut s = session(3);
    s.edit(|d, _| {
        std::sync::Arc::make_mut(&mut d.spreads[1]).pages[1].x += 200.0;
        Ok(())
    })
    .unwrap();
    // Centre 10 pt right of page 2, 190 pt left of page 3.
    let edge = s.doc().unwrap().doc.spreads[1].pages[0].width;
    let rect = json!([edge, 50.0, edge + 20.0, 80.0]);
    let id = s.execute("frame.create", &json!({"spread": 1, "rect": rect})).unwrap()["id"].as_u64().unwrap();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.set_active(0);
    s.execute("layout.pages.moveToDocument", &json!({"pages": [1], "document": 1})).unwrap();
    let here = s.documents()[0].doc.item(ItemId(id)).is_some();
    let there: usize = s.documents()[1].doc.spreads.iter().map(|sp| sp.items.len()).sum();
    assert_eq!(usize::from(here) + there, 1, "the object is in neither document, or in both");
}

/// Insert pages with an object centred at `centre` of `spread`: it stays on its page, at its place.
fn insert_beside(mut s: Session, spread: usize, centre: f64, insert: Value, count: usize) {
    let first = s.doc().unwrap().doc.spreads[spread].pages[0].clone();
    let rect = json!([centre - 10.0, 50.0, centre + 10.0, 80.0]);
    let id = ItemId(s.execute("frame.create", &json!({"spread": spread, "rect": rect})).unwrap()["id"].as_u64().unwrap());
    let was = s.doc().unwrap().doc.page_of_item(id).unwrap();
    s.execute("layout.pages.insert", &insert).unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.page_of_item(id), Some(was + count), "the object is on another page");
    let (_, _, pg) = d.pages().find(|(_, _, p)| p.id == first.id).unwrap();
    let now = d.item(id).unwrap().bounds().center().x - pg.x;
    assert!((now - (centre - first.x)).abs() < 1e-6, "{now} from its page, was {}", centre - first.x);
}

#[test]
fn an_object_left_of_a_spread_stays_there_when_two_pages_are_inserted_before_it() {
    // [1] [2 3] -> [1] [new new] [2 3]
    insert_beside(session(3), 1, -50.0, json!({"after": 0, "count": 2}), 2);
}

#[test]
fn an_object_left_of_a_single_sided_page_stays_there_when_a_page_is_inserted_before_it() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    insert_beside(s, 1, -50.0, json!({"after": 0}), 1);
}

/// Turns page 3's spread into one with a gap before page 3 and puts an object there that hangs off
/// page 2 by more than half. → the object and the size of the pages.
fn beside_a_gap(s: &mut Session) -> (u64, f64, f64) {
    s.edit(|d, _| {
        std::sync::Arc::make_mut(&mut d.spreads[1]).pages[1].x += 200.0;
        Ok(())
    })
    .unwrap();
    let page = s.doc().unwrap().doc.spreads[1].pages[0].clone();
    // Its centre is 10 pt past page 2 and 190 pt before page 3.
    let rect = json!([page.width - 10.0, 50.0, page.width + 30.0, 90.0]);
    let id = s.execute("frame.create", &json!({"spread": 1, "rect": rect})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(s.doc().unwrap().doc.page_of_item(ItemId(id)), Some(1));
    (id, page.width, page.height)
}

#[test]
fn a_page_rule_leaves_an_object_of_the_page_across_a_gap_alone() {
    let mut s = session(3);
    let (id, w, h) = beside_a_gap(&mut s);
    s.execute("liquid.pageRule", &json!({"rule": "scale", "pages": [3]})).unwrap();
    s.execute("layout.pageSize", &json!({"pages": [3], "width": 2.0 * w, "height": 2.0 * h})).unwrap();
    let width = s.doc().unwrap().doc.item(ItemId(id)).unwrap().bounds().width();
    assert!((width - 40.0).abs() < 1e-6, "an object of page 2 was scaled with page 3: {width}");
}

/// The page's own rule and anchor place an object that hangs off it into a gap as they place the
/// rest of the page.
#[test]
fn a_page_rule_and_an_anchor_place_an_object_of_the_page_that_is_in_a_gap() {
    for scale in [true, false] {
        let mut s = session(3);
        let (id, w, h) = beside_a_gap(&mut s);
        if scale {
            s.execute("liquid.pageRule", &json!({"rule": "scale", "pages": [2]})).unwrap();
        }
        // Without a rule, the right edge stays in place.
        let anchor = if scale { 0 } else { 2 };
        s.execute("layout.pageSize", &json!({"pages": [2], "width": 2.0 * w, "height": 2.0 * h, "anchor": anchor})).unwrap();
        let d = &s.doc().unwrap().doc;
        let page = d.spreads[1].pages[0].bounds();
        let past = d.item(ItemId(id)).unwrap().bounds().center().x - page.x1;
        let want = if scale { 20.0 } else { 10.0 };
        assert!((past - want).abs() < 1e-6, "scale {scale}: {past} past the page's edge");
    }
}

/// The last visible page can't be deleted: Smart Text Reflow then leaves its empty frame there too.
#[test]
fn smart_text_reflow_leaves_the_frame_of_the_last_visible_page() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false, "primaryTextFrame": true})).unwrap();
    let sid = s.doc().unwrap().doc.settings.primary_story.unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("text.insert", &json!({"text": "Words keep coming and the page fills up quickly with them. ".repeat(250)})).unwrap();
    let count = s.doc().unwrap().doc.page_count();
    assert!(count > 1, "pages were added");
    s.execute("layout.spreadVisibility", &json!({"pages": (1..count).collect::<Vec<_>>(), "hidden": true})).unwrap();
    let frames = s.doc().unwrap().doc.story(sid).unwrap().frames.clone();
    let end = s.doc().unwrap().doc.story(sid).unwrap().text.len();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 10, "focus": end})).unwrap();
    s.execute("text.insert", &json!({"text": "."})).unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!((d.page_count(), &d.story(sid).unwrap().frames), (count, &frames));
    assert!(frames.iter().all(|f| d.item(*f).is_some()));
}
