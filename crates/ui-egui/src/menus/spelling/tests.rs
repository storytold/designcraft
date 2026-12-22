use egui_kittest::{Harness, kittest::Queryable};

use super::*;

const TEXT: &str = "The jumpd fox. A jumpd dog.";

fn app_with(text: &str) -> (DesignApp, designcraft_doc::StoryId) {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.language = "en".into();
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [36, 36, 400, 200], "content": "text", "text": text})).unwrap();
    (app, designcraft_doc::StoryId(frame["story"].as_u64().unwrap()))
}

/// The text context menu, open near the top left, as a right-click in text opens it. A menu that closes opens again in the
/// next frame.
fn text_menu(app: DesignApp) -> Harness<'static, DesignApp> {
    let ctx = crate::test_window::context();
    crate::theme::install_fonts(&ctx, &app.ui.language);
    let mut h = egui_kittest::HarnessBuilder::<DesignApp>::default()
        .with_context(ctx)
        .with_size(egui::vec2(400.0, 800.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut DesignApp| {
                // The app runs the commands the menu's rows fire with the next frame, as the shipping window does.
                let ctx = ui.ctx().clone();
                crate::test_window::run_fired(&ctx, app);
                let opener = ui.allocate_response(egui::vec2(8.0, 8.0), egui::Sense::hover());
                let place = crate::menus::ContextPlace { id: egui::Id::unique("spelling-test-menu"), opener: &opener, at: egui::pos2(20.0, 20.0) };
                crate::menus::context_menu(app, ui, crate::menus::ContextMenu::Text, &place, &mut true);
                crate::test_window::leave_input(&ctx, app);
            },
            app,
        );
    h.run_steps(3);
    h
}

fn text_of(app: &DesignApp, sid: designcraft_doc::StoryId) -> String {
    app.session.doc().unwrap().doc.story(sid).unwrap().text.clone()
}

/// A right-click in a misspelled word offers its suggestions, and picking one corrects that word
/// only; elsewhere, and in a longer selection, the menu has no spelling rows.
#[test]
fn a_right_click_on_a_misspelled_word_offers_its_suggestions() {
    let (mut app, sid) = app_with(TEXT);
    app.run("text.select", json!({"story": sid.0, "anchor": 1, "focus": 1})).unwrap();
    prepare_context(&mut app);
    assert!(app.spelling_context.is_none(), "a correct word");
    app.run("text.select", json!({"story": sid.0, "anchor": 0, "focus": 6})).unwrap();
    prepare_context(&mut app);
    assert!(app.spelling_context.is_none(), "a longer selection isn't about the word at its end");
    app.run("text.select", json!({"story": sid.0, "anchor": 6, "focus": 6})).unwrap();
    prepare_context(&mut app);
    let Some(SpellingContext::Word { suggestions, .. }) = app.spelling_context.clone() else { panic!("the caret is in a misspelled word") };
    let suggestion = suggestions.first().expect("suggestions for jumpd").clone();
    let mut h = text_menu(app);
    assert!(h.query_by_label("Add to Dictionary").is_some() && h.query_by_label("Ignore All").is_some());
    let row = h.get_by_label(&suggestion).rect().center();
    h.hover_at(row);
    h.drag_at(row);
    h.drop_at(row);
    h.run_steps(4);
    assert_eq!(text_of(h.state(), sid), format!("The {suggestion} fox. A jumpd dog."));
    assert!(h.state().spelling_context.is_none(), "the section is gone with the word");
}

/// A press of the shown row named `name`.
fn press(h: &mut Harness<'static, DesignApp>, name: &str) {
    let row = h.get_by_label(name).rect().center();
    h.hover_at(row);
    h.drag_at(row);
    h.drop_at(row);
    h.run_steps(4);
}

/// With the spelling section showing, Show All Menu Items only shows the rows Edit › Menus hid and keeps the section; a row
/// of the menu's own runs its command once and drops the section.
#[test]
fn a_text_menu_row_runs_once_and_drops_the_spelling_section() {
    let (mut app, sid) = app_with(TEXT);
    app.run("text.select", json!({"story": sid.0, "anchor": 6, "focus": 6})).unwrap();
    // A row of Type › Change Case, which the text menu holds, hidden in Edit › Menus.
    let (menu, label) = crate::menus::all_menu_items().into_iter().find(|(menu, _)| menu == "Type/Change Case").expect("Change Case rows");
    crate::menus::run_ui(&mut app, "window.hideMenuItem", &json!({"item": crate::menus::menu_key(&menu, &label)})).unwrap().unwrap();
    prepare_context(&mut app);
    assert!(app.spelling_context.is_some(), "the caret is in a misspelled word");
    let hidden = app.ui.hidden_characters;
    let mut h = text_menu(app);
    press(&mut h, "Show All Menu Items");
    assert!(h.state().ui.show_full_menus, "Show All Menu Items ran");
    assert!(h.state().spelling_context.is_some(), "Show All Menu Items keeps the spelling section");
    press(&mut h, "Show Hidden Characters");
    assert_ne!(h.state().ui.hidden_characters, hidden, "the row ran once (twice would leave hidden characters as they were)");
    assert!(h.state().spelling_context.is_none(), "a row of the menu's own drops the spelling section");
}

/// The word's suggestions and Add to Dictionary belong to its document: in another one only Ignore
/// All is offered, and the section goes with the document.
#[test]
fn a_spelling_section_follows_its_document() {
    let (mut app, sid) = app_with(TEXT);
    app.run("text.select", json!({"story": sid.0, "anchor": 6, "focus": 6})).unwrap();
    prepare_context(&mut app);
    assert!(matches!(current(&mut app), Some((SpellingContext::Word { .. }, true))));
    app.run("file.new", json!({})).unwrap();
    assert!(matches!(current(&mut app), Some((SpellingContext::Word { .. }, false))));
    let h = text_menu(app);
    assert!(h.query_by_label("Ignore All").is_some() && h.query_by_label("Add to Dictionary").is_none());
    let mut app = h.into_state();
    app.run("file.close", json!({"index": 0})).unwrap();
    assert!(current(&mut app).is_none() && app.spelling_context.is_none());
}
