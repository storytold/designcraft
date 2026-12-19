//! `layout.pages.insert` without a `parent` gives the new pages the parent of the page they
//! follow, [None] included, instead of always the first parent (#2788).
use designcraft_engine::Session;
use serde_json::json;

fn parents(s: &Session) -> Vec<Option<u64>> {
    s.doc().unwrap().doc.pages().map(|(_, _, p)| p.parent.map(|id| id.0)).collect()
}

#[test]
fn a_page_added_after_a_page_without_a_parent_has_none() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    let a = s.doc().unwrap().doc.parents.first().map(|p| p.id.0).unwrap();
    s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": null})).unwrap();
    assert_eq!(parents(&s), [Some(a), None]);
    // As the Pages panel's Create new page button does: after the current page, no parent.
    s.execute("layout.pages.insert", &json!({"after": 1, "count": 1})).unwrap();
    assert_eq!(parents(&s), [Some(a), None, None], "the new page continues the page it follows");
    s.execute("layout.pages.insert", &json!({"after": 0, "count": 1})).unwrap();
    assert_eq!(parents(&s), [Some(a), Some(a), None, None]);
}

#[test]
fn pages_inserted_at_the_start_take_the_first_page_s_parent() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    let a = s.doc().unwrap().doc.parents.first().map(|p| p.id.0).unwrap();
    s.execute("layout.pages.applyParent", &json!({"pages": [0], "parent": null})).unwrap();
    s.execute("layout.pages.insert", &json!({"before": 0, "count": 1})).unwrap();
    assert_eq!(parents(&s), [None, None, Some(a)]);
}

#[test]
fn a_parent_given_still_wins() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("layout.pages.applyParent", &json!({"pages": [0], "parent": null})).unwrap();
    let a = s.doc().unwrap().doc.parents.first().map(|p| p.id.0).unwrap();
    s.execute("layout.pages.insert", &json!({"after": 0, "count": 1, "parent": a})).unwrap();
    assert_eq!(parents(&s), [None, Some(a)]);
}

#[test]
fn inserting_a_page_with_a_parent_applies_the_parent_page_size() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "facingPages": true, "width": 612.0, "height": 792.0})).unwrap();
    // Locally resize page 1 so its size differs from both the document and B-Parent.
    s.execute("layout.pageSize", &json!({"pages": [1], "width": 500.0, "height": 650.0})).unwrap();
    let b = s.execute("layout.parents.new", &json!({"prefix": "B", "width": 300.0, "height": 420.0})).unwrap()["id"].as_u64().unwrap();
    // Give B-Parent distinct left and right page sizes.
    s.execute("layout.parentPageSize", &json!({"parent": b, "page": 1, "width": 360.0, "height": 480.0})).unwrap();

    // Inserting two facing pages after page 1 puts them on left (page 2) and right (page 3).
    s.execute("layout.pages.insert", &json!({"after": 0, "count": 2, "parent": b})).unwrap();
    let d = &s.doc().unwrap().doc;
    let sizes: Vec<(f64, f64)> = (0..d.page_count()).map(|i| d.page(i).map(|p| (p.width, p.height)).unwrap()).collect();
    assert_eq!(sizes, vec![(500.0, 650.0), (300.0, 420.0), (360.0, 480.0)]);
    d.check().unwrap();

    // Undo restores the single resized page.
    s.execute("edit.undo", &json!({})).unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.page_count(), 1);
    assert_eq!(d.page(0).map(|p| (p.width, p.height)), Some((500.0, 650.0)));
}

#[test]
fn duplicate_spread_keeps_neighbor_items_aligned_when_source_differs_from_parent() {
    // LTR: spread 0 has page 1 resized to 500 while A-Parent stays 612; page 2 holds an item at x=80.
    // Duplicating spread 0 pairs the copy with page 2 on spread 1 and restores width 500.
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": true, "width": 612.0, "height": 792.0})).unwrap();
    s.execute("layout.pageSize", &json!({"pages": [1], "width": 500.0})).unwrap();
    let item = s.execute("frame.create", &json!({"spread": 1, "rect": [80.0, 100.0, 140.0, 150.0]})).unwrap()["id"].as_u64().unwrap();
    s.execute("layout.pages.duplicateSpread", &json!({"spread": 0})).unwrap();

    let d = &s.doc().unwrap().doc;
    assert_eq!(d.page_count(), 3);
    assert_eq!(d.page(1).map(|p| p.width), Some(500.0), "copied page restores source width");
    let neighbor_x = d.page(2).unwrap().x;
    assert!((neighbor_x - 500.0).abs() < 1e-6);
    let item_x = d.item(designcraft_doc::ItemId(item)).unwrap().bounds().x0;
    assert!((item_x - neighbor_x - 80.0).abs() < 1e-6, "neighbor item keeps offset 80, got {}", item_x - neighbor_x);
    d.check().unwrap();

    // RTL: single-page spread starting at page 2 (Right); duplicating pairs the copy to its left
    // on the same spread and restores width 500.
    let mut rtl = Session::new();
    rtl.execute("file.new", &json!({"pages": 1, "facingPages": true, "binding": "rightToLeft", "startPage": 2, "width": 612.0, "height": 792.0}))
        .unwrap();
    rtl.execute("layout.pageSize", &json!({"pages": [1], "width": 500.0})).unwrap();
    let orig = rtl.execute("frame.create", &json!({"spread": 0, "rect": [80.0, 100.0, 140.0, 150.0]})).unwrap()["id"].as_u64().unwrap();
    rtl.execute("layout.pages.duplicateSpread", &json!({"spread": 0})).unwrap();

    let d = &rtl.doc().unwrap().doc;
    let orig_x = d.page(0).unwrap().x;
    assert!((orig_x - 500.0).abs() < 1e-6);
    let orig_item_x = d.item(designcraft_doc::ItemId(orig)).unwrap().bounds().x0;
    assert!((orig_item_x - orig_x - 80.0).abs() < 1e-6, "original RTL item keeps offset 80, got {}", orig_item_x - orig_x);
    d.check().unwrap();
}

#[test]
fn data_merge_keeps_existing_items_aligned_on_rtl_facing_pages_with_resized_template() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": true, "binding": "rightToLeft", "width": 612.0, "height": 792.0})).unwrap();
    s.execute("layout.pageSize", &json!({"pages": [1, 2], "width": 500.0})).unwrap();
    let orig = s.execute("frame.create", &json!({"spread": 1, "rect": [80.0, 100.0, 140.0, 150.0]})).unwrap()["id"].as_u64().unwrap();
    s.execute("data.merge", &json!({"rows": [{"name": "A"}, {"name": "B"}], "perPage": "single"})).unwrap();

    let d = &s.doc().unwrap().doc;
    assert_eq!(d.page_count(), 4);
    assert_eq!(d.page(2).map(|p| p.width), Some(500.0));
    let page1_x = d.page(1).unwrap().x;
    assert!((page1_x - 500.0).abs() < 1e-6, "existing RTL right page sits beside restored width-500 left page");
    let item_x = d.item(designcraft_doc::ItemId(orig)).unwrap().bounds().x0;
    assert!((item_x - page1_x - 80.0).abs() < 1e-6, "first record item keeps offset 80, got {}", item_x - page1_x);
    d.check().unwrap();
}

#[test]
fn create_alternate_layout_keeps_items_aligned_on_rtl_facing_pages_with_resized_source() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3, "facingPages": true, "binding": "rightToLeft", "width": 612.0, "height": 792.0})).unwrap();
    s.execute("layout.pageSize", &json!({"pages": [1, 2, 3], "width": 500.0})).unwrap();
    // Spread 1 in RTL holds page 2 (Right, x=500) and page 3 (Left, x=0).
    let page2_x = s.doc().unwrap().doc.page(1).unwrap().x;
    s.execute("frame.create", &json!({"spread": 1, "rect": [page2_x + 80.0, 100.0, page2_x + 140.0, 150.0]})).unwrap();
    s.execute("layout.createAlternate", &json!({"name": "Alt", "width": 500.0, "height": 792.0, "rule": "off"})).unwrap();

    let d = &s.doc().unwrap().doc;
    assert_eq!(d.page_count(), 6);
    let (si, pi) = d.page_loc(4).unwrap();
    let alt_page2_x = d.spreads[si].pages[pi].x;
    assert!((alt_page2_x - 500.0).abs() < 1e-6);
    let copied = d.spreads[si].items.first().expect("copied item on alternate spread");
    assert!(
        (copied.bounds().x0 - alt_page2_x - 80.0).abs() < 1e-6,
        "alternate layout item keeps offset 80, got {}",
        copied.bounds().x0 - alt_page2_x
    );
    d.check().unwrap();
}

#[test]
fn inserting_without_changing_parent_keeps_alternate_layout_and_resized_page_size() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 612.0, "height": 792.0})).unwrap();
    s.execute("layout.pageSize", &json!({"pages": [1], "width": 500.0, "height": 650.0})).unwrap();
    s.execute("layout.createAlternate", &json!({"name": "Tablet H", "width": 1024.0, "height": 768.0, "rule": "off"})).unwrap();

    // Add Page after the alternate-layout page (no `parent` -> continues A-Parent): keeps 1024x768.
    s.execute("layout.pages.insert", &json!({"after": 1, "count": 1})).unwrap();
    assert_eq!(s.doc().unwrap().doc.page(2).map(|p| (p.width, p.height)), Some((1024.0, 768.0)));

    // Add Page after the locally resized first page (no `parent` -> continues A-Parent): keeps 500x650.
    s.execute("layout.pages.insert", &json!({"after": 0, "count": 1})).unwrap();
    assert_eq!(s.doc().unwrap().doc.page(1).map(|p| (p.width, p.height)), Some((500.0, 650.0)));

    // Choosing a different parent after the alternate-layout page still applies that parent's size.
    let b = s.execute("layout.parents.new", &json!({"prefix": "B", "width": 320.0, "height": 480.0})).unwrap()["id"].as_u64().unwrap();
    s.execute("layout.pages.insert", &json!({"after": 3, "count": 1, "parent": b})).unwrap();
    assert_eq!(s.doc().unwrap().doc.page(4).map(|p| (p.width, p.height)), Some((320.0, 480.0)));
    s.doc().unwrap().doc.check().unwrap();
}
