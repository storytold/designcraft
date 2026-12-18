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
