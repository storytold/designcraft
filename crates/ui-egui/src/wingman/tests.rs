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
fn malformed_story_replacement_preserves_text_but_explicit_empty_clears_it() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.call("create_frame", &json!({"rect":[0,0,32,24],"content":"text","text":"Keep this"})).unwrap();
    let frames = app.call("list_frames", &json!({})).unwrap();
    let story = frames["items"].as_array().unwrap().iter().find_map(|frame| frame["story"].as_u64()).unwrap();
    for params in [json!({"story":story}), json!({"story":story,"text":null})] {
        assert!(app.call("edit_design_command", &json!({"id":"story.setText","parameters":params})).is_err());
        assert_eq!(app.call("read_story", &json!({"story":story})).unwrap()["text"], "Keep this");
    }
    for offsets in [json!({"end":4}), json!({"start":null,"end":4}), json!({"start":"0","end":4}), json!({"start":0,"end":null})] {
        let mut params = offsets;
        params["story"] = json!(story);
        params["text"] = json!("X");
        assert!(app.call("edit_design_command", &json!({"id":"story.replaceRange","parameters":params})).is_err());
        assert_eq!(app.call("read_story", &json!({"story":story})).unwrap()["text"], "Keep this");
    }
    app.call("edit_design_command", &json!({"id":"story.replaceRange","parameters":{"story":story,"start":4,"text":" all"}})).unwrap();
    assert_eq!(app.call("read_story", &json!({"story":story})).unwrap()["text"], "Keep all this");
    app.call("edit_design_command", &json!({"id":"story.setText","parameters":{"story":story,"text":""}})).unwrap();
    assert_eq!(app.call("read_story", &json!({"story":story})).unwrap()["text"], "");
}

#[test]
fn anchored_object_addresses_cannot_fall_back_to_a_different_selection() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.call("create_frame", &json!({"rect":[0,0,80,80],"content":"text","text":"Box"})).unwrap();
    let frames = app.call("list_frames", &json!({})).unwrap();
    let story = frames["items"].as_array().unwrap().iter().find_map(|frame| frame["story"].as_u64()).unwrap();
    for _ in 0..2 {
        let item = app.call("create_frame", &json!({"rect":[90,90,110,110]})).unwrap();
        app.run("anchored.insert", json!({"ids":[item["id"]],"story":story,"pos":0})).unwrap();
    }
    let target = |app: &mut DesignApp, index| {
        app.call("edit_design_command", &json!({"id":"anchored.select","parameters":{"story":story,"index":index}})).unwrap();
        assert_eq!(app.reference("selection").unwrap()["anchored"], json!({"story":story,"index":index}));
        app.target()
    };
    assert_ne!(target(&mut app, 0), target(&mut app, 1));
    for address in [json!({"index":0}), json!({"story":story}), json!({"story":story,"index":null})] {
        assert!(app.call("edit_design_command", &json!({"id":"anchored.release","parameters":address})).is_err());
    }
    assert_eq!(app.reference("selection").unwrap()["anchored"]["index"], 1);
    app.call("edit_design_command", &json!({"id":"anchored.release","parameters":{}})).unwrap();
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
fn compact_title_ribbon_stays_reachable_on_home_and_focus_returns_on_close() {
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.show_wingman_pane = true;
    let ctx = egui::Context::default();
    app.install_framework(&ctx);
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(740.0, 650.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    h.get_by_role_and_label(Role::CheckBox, "Wingman").click();
    h.run_steps(2);
    assert!(h.state().wingman_open);
    h.set_size(egui::vec2(1200.0, 760.0));
    h.state_mut().run("file.new", json!({})).unwrap();
    h.run_steps(3);
    let message = h.get_by_label("Wingman message");
    assert!(h.state().canvas_rect.unwrap().right() <= message.rect().left());
    message.click();
    h.run_steps(2);
    assert!(h.state().wingman.composer_focused(&h.ctx));
    h.get_by_label("Close Wingman").click();
    h.run_steps(2);
    assert!(!h.state().wingman_open);
    assert!(h.state().wingman_launcher.is_some_and(|id| h.ctx.memory(|m| m.has_focus(id))));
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
