//! Undo history is bounded in bytes across the session, not only in steps: an edit copies the
//! whole story it changes, so typing in a book-length story must not keep one copy per key.

use designcraft_doc::build::NewDocument;
use designcraft_doc::{Document, ParaFormat, SpreadRef, StoryId};
use serde_json::{Value, json};

use crate::{DocState, Session};

/// A document with one story of `paras` short paragraphs, and the caret at its start.
fn big_doc(paras: usize) -> (Document, StoryId) {
    let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
    let layer = d.default_layer();
    let rect = d.spreads[0].pages[0].margin_rect();
    let text = (0..paras).map(|i| format!("paragraph {i}")).collect::<Vec<_>>().join("\n");
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), rect, layer, &text, ParaFormat::default()).unwrap();
    (d, sid)
}

fn open(s: &mut Session, paras: usize) -> StoryId {
    let (d, sid) = big_doc(paras);
    s.add_document(DocState::new(d, None));
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    sid
}

fn type_keys(s: &mut Session, n: usize) {
    for _ in 0..n {
        s.execute("text.insert", &json!({"text": "x"})).unwrap();
    }
}

fn text(s: &Session, sid: StoryId) -> String {
    s.active().unwrap().doc.story(sid).unwrap().text.clone()
}

fn story_bytes(s: &Session, sid: StoryId) -> usize {
    s.active().unwrap().doc.story(sid).unwrap().owned_bytes()
}

#[test]
fn typing_in_a_large_story_keeps_the_history_within_the_budget() {
    let mut s = Session::new();
    let sid = open(&mut s, 300);
    let one = story_bytes(&s, sid);
    s.history_budget = 5 * one;
    type_keys(&mut s, 40);
    assert!(s.history_bytes() <= s.history_budget, "{} > {}", s.history_bytes(), s.history_budget);
    let kept = s.active().unwrap().history.undo.len();
    assert!((2..40).contains(&kept), "the newest steps stay, the oldest go: {kept}");
    // The steps that stayed undo exactly.
    for k in 1..=kept {
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(text(&s, sid).matches('x').count(), 40 - k);
    }
    assert!(s.execute("edit.undo", &json!({})).is_err(), "nothing older was kept");
}

#[test]
fn a_budget_that_is_not_reached_changes_nothing() {
    let mut s = Session::new();
    let sid = open(&mut s, 300);
    type_keys(&mut s, 40);
    assert!(s.history_bytes() < s.history_budget);
    assert_eq!(s.active().unwrap().history.undo.len(), 40);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(text(&s, sid).matches('x').count(), 39);
}

#[test]
fn the_budget_is_shared_by_all_open_documents() {
    let mut s = Session::new();
    let a = open(&mut s, 300);
    let one = story_bytes(&s, a);
    s.history_budget = 6 * one;
    type_keys(&mut s, 20);
    let b = open(&mut s, 300);
    type_keys(&mut s, 20);
    assert!(s.history_bytes() <= s.history_budget, "{} > {}", s.history_bytes(), s.history_budget);
    for (d, doc) in s.docs.iter().enumerate() {
        assert!(!doc.history.undo.is_empty(), "document {d} keeps a step to undo");
    }
    assert_eq!(text(&s, b).matches('x').count(), 20);
}

#[test]
fn the_newest_step_stays_when_one_step_alone_is_over_the_budget() {
    let mut s = Session::new();
    let sid = open(&mut s, 300);
    s.history_budget = 1;
    type_keys(&mut s, 5);
    assert_eq!(s.active().unwrap().history.undo.len(), 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(text(&s, sid).matches('x').count(), 4);
}

#[test]
fn a_panicking_command_after_an_eviction_leaves_a_working_history() {
    let mut s = Session::new();
    let sid = open(&mut s, 300);
    s.history_budget = 4 * story_bytes(&s, sid);
    type_keys(&mut s, 12);
    let before = text(&s, sid);
    let err = s
        .guarded("test.panic", |s| {
            s.execute("text.insert", &json!({"text": "y"}))?;
            panic!("boom");
        })
        .unwrap_err();
    assert!(err.to_string().contains("boom"), "{err}");
    assert_eq!(text(&s, sid), before, "the document is as it was");
    assert!(s.history_bytes() <= s.history_budget);
    let kept = s.active().unwrap().history.undo.len();
    assert!(kept >= 1);
    let r: Value = s.execute("edit.undo", &json!({})).unwrap();
    assert!(r["undone"].is_string());
    assert_eq!(text(&s, sid).matches('x').count(), 11);
}

fn undo_depth(s: &Session) -> usize {
    s.active().unwrap().history.undo.len()
}

#[test]
fn a_panic_after_an_eviction_keeps_every_step_it_found() {
    let mut s = Session::new();
    let sid = open(&mut s, 300);
    s.active_mut().unwrap().history.limit = 6;
    s.history_budget = 4 * story_bytes(&s, sid);
    type_keys(&mut s, 5);
    let depth = undo_depth(&s);
    let before = text(&s, sid);
    s.guarded("test.panic", |s| {
        s.execute("text.insert", &json!({"text": "y"}))?;
        s.execute("text.insert", &json!({"text": "y"}))?;
        panic!("boom");
    })
    .unwrap_err();
    assert_eq!(text(&s, sid), before);
    assert_eq!(undo_depth(&s), depth, "rollback gives back the steps the command's own pushes would have evicted");
    for k in 1..=depth {
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(text(&s, sid).matches('x').count(), 5 - k);
    }
}

#[test]
fn a_panic_where_the_count_limit_and_the_budget_both_evict_loses_no_step() {
    let mut s = Session::new();
    let sid = open(&mut s, 300);
    s.active_mut().unwrap().history.limit = 2;
    type_keys(&mut s, 2);
    // From here on every push is over the budget as well as over the count limit.
    s.history_budget = story_bytes(&s, sid);
    let before = text(&s, sid);
    s.guarded("test.panic", |s| {
        s.execute("text.insert", &json!({"text": "y"}))?;
        panic!("boom");
    })
    .unwrap_err();
    assert_eq!(text(&s, sid), before);
    assert_eq!(undo_depth(&s), 2);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(text(&s, sid).matches('x').count(), 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(text(&s, sid).matches('x').count(), 0);
}

#[test]
fn a_committed_guarded_command_is_held_to_the_budget() {
    let mut s = Session::new();
    let sid = open(&mut s, 300);
    s.history_budget = 4 * story_bytes(&s, sid);
    s.guarded("test.ok", |s| {
        for _ in 0..12 {
            s.execute("text.insert", &json!({"text": "x"}))?;
        }
        Ok(json!({}))
    })
    .unwrap();
    assert!(s.history_bytes() <= s.history_budget, "{} > {}", s.history_bytes(), s.history_budget);
    assert!(undo_depth(&s) >= 1);
}

fn rebuilds() -> usize {
    crate::history_acct::REBUILDS.with(|c| c.get())
}

fn step_sizes() -> usize {
    crate::history_acct::STEP_SIZES.with(|c| c.get())
}

#[test]
fn enforcing_the_budget_costs_a_constant_number_of_step_sizes_when_under_it() {
    let mut s = Session::new();
    let mut sids = vec![];
    for _ in 0..10 {
        sids.push(open(&mut s, 5));
        type_keys(&mut s, 1000);
    }
    assert!(s.docs.iter().all(|d| d.history.undo.len() == 1000));
    assert!(s.history_bytes() < s.history_budget);
    // One more edit among 10,000 steps: the step it records and the one below it, not a rescan.
    s.active = Some(3);
    let before = step_sizes();
    s.execute("text.select", &json!({"story": sids[3].0, "anchor": 0, "focus": 0})).unwrap();
    let selecting = step_sizes() - before;
    type_keys(&mut s, 1);
    let typing = step_sizes() - before - selecting;
    assert_eq!(selecting, 0, "a command that records no step does not count anything");
    assert!(typing <= 4, "one edit sized {typing} steps");
    // Undo and redo size the step they move, and nothing else.
    let before = step_sizes();
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.redo", &json!({})).unwrap();
    let moving = step_sizes() - before;
    assert!(moving <= 8, "undo and redo sized {moving} steps");
    assert_eq!(rebuilds(), 0, "no recount from scratch");
    for d in &s.docs {
        assert!(d.acct_is_exact());
    }
}

/// Small deterministic generator for the random sequences below.
struct Rng(u64);

impl Rng {
    fn n(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % bound.max(1)
    }
}

#[test]
fn the_running_history_count_never_drifts_from_a_recount() {
    let dir = tempfile::tempdir().unwrap();
    for seed in 1..=300u64 {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut s = Session::new();
        let mut sids: Vec<(u64, StoryId)> = vec![];
        let mut one = 0;
        for _ in 0..(1 + r.n(3)) {
            let sid = open(&mut s, 3 + r.n(20));
            one = one.max(story_bytes(&s, sid));
            sids.push((s.active().unwrap().uid, sid));
        }
        for step in 0..30 {
            let before = rebuilds();
            let mut rolled_back = false;
            let uid = s.active().unwrap().uid;
            let sid = sids.iter().find(|(u, _)| *u == uid).unwrap().1;
            let len = text(&s, sid).len();
            let at = r.n(len + 1);
            let sel = |s: &mut Session, a: usize, b: usize| s.execute("text.select", &json!({"story": sid.0, "anchor": a, "focus": b})).unwrap();
            let op = r.n(20);
            match op {
                0..=3 => {
                    sel(&mut s, at, at);
                    let typed = ["x", "\n", "é"][r.n(3)];
                    s.execute("text.insert", &json!({"text": typed})).unwrap();
                }
                4 | 5 => {
                    sel(&mut s, at, (at + r.n(8)).min(len));
                    let _ = s.execute("text.delete", &json!({}));
                }
                6 | 7 => drop(s.execute("edit.undo", &json!({}))),
                8 | 9 => drop(s.execute("edit.redo", &json!({}))),
                10 => s.history_budget = [usize::MAX, 4 * one, one, 1][r.n(4)],
                11 => s.active = Some(r.n(s.docs.len())),
                12 if s.docs.len() > 1 && r.n(3) == 0 => {
                    s.execute("file.close", &json!({"discard": true})).ok();
                    sids.retain(|(u, _)| s.docs.iter().any(|d| d.uid == *u));
                    if s.active.is_none() {
                        s.active = Some(0);
                    }
                }
                12 => {
                    let path = dir.path().join(format!("{seed}-{step}.designcraft"));
                    s.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
                    sel(&mut s, 0, 0);
                    s.execute("text.insert", &json!({"text": "z"})).unwrap();
                    if r.n(2) == 0 {
                        s.execute("file.revert", &json!({})).unwrap();
                        let uid = s.active().unwrap().uid;
                        let sid = s.active().unwrap().doc.stories.iter().find(|(_, st)| !st.frames.is_empty()).map(|(id, _)| *id).unwrap();
                        sids.retain(|(u, _)| *u != uid);
                        sids.push((uid, sid));
                    }
                }
                // A gesture: begin, preview (more than once: each replaces the last), cancel or
                // commit it, or cancel the one of another document.
                14 => drop(s.begin_interaction("test")),
                15 | 16 => {
                    let typed = ["x", "yy", "é"][r.n(3)];
                    drop(s.preview("text.insert", json!({"text": typed})));
                }
                17 => s.cancel_interaction(),
                18 => drop(s.commit_interaction()),
                19 => {
                    let uid = s.docs[r.n(s.docs.len())].uid;
                    s.cancel_interaction_of(uid);
                }
                _ => {
                    sel(&mut s, at, at);
                    let _ = s.guarded("test.panic", |s| {
                        s.execute("text.insert", &json!({"text": "y"}))?;
                        s.execute("text.insert", &json!({"text": "y"}))?;
                        panic!("boom");
                    });
                    rolled_back = true;
                }
            }
            // What the next command would do first: make the count current.
            for d in &mut s.docs {
                d.acct_sync();
            }
            if !rolled_back {
                assert_eq!(rebuilds(), before, "seed {seed} step {step} op {op}: a recount was needed");
            }
            for d in &s.docs {
                assert!(d.acct_is_exact(), "seed {seed} step {step} op {op}: the running count drifted");
            }
            let total: usize = s.docs.iter().map(|d| d.acct_total()).sum();
            assert_eq!(total, s.history_bytes(), "seed {seed} step {step} op {op}");
        }
    }
}

/// The background link check rewrites assets in the document and in every undo and redo step
/// (`native_links::add_everywhere`): the steps' documents are new allocations, the stories they
/// hold are the same, so the count stays right without being told.
#[test]
fn rewriting_link_data_in_the_history_leaves_the_running_count_exact() {
    let dir = std::env::temp_dir().join(format!("dc-acct-links-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.svg");
    std::fs::write(&path, r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#).unwrap();
    let mut s = Session::new();
    let sid = open(&mut s, 50);
    type_keys(&mut s, 3);
    s.doc_mut().unwrap().selection = Default::default();
    s.execute("file.place", &json!({"path": path.to_string_lossy()})).unwrap();
    // Steps recorded while the link is still unchecked hold the asset without its hash.
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    type_keys(&mut s, 3);
    s.execute("edit.undo", &json!({})).unwrap();
    for d in &mut s.docs {
        d.acct_sync();
        assert!(d.acct_is_exact());
    }
    let docs_before: Vec<_> = s.active().unwrap().history.undo.iter().chain(&s.active().unwrap().history.redo).map(|e| e.doc.clone()).collect();
    crate::cmd::native_links::wait(&mut s);
    let st = s.active().unwrap();
    let rewritten = st.history.undo.iter().chain(&st.history.redo).zip(&docs_before).filter(|(e, old)| !std::sync::Arc::ptr_eq(&e.doc, old)).count();
    assert!(rewritten > 0, "the link check rewrote steps of the history");
    let (steps, redo) = (st.history.undo.len(), st.history.redo.len());
    assert!(steps >= 6 && redo == 1);
    for d in &mut s.docs {
        d.acct_sync();
        assert!(d.acct_is_exact(), "the count after the link check");
    }
    assert_eq!(s.docs[0].acct_total(), s.history_bytes());
    // And it keeps following the history afterwards.
    s.execute("edit.redo", &json!({})).unwrap();
    type_keys(&mut s, 2);
    s.execute("links.update", &json!({})).unwrap();
    for d in &mut s.docs {
        d.acct_sync();
        assert!(d.acct_is_exact());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Deleting text does not shrink the story's buffers. The step recorded by the next edit holds that
/// story as it was, allocation and all, so the count must charge what the step keeps allocated.
#[test]
fn a_step_is_charged_for_the_capacity_a_delete_left_in_its_story() {
    let mut s = Session::new();
    let sid = open(&mut s, 2000);
    let len = text(&s, sid).len();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 4, "focus": len})).unwrap();
    s.execute("text.delete", &json!({})).unwrap();
    let kept = s.active().unwrap().doc.story(sid).unwrap();
    assert!(kept.text.len() < len / 100, "most of the text is gone");
    assert!(kept.text.capacity() > len / 2, "the delete left the buffer allocated: {}", kept.text.capacity());
    let allocated = kept.owned_bytes();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    type_keys(&mut s, 1);
    // The step just recorded holds the story as the delete left it.
    let step = *step_sizes_of(&s).last().unwrap();
    assert!(step >= allocated, "the step is charged {step} bytes for a story that keeps {allocated} allocated");
    assert!(step > len / 2, "the step is charged for the retained buffer: {step} bytes, deleted {len}");
    assert!(s.active().unwrap().acct_is_exact());
}

fn step_sizes_of(s: &Session) -> Vec<usize> {
    let d = s.active().unwrap();
    crate::step_bytes(&d.history.undo, &d.doc)
}

/// A preview's document is dropped when the preview is replaced or cancelled. The count must not
/// take a later document at the same address for the one it sized the top steps against.
#[test]
fn the_count_does_not_mistake_a_new_document_for_a_dropped_one_at_its_address() {
    let mut reused = 0;
    for _ in 0..20 {
        let mut s = Session::new();
        open(&mut s, 50);
        type_keys(&mut s, 3);
        let st = s.active_mut().unwrap();
        st.acct_sync();
        // A document that is live for a moment (a preview), is sized against, and is dropped. It
        // shares every story with the newest step, so that step's size is 0 against it.
        let snapshot = st.doc.clone();
        let shown = (*st.history.undo.last().unwrap().doc).clone();
        st.doc = std::sync::Arc::new(shown);
        st.acct_sync();
        assert!(st.acct_is_exact());
        let gone = std::sync::Arc::as_ptr(&st.doc) as usize;
        st.doc = snapshot.clone();
        // New documents, until one is allocated where the dropped one was.
        let mut held = vec![];
        let mut found = None;
        for _ in 0..4096 {
            let a = std::sync::Arc::new((*snapshot).clone());
            if std::sync::Arc::as_ptr(&a) as usize == gone {
                found = Some(a);
                break;
            }
            held.push(a);
        }
        if let Some(a) = found {
            reused += 1;
            let st = s.active_mut().unwrap();
            st.doc = a;
            st.acct_sync();
            assert!(st.acct_is_exact(), "sized against a document that is gone");
        }
    }
    // Where the allocator never hands the address out again nothing was tested; say so.
    eprintln!("address reused in {reused} of 20 attempts");
}

#[test]
fn the_budget_reports_a_trim_once_per_ask_and_a_step_limit_does_not() {
    let mut s = Session::new();
    let sid = open(&mut s, 300);
    let one = story_bytes(&s, sid);
    type_keys(&mut s, 3);
    assert!(!s.take_history_trimmed(), "a budget that is not reached trims nothing");
    // The step limit drops the oldest step too, but that is not the budget.
    s.active_mut().unwrap().history.limit = 4;
    type_keys(&mut s, 10);
    assert_eq!(undo_depth(&s), 4);
    assert!(!s.take_history_trimmed(), "the step limit is not a budget trim");
    s.history_budget = 2 * one;
    type_keys(&mut s, 1);
    assert!(s.take_history_trimmed(), "the budget released a step");
    assert!(!s.take_history_trimmed(), "asking clears it");
    // The newest step stays however small the budget: every key releases the one before it.
    s.history_budget = 1;
    type_keys(&mut s, 3);
    assert!(s.take_history_trimmed());
    assert_eq!(undo_depth(&s), 1);
}

#[test]
fn editing_one_document_reports_the_steps_it_released_from_another() {
    let mut s = Session::new();
    let a = open(&mut s, 300);
    let one = story_bytes(&s, a);
    s.history_budget = 6 * one;
    type_keys(&mut s, 5);
    let a_steps = undo_depth(&s);
    let b = open(&mut s, 300);
    assert!(!s.take_history_trimmed(), "opening a document trims nothing");
    type_keys(&mut s, 20);
    assert!(s.take_history_trimmed());
    let docs = &s.docs;
    let a_doc = docs.iter().find(|d| d.doc.story(a).is_some_and(|st| st.text.matches('x').count() == 5)).unwrap();
    assert!(a_doc.history.undo.len() < a_steps, "document A lost older steps while B was edited");
    assert_eq!(text(&s, b).matches('x').count(), 20);
}

#[test]
fn asking_whether_history_was_trimmed_does_not_change_what_is_trimmed() {
    let run = |ask: bool| {
        let mut s = Session::new();
        let sid = open(&mut s, 300);
        s.history_budget = 5 * story_bytes(&s, sid);
        for _ in 0..40 {
            type_keys(&mut s, 1);
            if ask {
                s.take_history_trimmed();
            }
        }
        (undo_depth(&s), s.history_bytes(), text(&s, sid))
    };
    assert_eq!(run(false), run(true));
}

/// Only the inactive document has evictable steps. Lower the budget after setup so
/// even a single spurious check would release them.
fn over_budget_pair() -> (Session, StoryId) {
    let mut s = Session::new();
    open(&mut s, 5);
    type_keys(&mut s, 4);
    s.execute("edit.undo", &json!({})).unwrap();
    let sid = open(&mut s, 5);
    s.history_budget = 1;
    assert!(s.history_bytes() > s.history_budget);
    (s, sid)
}

fn assert_pair_unchanged(s: &mut Session, sid: StoryId, before: &str) {
    assert_eq!(text(s, sid), before);
    assert_eq!(undo_depth(s), 0);
    assert_eq!(s.docs[0].history.undo.len(), 3);
    assert_eq!(s.docs[0].history.redo.len(), 1);
    assert!(!s.take_history_trimmed());
}

#[test]
fn nested_rollback_keeps_the_other_documents_history() {
    let (mut s, sid) = over_budget_pair();
    let before = text(&s, sid);
    s.guarded("test.outer", |s| {
        let err = s
            .guarded("test.inner", |s| {
                s.execute("text.insert", &json!({"text": "y"}))?;
                panic!("inner rollback");
            })
            .unwrap_err();
        assert!(err.to_string().contains("inner rollback"));
        Ok(Value::Null)
    })
    .unwrap();
    assert_pair_unchanged(&mut s, sid, &before);

    // Conversely, a push before the failed child still needs a trim at commit.
    s.guarded("test.outer", |s| {
        type_keys(s, 1);
        s.guarded("test.inner", |s| {
            type_keys(s, 1);
            panic!("inner rollback");
        })
        .unwrap_err();
        assert_eq!(s.docs[0].history.undo.len(), 3);
        Ok(Value::Null)
    })
    .unwrap();
    assert_eq!(undo_depth(&s), 1);
    assert_eq!(s.docs[0].history.undo.len(), 1);
    assert!(s.take_history_trimmed());
}

#[test]
fn nested_rollback_discards_a_successful_childs_push_at_each_level() {
    for caught in [true, false] {
        let (mut s, sid) = over_budget_pair();
        let before = text(&s, sid);
        let outer = |s: &mut Session| {
            s.guarded("test.inner", |s| {
                type_keys(s, 2);
                Ok(Value::Null)
            })?;
            assert_eq!(undo_depth(s), 2);
            panic!("outer rollback");
        };
        if caught {
            s.guarded("test.top", |s| {
                let err = s.guarded("test.outer", outer).unwrap_err();
                assert!(err.to_string().contains("outer rollback"));
                Ok(Value::Null)
            })
            .unwrap();
        } else {
            let err = s.guarded("test.outer", outer).unwrap_err();
            assert!(err.to_string().contains("outer rollback"));
        }
        assert_pair_unchanged(&mut s, sid, &before);
    }
}

fn fail_script(s: &mut Session, prefix: &str) {
    let err = s.execute("script.run", &json!({"text": format!("{prefix}\nnope.command")})).unwrap_err();
    assert!(matches!(err, crate::EngineError::BadParams { ref msg, .. } if msg.contains("nope.command")), "{err}");
}

#[test]
fn failed_script_preserves_undo_and_redo_across_documents() {
    for count in [0, 3, 1] {
        let mut s = Session::new();
        let mut stories = Vec::new();
        for _ in 0..count {
            let sid = open(&mut s, 5);
            type_keys(&mut s, 4);
            let after = text(&s, sid);
            s.execute("edit.undo", &json!({})).unwrap();
            stories.push((sid, text(&s, sid), after));
        }
        s.history_budget = 1;
        let prefix = match count {
            0 => "file.new\nframe.create {\"rect\":[72,72,200,200]}\nfile.close",
            1 => "edit.redo\ntext.insert {\"text\":\"Q\"}\nedit.undo",
            _ => r#"text.insert {"text":"Q"}"#,
        };
        fail_script(&mut s, prefix);
        let depths: Vec<_> = s.docs.iter().map(|d| (d.history.undo.len(), d.history.redo.len())).collect();
        assert_eq!(depths, vec![(3, 1); count]);
        assert!(!s.take_history_trimmed());
        for (i, (sid, before, after)) in stories.into_iter().enumerate() {
            s.set_active(i);
            assert_eq!(text(&s, sid), before);
            s.execute("edit.redo", &json!({})).unwrap();
            assert_eq!(text(&s, sid), after);
        }
    }
}

#[test]
fn failed_script_keeps_only_pending_checks_for_surviving_edits() {
    for (parent, other) in [(true, false), (false, true), (true, true), (false, false)] {
        let (mut s, sid) = over_budget_pair();
        let before = text(&s, sid);
        s.guarded("test.outer", |s| {
            if parent {
                type_keys(s, 1);
            }
            let prefix = if other {
                "file.activate {\"index\":0}\ntext.insert {\"text\":\"Q\"}\nfile.activate {\"index\":1}\ntext.insert {\"text\":\"Z\"}"
            } else {
                r#"script.run {"text":"text.insert {\"text\":\"Z\"}"}"#
            };
            fail_script(s, prefix);
            assert_eq!(s.docs[0].history.undo.len(), if other { 4 } else { 3 });
            assert!(!s.take_history_trimmed());
            Ok(Value::Null)
        })
        .unwrap();
        assert_eq!(text(&s, sid), if parent { format!("x{before}") } else { before });
        assert_eq!(undo_depth(&s), usize::from(parent));
        assert_eq!(s.docs[0].history.undo.len(), if parent || other { 1 } else { 3 });
        assert_eq!(s.take_history_trimmed(), parent || other);
    }
}

#[test]
fn failed_script_with_a_temporary_document_does_not_trim_after_close() {
    let (mut s, sid) = over_budget_pair();
    let before = text(&s, sid);
    fail_script(&mut s, "file.new\nframe.create {\"rect\":[72,72,200,200]}\nfile.close");
    assert_eq!(s.docs.len(), 2);
    assert_pair_unchanged(&mut s, sid, &before);
}

#[test]
fn budget_trim_replaces_the_file_name_in_the_first_row() {
    check_trimmed_first_row(false);
}

#[test]
fn budget_trim_advances_the_first_row_after_a_count_trim() {
    check_trimmed_first_row(true);
}

fn check_trimmed_first_row(count_trim: bool) {
    let mut s = Session::new();
    let sid = open(&mut s, 2);
    s.doc_mut().unwrap().path = Some("/tmp/Sample.designcraft".into());
    type_keys(&mut s, 1);
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 1})).unwrap();
    s.execute("text.delete", &json!({})).unwrap();
    let deleted = text(&s, sid);
    let before = s.execute("document.history.states", &json!({})).unwrap();
    let label = &before["states"][2]["label"];
    assert_eq!(before["states"][0]["kind"], "file");
    assert_ne!(label, &before["states"][1]["label"]);

    if count_trim {
        s.doc_mut().unwrap().history.limit = 2;
    }
    s.history_budget = 1;
    type_keys(&mut s, 1);
    let edited = text(&s, sid);
    for command in [None, Some("edit.undo"), Some("edit.redo")] {
        if let Some(id) = command {
            s.execute(id, &json!({})).unwrap();
        }
        let rows = s.execute("document.history.states", &json!({})).unwrap();
        let undone = command == Some("edit.undo");
        assert_eq!(rows["states"].as_array().unwrap().len(), 2);
        assert_eq!(rows["current"], usize::from(!undone));
        assert_eq!(&text(&s, sid), if undone { &deleted } else { &edited });
        assert_eq!(&rows["states"][0]["label"], label);
        assert_eq!(rows["states"][0]["kind"], "action");
    }
}
