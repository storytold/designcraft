//! The warnings about missing or modified links: once when a document opens, and before output.

use super::*;
use crate::DesignApp;
use crate::app::link_open::LinkProblems;
use designcraft_engine::FindMissingLinks;

/// A saved document in `dir` that links `art.png` beside it (too large to be embedded on placing).
fn linked_document(dir: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let image = dir.join("art.png");
    let png = designcraft_render::Rendered { width: 10, height: 10, pixels: vec![200; 400] }.to_png();
    std::fs::write(&image, crate::tests::past_auto_embed(&png)).unwrap();
    let doc = dir.join("doc.designcraft");
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("file.place", json!({"path": image.to_string_lossy()})).unwrap();
    app.run("file.saveAs", json!({"path": doc.to_string_lossy()})).unwrap();
    (doc, image)
}

/// An app that opens `doc` with the search on open off and the warning as `warn` says.
fn opened(doc: &std::path::Path, warn: bool) -> DesignApp {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.prefs.find_missing_links = FindMissingLinks::Off;
    app.session.prefs.check_links_on_open = warn;
    app.run("file.open", json!({"path": doc.to_string_lossy()})).unwrap();
    app
}

/// Frames until the links worker's statuses for the active document are known and pass `done`
/// (two seconds at most).
fn settle(app: &mut DesignApp, ctx: &egui::Context, frame: impl Fn(&mut DesignApp, &egui::Context), done: impl Fn(&LinkProblems) -> bool) {
    let uid = app.session.active().unwrap().uid;
    for _ in 0..200 {
        frame(app, ctx);
        if app.link_problems(uid).is_some_and(|problems| done(&problems)) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn a_missing_link_is_warned_about_once_when_its_document_opens() {
    let dir = tempfile::tempdir().unwrap();
    let (doc, image) = linked_document(dir.path());
    std::fs::remove_file(&image).unwrap();
    let ctx = crate::test_window::context();

    let mut app = opened(&doc, true);
    settle(&mut app, &ctx, DesignApp::poll_link_open, |problems| !problems.missing.is_empty());
    let d = app.ui.dialog.as_ref().expect("the warning opens once the statuses are known");
    assert_eq!(d.id, link_forms::WARNING);
    assert!(d.fields["missing"].as_array().unwrap().iter().any(|name| name == "art.png"), "{:?}", d.fields);
    cancel(&mut app);
    for _ in 0..3 {
        app.poll_link_open(&ctx);
    }
    assert!(app.ui.dialog.is_none(), "the warning shows once per opened document");

    // The same missing link, known as missing, with the preference off.
    let mut app = opened(&doc, false);
    settle(&mut app, &ctx, DesignApp::poll_link_open, |problems| !problems.missing.is_empty());
    let uid = app.session.active().unwrap().uid;
    assert!(app.link_problems(uid).is_some_and(|problems| !problems.missing.is_empty()), "the link is known to be missing");
    app.poll_link_open(&ctx);
    assert!(app.ui.dialog.is_none(), "Check Links When Opening Documents off: no warning");
}

#[test]
fn pdf_export_asks_about_a_modified_link_before_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let (doc, image) = linked_document(dir.path());
    std::fs::write(&image, designcraft_render::Rendered { width: 12, height: 12, pixels: vec![40; 576] }.to_png()).unwrap();
    let ctx = crate::test_window::context();
    let mut app = opened(&doc, false);
    app.services.write = Some(Box::new(|path: &str, bytes: &[u8]| std::fs::write(path, bytes).map_err(|e| e.to_string())));
    settle(&mut app, &ctx, |app, ctx| app.link_rows(ctx, None), |problems| !problems.modified.is_empty());
    let pdf = dir.path().join("out.pdf");
    let answer = pdf.clone();
    app.answer_dialogs(move |request| match request {
        craft_dialogs::Request::File(_) => craft_dialogs::Answer::Paths(vec![answer.clone()]),
        craft_dialogs::Request::Message(_) => craft_dialogs::Answer::Cancelled,
    });

    open_pdf_export(&mut app);
    let export = app.ui.dialog.as_ref().unwrap().fields.clone();
    confirm(&mut app).unwrap();
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some(link_forms::OUTPUT), "asked before the file");
    // Cancel, the default button: back to the export dialog as it was, nothing written.
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    let d = app.ui.dialog.as_ref().unwrap();
    assert_eq!((d.id.as_str(), &d.fields), ("pdfExport", &export));
    assert!(!pdf.exists());

    confirm(&mut app).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("action".into(), json!("update"));
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    let rows = app.session.execute("links.list", &json!({})).unwrap();
    assert_eq!(rows[0]["status"], "ok", "Update and Continue updates the link: {rows:?}");
    assert!(pdf.exists(), "and goes on to the save step and the export: {:?}", app.ui.status);
}

/// The check before output looks at the files as they are when OK is pressed: a file changed
/// after the Links panel's rows were made still stops the export.
#[test]
fn pdf_export_asks_about_a_link_changed_after_its_row_was_shown() {
    let dir = tempfile::tempdir().unwrap();
    let (doc, image) = linked_document(dir.path());
    let ctx = crate::test_window::context();
    let mut app = opened(&doc, false);
    for _ in 0..1000 {
        if !app.session.active().unwrap().links.checking() {
            break;
        }
        app.poll_link_checks(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    settle(&mut app, &ctx, |app, ctx| app.link_rows(ctx, None), LinkProblems::is_empty);
    let uid = app.session.active().unwrap().uid;
    assert!(app.link_problems(uid).is_some_and(|problems| problems.is_empty()), "the rows say the link is fine");
    std::fs::write(&image, designcraft_render::Rendered { width: 12, height: 12, pixels: vec![40; 576] }.to_png()).unwrap();

    open_pdf_export(&mut app);
    confirm(&mut app).unwrap();
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some(link_forms::OUTPUT), "asked before the file");
}

/// Check Before Export, Print And Package, once turned on, asks about preflight errors before the file: Show Preflight,
/// the default button, writes nothing, and Continue goes on.
#[test]
fn pdf_export_asks_about_preflight_errors_before_the_file() {
    use crate::preflight_output::ALERT;
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("out.pdf");
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.services.write = Some(Box::new(|path: &str, bytes: &[u8]| std::fs::write(path, bytes).map_err(|e| e.to_string())));
    app.run("file.new", json!({"pages": 1})).unwrap();
    let text = "Words that do not fit the frame. ".repeat(40);
    app.run("frame.create", json!({"rect": [72, 72, 200, 100], "content": "text", "text": text})).unwrap();
    let answer = pdf.clone();
    app.answer_dialogs(move |request| match request {
        craft_dialogs::Request::File(_) => craft_dialogs::Answer::Paths(vec![answer.clone()]),
        craft_dialogs::Request::Message(_) => craft_dialogs::Answer::Cancelled,
    });
    let asked = |app: &DesignApp| app.ui.dialog.as_ref().is_some_and(|d| d.id == ALERT);

    open_pdf_export(&mut app);
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert!(!asked(&app) && pdf.exists(), "not turned on: {:?}", app.ui.status);
    std::fs::remove_file(&pdf).unwrap();

    app.run("preflight.options", json!({"checkBeforeOutput": true})).unwrap();
    open_pdf_export(&mut app);
    confirm(&mut app).unwrap();
    assert!(asked(&app));
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert!(app.ui.dialog.is_none() && !pdf.exists(), "Show Preflight exports nothing");

    open_pdf_export(&mut app);
    confirm(&mut app).unwrap();
    app.ui.dialog.as_mut().unwrap().fields.insert("action".into(), json!("continue"));
    confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert!(!asked(&app) && pdf.exists(), "Continue exports: {:?}", app.ui.status);
}
