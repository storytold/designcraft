use super::*;

#[test]
fn document_tools_are_scoped_and_edits_use_native_undo() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    assert!(!app.ui.show_wingman_pane);
    assert!(app.reference("document").is_none());
    app.run("file.new", json!({})).unwrap();
    let before = app.call("list_frames", &json!({})).unwrap()["items"].as_array().unwrap().len();
    let target = app.target();
    assert!(app.call("file.save", &json!({})).is_err());
    assert!(app.call("create_frame", &json!({"rect":[0,0,32,24],"path":"example.txt"})).is_err());
    assert_eq!(app.target(), target);
    app.call("create_frame", &json!({"rect":[0,0,32,24],"content":"text","text":"Hello"})).unwrap();
    assert_ne!(app.target(), target);
    assert_eq!(app.call("list_frames", &json!({})).unwrap()["items"].as_array().unwrap().len(), before + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.call("list_frames", &json!({})).unwrap()["items"].as_array().unwrap().len(), before);
}
