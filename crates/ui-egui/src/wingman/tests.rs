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

#[test]
fn malformed_native_delete_does_not_fall_back_to_the_selection() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.call("create_frame", &json!({"rect":[0,0,32,24]})).unwrap();
    let before = app.target();
    for params in [json!({"items":[1]}), json!({"ids":0}), json!({"id":1}), json!({"ids":[1,"other"]})] {
        assert!(app.call("edit_design_command", &json!({"id":"edit.clear","parameters":params})).is_err());
        assert_eq!(app.target(), before);
    }
}

#[test]
fn rejected_placement_preserves_loaded_artwork_and_selection() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let loaded = designcraft_engine::LoadedGraphic { asset: designcraft_doc::AssetId(97), size: (64., 64.) };
    app.session.loaded = Some(loaded);
    app.session.loaded_queue.push_back(loaded);
    let before = app.target();
    for p in [json!({"frame":"not an ID"}), json!({"rect":[5,5,1,1]}), json!({"x":true,"y":0})] {
        assert!(app.call("edit_design_command", &json!({"id":"place.drop","parameters":p})).is_err());
        assert_eq!(app.target(), before);
    }
}
