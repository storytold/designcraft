//! Smart Text Reflow in a document that has blank pages after the primary story: when it adds or
//! removes pages for the story, the document ends where the story ends (#5109).

use std::sync::Arc;

use designcraft_doc::{Document, PageId, StoryId};
use designcraft_engine::{Session, cmd::base64_encode, compose};
use serde_json::{Value, json};

const SENTENCE: &str = "Words keep coming and the page fills up quickly with them. ";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn doc(s: &Session) -> &Arc<Document> {
    &s.doc().unwrap().doc
}

/// A 6 x 9 in document with a primary text frame on its one page, then `blank` pages added by hand.
fn book(facing: bool, blank: usize) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"width": 432, "height": 648, "pages": 1, "facingPages": facing, "primaryTextFrame": true}));
    if blank > 0 {
        run(&mut s, "layout.pages.insert", json!({"after": 0, "count": blank}));
    }
    s
}

fn story(s: &Session) -> StoryId {
    doc(s).settings.primary_story.unwrap()
}

/// The pages after the first, which were added by hand.
fn hand_made(s: &Session) -> Vec<PageId> {
    doc(s).pages().skip(1).map(|(_, _, p)| p.id).collect()
}

/// Those of `pages` the document still has, in its order.
fn left_of(s: &Session, pages: &[PageId]) -> Vec<PageId> {
    doc(s).pages().map(|(_, _, p)| p.id).filter(|id| pages.contains(id)).collect()
}

fn select(s: &mut Session, from: usize, to: usize) {
    let sid = story(s).0;
    run(s, "text.select", json!({"story": sid, "anchor": from, "focus": to}));
}

fn type_text(s: &mut Session, sentences: usize) {
    select(s, 0, 0);
    run(s, "text.insert", json!({"text": SENTENCE.repeat(sentences)}));
}

fn place_text(s: &mut Session, sentences: usize) {
    select(s, 0, 0);
    let bytes = base64_encode(SENTENCE.repeat(sentences).as_bytes());
    run(s, "file.place", json!({"name": "book.txt", "base64": bytes}));
}

/// All the text is set, and the document's last page holds the end of it.
fn assert_ends_with_story(s: &Session, case: &str) {
    let (d, sid) = (doc(s), story(s));
    let cs = compose::compose_story(d, sid, &Default::default());
    assert!(!cs.is_overset(), "{case}: the story fits");
    let frames = &d.story(sid).unwrap().frames;
    let end = frames.iter().rev().find(|f| cs.frame(**f).is_some_and(|ft| !ft.range.is_empty())).unwrap_or(&frames[0]);
    assert_eq!(d.page_of_item(*end).map(|p| p + 1), Some(d.page_count()), "{case}: no page after the story");
    d.check().unwrap();
}

#[test]
fn text_that_adds_pages_leaves_no_blank_ones_after_it() {
    for facing in [false, true] {
        for (how, flow) in [("insert", type_text as fn(&mut Session, usize)), ("place", place_text)] {
            let case = format!("{how}, facing {facing}");
            let mut plain = book(facing, 0);
            flow(&mut plain, 320);
            let mut s = book(facing, 4);
            let before = doc(&s).clone();
            let steps = s.doc().unwrap().history.undo.len();
            select(&mut s, 0, 0);
            flow(&mut s, 320);
            assert!(doc(&plain).page_count() > before.page_count(), "{case}: the story needs more pages than there were");
            assert_eq!(doc(&s).page_count(), doc(&plain).page_count(), "{case}: as many pages as the story needs");
            assert_ends_with_story(&s, &case);
            // One undo takes back the text and every change of pages.
            assert_eq!(s.doc().unwrap().history.undo.len(), steps + 1, "{case}");
            run(&mut s, "edit.undo", json!({}));
            assert!(Arc::ptr_eq(doc(&s), &before), "{case}: undo");
        }
    }
}

#[test]
fn text_that_gives_pages_back_leaves_no_blank_ones_after_it() {
    for facing in [false, true] {
        let mut s = book(facing, 0);
        type_text(&mut s, 320);
        // Blank pages in the middle of the story and after it.
        let count = doc(&s).page_count();
        run(&mut s, "layout.pages.insert", json!({"after": 2, "count": 1}));
        run(&mut s, "layout.pages.insert", json!({"after": count, "count": 2}));
        assert_eq!(doc(&s).page_count(), count + 3, "pages added by hand stay while the story is as it was");
        let before = doc(&s).clone();
        let end = before.story(story(&s)).unwrap().len();
        select(&mut s, SENTENCE.len() * 10, end);
        run(&mut s, "text.delete", json!({}));
        assert_ends_with_story(&s, &format!("facing {facing}"));
        run(&mut s, "edit.undo", json!({}));
        assert!(Arc::ptr_eq(doc(&s), &before));
    }
}

/// The second of four pages added by hand is set up in some way: it stays with the one before it,
/// and the blank ones after it go.
#[test]
fn a_page_someone_set_up_stays_when_text_adds_pages() {
    type SetUp = fn(&mut Session);
    let cases: [(&str, SetUp); 4] = [
        ("object", |s| {
            run(s, "frame.create", json!({"spread": 2, "rect": [100, 100, 200, 200], "content": "unassigned"}));
        }),
        ("guide", |s| {
            run(s, "guide.add", json!({"spread": 2, "page": 0, "orientation": "horizontal", "position": 100}));
        }),
        ("parent", |s| {
            let id = run(s, "layout.parents.new", json!({"prefix": "B", "name": "Back"}))["id"].clone();
            run(s, "layout.pages.applyParent", json!({"pages": [2], "parent": id}));
        }),
        ("color label", |s| {
            run(s, "layout.pages.colorLabel", json!({"pages": [2], "color": "Red"}));
        }),
    ];
    for (name, set_up) in cases {
        let mut s = book(false, 4);
        let pages = hand_made(&s);
        set_up(&mut s);
        type_text(&mut s, 320);
        assert_eq!(left_of(&s, &pages), pages[..2], "{name}");
        doc(&s).check().unwrap();
    }
}

/// An object beside a page belongs to it, also when the pages added before it move the page to the
/// other side of its spread and the object lies over the page next to it meanwhile.
#[test]
fn a_page_with_an_object_beside_it_stays_when_text_adds_pages() {
    let mut sides = Vec::new();
    for sentences in [100, 160, 220, 280, 340] {
        let mut s = book(true, 2);
        let pages = hand_made(&s);
        let id = run(&mut s, "frame.create", json!({"spread": 1, "rect": [-60, 50, -40, 80], "content": "unassigned"}))["id"].as_u64().unwrap();
        type_text(&mut s, sentences);
        assert_eq!(left_of(&s, &pages), pages[..1], "{sentences} sentences");
        assert!(doc(&s).item(designcraft_doc::ItemId(id)).is_some());
        sides.push(doc(&s).pages().find(|(_, _, p)| p.id == pages[0]).unwrap().2.side);
    }
    assert!(sides.iter().any(|side| *side != sides[0]), "the page landed on both sides: {sides:?}");
}

/// Every page of a new document has a primary frame, and those after the text are empty. A page
/// added by hand after them is not taken away by the command that adds it, nor by one that leaves
/// the text alone.
#[test]
fn a_page_added_by_hand_stays_while_the_text_is_as_it_was() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({"pages": 3, "facingPages": false, "primaryTextFrame": true}));
    run(&mut s, "layout.pages.insert", json!({"after": 2, "count": 1}));
    let count = doc(&s).page_count();
    assert_eq!(count, 4);
    run(&mut s, "frame.create", json!({"spread": 0, "rect": [0, 0, 20, 20], "content": "unassigned"}));
    assert_eq!(doc(&s).page_count(), count);
}

/// An object that reaches from one page onto the next shows on both: the page it isn't counted to
/// is not blank.
#[test]
fn a_page_an_object_reaches_onto_stays_when_text_adds_pages() {
    let mut facing = 0;
    for sentences in [100, 160, 220, 280, 340] {
        let mut s = book(true, 3);
        let pages = hand_made(&s);
        // Most of it on the left page, the rest on the right one.
        run(&mut s, "frame.create", json!({"spread": 1, "rect": [100, 100, 500, 300], "content": "unassigned"}));
        type_text(&mut s, sentences);
        let together = doc(&s).spreads.iter().any(|sp| pages[..2].iter().all(|id| sp.pages.iter().any(|p| p.id == *id)));
        if together {
            facing += 1;
            assert_eq!(left_of(&s, &pages), pages[..2], "{sentences} sentences");
        }
        assert!(left_of(&s, &pages).contains(&pages[0]), "{sentences} sentences");
    }
    assert!(facing > 0, "the two pages still face each other in some case");
}

/// A section that starts after the story is not the story's, as an alternate layout isn't: its
/// pages and those before them stay.
#[test]
fn the_pages_of_a_later_section_stay_when_text_adds_pages() {
    let mut s = book(false, 4);
    let pages = hand_made(&s);
    run(&mut s, "layout.section", json!({"page": 3, "style": "lowerRoman"}));
    type_text(&mut s, 320);
    assert_eq!(left_of(&s, &pages), pages);
}
