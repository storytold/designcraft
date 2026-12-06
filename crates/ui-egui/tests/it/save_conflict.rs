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
