//! The session's one composition cache lets go of a document's compositions when it is closed or
//! replaced, and keeps what the other open documents still use.

use std::sync::Arc;

use designcraft_doc::build::NewDocument;
use designcraft_doc::{Document, ParaFormat, SpreadRef, StoryId};
use serde_json::json;

use crate::{DocState, Session};

/// A threaded story over `pages` pages. `pad` single-frame stories come first, so the story's id
/// differs between documents built with different `pad` (ids are counted per document).
fn document(pages: usize, pad: usize) -> (Document, StoryId) {
    let mut d = Document::new(&NewDocument { pages, ..Default::default() });
    let lid = d.default_layer();
    let rect = d.spreads[0].pages[0].margin_rect();
    for _ in 0..pad {
        d.add_text_frame(SpreadRef::Doc(0), rect, lid, "pad", ParaFormat::default()).unwrap();
    }
    let text = "Lorem ipsum dolor sit amet, consectetur adipiscing elit sed do eiusmod tempor. ".repeat(40 * pages);
    let mut prev = None;
    let mut story = None;
    for abs in 0..pages {
        let (si, pi) = d.page_loc(abs).unwrap();
        let rect = d.spreads[si].pages[pi].margin_rect();
        let (fid, sid) = d.add_text_frame(SpreadRef::Doc(si), rect, lid, if abs == 0 { &text } else { "" }, ParaFormat::default()).unwrap();
        if let Some(p) = prev {
            d.thread(p, fid).unwrap();
        }
        prev = Some(fid);
        story.get_or_insert(sid);
    }
    (d, story.unwrap())
}

/// Open `n` documents, each with its story composed in the session's cache. Returns their
/// story ids, in the order opened.
fn open_composed(s: &mut Session, n: usize) -> Vec<StoryId> {
    (0..n)
        .map(|k| {
            let (d, sid) = document(4, k);
            s.add_document(DocState::new(d, None));
            s.cache.get(&s.doc().unwrap().doc, sid, None);
            sid
        })
        .collect()
}

#[test]
fn closing_a_document_releases_its_compositions_and_only_those() {
    let mut s = Session::new();
    let sids = open_composed(&mut s, 3);
    assert!(sids[0] != sids[1] && sids[1] != sids[2], "ids differ, so the entries sit side by side");
    let (held, bytes) = (s.cache.len(), s.cache.approx_bytes());
    assert!(held >= 3 && bytes > 0);

    // Document 1 in the middle: its entry goes, the others' stay and still answer from the cache.
    let before: Vec<_> = [0, 2].map(|i| (s.docs[i].doc.clone(), s.cache.get(&s.docs[i].doc, sids[i], None))).into();
    s.close_document(1);
    assert!(s.cache.len() < held && s.cache.approx_bytes() < bytes, "the closed document's composition is released");
    for (k, (doc, composed)) in before.iter().enumerate() {
        let sid = sids[[0, 2][k]];
        assert!(Arc::ptr_eq(composed, &s.cache.get(doc, sid, None)), "document {k}'s composition is still a hit");
    }

    let after_one = s.cache.approx_bytes();
    s.close_document(0);
    assert!(s.cache.approx_bytes() < after_one);
    s.close_document(0);
    assert_eq!((s.cache.len(), s.cache.approx_bytes()), (0, 0), "nothing is held once every document is closed");
}

#[test]
fn an_edited_document_keeps_its_previous_composition_when_another_closes() {
    let mut s = Session::new();
    let sids = open_composed(&mut s, 2);
    // Edit document 1: its entry moves on and the composition before the edit becomes `previous`.
    s.execute("text.select", &json!({"story": sids[1].0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("text.insert", &json!({"text": "x"})).unwrap();
    let old = s.docs[1].history.undo.last().unwrap().doc.clone();
    let doc = s.docs[1].doc.clone();
    s.cache.get(&doc, sids[1], None);
    assert!(s.cache.composed_for(&old, sids[1]).is_some(), "the state before the edit is held for the repaint");
    s.close_document(0);
    assert!(s.cache.composed_for(&old, sids[1]).is_some(), "closing another document keeps it");
    assert!(s.cache.composed_for(&doc, sids[1]).is_some());
}

#[test]
fn reverting_a_document_releases_the_compositions_of_the_state_it_replaced() {
    let dir = std::env::temp_dir().join(format!("dc-cache-revert-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("doc.designcraft");
    let mut s = Session::new();
    let (d, sid) = document(4, 0);
    s.add_document(DocState::new(d, None));
    s.execute("file.saveAs", &json!({"path": path.to_str().unwrap()})).unwrap();
    // An edit makes the document differ from the file; the cache holds its two latest states.
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("text.insert", &json!({"text": "x"})).unwrap();
    s.cache.get(&s.doc().unwrap().doc, sid, None);
    assert!(s.cache.approx_bytes() > 0);
    s.execute("file.revert", &json!({})).unwrap();
    assert_eq!(s.cache.approx_bytes(), 0, "the replaced document's compositions are gone");
    let _ = std::fs::remove_dir_all(&dir);
}

/// What one composition of the test story weighs, measured in a cache of its own.
fn unit() -> usize {
    let (d, sid) = document(4, 0);
    let c = designcraft_compose::Cache::new();
    c.get(&d, sid, None);
    c.approx_bytes()
}

#[test]
fn a_reflow_hold_keeps_its_composition_when_another_document_closes() {
    let mut s = Session::new();
    let sids = open_composed(&mut s, 2);
    s.execute("text.select", &json!({"story": sids[1].0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("text.insert", &json!({"text": "x"})).unwrap();
    // The state before the edit is held only by the hold: nothing else of document 1 shares its story.
    let held = s.docs[1].history.undo.last().unwrap().doc.clone();
    s.docs[1].history.undo.clear();
    s.docs[1].saved_doc = s.docs[1].doc.clone();
    s.docs[1].reflow_holds.push(held.clone());
    let composed = s.cache.get(&held, sids[1], None);
    s.close_document(0);
    assert!(Arc::ptr_eq(&composed, &s.cache.get(&held, sids[1], None)), "the held state is still a hit");
}

#[test]
fn save_as_neither_leaks_nor_drops_what_the_document_needs() {
    let dir = std::env::temp_dir().join(format!("dc-cache-saveas-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Session::new();
    let sids = open_composed(&mut s, 2);
    // Document 1 is active. Save it under a name (its title and path change).
    s.execute("file.saveAs", &json!({"path": dir.join("renamed.designcraft").to_str().unwrap()})).unwrap();
    let doc = s.docs[1].doc.clone();
    let composed = s.cache.get(&doc, sids[1], None);
    let other = s.cache.get(&s.docs[0].doc.clone(), sids[0], None);
    s.release_cache();
    let live = designcraft_compose::Cache::new();
    // Saving composed every story of the saved document (its small pad story too).
    for d in &s.docs {
        for (sid, _) in &d.doc.stories {
            live.get(&d.doc, *sid, None);
        }
    }
    assert!(s.cache.len() <= live.len(), "no composition beyond the open documents' stories");
    assert_eq!(s.cache.approx_bytes(), live.approx_bytes(), "what is held is what the two open documents need");
    assert!(Arc::ptr_eq(&composed, &s.cache.get(&doc, sids[1], None)), "the saved document's composition is still a hit");
    assert!(Arc::ptr_eq(&other, &s.cache.get(&s.docs[0].doc.clone(), sids[0], None)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn closing_frees_exactly_what_the_closed_document_alone_held() {
    // Documents 0 and 1 share a story id (so one entry, and the other's composition as its
    // previous one); document 2 has an id of its own.
    let open = |s: &mut Session| {
        for pad in [0, 0, 2] {
            let (d, sid) = document(4, pad);
            s.add_document(DocState::new(d, None));
            s.cache.get(&s.doc().unwrap().doc, sid, None);
        }
    };
    let u = unit();

    let mut s = Session::new();
    open(&mut s);
    assert_eq!(s.cache.approx_bytes(), 3 * u, "two entries and the replaced composition");
    // The document whose composition was replaced holds nothing now but the previous one.
    s.close_document(0);
    assert_eq!(s.cache.approx_bytes(), 2 * u);
    s.close_document(1);
    assert_eq!(s.cache.approx_bytes(), u, "the document with its own id is left");

    let mut s = Session::new();
    open(&mut s);
    // The document that owns the shared entry: its entry goes, the other's composition stays.
    s.close_document(1);
    assert_eq!(s.cache.approx_bytes(), 2 * u);
    s.close_document(1);
    assert_eq!(s.cache.approx_bytes(), u, "the shared id's remaining composition");
    s.close_document(0);
    assert_eq!(s.cache.approx_bytes(), 0);
}

fn compose_preview_text(s: &mut Session) -> (Arc<Document>, StoryId) {
    s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text", "text": "preview"})).unwrap();
    let doc = s.doc().unwrap().doc.clone();
    let sid = *doc.stories.iter().next().unwrap().0;
    s.cache.get(&doc, sid, None);
    (doc, sid)
}

fn undo_preview_text(s: &mut Session) -> (Arc<Document>, StoryId) {
    let (doc, sid) = compose_preview_text(s);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(!s.doc().unwrap().is_dirty());
    assert!(s.cache.composed_for(&doc, sid).is_some(), "redo still owns the composed story");
    (doc, sid)
}

#[test]
fn replacing_the_only_preview_releases_its_redo() {
    let mut s = Session::new();
    let uid = s.preview_new_document(&json!({"pages": 1})).unwrap();
    undo_preview_text(&mut s);
    assert_ne!(s.preview_new_document(&json!({"pages": 2})).unwrap(), uid);
    assert_eq!(s.docs.len(), 1);
    assert_eq!((s.cache.len(), s.cache.approx_bytes()), (0, 0));
}

#[test]
fn replacing_a_preview_keeps_an_edited_tab() {
    replace_with_survivor(None);
}

#[test]
fn replacing_a_preview_keeps_a_saved_tab() {
    let path = std::env::temp_dir().join(format!("dc-cache-preview-{}.designcraft", std::process::id()));
    replace_with_survivor(Some(&path));
    let _ = std::fs::remove_file(path);
}

fn replace_with_survivor(path: Option<&std::path::Path>) {
    let mut s = Session::new();
    let first = s.preview_new_document(&json!({})).unwrap();
    let (_, sid) = compose_preview_text(&mut s);
    if let Some(path) = path {
        s.execute("file.saveAs", &json!({"path": path})).unwrap();
        assert!(!s.doc().unwrap().is_dirty());
    } else {
        assert!(s.doc().unwrap().is_dirty());
    }
    let live = s.doc().unwrap().doc.clone();
    let composed = s.cache.get(&live, sid, None);
    let preview = s.preview_new_document(&json!({"pages": 1})).unwrap();
    assert_eq!(s.docs.len(), 2);
    let (discarded, story) = undo_preview_text(&mut s);
    assert!(s.preview_new_document(&json!({"width": 0})).is_err());
    assert!(s.cache.composed_for(&discarded, story).is_some());
    assert_ne!(s.preview_new_document(&json!({"pages": 2})).unwrap(), preview);
    assert_eq!((s.docs.len(), s.docs[0].uid), (2, first));
    assert!(Arc::ptr_eq(&composed, &s.cache.composed_for(&s.docs[0].doc, sid).unwrap()));
    assert!(s.cache.composed_for(&discarded, story).is_none());
}

#[test]
fn keeping_a_clean_preview_releases_the_redo_it_discards() {
    let mut s = Session::new();
    let uid = s.preview_new_document(&json!({})).unwrap();
    let (discarded, sid) = undo_preview_text(&mut s);
    assert_eq!(s.keep_new_document_preview(), Some(0));
    assert_eq!(s.doc().unwrap().uid, uid);
    assert!(s.cache.composed_for(&discarded, sid).is_none());
}

#[test]
fn ending_the_only_preview_isolates_late_render_jobs() {
    let mut s = Session::new();
    let uid = s.preview_new_document(&json!({})).unwrap();
    let (doc, sid) = undo_preview_text(&mut s);
    let render = s.cache.clone();
    assert_eq!(s.end_new_document_preview(), Some(uid));
    render.get(&doc, sid, None);
    assert!(s.cache.is_empty());
}

fn roll_back_added_document(s: &mut Session) {
    let (doc, sid) = document(1, 2);
    let mut composed = false;
    let result = s.guarded("test.addThenPanic", |s| {
        s.add_document(DocState::new(doc, None));
        s.cache.get(&s.doc().unwrap().doc, sid, None);
        composed = true;
        panic!("after composing the added document");
    });
    assert!(composed && result.is_err());
}

#[test]
fn rollback_releases_only_the_added_documents_composition() {
    let mut s = Session::new();
    let sid = open_composed(&mut s, 1)[0];
    let doc = s.doc().unwrap().doc.clone();
    let composed = s.cache.get(&doc, sid, None);
    let before = (s.cache.len(), s.cache.approx_bytes());
    roll_back_added_document(&mut s);
    assert_eq!(s.docs.len(), 1);
    assert!(Arc::ptr_eq(&composed, &s.cache.composed_for(&s.doc().unwrap().doc, sid).unwrap()));
    assert_eq!((s.cache.len(), s.cache.approx_bytes()), before);
}

#[test]
fn rollback_to_an_empty_session_retires_the_cache() {
    let mut s = Session::new();
    let render = s.cache.clone();
    roll_back_added_document(&mut s);
    assert!(s.docs.is_empty());
    assert_eq!((s.cache.len(), s.cache.approx_bytes()), (0, 0));
    assert!(!Arc::ptr_eq(&render, &s.cache));
}

#[test]
fn a_previous_composition_keeps_its_story_address_taken() {
    let mut s = Session::new();
    let sids = open_composed(&mut s, 2);
    let old = s.docs[1].doc.stories.get(&sids[1]).unwrap().clone();
    // Edit and recompose: the composition of `old` becomes `previous`.
    s.execute("text.select", &json!({"story": sids[1].0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("text.insert", &json!({"text": "x"})).unwrap();
    s.cache.get(&s.docs[1].doc, sids[1], None);
    // No document holds `old` any more, as when the undo limit drops its state.
    s.docs[1].history.undo.clear();
    s.docs[1].saved_doc = s.docs[1].doc.clone();
    // The release matches `previous` by address: the cache has to keep that address from going to
    // a later story (the weak reference), without keeping the story itself.
    assert_eq!((Arc::strong_count(&old), Arc::weak_count(&old)), (1, 1), "only the test holds the story, the cache its address");
    let held = s.cache.len();
    s.release_cache();
    assert_eq!(s.cache.len(), held - 1, "the composition of the dropped version is released");
    assert_eq!(Arc::weak_count(&old), 0, "and so is its address");
}

#[test]
fn closing_a_document_forgets_the_variables_read_from_its_stories() {
    let mut s = Session::new();
    let sids = open_composed(&mut s, 2);
    let closed = s.docs[1].doc.stories.get(&sids[1]).unwrap().clone();
    assert_eq!(Arc::weak_count(&closed), 1, "composing it read its variables");
    s.close_document(1);
    assert_eq!((Arc::strong_count(&closed), Arc::weak_count(&closed)), (1, 0), "nothing of the closed document's story is kept");
}
