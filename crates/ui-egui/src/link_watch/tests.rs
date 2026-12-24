// The checks run on the native worker only.
#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use egui::{Pos2, Rect, vec2};
use egui_kittest::Harness;
use serde_json::json;

use super::*;
use crate::canvas::link_badges::{self, Badge};

fn png(w: u32) -> Vec<u8> {
    designcraft_render::Rendered { width: w, height: 4, pixels: vec![200u8; (w * 16) as usize] }.to_png()
}

/// An app that checks links on the calling thread, with a new document.
fn app() -> DesignApp {
    let launch: crate::edit_original::LaunchFn = Box::new(|_, _| Ok(()));
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services { launch: Some(launch), ..Default::default() });
    app.links_worker.inline = true;
    app.run("file.new", json!({})).unwrap();
    app
}

/// One frame of the watch with the window's focus as given.
fn tick(app: &mut DesignApp, focused: Option<bool>) {
    super::tick(app, &egui::Context::default(), focused);
}

/// The time between checks is up for the active document (the timer's check).
fn timer(app: &mut DesignApp) {
    let uid = app.session.active().unwrap().uid;
    app.links_worker.expire(uid);
}

/// Places `file` (linked) at 100,100, 200 pt wide, with nothing left selected → (frame, asset).
fn place(app: &mut DesignApp, file: &Path) -> (u64, u64) {
    let r = app.run("file.place", json!({"path": file.to_string_lossy(), "x": 100, "y": 100, "width": 200})).unwrap();
    app.run("selection.set", json!({"ids": []})).unwrap();
    (r["id"].as_u64().unwrap(), r["asset"].as_u64().unwrap())
}

fn state(app: &DesignApp, asset: u64) -> Option<LinkState> {
    app.link_watch.state(app.session.active().unwrap().uid, asset)
}

fn pixels(app: &DesignApp, asset: u64) -> Option<(u32, u32)> {
    app.session.doc().unwrap().doc.assets[&designcraft_doc::AssetId(asset)].pixels
}

fn undo_len(app: &DesignApp) -> usize {
    app.session.doc().unwrap().history.undo.len()
}

/// Coming back to the window checks every linked graphic again at once; between checks nothing
/// is looked at, until the time between checks is up.
#[test]
fn focus_regained_checks_the_links_again_and_so_does_the_timer() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    let mut app = app();
    let (_, asset) = place(&mut app, &file);
    tick(&mut app, Some(true));
    assert_eq!(state(&app, asset), Some(LinkState::Ok));
    // Another application saves a wider image while the window is away.
    std::fs::write(&file, png(9)).unwrap();
    tick(&mut app, Some(true));
    tick(&mut app, Some(true));
    assert_eq!(state(&app, asset), Some(LinkState::Ok), "not due yet");
    tick(&mut app, Some(false));
    tick(&mut app, Some(true));
    assert_eq!(state(&app, asset), Some(LinkState::Modified), "focus regained: checked");
    // The preference is off: shown, not updated.
    assert_eq!(pixels(&app, asset), Some((4, 4)));
    // Missing, found by the timer alone.
    std::fs::remove_file(&file).unwrap();
    tick(&mut app, Some(true));
    assert_eq!(state(&app, asset), Some(LinkState::Modified), "not due yet");
    timer(&mut app);
    tick(&mut app, Some(true));
    assert_eq!(state(&app, asset), Some(LinkState::Missing));
    // Another document: what was found about this one isn't shown for it.
    let uid = app.session.active().unwrap().uid;
    app.run("file.new", json!({})).unwrap();
    tick(&mut app, Some(true));
    assert_eq!(app.link_watch.state(uid, asset), None);
    assert!(!app.link_watch.flagged(app.session.active().unwrap().uid));
}

/// With Update Modified Links When DesignCraft Comes Back to the Front on, focus regained updates
/// every modified graphic in one undo step; off (the default), it only shows them.
#[test]
fn the_auto_update_preference_updates_modified_links_on_focus() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.png"), dir.path().join("b.png"));
    std::fs::write(&a, png(4)).unwrap();
    std::fs::write(&b, png(5)).unwrap();
    let mut app = app();
    assert!(!app.session.prefs.auto_update_links, "off by default");
    let (_, aa) = place(&mut app, &a);
    let (_, ab) = place(&mut app, &b);
    tick(&mut app, Some(true));
    std::fs::write(&a, png(8)).unwrap();
    std::fs::write(&b, png(10)).unwrap();
    // Off: focus back, nothing updated.
    let undo = undo_len(&app);
    tick(&mut app, Some(false));
    tick(&mut app, Some(true));
    assert_eq!((state(&app, aa), state(&app, ab)), (Some(LinkState::Modified), Some(LinkState::Modified)));
    assert_eq!((pixels(&app, aa), pixels(&app, ab)), (Some((4, 4)), Some((5, 4))));
    assert_eq!(undo_len(&app), undo);
    // On: focus back updates both, in one step.
    app.run("prefs.set", json!({"autoUpdateLinks": true})).unwrap();
    tick(&mut app, Some(false));
    tick(&mut app, Some(true));
    assert_eq!((pixels(&app, aa), pixels(&app, ab)), (Some((8, 4)), Some((10, 4))));
    assert_eq!(undo_len(&app), undo + 1, "one undo step");
    assert_eq!((state(&app, aa), state(&app, ab)), (Some(LinkState::Ok), Some(LinkState::Ok)));
    // The timer alone never updates, even with the preference on.
    std::fs::write(&a, png(3)).unwrap();
    timer(&mut app);
    tick(&mut app, Some(true));
    assert_eq!(state(&app, aa), Some(LinkState::Modified));
    assert_eq!(pixels(&app, aa), Some((8, 4)));
    // Undo puts the old copy back; the next check (the document changed) shows it modified.
    app.run("prefs.set", json!({"autoUpdateLinks": false})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    tick(&mut app, Some(true));
    assert_eq!(state(&app, ab), Some(LinkState::Modified));
}

/// A graphic opened with Edit Original is updated once a check sees its file changed while the
/// window is in front, even when the host never reported the window losing focus.
#[test]
fn an_edit_original_file_is_updated_without_a_focus_change() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    let mut app = app();
    let (frame, asset) = place(&mut app, &file);
    app.run("selection.set", json!({"ids": [frame]})).unwrap();
    app.run(crate::edit_original::EDIT_ORIGINAL, json!({})).unwrap();
    tick(&mut app, Some(true));
    std::fs::write(&file, png(7)).unwrap();
    // The window stays focused as far as the host says: the timer finds it and updates it.
    timer(&mut app);
    tick(&mut app, Some(true));
    assert_eq!(pixels(&app, asset), Some((7, 4)));
    // While the window is away it waits.
    std::fs::write(&file, png(6)).unwrap();
    timer(&mut app);
    tick(&mut app, Some(false));
    assert_eq!(pixels(&app, asset), Some((7, 4)));
}

/// During a gesture nothing is checked or updated (its next preview would put the old copy back)
/// and the Edit Original file isn't marked as seen: the update comes once the gesture ends.
#[test]
fn updates_wait_for_a_gesture_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    let mut app = app();
    let (frame, asset) = place(&mut app, &file);
    app.run("selection.set", json!({"ids": [frame]})).unwrap();
    app.run(crate::edit_original::EDIT_ORIGINAL, json!({})).unwrap();
    tick(&mut app, Some(true));
    std::fs::write(&file, png(7)).unwrap();
    app.session.begin_interaction("Move").unwrap();
    assert_eq!(crate::edit_original::refresh_edited(&mut app), 0);
    timer(&mut app);
    tick(&mut app, Some(true));
    assert_eq!(pixels(&app, asset), Some((4, 4)), "not during the gesture");
    app.session.commit_interaction().unwrap();
    tick(&mut app, Some(true));
    assert_eq!(pixels(&app, asset), Some((7, 4)), "after it");
}

/// The badges and the panel share one check: checks run on the panel's background worker, and a
/// document that links no file isn't checked at all.
#[test]
fn the_watch_uses_the_links_panels_worker() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    let mut app = app();
    app.links_worker.inline = false;
    let ctx = egui::Context::default();
    super::tick(&mut app, &ctx, Some(true));
    assert!(!app.links_worker.checking(), "nothing linked: nothing checked");
    let (_, asset) = place(&mut app, &file);
    std::fs::write(&file, png(9)).unwrap();
    let start = std::time::Instant::now();
    while state(&app, asset) != Some(LinkState::Modified) {
        assert!(start.elapsed() < std::time::Duration::from_secs(20), "the worker never answered");
        super::tick(&mut app, &ctx, Some(true));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(app.link_watch.flagged(app.session.active().unwrap().uid));
}

/// A check that finishes after the document changed (an edit, a Revert) doesn't update from what
/// it found: it shows the badges, and the next check, of the document as it is now, updates.
#[test]
fn a_check_of_an_older_state_updates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    let mut app = app();
    app.run("prefs.set", json!({"autoUpdateLinks": true})).unwrap();
    let (frame, asset) = place(&mut app, &file);
    tick(&mut app, Some(true));
    std::fs::write(&file, png(9)).unwrap();
    // Focus comes back and a check of the document as it is runs; then the document changes
    // before the watch takes that check in.
    tick(&mut app, Some(false));
    app.link_watch.focused = Some(false);
    let uid = app.session.active().unwrap().uid;
    app.links_worker.recheck(uid);
    app.link_watch.update_from = Some(std::time::Instant::now());
    let (snapshot, _) = super::snapshot(&mut app).unwrap();
    app.links_worker.refresh(&egui::Context::default(), &snapshot);
    app.run("transform.move", json!({"ids": [frame], "dx": 10, "dy": 0})).unwrap();
    let undo = undo_len(&app);
    let now = super::snapshot(&mut app).unwrap().0.key;
    super::take_in(&mut app, now);
    assert_eq!(state(&app, asset), Some(LinkState::Modified), "the badge shows");
    assert_eq!((pixels(&app, asset), undo_len(&app)), (Some((4, 4)), undo), "nothing updated");
    assert!(app.link_watch.update_from.is_some(), "the request to update is kept");
    // The next check is of the document as it is now: it updates.
    tick(&mut app, Some(false));
    assert_eq!(pixels(&app, asset), Some((9, 4)), "updated from a check of this state");
}

/// A linked text file that keeps its size but changes its words shows as modified in the Links
/// panel once a check has compared it.
#[test]
fn a_text_file_changed_at_the_same_size_shows_modified_after_a_check() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("story.txt");
    std::fs::write(&file, "Words one").unwrap();
    let mut app = app();
    app.run("file.place", json!({"path": file.to_string_lossy(), "link": true, "x": 100, "y": 100})).unwrap();
    let text_row = |app: &DesignApp| {
        let uid = app.session.active().unwrap().uid;
        let latest = app.links_worker.latest(uid).unwrap();
        latest.rows.iter().find(|r| r.get("story").is_some()).cloned().unwrap()
    };
    tick(&mut app, Some(true));
    assert_eq!(text_row(&app)["status"], "ok");
    // The same number of bytes, other words, saved a while ago.
    std::fs::write(&file, "Words two").unwrap();
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(past).unwrap();
    timer(&mut app);
    tick(&mut app, Some(true));
    assert_eq!(text_row(&app)["status"], "modified");
}

// ---- Canvas badges ----

fn harness(app: DesignApp) -> Harness<'static, DesignApp> {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(0.25).build_ui_state(
        |ui, app: &mut DesignApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn shown_badges(h: &Harness<'_, DesignApp>) -> Vec<Badge> {
    let app = h.state();
    let xf = crate::canvas::Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    link_badges::badges(app, &xf, Rect::EVERYTHING)
}

fn click(h: &mut Harness<'_, DesignApp>, p: Pos2) {
    h.hover_at(p);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
        h.step();
    }
    h.run_steps(2);
}

/// The modified badge sits inside the frame's top-left corner at a fixed size on screen; a click
/// on it updates the graphic in one undo step and selects nothing; undo shows it again.
#[test]
fn clicking_a_modified_badge_updates_the_graphic_without_selecting_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    let mut app = app();
    let (frame, asset) = place(&mut app, &file);
    let mut h = harness(app);
    assert!(shown_badges(&h).is_empty(), "an unchanged link has no badge");
    std::fs::write(&file, png(9)).unwrap();
    timer(h.state_mut());
    h.run_steps(16);
    let badges = shown_badges(&h);
    assert_eq!(badges.len(), 1);
    let b = badges[0];
    assert_eq!((b.asset, b.state), (asset, LinkState::Modified));
    assert_eq!(b.rect.size(), vec2(link_badges::SIZE, link_badges::SIZE));
    let frame_rect = {
        let app = h.state();
        let xf = crate::canvas::Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
        let doc = &app.session.doc().unwrap().doc;
        let layout = designcraft_tools::CanvasLayout::new(doc, false);
        xf.rect(layout.slots[0].xf.transform_rect_bbox(doc.item(designcraft_doc::ItemId(frame)).unwrap().bounds()))
    };
    assert!(frame_rect.contains(b.rect.min) && (b.rect.min - frame_rect.min).length() < 8.0, "{:?} in {frame_rect:?}", b.rect);
    // The same size at another zoom.
    h.state_mut().run("view.zoomIn", json!({})).unwrap();
    h.run_steps(2);
    assert_eq!(shown_badges(&h)[0].rect.size(), vec2(link_badges::SIZE, link_badges::SIZE));
    let b = shown_badges(&h)[0];
    let undo = undo_len(h.state());
    let item_before = h.state().session.doc().unwrap().doc.item(designcraft_doc::ItemId(frame)).unwrap().bounds();
    click(&mut h, b.rect.center());
    let app = h.state();
    assert_eq!(pixels(app, asset), Some((9, 4)), "updated");
    assert_eq!(undo_len(app), undo + 1, "one undo step");
    assert!(app.session.doc().unwrap().selection.items.is_empty(), "the click didn't select the frame");
    assert_eq!(app.session.doc().unwrap().doc.item(designcraft_doc::ItemId(frame)).unwrap().bounds(), item_before, "nor move it");
    assert!(shown_badges(&h).is_empty(), "the badge goes at once");
    // Undo: the old copy, so the badge is back after the next check.
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(16);
    assert_eq!(shown_badges(&h).iter().map(|b| b.state).collect::<Vec<_>>(), [LinkState::Modified]);
    // Hide Frame Edges hides the badges; so does Preview.
    h.state_mut().ui.frame_edges = false;
    assert!(shown_badges(&h).is_empty());
    h.state_mut().ui.frame_edges = true;
    h.state_mut().ui.screen_mode = crate::ScreenMode::Preview;
    assert!(shown_badges(&h).is_empty());
}

/// A badge sits on its graphic when an object on an earlier spread has enlarged that spread's
/// pasteboard, which pushes the later spreads down; and one whose place is outside its spread's
/// pasteboard (clipped away there) is not shown, so it can't take clicks over the next spread.
#[test]
fn badges_follow_each_spreads_own_pasteboard() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    let mut app = app();
    app.run("file.new", json!({"pages": 2, "facingPages": false})).unwrap();
    let r = app.run("file.place", json!({"path": file.to_string_lossy(), "spread": 1, "x": 100, "y": 100, "width": 200})).unwrap();
    let (frame, asset) = (r["id"].as_u64().unwrap(), r["asset"].as_u64().unwrap());
    // An object hanging well below the first page enlarges its spread's pasteboard once the
    // document is shown again; the second spread sits lower by what the first grew.
    let base = app.session.doc().unwrap().canvas_layout().slots[1].xf;
    app.run("frame.create", json!({"rect": [100, 900, 200, 1200]})).unwrap();
    app.run("layout.parents.edit", json!({"on": true})).unwrap();
    app.run("layout.parents.edit", json!({"on": false})).unwrap();
    app.run("selection.set", json!({"ids": []})).unwrap();
    std::fs::remove_file(&file).unwrap();
    let mut h = harness(app);
    h.run_steps(16);
    let frame_rect = |h: &Harness<'_, DesignApp>| {
        let app = h.state();
        let xf = crate::canvas::Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
        let st = app.session.doc().unwrap();
        xf.rect(st.canvas_layout().slots[1].xf.transform_rect_bbox(st.doc.item(designcraft_doc::ItemId(frame)).unwrap().bounds()))
    };
    assert_ne!(h.state().session.doc().unwrap().canvas_layout().slots[1].xf, base, "the second spread moved down");
    let badges = shown_badges(&h);
    assert_eq!(badges.len(), 1);
    let b = badges[0];
    assert_eq!((b.asset, b.state), (asset, LinkState::Missing));
    let fr = frame_rect(&h);
    assert!(fr.contains(b.rect.center()), "{:?} in {fr:?}", b.rect);

    // Moved so that its top-left corner is far outside its spread's pasteboard: no badge there.
    let (top, y) = {
        let st = h.state().session.doc().unwrap();
        let slot = &st.canvas_layout().slots[1];
        (slot.pasteboard.y0, slot.xf.transform_rect_bbox(st.doc.item(designcraft_doc::ItemId(frame)).unwrap().bounds()).y0)
    };
    h.state_mut().run("transform.move", json!({"ids": [frame], "dx": 0, "dy": top - y - 400.0})).unwrap();
    h.run_steps(4);
    assert!(shown_badges(&h).is_empty(), "a badge outside the pasteboard is clipped away");
}

/// A press on a badge dragged away is no click: nothing is updated, and the tool never saw the
/// press (no frame moved or selected).
#[test]
fn a_drag_from_a_badge_neither_updates_nor_moves_the_frame() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    let mut app = app();
    let (frame, asset) = place(&mut app, &file);
    std::fs::write(&file, png(9)).unwrap();
    let mut h = harness(app);
    h.run_steps(16);
    let b = shown_badges(&h)[0];
    let before = h.state().session.doc().unwrap().doc.item(designcraft_doc::ItemId(frame)).unwrap().bounds();
    let (a, to) = (b.rect.center(), b.rect.center() + vec2(80.0, 60.0));
    h.hover_at(a);
    h.step();
    h.event(egui::Event::PointerButton { pos: a, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.step();
    for k in 1..=4 {
        h.hover_at(a + (to - a) * (k as f32 / 4.0));
        h.step();
    }
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
    h.run_steps(3);
    let app = h.state();
    assert_eq!(pixels(app, asset), Some((4, 4)), "not updated");
    assert_eq!(app.session.doc().unwrap().doc.item(designcraft_doc::ItemId(frame)).unwrap().bounds(), before, "not moved");
    assert!(app.session.doc().unwrap().selection.items.is_empty(), "not selected");
}

/// A missing file's badge relinks: the click asks for the file.
#[test]
fn clicking_a_missing_badge_relinks() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    let other = dir.path().join("found.png");
    std::fs::write(&file, png(4)).unwrap();
    std::fs::write(&other, png(6)).unwrap();
    let mut app = app();
    let (_, asset) = place(&mut app, &file);
    std::fs::remove_file(&file).unwrap();
    app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some(other.to_string_lossy().to_string())));
    let mut h = harness(app);
    h.run_steps(16);
    let b = shown_badges(&h)[0];
    assert_eq!(b.state, LinkState::Missing);
    click(&mut h, b.rect.center());
    h.state_mut().settle_dialogs();
    h.run_steps(16);
    let app = h.state();
    assert_eq!(pixels(app, asset), Some((6, 4)), "relinked to the file chosen");
    assert!(shown_badges(&h).is_empty());
}

/// Coming back to the window with the preference on asks for an update from the check that
/// follows: a document with no links doesn't take it, so it isn't kept for a graphic linked
/// later.
#[test]
fn a_focus_request_does_not_outlive_a_document_without_links() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    let mut app = app();
    app.run("prefs.set", json!({"autoUpdateLinks": true})).unwrap();
    tick(&mut app, Some(false));
    tick(&mut app, Some(true));
    // Linked afterwards, the window already in front, then changed by another application.
    let (_, asset) = place(&mut app, &file);
    std::fs::write(&file, png(9)).unwrap();
    timer(&mut app);
    tick(&mut app, Some(true));
    assert_eq!(state(&app, asset), Some(LinkState::Modified));
    assert_eq!(pixels(&app, asset), Some((4, 4)), "shown modified, not updated: the window didn't come back");
}

/// A badge click on a graphic whose file isn't there to update from leaves the badge and says so.
#[test]
fn an_update_that_found_no_file_keeps_the_badge() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    let mut app = app();
    let (_, asset) = place(&mut app, &file);
    tick(&mut app, Some(true));
    std::fs::write(&file, png(9)).unwrap();
    timer(&mut app);
    tick(&mut app, Some(true));
    assert_eq!(state(&app, asset), Some(LinkState::Modified));
    std::fs::remove_file(&file).unwrap();
    app.ui.status.clear();
    assert!(!update_one(&mut app, asset));
    assert_eq!(state(&app, asset), Some(LinkState::Modified), "not shown as up to date");
    assert!(!app.ui.status.is_empty(), "the status line says it wasn't updated");
}

/// View › Extras › Hide Link Badge hides the clickable badges too.
#[test]
fn hiding_link_badges_hides_the_clickable_ones() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    std::fs::write(&file, png(4)).unwrap();
    let mut app = app();
    place(&mut app, &file);
    let mut h = harness(app);
    std::fs::write(&file, png(9)).unwrap();
    timer(h.state_mut());
    h.run_steps(16);
    assert_eq!(shown_badges(&h).len(), 1);
    h.state_mut().run("view.linkBadge", json!({})).unwrap();
    assert!(shown_badges(&h).is_empty());
    h.state_mut().run("view.linkBadge", json!({})).unwrap();
    assert_eq!(shown_badges(&h).len(), 1);
}
