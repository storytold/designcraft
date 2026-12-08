//! Public desktop Save/Save As routes using our own synthetic document.
use designcraft_ui_egui::{DesignApp, Services};
use serde_json::json;

#[test]
fn save_conflict_from_the_save_menu_preserves_the_other_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shared.designcraft");
    let mut app = DesignApp::new(designcraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("file.saveAs", json!({"path":path})).unwrap();
    let mut other = designcraft_engine::Session::new();
    other.execute("file.open", &json!({"path":path})).unwrap();
    app.run("frame.create", json!({"rect":[36,36,200,100],"content":"text","text":"GUI writer","caret":false})).unwrap();
    app.run("app.save", json!({})).unwrap();
    assert!(other.execute("file.save", &json!({})).is_err(), "the API cannot erase the GUI save");
    other.execute("file.open", &json!({"path":path})).unwrap();
    other.execute("frame.create", &json!({"rect":[36,36,200,100],"content":"text","text":"API writer","caret":false})).unwrap();
    other.execute("file.save", &json!({})).unwrap();
    let disk = std::fs::read(&path).unwrap();
    app.run("frame.create", json!({"rect":[36,36,200,100],"content":"text","text":"Unsaved GUI","caret":false})).unwrap();
    let error = app.run("app.save", json!({})).unwrap_err();
    assert!(error.contains("onDiskChanged"), "{error}");
    assert!(app.run("app.saveDialog", json!({"path":path})).unwrap_err().contains("onDiskChanged"));
    assert!(app.session.doc().unwrap().is_dirty());
    assert_eq!(std::fs::read(&path).unwrap(), disk, "the menu cannot erase the API save");
    app.run("app.saveDialog", json!({"path":dir.path().join("GUI copy.designcraft")})).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), disk);
}

fn idml_app(path: &std::path::Path) -> DesignApp {
    let mut services = Services::default();
    services.write = Some(Box::new(|path, bytes| std::fs::write(path, bytes).map_err(|e| e.to_string())));
    let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
    app.session.prefs.save_format = designcraft_engine::SaveFormat::Idml;
    app.run("file.new", json!({})).unwrap();
    app.run("file.saveAs", json!({"path":path})).unwrap();
    app.run("frame.create", json!({"rect":[36,36,200,100],"content":"text","text":"GUI export","caret":false})).unwrap();
    app
}

#[test]
fn idml_menu_export_refreshes_its_own_baseline_without_marking_saved() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("own.idml");
    let mut app = idml_app(&path);
    let saved_revision = app.session.doc().unwrap().saved_revision;
    app.run("app.exportIdml", json!({"path":path})).unwrap();
    assert!(app.session.doc().unwrap().is_dirty());
    assert_eq!(app.session.doc().unwrap().saved_revision, saved_revision);
    app.run("app.save", json!({})).unwrap();
    assert!(!app.session.doc().unwrap().is_dirty());
}

#[test]
fn idml_menu_export_cannot_replace_a_newer_own_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("own.idml");
    let mut app = idml_app(&path);
    let mut other = designcraft_engine::Session::new();
    other.prefs.save_format = designcraft_engine::SaveFormat::Idml;
    other.execute("file.open", &json!({"path":path})).unwrap();
    other.execute("frame.create", &json!({"rect":[36,36,200,100],"content":"text","text":"Newer writer","caret":false})).unwrap();
    other.execute("file.save", &json!({})).unwrap();
    let disk = std::fs::read(&path).unwrap();
    let error = app.run("app.exportIdml", json!({"path":path})).unwrap_err();
    assert!(error.contains("onDiskChanged"), "{error}");
    assert_eq!(std::fs::read(&path).unwrap(), disk);
    assert!(app.session.doc().unwrap().is_dirty());
}
