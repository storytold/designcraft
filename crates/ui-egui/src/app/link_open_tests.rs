//! Who asked for a check, a search or an output decides which files it may look at.

use super::*;
use designcraft_engine::file_access::confine;
use std::path::{Path, PathBuf};

/// `in/doc.designcraft` links `outside/near.png`, which is there, and `outside/art.png`, which was
/// moved to `outside/moved/art.png`. The agent's folder is `in`.
struct Folders {
    _dir: tempfile::TempDir,
    doc: PathBuf,
    outside: PathBuf,
    agent: Asker,
}

fn folders() -> Folders {
    let dir = tempfile::tempdir().unwrap();
    let (inside, outside) = (dir.path().join("in"), dir.path().join("outside"));
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::create_dir_all(outside.join("moved")).unwrap();
    let mut app = app();
    app.run("file.new", json!({})).unwrap();
    for (name, grey, x) in [("near.png", 200, 50), ("art.png", 40, 150)] {
        let png = designcraft_render::Rendered { width: 10, height: 10, pixels: vec![grey; 400] }.to_png();
        let path = outside.join(name);
        std::fs::write(&path, crate::tests::past_auto_embed(&png)).unwrap();
        // At a place of its own: without one it would fill the frame just placed.
        app.run("file.place", json!({"path": path.to_string_lossy(), "x": x, "y": 50})).unwrap();
    }
    let doc = inside.join("doc.designcraft");
    app.run("file.saveAs", json!({"path": doc.to_string_lossy()})).unwrap();
    std::fs::rename(outside.join("art.png"), outside.join("moved/art.png")).unwrap();
    let agent = AutomationRoots::new(&[&inside], &[]).unwrap();
    Folders { _dir: dir, doc, outside, agent }
}

fn app() -> DesignApp {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.prefs.find_missing_links = FindMissingLinks::Off;
    app
}

/// An app in which `asker` opened `doc`.
fn opened(doc: &Path, asker: &Asker, warn: bool) -> DesignApp {
    let mut app = app();
    app.session.prefs.check_links_on_open = warn;
    run_for(asker, || app.run("file.open", json!({"path": doc.to_string_lossy()}))).unwrap();
    app
}

/// Frames, outside every scope, until `done` (five seconds at most).
fn frames(app: &mut DesignApp, ctx: &egui::Context, done: impl Fn(&DesignApp) -> bool) {
    for _ in 0..500 {
        app.poll_link_open(ctx);
        if done(app) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the document's links never got there");
}

fn relinked(app: &DesignApp, folders: &Folders) -> bool {
    let moved = folders.outside.join("moved/art.png");
    app.session.active().unwrap().doc.assets.values().any(|a| a.link.as_deref().is_some_and(|link| Path::new(link) == moved))
}

fn missing(problems: &LinkProblems) -> Vec<&str> {
    let mut names: Vec<&str> = problems.missing.iter().map(|(_, name)| name.as_str()).collect();
    names.sort_unstable();
    names
}

/// Search Near Document, chosen in the warning by `asker`.
fn search(app: &mut DesignApp, asker: &Asker) {
    let uid = app.session.active().unwrap().uid;
    let mut d = crate::dialogs::link_forms::warning_dialog(uid, &LinkProblems::default(), true);
    d.fields.insert("action".into(), json!("search"));
    app.ui.dialog = Some(d);
    run_for(asker, || crate::dialogs::confirm(app)).unwrap();
}

#[test]
fn search_near_document_looks_where_whoever_asked_may() {
    let ctx = crate::test_window::context();
    let f = folders();
    for (opener, asker) in [(&None, &f.agent), (&f.agent, &None)] {
        let mut app = opened(&f.doc, opener, false);
        frames(&mut app, &ctx, |app| app.link_open.pending.is_empty());
        search(&mut app, asker);
        frames(&mut app, &ctx, |app| app.link_open.pending.is_empty());
        assert_eq!(relinked(&app, &f), asker.is_none(), "opened by an agent: {}", opener.is_some());
    }
}

/// A search asked for while another's is waiting for statuses, running, or waiting to relink
/// takes its place, with who asked.
#[test]
fn a_later_search_replaces_who_asked() {
    let ctx = crate::test_window::context();
    let f = folders();
    let stages: [fn(&Step) -> bool; 3] =
        [|step| matches!(step, Step::Settling { .. }), |step| matches!(step, Step::Searching { .. }), |step| matches!(step, Step::Found { .. })];
    for (first, second) in [(&None, &f.agent), (&f.agent, &None)] {
        for (at, stage) in stages.iter().enumerate() {
            let mut app = opened(&f.doc, &None, false);
            frames(&mut app, &ctx, |app| app.link_open.pending.is_empty());
            search(&mut app, first);
            if at > 0 {
                // An open dialog keeps what was found waiting.
                app.ui.dialog = Some(crate::dialogs::Dialog::new("test", json!({})));
                frames(&mut app, &ctx, |app| app.link_open.pending.values().any(|p| stage(&p.step)));
            }
            assert!(app.link_open.pending.values().any(|p| stage(&p.step)));
            search(&mut app, second);
            frames(&mut app, &ctx, |app| app.link_open.pending.is_empty());
            assert_eq!(relinked(&app, &f), second.is_none(), "replaced at stage {at}, first by an agent: {}", first.is_some());
        }
    }
}

/// The warning about a document an agent opened says what the agent may know, whatever the canvas
/// shows of the same links, whichever of the two asks first.
#[test]
fn the_warning_and_the_canvas_keep_their_own_statuses() {
    let ctx = crate::test_window::context();
    let f = folders();
    for canvas_first in [true, false] {
        let mut app = opened(&f.doc, &f.agent, true);
        let uid = app.session.active().unwrap().uid;
        if canvas_first {
            for _ in 0..500 {
                app.link_rows(&ctx, None);
                if app.link_problems(uid).is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        let mut canvas = None;
        for _ in 0..500 {
            app.poll_link_open(&ctx);
            app.link_rows(&ctx, None);
            canvas = app.link_problems(uid);
            if canvas.is_some() && app.ui.dialog.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(missing(&canvas.expect("the canvas has its statuses")), ["art.png"], "canvas first: {canvas_first}");
        let d = app.ui.dialog.as_ref().expect("the warning opens once the statuses are known");
        let mut named: Vec<_> = d.fields["missing"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        named.sort_unstable();
        assert_eq!(named, ["art.png", "near.png"], "canvas first: {canvas_first}");
    }
}

#[test]
fn the_check_before_output_asks_only_files_its_caller_may() {
    let f = folders();
    let app = opened(&f.doc, &None, false);
    let rows = |asker: &Asker| {
        // The files may take longer than one check waits.
        let rows = run_for(asker, || (0..20).find_map(|_| crate::dialogs::link_forms::current_rows(&app)));
        LinkProblems::from_rows(&rows.expect("the files answer")).unwrap()
    };
    assert_eq!(missing(&rows(&None)), ["art.png"]);
    assert_eq!(missing(&rows(&f.agent)), ["art.png", "near.png"]);
}

/// An output an agent confirmed, held for its links and continued by the person, still runs
/// inside the agent's folders; one the person confirmed and an agent continues does too.
#[test]
fn a_held_output_runs_for_whoever_confirmed_it() {
    let f = folders();
    for (confirmed, continued) in [(&f.agent, &None), (&None, &f.agent), (&None, &None)] {
        let mut app = opened(&f.doc, &None, false);
        let cover = f.outside.join("near.png");
        app.ui.dialog = Some(crate::dialogs::Dialog::new("epubExport", json!({"coverImage": cover.to_string_lossy()})));
        run_for(confirmed, || {
            for _ in 0..20 {
                let d = app.ui.dialog.take().unwrap();
                if crate::dialogs::link_forms::hold_output(&mut app, d.clone()).is_err() {
                    return;
                }
                app.ui.dialog = Some(d);
            }
        });
        assert!(app.link_open.held_output.is_some(), "asked about the missing link first");
        app.ui.dialog.as_mut().unwrap().fields.insert("action".into(), json!("continue"));
        // Handed over at once, so the export's own answer comes back.
        app.services.download = Some(Box::new(|_: &str, _: &[u8]| Ok(())));
        app.services.write = Some(Box::new(|_: &str, _: &[u8]| Ok(())));
        let result = run_for(continued, || crate::dialogs::confirm(&mut app));
        let agents = confirmed.is_some() || continued.is_some();
        assert_eq!(result.is_err(), agents, "the cover image is outside the agent's folders: {result:?}");
    }
}

#[test]
fn a_relink_starts_in_a_folder_its_caller_may_read() {
    let f = folders();
    let mut app = opened(&f.doc, &None, false);
    app.session.prefs.relink_folder = designcraft_engine::RelinkFolder::Original;
    let near = app.session.active().unwrap().doc.assets.values().find(|a| a.name == "near.png").unwrap().id.0;
    assert_eq!(app.relink_start_folder(Some(near)), Some(f.outside.clone()));
    let inside = f.doc.parent().map(Path::to_path_buf);
    assert_eq!(confine(f.agent.as_ref(), || app.relink_start_folder(Some(near))), inside);
    app.session.prefs.relink_folder = designcraft_engine::RelinkFolder::Recent;
    app.ui.last_relink_folder = Some(f.outside.to_string_lossy().into_owned());
    assert_eq!(confine(f.agent.as_ref(), || app.relink_start_folder(Some(near))), inside);
}

/// The print dialog held for a missing link, then continued: from the window it prints in the
/// background, as its own OK does; from a programmatic caller it returns the finished receipt.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_held_print_continues_as_the_answer_was_given() {
    let _serial = designcraft_engine::cmd::print_testing::serialize();
    let f = folders();
    for window in [true, false] {
        let mut app = opened(&f.doc, &None, false);
        app.ui.language = "en".to_owned();
        crate::dialogs::open_print(&mut app);
        for _ in 0..20 {
            let d = app.ui.dialog.take().unwrap();
            if crate::dialogs::link_forms::hold_output(&mut app, d.clone()).is_err() {
                break;
            }
            app.ui.dialog = Some(d);
        }
        assert!(app.link_open.held_output.is_some(), "asked about the missing link first");
        app.ui.dialog.as_mut().unwrap().fields.insert("action".into(), json!("continue"));
        let held = designcraft_engine::cmd::print_testing::hold_next_print();
        if window {
            let result = crate::dialogs::confirm_from_window(&mut app).unwrap();
            assert_eq!(result["pending"], true, "{result}");
            assert!(held.wait_until_held() && !held.ran_here(), "the window's continuation printed in the background");
            held.release();
            assert!(app.session.wait_for_print(std::time::Duration::from_secs(10)));
        } else {
            let result = crate::dialogs::confirm(&mut app).unwrap();
            assert_eq!(result["submissions"][0]["receipt"], "request id is held-1", "{result}");
            assert!(result.get("pending").is_none());
            assert!(held.wait_until_held() && held.ran_here(), "a programmatic continuation returned its finished submission");
            assert!(app.printing.is_none());
        }
    }
}
