//! Preferences › File Handling › Save documents as.

use std::sync::{Arc, Mutex};

use serde_json::json;

use crate::DesignApp;

#[test]
fn choosing_idml_makes_save_suggest_and_write_idml() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"title": "Brochure"})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 400, 200], "content": "text", "text": "Hello"})).unwrap();
    // Preferences › File Handling: InDesign Markup.
    app.run("app.preferences", json!({})).unwrap();
    let d = app.ui.dialog.as_mut().unwrap();
    assert_eq!(d.fields["saveFormat"], "designcraft", "DesignCraft's own format by default");
    d.fields.insert("saveFormat".into(), json!("idml"));
    crate::dialogs::confirm(&mut app).unwrap();
    assert_eq!(app.session.prefs.save_format, designcraft_engine::SaveFormat::Idml);
    // Save: the dialog suggests a .idml name; a name typed without an extension gets .idml.
    let dir = tempfile::tempdir().unwrap();
    let typed = dir.path().join("Brochure");
    let suggested = Arc::new(Mutex::new(String::new()));
    let seen = suggested.clone();
    app.answer_dialogs(move |request| {
        let craft_dialogs::Request::File(dialog) = request else { return craft_dialogs::Answer::Cancelled };
        assert_eq!(dialog.kind, craft_dialogs::Kind::Save);
        *seen.lock().unwrap() = dialog.file_name.clone().unwrap_or_default();
        craft_dialogs::Answer::Saved { path: typed.clone(), filter: None }
    });
    app.run("app.save", json!({})).unwrap();
    app.settle_dialogs();
    assert_eq!(*suggested.lock().unwrap(), "Brochure.idml");
    let path = dir.path().join("Brochure.idml");
    assert!(designcraft_idml::is_idml(&std::fs::read(&path).unwrap()));
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some(path.to_str().unwrap()));
    // Back to DesignCraft's format: Save As suggests .designcraft again.
    app.run("app.preferences", json!({})).unwrap();
    let d = app.ui.dialog.as_mut().unwrap();
    assert_eq!(d.fields["saveFormat"], "idml", "the dialog shows the current choice");
    d.fields.insert("saveFormat".into(), json!("designcraft"));
    crate::dialogs::confirm(&mut app).unwrap();
    let seen = suggested.clone();
    app.answer_dialogs(move |request| {
        let craft_dialogs::Request::File(dialog) = request else { return craft_dialogs::Answer::Cancelled };
        *seen.lock().unwrap() = dialog.file_name.clone().unwrap_or_default();
        craft_dialogs::Answer::Cancelled
    });
    app.run("app.saveDialog", json!({})).unwrap();
    app.settle_dialogs();
    // Started beside the saved file.
    let suggested = suggested.lock().unwrap().clone();
    assert_eq!(std::path::Path::new(&suggested).file_name().unwrap(), "Brochure.designcraft", "{suggested}");
}

#[test]
fn a_typed_extension_is_kept() {
    assert_eq!(super::run::with_save_extension("/a/Brochure", "idml"), "/a/Brochure.idml");
    assert_eq!(super::run::with_save_extension("/a/Brochure.idml", "designcraft"), "/a/Brochure.idml");
    assert_eq!(super::run::with_save_extension("/a/Brochure.designcraft", "idml"), "/a/Brochure.designcraft");
    assert_eq!(super::run::with_save_extension("/a/Brochure.IDML", "designcraft"), "/a/Brochure.IDML");
    // A dot in the name isn't an extension: the chosen format is added.
    assert_eq!(super::run::with_save_extension("/a/Issue 3.1", "idml"), "/a/Issue 3.1.idml");
    assert_eq!(super::run::with_save_extension("/a/v1.2 Brochure", "designcraft"), "/a/v1.2 Brochure.designcraft");
}
/// The web build saves by download: the download is named and written in the chosen format.
#[test]
fn a_download_save_follows_the_save_format() {
    for (format, ext) in [("idml", "idml"), ("designcraft", "designcraft")] {
        let dir = tempfile::tempdir().unwrap();
        // The title is a path in the temporary folder: on the desktop, marking the download
        // saved writes there too.
        let title = dir.path().join("Brochure").to_string_lossy().to_string();
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let got: Arc<Mutex<Vec<(String, Vec<u8>)>>> = Arc::default();
        let sink = got.clone();
        app.services.download = Some(Box::new(move |name: &str, bytes: &[u8]| {
            sink.lock().unwrap().push((name.to_string(), bytes.to_vec()));
            Ok(())
        }));
        app.run("prefs.set", json!({"saveFormat": format})).unwrap();
        app.run("file.new", json!({"title": title})).unwrap();
        app.run("frame.create", json!({"rect": [72, 72, 400, 200], "content": "text", "text": "Hello"})).unwrap();
        app.run("app.save", json!({})).unwrap();
        let got = got.lock().unwrap();
        let [(name, bytes)] = got.as_slice() else { panic!("one download: {:?}", got.len()) };
        assert!(name.ends_with(&format!("Brochure.{ext}")), "{name}");
        assert_eq!(designcraft_idml::is_idml(bytes), format == "idml", "{format}");
        assert!(!app.session.active().unwrap().is_dirty(), "the document counts as saved");
    }
}

/// Answers file dialogs with `path` using the response of the corresponding native panel.
fn answer_with(app: &mut DesignApp, path: &std::path::Path) {
    let path = path.to_path_buf();
    app.answer_dialogs(move |request| match request {
        craft_dialogs::Request::File(dialog) if dialog.kind == craft_dialogs::Kind::Save => {
            craft_dialogs::Answer::Saved { path: path.clone(), filter: None }
        }
        craft_dialogs::Request::File(_) => craft_dialogs::Answer::Paths(vec![path.clone()]),
        _ => craft_dialogs::Answer::Cancelled,
    });
}

/// A new document with a text frame holding an editorial note: IDML can't keep it.
fn document_with_a_note(app: &mut DesignApp, title: &str) {
    app.run("file.new", json!({"title": title})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 400, 200], "content": "text", "text": "Hello"})).unwrap();
    app.run("note.new", json!({"text": "Check this"})).unwrap();
}

#[test]
fn a_deferred_idml_save_uses_its_original_document() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    document_with_a_note(&mut app, "Original");
    let original = app.session.active().unwrap().uid;
    let path = dir.path().join("Original.idml");
    app.run("app.saveDialog", json!({"path": path.to_string_lossy()})).unwrap();
    app.run("file.new", json!({"title": "Later"})).unwrap();
    let later = app.session.active().unwrap().uid;
    crate::dialogs::confirm(&mut app).unwrap();
    assert_eq!(app.session.active().unwrap().uid, original);
    assert_eq!(app.session.active().unwrap().path.as_deref(), path.to_str());
    let other = app.session.documents().iter().find(|doc| doc.uid == later).unwrap();
    assert!(other.path.is_none());
    assert!(path.exists());
}

#[test]
fn a_deferred_idml_save_rejects_a_closed_original_document() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    document_with_a_note(&mut app, "Original");
    let path = dir.path().join("Original.idml");
    app.run("app.saveDialog", json!({"path": path.to_string_lossy()})).unwrap();
    app.run("file.close", json!({"index": 0})).unwrap();
    app.run("file.new", json!({"title": "Later"})).unwrap();
    let later = app.session.active().unwrap().uid;
    assert!(crate::dialogs::confirm(&mut app).is_err());
    assert_eq!(app.session.active().unwrap().uid, later);
    assert!(app.session.active().unwrap().path.is_none());
    assert!(!path.exists());
}

/// CodeRabbit on #1105: a save as IDML that would lose editorial notes asks first. Cancel saves
/// nothing; Save Anyway writes the IDML; Save as DesignCraft… asks where and writes DesignCraft's
/// format instead, which keeps the notes.
#[test]
fn an_idml_save_that_would_lose_notes_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("prefs.set", json!({"saveFormat": "idml"})).unwrap();
    document_with_a_note(&mut app, "Notes");
    let idml = dir.path().join("Notes.idml");
    answer_with(&mut app, &idml);

    // Cancel: nothing written, still unsaved.
    app.run("app.save", json!({})).unwrap();
    app.settle_dialogs();
    let d = app.ui.dialog.as_ref().expect("the IDML loss question");
    assert_eq!((d.id.as_str(), &d.fields["editorialNotes"], &d.fields["endnotes"]), ("idmlLoss", &json!(1), &json!(0)));
    crate::dialogs::cancel(&mut app);
    assert!(app.ui.dialog.is_none() && app.lossy_save.is_none());
    assert!(!idml.exists());
    assert!(app.session.active().unwrap().is_dirty());

    // Save Anyway: the IDML is written and the document counts as saved.
    app.run("app.save", json!({})).unwrap();
    app.settle_dialogs();
    crate::dialogs::confirm(&mut app).unwrap();
    assert!(designcraft_idml::is_idml(&std::fs::read(&idml).unwrap()));
    assert!(!app.session.active().unwrap().is_dirty());
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some(idml.to_str().unwrap()));

    // ⌘S to its own IDML file asks again; Save as DesignCraft… saves as DesignCraft instead.
    app.run("note.new", json!({"text": "And this"})).unwrap();
    let before = std::fs::read(&idml).unwrap();
    let native = dir.path().join("Notes.designcraft");
    answer_with(&mut app, &native);
    app.run("app.save", json!({})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("idmlLoss"));
    app.ui.dialog.as_mut().unwrap().fields.insert("asDesigncraft".into(), json!(true));
    crate::dialogs::confirm(&mut app).unwrap();
    app.settle_dialogs();
    assert_eq!(std::fs::read(&idml).unwrap(), before, "the IDML file is untouched");
    let saved = std::fs::read(&native).unwrap();
    assert!(!designcraft_idml::is_idml(&saved));
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some(native.to_str().unwrap()));
    assert!(!app.session.active().unwrap().is_dirty());

    // Save a Copy to an IDML name asks too; Cancel writes nothing.
    let copy = dir.path().join("Copy.idml");
    app.run("app.saveCopyDialog", json!({"path": copy.to_string_lossy()})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("idmlLoss"));
    crate::dialogs::cancel(&mut app);
    assert!(!copy.exists());
}

/// In a browser, the download asks the same question; Save as DesignCraft… downloads DesignCraft's
/// format.
#[test]
fn a_download_that_would_lose_notes_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    let title = dir.path().join("Notes").to_string_lossy().to_string();
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let got: Arc<Mutex<Vec<(String, Vec<u8>)>>> = Arc::default();
    let sink = got.clone();
    app.services.download = Some(Box::new(move |name: &str, bytes: &[u8]| {
        sink.lock().unwrap().push((name.to_string(), bytes.to_vec()));
        Ok(())
    }));
    app.run("prefs.set", json!({"saveFormat": "idml"})).unwrap();
    document_with_a_note(&mut app, &title);
    app.run("app.save", json!({})).unwrap();
    assert!(got.lock().unwrap().is_empty(), "nothing downloaded before the answer");
    app.ui.dialog.as_mut().unwrap().fields.insert("asDesigncraft".into(), json!(true));
    crate::dialogs::confirm(&mut app).unwrap();
    let got = got.lock().unwrap();
    let [(name, bytes)] = got.as_slice() else { panic!("one download: {:?}", got.len()) };
    assert!(name.ends_with("Notes.designcraft"), "{name}");
    assert!(!designcraft_idml::is_idml(bytes));
    assert!(!app.session.active().unwrap().is_dirty());
}

/// Don't ask again (with Save Anyway) stops the question for that document, for this session
/// only (it is kept by the app, not in the document or the preferences): another document is
/// still asked about.
#[test]
fn dont_ask_again_holds_for_the_document_in_this_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    document_with_a_note(&mut app, "Notes");
    let idml = dir.path().join("Notes.idml");
    // Not ticked: asked again next time.
    app.run("app.saveDialog", json!({"path": idml.to_string_lossy()})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().unwrap().fields["dontAskAgain"], false);
    crate::dialogs::confirm(&mut app).unwrap();
    app.run("note.new", json!({"text": "Two"})).unwrap();
    app.run("app.save", json!({})).unwrap();
    // Ticked, but Save as DesignCraft… chosen: it doesn't count.
    let d = app.ui.dialog.as_mut().expect("asked again");
    d.fields.insert("dontAskAgain".into(), json!(true));
    d.fields.insert("asDesigncraft".into(), json!(true));
    answer_with(&mut app, &dir.path().join("Notes.designcraft"));
    crate::dialogs::confirm(&mut app).unwrap();
    app.settle_dialogs();
    app.run("app.saveDialog", json!({"path": idml.to_string_lossy()})).unwrap();
    // Ticked with Save Anyway: saved, and not asked again for this document.
    app.ui.dialog.as_mut().expect("still asked").fields.insert("dontAskAgain".into(), json!(true));
    crate::dialogs::confirm(&mut app).unwrap();
    app.run("note.new", json!({"text": "Three"})).unwrap();
    app.run("app.save", json!({})).unwrap();
    assert!(app.ui.dialog.is_none(), "not asked again");
    assert!(!app.session.active().unwrap().is_dirty(), "saved as IDML");
    assert!(designcraft_idml::is_idml(&std::fs::read(&idml).unwrap()));
    // Another document is still asked about.
    document_with_a_note(&mut app, "Other");
    app.run("app.saveDialog", json!({"path": dir.path().join("Other.idml").to_string_lossy()})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("idmlLoss"));
    crate::dialogs::cancel(&mut app);
}

/// Hyphenation exceptions alone are enough for the IDML loss question.
#[test]
fn an_idml_save_that_would_lose_hyphenation_exceptions_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"title": "Words"})).unwrap();
    app.run("hyphenation.addException", json!({"word": "Zu~ckerkuchen"})).unwrap();
    let path = dir.path().join("Words.idml");
    app.run("app.saveDialog", json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("idmlLoss"));
    assert!(!path.exists());
}

/// Cross-reference formats with layered `<cs>` styles are enough for the IDML loss question.
#[test]
fn an_idml_save_that_would_lose_xref_style_layers_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"title": "Refs"})).unwrap();
    app.run("style.character.create", json!({"name": "Bold", "chars": {"size": 14}})).unwrap();
    app.run("style.character.create", json!({"name": "Italic", "chars": {"skew": 12}})).unwrap();
    app.run("xref.defineFormat", json!({"name": "Layered", "definition": "<cs name=\"Bold\"><cs name=\"Italic\"><pageNum /></cs></cs>"})).unwrap();
    let path = dir.path().join("Refs.idml");
    app.run("app.saveDialog", json!({"path": path.to_string_lossy()})).unwrap();
    let d = app.ui.dialog.as_ref().expect("asked first");
    assert_eq!((d.id.as_str(), &d.fields["xrefStyleLayers"]), ("idmlLoss", &json!(1)));
    assert!(!path.exists());
}

/// A deferred IDML save that passed preflight with zero losses must not pass `allowLoss: true` when
/// an edit introduces lossy cross-reference styling before the write runs (either on Esc or when
/// link checks finish).
#[test]
fn deferred_zero_loss_idml_save_rechecks_losses_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("art.png");
    std::fs::write(&image, designcraft_render::Rendered { width: 10, height: 10, pixels: vec![200; 400] }.to_png()).unwrap();
    let native = dir.path().join("Refs.designcraft");
    let mut first = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    first.run("file.new", json!({"title": "Refs"})).unwrap();
    first.run("file.place", json!({"path": image.to_string_lossy()})).unwrap();
    first.run("file.saveAs", json!({"path": native.to_string_lossy()})).unwrap();

    let add_layered_xref = |app: &mut DesignApp| {
        app.run("style.character.create", json!({"name": "Bold", "chars": {"size": 14}})).unwrap();
        app.run("style.character.create", json!({"name": "Italic", "chars": {"skew": 12}})).unwrap();
        app.run("xref.defineFormat", json!({"name": "Layered", "definition": "<cs name=\"Bold\"><cs name=\"Italic\"><pageNum /></cs></cs>"}))
            .unwrap();
    };

    // 1. Esc while link checks run triggers the waiting save immediately.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.open", json!({"path": native.to_string_lossy()})).unwrap();
    assert!(app.session.active().unwrap().links.checking());
    let idml = dir.path().join("Refs.idml");
    assert_eq!(app.run("app.saveDialog", json!({"path": idml.to_string_lossy()})).unwrap()["waiting"], true);
    assert!(app.ui.dialog.is_none());
    add_layered_xref(&mut app);
    app.run_waiting_save(true);
    let d = app.ui.dialog.as_ref().expect("re-prompted with idmlLoss");
    assert_eq!((d.id.as_str(), &d.fields["xrefStyleLayers"]), ("idmlLoss", &json!(1)));
    assert!(!idml.exists());
    assert!(app.session.active().unwrap().is_dirty());
    crate::dialogs::confirm(&mut app).unwrap();
    app.run_waiting_save(true);
    assert!(idml.exists());
    assert!(!app.session.active().unwrap().is_dirty());

    // 2. Link-check completion path also re-prompts before writing.
    let mut app2 = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app2.run("file.open", json!({"path": native.to_string_lossy()})).unwrap();
    assert!(app2.session.active().unwrap().links.checking());
    let idml2 = dir.path().join("Refs2.idml");
    assert_eq!(app2.run("app.saveDialog", json!({"path": idml2.to_string_lossy()})).unwrap()["waiting"], true);
    add_layered_xref(&mut app2);
    let ctx = crate::test_window::context();
    for _ in 0..1000 {
        if app2.waiting_save.is_none() {
            break;
        }
        app2.poll_link_checks(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(app2.waiting_save.is_none());
    let d2 = app2.ui.dialog.as_ref().expect("re-prompted when link checks finished");
    assert_eq!((d2.id.as_str(), &d2.fields["xrefStyleLayers"]), ("idmlLoss", &json!(1)));
    assert!(!idml2.exists());
    assert!(app2.session.active().unwrap().is_dirty());
}

/// Editing the document after `idmlLoss` opened invalidates the explicit consent snapshot so a
/// newly introduced lossy cross-reference format must be acknowledged before writing.
#[test]
fn explicit_idml_loss_consent_is_revalidated_after_edit() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    document_with_a_note(&mut app, "NotesAndRefs");
    let path = dir.path().join("NotesAndRefs.idml");
    app.run("app.saveDialog", json!({"path": path.to_string_lossy()})).unwrap();
    let d = app.ui.dialog.as_ref().expect("asked for editorial note");
    assert_eq!((d.id.as_str(), &d.fields["editorialNotes"], &d.fields["xrefStyleLayers"]), ("idmlLoss", &json!(1), &json!(0)));
    app.run("style.character.create", json!({"name": "Bold", "chars": {"size": 14}})).unwrap();
    app.run("style.character.create", json!({"name": "Italic", "chars": {"skew": 12}})).unwrap();
    app.run("xref.defineFormat", json!({"name": "Layered", "definition": "<cs name=\"Bold\"><cs name=\"Italic\"><pageNum /></cs></cs>"})).unwrap();
    crate::dialogs::confirm(&mut app).unwrap();
    assert!(!path.exists(), "stale consent must not write newly added lossy format");
    let d2 = app.ui.dialog.as_ref().expect("re-prompted with updated loss counts");
    assert_eq!((d2.id.as_str(), &d2.fields["editorialNotes"], &d2.fields["xrefStyleLayers"]), ("idmlLoss", &json!(1), &json!(1)));
    crate::dialogs::confirm(&mut app).unwrap();
    assert!(path.exists(), "fresh consent writes IDML");
}

/// A deferred desktop IDML save started under automation roots must keep those roots across
/// `idmlLoss` prompts, stale-consent retries, and `dontAskAgain` confirmations answered unconfined.
#[test]
fn deferred_idml_loss_prompt_preserves_automation_roots() {
    let dir = tempfile::tempdir().unwrap();
    let allowed = dir.path().join("allowed");
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&allowed).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let image = allowed.join("art.png");
    std::fs::write(&image, designcraft_render::Rendered { width: 10, height: 10, pixels: vec![200; 400] }.to_png()).unwrap();
    let native = allowed.join("Scoped.designcraft");
    let mut first = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    first.run("file.new", json!({"title": "Scoped"})).unwrap();
    first.run("file.place", json!({"path": image.to_string_lossy()})).unwrap();
    first.run("file.saveAs", json!({"path": native.to_string_lossy()})).unwrap();

    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.open", json!({"path": native.to_string_lossy()})).unwrap();
    assert!(app.session.active().unwrap().links.checking());

    let roots = designcraft_engine::file_access::AutomationRoots::new(&[allowed.as_path()], &[allowed.as_path()]).unwrap().unwrap();
    let blocked = outside.join("Blocked.idml");
    let started =
        designcraft_engine::file_access::confine(Some(&roots), || app.run("app.saveDialog", json!({"path": blocked.to_string_lossy()}))).unwrap();
    assert_eq!(started["waiting"], true);
    assert!(app.ui.dialog.is_none());

    app.run("style.character.create", json!({"name": "Bold", "chars": {"size": 14}})).unwrap();
    app.run("style.character.create", json!({"name": "Italic", "chars": {"skew": 12}})).unwrap();
    app.run("xref.defineFormat", json!({"name": "Layered", "definition": "<cs name=\"Bold\"><cs name=\"Italic\"><pageNum /></cs></cs>"})).unwrap();

    // Wait for link checks to finish unconfined; waiting_save restores `roots` and opens `idmlLoss`.
    let ctx = crate::test_window::context();
    for _ in 0..1000 {
        if app.waiting_save.is_none() && !app.session.active().unwrap().links.checking() {
            break;
        }
        app.poll_link_checks(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(app.waiting_save.is_none());
    assert!(!app.session.active().unwrap().links.checking());
    let d = app.ui.dialog.as_ref().expect("deferred zero-loss save opened idmlLoss");
    assert_eq!((d.id.as_str(), &d.fields["xrefStyleLayers"]), ("idmlLoss", &json!(1)));
    assert!(!blocked.exists());

    // Edit again so the first unconfined confirmation retries `idmlLoss` with stale consent.
    app.run("hyphenation.addException", json!({"word": "Zu~ckerkuchen"})).unwrap();
    crate::dialogs::confirm(&mut app).unwrap();
    let d2 = app.ui.dialog.as_ref().expect("stale consent re-prompted idmlLoss");
    assert_eq!((d2.id.as_str(), &d2.fields["hyphenationExceptions"], &d2.fields["xrefStyleLayers"]), ("idmlLoss", &json!(1), &json!(1)));
    assert!(!blocked.exists());

    // Even with Don't ask again ticked and an unconfined responder, the initiating write root holds.
    app.ui.dialog.as_mut().unwrap().fields.insert("dontAskAgain".into(), json!(true));
    let err = crate::dialogs::confirm(&mut app).unwrap_err();
    assert!(err.contains("outside the write root"), "{err}");
    assert!(!blocked.exists(), "blocked file must not be written outside initiating automation roots");
}

/// Browser Save must keep the output format chosen at initiation when renewing stale IDML consent,
/// even if `prefs.saveFormat` changes before the retry.
#[test]
fn browser_download_keeps_initial_format_on_idml_consent_retry() {
    let dir = tempfile::tempdir().unwrap();
    let title = dir.path().join("DownloadRetry").to_string_lossy().to_string();
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let got: Arc<Mutex<Vec<(String, Vec<u8>)>>> = Arc::default();
    let sink = got.clone();
    app.services.download = Some(Box::new(move |name: &str, bytes: &[u8]| {
        sink.lock().unwrap().push((name.to_string(), bytes.to_vec()));
        Ok(())
    }));
    app.run("prefs.set", json!({"saveFormat": "idml"})).unwrap();
    document_with_a_note(&mut app, &title);
    app.run("app.save", json!({})).unwrap();
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("idmlLoss"));
    assert!(got.lock().unwrap().is_empty());

    // Make the pending IDML consent stale and switch the save-format preference to DesignCraft.
    app.run("style.character.create", json!({"name": "Bold", "chars": {"size": 14}})).unwrap();
    app.run("style.character.create", json!({"name": "Italic", "chars": {"skew": 12}})).unwrap();
    app.run("xref.defineFormat", json!({"name": "Layered", "definition": "<cs name=\"Bold\"><cs name=\"Italic\"><pageNum /></cs></cs>"})).unwrap();
    app.run("prefs.set", json!({"saveFormat": "designcraft"})).unwrap();

    crate::dialogs::confirm(&mut app).unwrap();
    assert!(got.lock().unwrap().is_empty(), "stale consent must not download yet");
    let d2 = app.ui.dialog.as_ref().expect("re-prompted with refreshed IDML losses");
    assert_eq!((d2.id.as_str(), &d2.fields["editorialNotes"], &d2.fields["xrefStyleLayers"]), ("idmlLoss", &json!(1), &json!(1)));

    crate::dialogs::confirm(&mut app).unwrap();
    let got = got.lock().unwrap();
    let [(name, bytes)] = got.as_slice() else { panic!("expected one download, got {}", got.len()) };
    assert!(name.ends_with("DownloadRetry.idml"), "{name}");
    assert!(designcraft_idml::is_idml(bytes), "retry must stay IDML");
}

/// Cancelling an `idmlLoss` prompt that opened after a link-check wait must not complete Close or
/// Quit, even if the document was reverted to clean before Cancel was pressed.
#[test]
fn deferred_idml_loss_cancel_does_not_complete_close_or_quit() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("art.png");
    std::fs::write(&image, designcraft_render::Rendered { width: 10, height: 10, pixels: vec![200; 400] }.to_png()).unwrap();
    let native = dir.path().join("CloseQuit.designcraft");
    let idml = dir.path().join("CloseQuit.idml");
    let mut first = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    first.run("file.new", json!({"title": "CloseQuit"})).unwrap();
    first.run("file.place", json!({"path": image.to_string_lossy()})).unwrap();
    first.run("file.saveAs", json!({"path": native.to_string_lossy()})).unwrap();

    let add_layered_xref = |app: &mut DesignApp| -> usize {
        app.run("style.character.create", json!({"name": "Bold", "chars": {"size": 14}})).unwrap();
        app.run("style.character.create", json!({"name": "Italic", "chars": {"skew": 12}})).unwrap();
        app.run("xref.defineFormat", json!({"name": "Layered", "definition": "<cs name=\"Bold\"><cs name=\"Italic\"><pageNum /></cs></cs>"}))
            .unwrap();
        3
    };
    let undo_to_clean = |app: &mut DesignApp, steps: usize| {
        for _ in 0..steps {
            app.run("edit.undo", json!({})).unwrap();
        }
        assert!(!app.session.active().unwrap().is_dirty(), "document reverted to clean before cancel");
    };

    // 1. Close path.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.open", json!({"path": native.to_string_lossy()})).unwrap();
    assert!(app.session.active().unwrap().links.checking());
    app.session.active_mut().unwrap().path = Some(idml.to_string_lossy().to_string());
    app.run("frame.create", json!({"rect": [10, 10, 100, 100]})).unwrap();
    crate::menus::close_document(&mut app, Some(0));
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("closeDocument"));
    crate::dialogs::confirm(&mut app).unwrap();
    assert!(app.waiting_save.is_some());
    let steps = 1 + add_layered_xref(&mut app);
    app.run_waiting_save(true);
    assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("idmlLoss"));
    undo_to_clean(&mut app, steps);
    crate::dialogs::cancel(&mut app);
    assert_eq!(app.session.documents().len(), 1, "cancelled idmlLoss must not close the document");

    // 2. Quit path.
    let ctx = crate::test_window::context();
    let quit_frame = |app: &mut DesignApp, close: bool| {
        let mut raw = egui::RawInput::default();
        if close {
            raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        }
        let mut out = ctx.run_ui(raw, |ui| app.handle_quit(ui.ctx()));
        out.textures_delta.clear();
    };
    let mut app2 = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app2.run("file.open", json!({"path": native.to_string_lossy()})).unwrap();
    assert!(app2.session.active().unwrap().links.checking());
    app2.session.active_mut().unwrap().path = Some(idml.to_string_lossy().to_string());
    app2.run("frame.create", json!({"rect": [10, 10, 100, 100]})).unwrap();
    quit_frame(&mut app2, true);
    assert_eq!(app2.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("closeDocument"));
    crate::dialogs::confirm(&mut app2).unwrap();
    assert!(app2.waiting_save.is_some());
    quit_frame(&mut app2, false);
    assert!(app2.quitting.is_some(), "Quit must keep waiting while link-check save is pending");
    let steps2 = 1 + add_layered_xref(&mut app2);
    app2.run_waiting_save(true);
    assert_eq!(app2.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("idmlLoss"));
    undo_to_clean(&mut app2, steps2);
    crate::dialogs::cancel(&mut app2);
    assert!(app2.quitting.is_none(), "cancelled idmlLoss must stop Quit");
    assert_eq!(app2.session.documents().len(), 1, "cancelled idmlLoss must keep the document open");
}
