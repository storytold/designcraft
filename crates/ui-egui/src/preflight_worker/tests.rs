use std::sync::Arc;

use egui::vec2;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::Checked;
use crate::test_window;

/// A document whose one text frame is too small for its text (one preflight error), with the
/// frame's id.
fn overset_app() -> (crate::DesignApp, u64) {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 3})).unwrap();
    let text = "Words that do not fit the frame. ".repeat(40);
    let r = app.run("frame.create", json!({"rect": [72, 72, 200, 100], "content": "text", "text": text})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();
    (app, r["id"].as_u64().unwrap())
}

/// The active document's current state.
fn current(app: &crate::DesignApp) -> Checked {
    Checked::new(app).unwrap().0
}

/// The errors in the issues last found for the active document, and whether they are of its
/// current state.
fn found(app: &crate::DesignApp) -> Option<(usize, bool)> {
    let now = current(app);
    let f = app.preflight.found.iter().find(|f| f.of.uid == now.uid)?;
    Some((f.issues.iter().filter(|i| i.severity == "error").count(), f.of.same(&now)))
}

/// Waits for the worker's next result and keeps it, as a frame that polls would. Panics when the
/// worker has ended without one.
#[cfg(not(target_arch = "wasm32"))]
fn wait_for_worker(app: &mut crate::DesignApp) {
    let Some(found) = app.preflight.worker.wait() else { panic!("the preflight worker ended before it sent a result") };
    app.preflight.keep(found);
}

/// A worker whose thread never takes a job: the test reads the queue.
fn stalled_worker(app: &mut crate::DesignApp) -> (std::sync::mpsc::Receiver<super::Job>, std::sync::mpsc::Sender<super::Found>) {
    let (tx, jobs) = std::sync::mpsc::sync_channel(1);
    let (done, rx) = std::sync::mpsc::channel();
    app.preflight.worker.channels = Some(super::Channel { tx, rx, cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)) });
    (jobs, done)
}

/// Frames with the status bar and the Preflight panel showing check each state of the document
/// once, however many frames draw it.
#[test]
fn each_document_state_is_checked_once() {
    let (mut app, id) = overset_app();
    app.ui.dock_tab = "properties".into();
    let mut h = test_window::open(app, vec2(1200.0, 700.0));
    h.state_mut().app.run("window.panel", json!({"panel": "preflight"})).unwrap();
    h.run_steps(20);
    assert_eq!(h.state().app.preflight.inline_checks, 1);
    assert_eq!(found(&h.state().app), Some((1, true)));
    for k in 0..5 {
        let dx = if k % 2 == 0 { 1.0 } else { -1.0 };
        h.state_mut().app.run("transform.move", json!({"ids": [id], "dx": dx, "dy": 0.0})).unwrap();
        h.run_steps(10);
    }
    assert_eq!(h.state().app.preflight.inline_checks, 6, "one check per edit");
    assert_eq!(found(&h.state().app), Some((1, true)));
}

/// Saving under a new path changes where relative links resolve, and a font reload replaces the
/// compositions and bumps the revision: either way the document is checked again.
#[test]
fn a_new_save_path_or_font_reload_is_checked_again() {
    let (mut app, _) = overset_app();
    let ctx = crate::test_window::context();
    assert!(super::issues(&mut app, &ctx).is_some());
    assert!(super::issues(&mut app, &ctx).is_some());
    assert_eq!(app.preflight.inline_checks, 1);
    let dir = tempfile::tempdir().unwrap();
    app.run("file.saveAs", json!({"path": dir.path().join("a.designcraft").to_string_lossy()})).unwrap();
    assert!(super::issues(&mut app, &ctx).is_some());
    assert_eq!(app.preflight.inline_checks, 2, "saved under a path");
    app.session.cache = Arc::new(designcraft_compose::Cache::new());
    assert!(super::issues(&mut app, &ctx).is_some());
    assert_eq!(app.preflight.inline_checks, 3, "new compositions");
    if let Some(st) = app.session.active_mut() {
        st.bump_revision();
    }
    assert!(super::issues(&mut app, &ctx).is_some());
    assert_eq!(app.preflight.inline_checks, 4, "a new revision");
    assert_eq!(found(&app), Some((1, true)));
}

/// States asked for while the worker is busy don't queue up: one job waits in the worker's queue
/// and one beside it, the newest state, which replaces the one before.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_busy_worker_keeps_one_waiting_job() {
    let (mut app, id) = overset_app();
    let ctx = crate::test_window::context();
    let (jobs, _done) = stalled_worker(&mut app);
    for k in 0..20 {
        let dx = if k % 2 == 0 { 1.0 } else { -1.0 };
        app.run("transform.move", json!({"ids": [id], "dx": dx, "dy": 0.0})).unwrap();
        assert!(super::issues(&mut app, &ctx).is_none(), "nothing found yet");
    }
    assert_eq!(app.preflight.inline_checks, 0);
    let now = current(&app);
    let waiting = app.preflight.worker.waiting.as_ref().expect("the newest state waits");
    assert!(waiting.of.same(&now));
    let queued = jobs.try_recv().expect("the first state is queued");
    assert!(!queued.of.same(&now));
    assert!(jobs.try_recv().is_err(), "nothing else is queued");
}

/// An unchanged document is checked again once its result is older than the refresh interval
/// (linked files can change outside the app), and not before.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_unchanged_document_is_checked_again_after_the_refresh_interval() {
    let (mut app, _) = overset_app();
    let ctx = crate::test_window::context();
    let (jobs, done) = stalled_worker(&mut app);
    assert!(super::issues_at(&mut app, &ctx, 10.0).is_none());
    let job = jobs.try_recv().expect("the state is queued");
    done.send(super::Found { of: job.of, nth: job.nth, issues: Arc::new(vec![]), took: std::time::Duration::ZERO, asked_at: 0.0 }).unwrap();
    assert!(super::issues_at(&mut app, &ctx, 11.0).is_some(), "the worker's result");
    let refresh = super::REFRESH_MIN.as_secs_f64();
    assert!(super::issues_at(&mut app, &ctx, 11.0 + refresh - 0.5).is_some());
    assert!(jobs.try_recv().is_err(), "not checked again yet");
    assert!(super::issues_at(&mut app, &ctx, 11.0 + refresh).is_some(), "the last issues stay shown");
    assert!(jobs.try_recv().expect("checked again").of.same(&current(&app)));
    assert!(super::issues_at(&mut app, &ctx, 11.0 + refresh + 0.5).is_some());
    assert!(jobs.try_recv().is_err(), "asked once");
    // A check that outlasts the refresh interval isn't asked for again while it runs.
    assert!(super::issues_at(&mut app, &ctx, 11.0 + 3.0 * refresh).is_some());
    assert!(jobs.try_recv().is_err(), "the check of this state is still running");
    assert_eq!(app.preflight.inline_checks, 0);
}

/// Issues shown before they are due to be checked again ask for a frame at that time, so the check
/// runs even when nothing else wakes the interface.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn shown_issues_ask_for_a_frame_when_they_are_due_again() {
    let (mut app, _) = overset_app();
    let ctx = crate::test_window::context();
    let (jobs, done) = stalled_worker(&mut app);
    assert!(super::issues_at(&mut app, &ctx, 10.0).is_none());
    let job = jobs.try_recv().expect("the state is queued");
    done.send(super::Found { of: job.of, nth: job.nth, issues: Arc::new(vec![]), took: std::time::Duration::ZERO, asked_at: 0.0 }).unwrap();
    for _ in 0..3 {
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
    }
    assert!(!ctx.has_requested_repaint());
    assert!(super::issues_at(&mut app, &ctx, 11.0).is_some());
    assert!(ctx.has_requested_repaint());
}

/// A worker that ends leaves checks to the interface thread, and a new one is tried after
/// `RETRY_AFTER`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_worker_that_ends_is_tried_again_later() {
    let (mut app, _) = overset_app();
    let ctx = crate::test_window::context();
    let (_jobs, done) = stalled_worker(&mut app);
    drop(done);
    assert_eq!(super::issues(&mut app, &ctx).map(|i| i.iter().filter(|i| i.severity == "error").count()), Some(1));
    assert_eq!(app.preflight.inline_checks, 1, "checked on the interface thread");
    assert!(app.preflight.worker.channels.is_none() && !app.preflight.worker.retry_due());
    // The shown issues ask for a frame when a new worker may be tried.
    for _ in 0..3 {
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
    }
    assert!(!ctx.has_requested_repaint());
    assert!(super::issues(&mut app, &ctx).is_some());
    assert!(ctx.has_requested_repaint());
    assert_eq!(app.preflight.inline_checks, 1);
    let worker = &mut app.preflight.worker;
    worker.failed = std::time::Instant::now().checked_sub(super::RETRY_AFTER);
    assert!(worker.retry_due());
    assert_eq!(worker.retry_wait(), Some(std::time::Duration::ZERO));
}

/// A check of another document that has been running longer than `SUPERSEDE_AFTER` (a file
/// on a share that doesn't answer) doesn't hold up the active document: a fresh worker takes it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_blocked_check_of_another_document_is_superseded() {
    let (mut app, _) = overset_app();
    let ctx = crate::test_window::context();
    let (jobs, _done) = stalled_worker(&mut app);
    let mut other = current(&app);
    other.uid += 1;
    let long_ago = std::time::Instant::now().checked_sub(super::SUPERSEDE_AFTER * 2).unwrap();
    let in_flight = |app: &crate::DesignApp| app.preflight.worker.in_flight.iter().map(|(of, _)| of.same(&current(app))).collect::<Vec<_>>();
    // Asked while the other document's check had only just started: the active document's job is
    // queued behind it.
    app.preflight.worker.in_flight.push_back((other.clone(), std::time::Instant::now()));
    for _ in 0..3 {
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
    }
    assert!(!ctx.has_requested_repaint());
    assert!(super::issues(&mut app, &ctx).is_none());
    assert!(ctx.has_requested_repaint(), "a frame comes back to see whether it is blocked");
    assert!(jobs.try_recv().is_ok_and(|job| job.of.same(&current(&app))), "queued behind the other document's check");
    assert_eq!(in_flight(&app), vec![false, true]);
    // A later frame, once that check has been running too long, moves the job to a fresh worker.
    app.preflight.worker.in_flight.front_mut().unwrap().1 = long_ago;
    assert!(super::issues(&mut app, &ctx).is_none());
    assert!(jobs.try_recv().is_err(), "the blocked worker gets nothing more");
    assert_eq!(in_flight(&app), vec![true], "the fresh worker has the active document");
    // The same document's own earlier state waits for its worker instead.
    let (jobs, _done) = stalled_worker(&mut app);
    let mut earlier = current(&app);
    earlier.revision += 1;
    app.preflight.worker.in_flight = [(earlier, long_ago)].into();
    app.preflight.worker.asked = Checked::default();
    assert!(super::issues(&mut app, &ctx).is_none());
    assert!(jobs.try_recv().is_ok(), "queued on the same worker");
}

/// A worker checking an older state of the document leaves the interface thread's composition of
/// the current state in its cache.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_check_of_an_older_state_keeps_the_current_compositions() {
    let (mut app, id) = overset_app();
    // The app scans the installed fonts in the background, and the scan finishing replaces cached
    // compositions: listing the families waits for it.
    designcraft_fonts::FontDb::global().families();
    let (older, _) = Checked::new(&app).unwrap();
    let older_doc = Arc::clone(&app.session.active().unwrap().doc);
    app.run("transform.move", json!({"ids": [id], "dx": 1.0, "dy": 0.0})).unwrap();
    let doc = Arc::clone(&app.session.active().unwrap().doc);
    let sid = *doc.stories.keys().next().unwrap();
    let cache = Arc::clone(&app.session.cache);
    let current = cache.get(&doc, sid, None);
    let mut own = None;
    let found =
        super::check(&mut own, &mut Default::default(), super::Job { of: older, nth: 0, doc: Arc::clone(&older_doc), cache: Arc::clone(&cache) });
    assert_eq!(found.issues.iter().filter(|i| i.severity == "error").count(), 1);
    assert!(Arc::ptr_eq(&cache.get(&doc, sid, None), &current), "the current state's composition is kept");
    // The worker keeps its compositions for the next check of the document over the same cache.
    let earlier = own.as_ref().unwrap().1.get(&older_doc, sid, None);
    let (of, doc) = Checked::new(&app).unwrap();
    super::check(&mut own, &mut Default::default(), super::Job { of, nth: 0, doc, cache: Arc::clone(&cache) });
    assert!(Arc::ptr_eq(&own.as_ref().unwrap().1.get(&older_doc, sid, None), &earlier), "kept for the next check");
    let reloaded = Arc::new(designcraft_compose::Cache::new());
    let (of, doc) = Checked::new(&app).unwrap();
    super::check(&mut own, &mut Default::default(), super::Job { of, nth: 0, doc, cache: Arc::clone(&reloaded) });
    assert!(own.as_ref().unwrap().1.base().is_some_and(|b| Arc::ptr_eq(b, &reloaded)), "a new cache after a font reload");
}

/// Closing the last document drops the job waiting for a busy worker, which holds that document.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn closing_the_last_document_drops_the_waiting_job() {
    let (mut app, id) = overset_app();
    let ctx = crate::test_window::context();
    let (_jobs, _done) = stalled_worker(&mut app);
    for dx in [1.0, -1.0] {
        app.run("transform.move", json!({"ids": [id], "dx": dx, "dy": 0.0})).unwrap();
        assert!(super::issues(&mut app, &ctx).is_none());
    }
    assert!(app.preflight.worker.waiting.is_some());
    app.run("file.close", json!({})).unwrap();
    assert!(app.session.active().is_none());
    assert!(super::issues(&mut app, &ctx).is_none());
    assert!(app.preflight.worker.waiting.is_none(), "the waiting job is dropped");
    assert!(app.preflight.found.is_empty());
}

/// A result for another document keeps the active document's issues, and the issues of at most
/// `MAX_DOCUMENTS` documents are kept.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn another_documents_result_keeps_the_active_documents_issues() {
    let (mut app, _) = overset_app();
    let ctx = crate::test_window::context();
    let errors = |app: &mut crate::DesignApp| super::issues(app, &ctx).map(|i| i.iter().filter(|i| i.severity == "error").count());
    assert_eq!(errors(&mut app), Some(1));
    let (_jobs, done) = stalled_worker(&mut app);
    for k in 1..=super::MAX_DOCUMENTS as u64 + 2 {
        let mut other = current(&app);
        other.uid += k;
        done.send(super::Found { of: other, nth: super::next_check(), issues: Arc::new(vec![]), took: std::time::Duration::ZERO, asked_at: 0.0 })
            .unwrap();
        assert_eq!(errors(&mut app), Some(1), "the active document's issues");
    }
    assert_eq!(app.preflight.found.len(), super::MAX_DOCUMENTS);
    assert_eq!(app.preflight.inline_checks, 1);
}

/// With the worker running, edits and the frames that draw them run no check on the interface
/// thread. The count last found stays shown until the worker has checked the current state.
#[test]
fn the_worker_checks_and_the_interface_thread_does_not() {
    let (app, id) = overset_app();
    let mut h = test_window::open(app, vec2(1200.0, 700.0));
    let ctx = h.ctx.clone();
    assert_eq!(found(&h.state().app), Some((1, true)), "checked on the interface thread before the worker starts");
    super::start_worker(&mut h.state_mut().app, &ctx);
    h.state_mut().app.preflight.inline_checks = 0;
    for k in 0..20 {
        let dx = if k % 2 == 0 { 1.0 } else { -1.0 };
        h.state_mut().app.run("transform.move", json!({"ids": [id], "dx": dx, "dy": 0.0})).unwrap();
        h.run_steps(1);
        assert_eq!(found(&h.state().app).map(|f| f.0), Some(1), "the count last found stays shown");
    }
    assert_eq!(h.state().app.preflight.inline_checks, 0, "no check ran on the interface thread");
    // The last frame handed the current state to the worker, whose last answer is for it.
    while found(&h.state().app) != Some((1, true)) {
        wait_for_worker(&mut h.state_mut().app);
    }
    let issues = super::issues(&mut h.state_mut().app, &ctx).unwrap();
    assert_eq!(issues.iter().filter(|i| i.severity == "error").count(), 1);
    assert_eq!(h.state().app.preflight.inline_checks, 0, "the worker's answer is kept, not checked again");
}

/// Until the active document's first check ends, the status bar and the Preflight panel show that
/// it is being checked, not a clean result.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_first_check_shows_as_checking() {
    let (mut app, _) = overset_app();
    app.ui.dock_tab = "properties".into();
    let (_jobs, _done) = stalled_worker(&mut app);
    let mut h = test_window::open(app, vec2(1200.0, 700.0));
    h.state_mut().app.run("window.panel", json!({"panel": "preflight"})).unwrap();
    h.run_steps(5);
    assert!(h.state().app.preflight.found.is_empty(), "nothing found yet");
    assert_eq!(h.state().app.preflight.inline_checks, 0);
    assert!(painted(&h, "Checking ▾"), "the status bar shows the check");
    assert!(h.query_by_role_and_label(egui::accesskit::Role::Button, "Checking, Preflight").is_some(), "and says it");
    assert!(!painted(&h, "No errors ▾"));
    assert!(h.query_by_label("Checking").is_some(), "the Preflight panel shows the check");
    assert!(h.query_by_label("No errors").is_none());
}

/// Whether the last frame painted `text` as one run of text.
#[cfg(not(target_arch = "wasm32"))]
fn painted<S>(h: &egui_kittest::Harness<'_, S>, text: &str) -> bool {
    fn has(shape: &egui::Shape, text: &str) -> bool {
        match shape {
            egui::Shape::Text(shape) => shape.galley.text() == text,
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| has(shape, text)),
            _ => false,
        }
    }
    h.output().shapes.iter().any(|clipped| has(&clipped.shape, text))
}

/// Waiting for a worker that ended before it answered fails the test instead of leaving it
/// waiting.
#[cfg(not(target_arch = "wasm32"))]
#[test]
#[should_panic(expected = "the preflight worker ended before it sent a result")]
fn waiting_for_a_worker_that_ended_fails() {
    let (mut app, _) = overset_app();
    drop(stalled_worker(&mut app));
    wait_for_worker(&mut app);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn stopping_the_worker_discards_buffered_jobs() {
    let (mut app, id) = overset_app();
    let ctx = crate::test_window::context();
    assert!(super::issues(&mut app, &ctx).is_some());

    let (jobs, _done) = stalled_worker(&mut app);
    let cancel = Arc::clone(&app.preflight.worker.channels.as_ref().unwrap().cancel);
    assert!(!cancel.load(std::sync::atomic::Ordering::Acquire));
    app.run("transform.move", json!({"ids": [id], "dx": 1.0, "dy": 0.0})).unwrap();
    assert!(super::issues(&mut app, &ctx).is_some());
    app.run("transform.move", json!({"ids": [id], "dx": -1.0, "dy": 0.0})).unwrap();
    assert!(super::issues(&mut app, &ctx).is_some());
    assert!(app.preflight.worker.waiting.is_some());

    app.run("preflight.setOn", json!({"on": false})).unwrap();
    assert!(super::issues(&mut app, &ctx).is_none());
    assert!(cancel.load(std::sync::atomic::Ordering::Acquire));
    assert!(app.preflight.found.is_empty());
    assert!(app.preflight.worker.waiting.is_none());
    assert!(app.preflight.worker.in_flight.is_empty());
    assert!(app.preflight.worker.channels.is_none());

    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let live = Arc::new(std::sync::atomic::AtomicUsize::new(1));
    super::run_worker(jobs, done_tx, cancel, super::Alive { live: Arc::clone(&live), ctx });
    assert!(matches!(done_rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected)));
    assert_eq!(live.load(std::sync::atomic::Ordering::Relaxed), 0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn worker_cap_waits_without_polling_and_wakes_when_a_slot_frees() {
    let (mut app, _) = overset_app();
    let ctx = crate::test_window::context();
    for _ in 0..3 {
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
    }
    assert!(!ctx.has_requested_repaint());

    let (of, doc) = Checked::new(&app).unwrap();
    let cache = Arc::clone(&app.session.cache);
    app.preflight.worker.live.store(super::MAX_WORKERS, std::sync::atomic::Ordering::Release);
    assert!(app.preflight.worker.ask_with(&ctx, of.clone(), Arc::clone(&doc), &cache, false, true));
    assert!(app.preflight.worker.channels.is_none());
    assert!(!ctx.has_requested_repaint(), "cap wait must not poll on a timer");

    // Dropping a worker at the cap wakes the interface after decrementing the counter.
    drop(super::Alive { live: Arc::clone(&app.preflight.worker.live), ctx: ctx.clone() });
    assert_eq!(app.preflight.worker.live.load(std::sync::atomic::Ordering::Acquire), super::MAX_WORKERS - 1);
    assert!(ctx.has_requested_repaint(), "freeing a slot at the cap must wake the interface");

    // Dropping a worker below the cap does not request an extra repaint.
    for _ in 0..3 {
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
    }
    assert!(!ctx.has_requested_repaint());
    let below_cap = Arc::new(std::sync::atomic::AtomicUsize::new(1));
    drop(super::Alive { live: below_cap, ctx: ctx.clone() });
    assert!(!ctx.has_requested_repaint());

    // Once a slot is free, ask spawns a worker and completes the check.
    assert!(app.preflight.worker.ask_with(&ctx, of, doc, &cache, false, true));
    assert!(app.preflight.worker.channels.is_some());
    assert!(app.preflight.worker.wait().is_some());
    app.preflight.stop();
}

/// The global default decides for the documents opened or created after it changes; a document's
/// own switch stays with it.
#[test]
fn the_global_default_applies_to_later_documents_only() {
    let (mut app, _) = overset_app();
    let ctx = crate::test_window::context();
    app.run("app.preflightForAll", json!({"on": false})).unwrap();
    assert!(super::issues(&mut app, &ctx).is_some(), "the open document is still checked");
    app.run("file.new", json!({})).unwrap();
    assert!(super::issues(&mut app, &ctx).is_none(), "a new document starts unchecked");
    app.run("preflight.setOn", json!({"on": true})).unwrap();
    assert!(super::issues(&mut app, &ctx).is_some(), "its own switch turns it on");
    let empty = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    assert!(crate::menus::menu_enabled(&empty, "app.preflightForAll"), "the default can be set with no document open");
}

/// Issues found under one profile are not shown as another's while the worker checks again.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_profile_change_drops_the_issues_of_the_profile_before() {
    let (mut app, _) = overset_app();
    let ctx = crate::test_window::context();
    assert!(super::issues(&mut app, &ctx).is_some());
    let (jobs, _done) = stalled_worker(&mut app);
    app.run("preflight.setProfile", json!({"name": "[Print Ready]"})).unwrap();
    assert!(super::issues(&mut app, &ctx).is_none(), "nothing found yet under the new profile");
    assert!(jobs.try_recv().is_ok_and(|job| job.of.same(&current(&app))), "the document is checked again");
}

#[test]
fn turning_live_preflight_off_stops_checks_and_clears_cached_issues() {
    let (mut app, id) = overset_app();
    let ctx = crate::test_window::context();
    assert_eq!(super::issues(&mut app, &ctx).unwrap().iter().filter(|i| i.severity == "error").count(), 1);
    assert_eq!(app.preflight.inline_checks, 1);

    app.run("preflight.setOn", json!({"on": false})).unwrap();
    assert!(super::issues(&mut app, &ctx).is_none());
    assert!(app.preflight.found.is_empty());
    for _ in 0..3 {
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
    }
    assert!(!ctx.has_requested_repaint());

    let checks = app.preflight.inline_checks;
    app.run("transform.move", json!({"ids": [id], "dx": 1.0, "dy": 0.0})).unwrap();
    assert!(super::issues(&mut app, &ctx).is_none());
    assert!(crate::panels::preflight_errors(&mut app, &ctx).is_none());
    assert_eq!(app.preflight.inline_checks, checks);
    assert!(!ctx.has_requested_repaint());

    // On-demand preflight still runs while live preflight is off.
    let manual = app.run("preflight.run", json!({})).unwrap();
    assert!(manual["issues"].as_array().unwrap().iter().any(|i| i["severity"] == "error"));

    assert!(app.run("preflight.setOn", json!({"on": "yes"})).is_err());
    assert!(!super::live(&app));

    app.run("preflight.setOn", json!({"on": true})).unwrap();
    assert_eq!(super::issues(&mut app, &ctx).unwrap().iter().filter(|i| i.severity == "error").count(), 1);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn preflight_toggle_updates_panel_and_status_bar_and_skips_edits() {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::NodeT as _;

    let (mut app, id) = overset_app();
    app.ui.dock_tab = "properties".into();
    let mut h = test_window::open(app, vec2(1200.0, 700.0));
    h.state_mut().app.run("window.panel", json!({"panel": "preflight"})).unwrap();
    h.run_steps(6);

    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "On").accesskit_node().toggled(), Some(Toggled::True));
    assert!(painted(&h, "1 error ▾"));
    assert!(h.query_by_role_and_label(Role::Button, "1 error, Preflight").is_some(), "the button's name says the count");
    assert!(h.query_all_by(|n| n.role() == Role::TreeItem && n.label().is_some_and(|l| l.contains("Overset"))).next().is_some());

    let before_dirty = h.state().app.session.active().unwrap().is_dirty();
    let before_undo = h.state().app.session.active().unwrap().history.undo.len();
    let on_box = h.get_by_role_and_label(Role::CheckBox, "On").rect().center();
    test_window::click_at(&mut h, on_box);

    assert!(!super::live(&h.state().app));
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "On").accesskit_node().toggled(), Some(Toggled::False));
    assert!(h.query_by_label("Preflight is off").is_some());
    assert!(h.query_all_by(|n| n.role() == Role::TreeItem && n.label().is_some_and(|l| l.contains("Overset"))).next().is_none());
    assert!(painted(&h, "Off ▾"));
    assert_eq!(h.state().app.session.active().unwrap().is_dirty(), before_dirty);
    assert_eq!(h.state().app.session.active().unwrap().history.undo.len(), before_undo);

    let checks = h.state().app.preflight.inline_checks;
    h.state_mut().app.run("transform.move", json!({"ids": [id], "dx": 1.0, "dy": 0.0})).unwrap();
    h.run_steps(6);
    assert_eq!(h.state().app.preflight.inline_checks, checks, "edits do not run live preflight while off");

    let status_btn = h.get_by_role_and_label(Role::Button, "Off, Preflight").rect().center();
    test_window::click_at(&mut h, status_btn);
    let enable_item = h.get_by_role_and_label(Role::MenuItemCheckBox, "Preflight Document");
    assert_eq!(enable_item.accesskit_node().toggled(), Some(Toggled::False));
    let enable_pos = enable_item.rect().center();
    test_window::click_at(&mut h, enable_pos);

    assert!(super::live(&h.state().app));
    assert!(painted(&h, "1 error ▾"));
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "On").accesskit_node().toggled(), Some(Toggled::True));
    assert!(h.query_all_by(|n| n.role() == Role::TreeItem && n.label().is_some_and(|l| l.contains("Overset"))).next().is_some());

    // Keyboard toggle via Space works without trapping Tab focus.
    h.get_by_role_and_label(Role::CheckBox, "On").focus();
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::CheckBox, "On").is_focused());
    h.key_press(egui::Key::Space);
    h.run_steps(4);
    assert!(!super::live(&h.state().app));
    h.key_press(egui::Key::Tab);
    h.run_steps(2);
    assert!(!h.get_by_role_and_label(Role::CheckBox, "On").is_focused());
}

/// Has Export PDF ask about preflight errors and write into a folder of its own, and gives that folder and the file.
#[cfg(not(target_arch = "wasm32"))]
fn exports_to_a_folder(app: &mut crate::DesignApp) -> (tempfile::TempDir, std::path::PathBuf) {
    app.run("preflight.options", json!({"checkBeforeOutput": true})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("out.pdf");
    let answer = pdf.clone();
    app.services.write = Some(Box::new(|path: &str, bytes: &[u8]| std::fs::write(path, bytes).map_err(|e| e.to_string())));
    app.answer_dialogs(move |request| match request {
        craft_dialogs::Request::File(_) => craft_dialogs::Answer::Paths(vec![answer.clone()]),
        craft_dialogs::Request::Message(_) => craft_dialogs::Answer::Cancelled,
    });
    (dir, pdf)
}

/// Export PDF confirmed before the worker has checked the document as it is: the alert says so and
/// nothing is checked on the interface thread. The worker's answer lets a clean document go on to
/// the export by itself and shows the errors of another; Continue doesn't wait for it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_alert_before_output_opens_while_the_document_is_checked() {
    use crate::preflight_output::ALERT;
    let asked = |app: &crate::DesignApp| app.ui.dialog.as_ref().filter(|d| d.id == ALERT).map(|d| d.fields["errors"].as_u64());
    for (errors, go_on) in [(0, false), (1, false), (1, true)] {
        let (mut app, id) = overset_app();
        if errors == 0 {
            app.run("selection.set", json!({"ids": [id]})).unwrap();
            app.run("edit.clear", json!({})).unwrap();
        }
        let (_dir, pdf) = exports_to_a_folder(&mut app);
        let (jobs, done) = stalled_worker(&mut app);
        crate::dialogs::open_pdf_export(&mut app);
        crate::dialogs::confirm(&mut app).unwrap();
        let mut h = test_window::open(app, vec2(1200.0, 700.0));
        h.run_steps(4);
        assert_eq!(asked(&h.state().app), Some(None), "still checking");
        assert!(!pdf.exists());
        assert_eq!(h.state().app.preflight.inline_checks, 0);
        if go_on {
            h.get_by_role_and_label(egui::accesskit::Role::Button, "Continue").click();
            h.run_steps(4);
        } else {
            let job = jobs.try_recv().expect("the document is queued for a check");
            done.send(super::check(&mut None, &mut super::LinkListChecks::default(), job)).unwrap();
            h.run_steps(4);
        }
        h.state_mut().app.settle_dialogs();
        if errors == 1 && !go_on {
            assert_eq!(asked(&h.state().app), Some(Some(1)), "the errors are said");
            assert!(!pdf.exists());
        } else {
            assert_eq!(asked(&h.state().app), None);
            assert!(pdf.exists(), "{:?}", h.state().app.ui.status);
        }
    }
}

/// The alert waits for the check of a document with one error. Another document, clean and
/// already checked, becomes active (as when a file read in the background opens). Nothing may be output.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn another_documents_clean_check_does_not_start_the_held_output() {
    let (mut app, _) = overset_app();
    let (_dir, pdf) = exports_to_a_folder(&mut app);
    let (_jobs, _done) = stalled_worker(&mut app);
    crate::dialogs::open_pdf_export(&mut app);
    crate::dialogs::confirm(&mut app).unwrap();
    assert!(app.ui.dialog.as_ref().is_some_and(|d| d.id == crate::preflight_output::ALERT));
    app.run("file.new", json!({"pages": 1})).unwrap();
    let (of, doc) = Checked::new(&app).unwrap();
    let cache = Arc::clone(&app.session.cache);
    app.preflight.check_here(of, &doc, &cache, 0.0);
    let mut h = test_window::open(app, vec2(1200.0, 700.0));
    h.run_steps(4);
    h.state_mut().app.settle_dialogs();
    assert!(!pdf.exists(), "the document with the error was exported without its check");
}

/// Escape in the frame that brings a clean result closes the alert: nothing is output.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn escape_goes_before_the_output_that_starts_by_itself() {
    let (mut app, id) = overset_app();
    app.run("selection.set", json!({"ids": [id]})).unwrap();
    app.run("edit.clear", json!({})).unwrap();
    let (_dir, pdf) = exports_to_a_folder(&mut app);
    let (jobs, done) = stalled_worker(&mut app);
    crate::dialogs::open_pdf_export(&mut app);
    crate::dialogs::confirm(&mut app).unwrap();
    let mut h = test_window::open(app, vec2(1200.0, 700.0));
    h.run_steps(4);
    let job = jobs.try_recv().expect("the document is queued for a check");
    done.send(super::check(&mut None, &mut super::LinkListChecks::default(), job)).unwrap();
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    h.state_mut().app.settle_dialogs();
    assert!(!pdf.exists());
}

/// A rule that is an error and isn't checked live keeps a document from going out unasked, until File › Preflight… has
/// checked the document as it is.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_error_rule_that_is_not_checked_live_is_named_before_output() {
    let (mut app, id) = overset_app();
    app.run("preflight.options", json!({"checkBeforeOutput": true})).unwrap();
    app.run("selection.set", json!({"ids": [id]})).unwrap();
    app.run("edit.clear", json!({})).unwrap();
    for (severity, asks) in [("warning", false), ("error", true)] {
        let settings = json!({"color": {"inkLimit": {"on": true, "severity": severity}}});
        app.run("preset.save", json!({"kind": "preflight", "name": severity, "settings": settings})).unwrap();
        app.run("preflight.options", json!({"workingProfile": severity})).unwrap();
        let (of, doc) = Checked::new(&app).unwrap();
        let cache = Arc::clone(&app.session.cache);
        app.preflight.check_here(of, &doc, &cache, 0.0);
        let held = |app: &mut crate::DesignApp| {
            let d = crate::dialogs::Dialog::new("pdfExport", json!({}));
            crate::preflight_output::hold(app, d).is_err()
        };
        assert_eq!(held(&mut app), asks, "{severity}");
        app.run("app.preflightNow", json!({})).unwrap();
        assert!(!held(&mut app), "{severity}: checked in full");
        app.run("frame.create", json!({"rect": [10, 10, 60, 60]})).unwrap();
    }
}

/// What File › Preflight… found stands while the worker finds the same, whose checks leave out the rules that aren't live,
/// and gives way to what a later check finds, in the panel and before output. A check from before it and a selection change
/// nothing.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_manual_check_gives_way_to_what_a_later_check_finds() {
    use crate::panels::preflight::checked_now;
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("art.png");
    let png = designcraft_render::Rendered { width: 10, height: 10, pixels: vec![200; 400] }.to_png();
    std::fs::write(&image, crate::tests::past_auto_embed(&png)).unwrap();
    let (mut app, _) = overset_app();
    app.run("file.place", json!({"path": image.to_string_lossy()})).unwrap();
    let inked = app.run("frame.create", json!({"rect": [72, 300, 172, 400]})).unwrap()["id"].clone();
    app.run("object.fill", json!({"swatch": "[Registration]", "ids": [inked.clone()]})).unwrap();
    app.run("preset.save", json!({"kind": "preflight", "name": "Ink", "settings": {"color": {"inkLimit": {"on": true}}}})).unwrap();
    app.run("preflight.options", json!({"workingProfile": "Ink", "checkBeforeOutput": true})).unwrap();
    let ctx = crate::test_window::context();
    let (jobs, done) = stalled_worker(&mut app);
    assert!(super::issues_at(&mut app, &ctx, 10.0).is_none());
    let before = jobs.try_recv().expect("the state is queued");
    app.run("app.preflightNow", json!({})).unwrap();
    let kinds = |app: &crate::DesignApp| checked_now(app).map(|issues| issues.iter().map(|i| i.kind).collect::<Vec<_>>());
    let found = kinds(&app).expect("a result");
    assert!(found.contains(&"inkLimit") && found.contains(&"overset") && !found.contains(&"missingLink"), "{found:?}");

    done.send(super::Found { of: before.of, nth: before.nth, issues: Arc::new(vec![]), took: std::time::Duration::ZERO, asked_at: 0.0 }).unwrap();
    super::issues_at(&mut app, &ctx, 20.0);
    assert_eq!(kinds(&app).as_ref(), Some(&found), "an earlier check");
    let revision = app.session.active().unwrap().revision;
    app.run("selection.set", json!({"ids": [inked]})).unwrap();
    assert_ne!(app.session.active().unwrap().revision, revision);
    assert_eq!(kinds(&app).as_ref(), Some(&found), "a selection");
    for (now, gone) in [(30.0, false), (40.0, true)] {
        if gone {
            std::fs::remove_file(&image).unwrap();
        }
        super::issues_at(&mut app, &ctx, now);
        let job = jobs.try_recv().expect("checked again");
        done.send(super::check(&mut None, &mut super::LinkListChecks::default(), job)).unwrap();
        super::issues_at(&mut app, &ctx, now + 0.5);
        assert_eq!(kinds(&app).as_ref(), (!gone).then_some(&found), "the file is gone: {gone}");
    }
    let output = crate::dialogs::Dialog::new("pdfExport", json!({}));
    assert!(crate::preflight_output::hold(&mut app, output).is_err());
    assert_eq!(app.ui.dialog.take().unwrap().fields["errors"], 2, "the overset text and the missing link");
    let mut h = test_window::open(app, vec2(1200.0, 700.0));
    h.run_steps(4);
    let link = h.query_all_by(|n| n.role() == egui::accesskit::Role::TreeItem && n.label().is_some_and(|l| l.contains("Missing link: "))).next();
    assert!(link.is_some());
}
