//! Successors, on the framework menu bar, of four native menu tests: a long menu in a short window stays inside it and
//! reaches its last row, a menu reopens at the top, a tiny window does not force the menu taller than itself, and a menu
//! row is chosen by a click at its far end. They run the shipping window, with the craft UI runtime.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::{Value, json};

use crate::test_window;

const ROWS: &[Role] = &[Role::MenuItem, Role::MenuItemRadio, Role::Button];

/// The window, with no document open, at `size`.
fn open(size: egui::Vec2) -> egui_kittest::Harness<'static, test_window::Window> {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.language = "en".into();
    test_window::open_stepped(app, size, 1.0, 0.05)
}

/// The menu bar's `title` button.
fn bar_item(h: &egui_kittest::Harness<'static, test_window::Window>, title: &str) -> egui::Pos2 {
    h.query_all_by_label(title)
        .filter(|node| ROWS.contains(&node.accesskit_node().role()))
        .min_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
        .unwrap_or_else(|| panic!("no menu bar item {title:?}"))
        .rect()
        .center()
}

/// The row named `label` (a part of its name) of the open menu.
fn row(h: &egui_kittest::Harness<'static, test_window::Window>, label: &str) -> Option<egui::Rect> {
    h.query_all_by_label_contains(label).filter(|node| ROWS.contains(&node.accesskit_node().role())).map(|node| node.rect()).next_back()
}

fn open_menu(h: &mut egui_kittest::Harness<'static, test_window::Window>, title: &str) {
    let at = bar_item(h, title);
    test_window::click_at(h, at);
}

/// What the tree holds of open menus, for a failure message: each menu node's name and rect, and the rows whose name
/// contains `label`.
fn menus_seen(h: &egui_kittest::Harness<'static, test_window::Window>, label: &str) -> String {
    let menus: Vec<_> =
        h.query_all_by_role(Role::Menu).map(|node| (node.accesskit_node().label(), node.rect(), node.accesskit_node().is_hidden())).collect();
    let rows: Vec<_> = h
        .query_all_by_label_contains(label)
        .map(|node| (node.accesskit_node().role(), node.accesskit_node().label(), node.rect(), node.accesskit_node().is_hidden()))
        .collect();
    format!("menus {menus:?}, {label:?} rows {rows:?}")
}

/// The bounds of the open menu: the smallest menu node holding the row `label`.
fn menu_bounds(h: &egui_kittest::Harness<'static, test_window::Window>, label: &str) -> Option<egui::Rect> {
    let row = row(h, label)?;
    h.query_all_by_role(Role::Menu)
        .map(|node| node.rect())
        .filter(|rect| rect.contains(row.center()) || rect.intersects(row))
        .min_by(|a, b| a.area().total_cmp(&b.area()))
}

/// File ▸ Adjust Layout… in the menu bar opens the Adjust Layout dialog, and Edit does not list it. (The Properties panel's
/// own Adjust Layout button is a button, not a menu row.)
#[test]
fn the_file_menu_adjust_layout_row_opens_the_dialog() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.language = "en".into();
    app.run("file.new", json!({})).unwrap();
    let mut h = test_window::open_stepped(app, vec2(1440.0, 900.0), 1.0, 0.05);
    let menu_row = |h: &egui_kittest::Harness<'static, test_window::Window>| {
        h.query_all_by_label_contains("Adjust Layout").find(|node| node.accesskit_node().role() == Role::MenuItem).map(|node| node.rect())
    };
    open_menu(&mut h, "Edit");
    assert!(menu_row(&h).is_none(), "Edit does not list Adjust Layout");
    open_menu(&mut h, "File");
    let rect = menu_row(&h).unwrap_or_else(|| panic!("File lists Adjust Layout…: {}", menus_seen(&h, "Adjust Layout")));
    test_window::click_at(&mut h, rect.center());
    assert_eq!(h.state().app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("adjustLayout"));
}

/// Successor of `oversized_edit_menu_scrolls_to_preferences`: in a window shorter than the Edit menu the menu stays inside the
/// window, clicking in it does not dismiss it, its last row (Preferences…) is brought into view by scrolling, and a click on it opens
/// Preferences.
#[test]
fn the_framework_edit_menu_in_a_short_window_scrolls_to_preferences() {
    let mut h = open(vec2(700.0, 260.0));
    open_menu(&mut h, "Edit");
    let window = h.ctx.content_rect();
    let menu = menu_bounds(&h, "Undo").expect("the Edit menu is open");
    assert!(window.expand(1.0).contains_rect(menu), "the menu {menu:?} stays inside the window {window:?}");
    let prefs =
        h.query_all_by_label_contains("Preferences").find(|node| ROWS.contains(&node.accesskit_node().role())).expect("Preferences… is listed");
    prefs.scroll_to_me();
    h.run_steps(4);
    let rect = row(&h, "Preferences").expect("Preferences… is still listed");
    assert!(window.expand(1.0).contains_rect(rect), "scrolling brings Preferences… into view: {rect:?} in {window:?}");
    assert!(row(&h, "Undo").is_some(), "the menu stayed open while it scrolled");
    test_window::click_at(&mut h, rect.center());
    assert_eq!(h.state().app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("preferences"));
}

/// Successor of `menu_button_fits_its_anchor_and_resets_scroll_on_reopen`: a long menu fits its window wherever it is opened
/// from, and reopened after being scrolled it starts at its first row again.
#[test]
fn a_framework_menu_fits_its_window_and_reopens_at_the_top() {
    let mut h = open(vec2(700.0, 260.0));
    let window = h.ctx.content_rect();
    open_menu(&mut h, "Edit");
    let menu = menu_bounds(&h, "Undo").expect("the Edit menu is open");
    assert!(window.expand(1.0).contains_rect(menu), "the menu {menu:?} fits the window {window:?}");
    h.query_all_by_label_contains("Preferences")
        .find(|node| ROWS.contains(&node.accesskit_node().role()))
        .expect("Preferences… is listed")
        .scroll_to_me();
    h.run_steps(4);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(row(&h, "Undo").is_none(), "Esc closes the menu");
    open_menu(&mut h, "Edit");
    let undo = row(&h, "Undo").expect("the reopened menu lists Undo");
    assert!(window.expand(1.0).contains_rect(undo), "the reopened menu starts at its first row: {undo:?} in {window:?}; {}", menus_seen(&h, "Undo"));
}

/// Successor of `tiny_menu_viewport_does_not_force_the_default_scroll_height`: in a very short window the menu is no taller than
/// the window.
#[test]
fn a_framework_menu_in_a_tiny_window_is_no_taller_than_it() {
    let mut h = open(vec2(700.0, 120.0));
    let window = h.ctx.content_rect();
    open_menu(&mut h, "Edit");
    // The menu node is named for its title; in a window this short its rows may all be out of view.
    let named = h.query_all_by_role_and_label(Role::Menu, "Edit").find(|node| !node.accesskit_node().is_hidden()).map(|node| node.rect());
    let menu = named.or_else(|| menu_bounds(&h, "Undo")).unwrap_or_else(|| panic!("the Edit menu is open: {}", menus_seen(&h, "Undo")));
    assert!(menu.height() <= window.height() + 1.0, "the menu {menu:?} is no taller than the window {window:?}");
}

/// Successor of `menu_rows_are_selectable_across_the_full_width`: a click at the far end of a menu row, past its text, chooses the
/// row.
#[test]
fn a_framework_menu_row_is_chosen_by_a_click_at_its_far_end() {
    // A window tall enough for the whole Edit menu: in a shorter one the menu scrolls and its last row, Preferences…,
    // starts out of view, where a click lands on no row.
    let mut h = open(vec2(1000.0, 1000.0));
    open_menu(&mut h, "Edit");
    let rect = row(&h, "Preferences").expect("Preferences… is listed");
    let window = h.ctx.content_rect();
    let menu = menu_bounds(&h, "Preferences").unwrap_or_else(|| panic!("the Edit menu is open: {}", menus_seen(&h, "Preferences")));
    assert!(window.contains_rect(rect) && menu.contains(rect.center()), "Preferences… is in view: {rect:?} in the menu {menu:?}, window {window:?}");
    assert!(rect.left() <= menu.left() + 1.0 && rect.right() >= menu.right() - 1.0, "the row is the menu's full width: {rect:?} in {menu:?}");
    let far = egui::pos2(rect.right() - 6.0, rect.center().y);
    test_window::click_at(&mut h, far);
    assert!(h.state().app.ui.dialog.is_some(), "clicking the empty end of the Preferences… row chooses it");
}

fn index_page_reference_window(text: &str, focus: usize) -> (egui_kittest::Harness<'static, test_window::Window>, Value) {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.language = "en".into();
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [72, 72, 400, 300], "content": "text", "text": text})).unwrap();
    app.run("tool.select", json!({"tool": "type"})).unwrap();
    app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": focus})).unwrap();
    (test_window::open_stepped(app, vec2(1200.0, 1100.0), 1.0, 0.05), frame["story"].clone())
}

fn open_index_page_reference(h: &mut egui_kittest::Harness<'static, test_window::Window>) {
    open_menu(h, "Layout");
    let index = row(h, "Index").expect("Layout has an Index submenu");
    h.hover_at(index.center());
    h.run_steps(12);
    let add = row(h, "New Page Reference").unwrap_or_else(|| panic!("the Index submenu is open: {}", menus_seen(h, "Index")));
    test_window::click_at(h, add.center());
    assert_eq!(h.state().app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("cmd:index.addReference"));
}

fn topic_field<'a>(h: &'a egui_kittest::Harness<'static, test_window::Window>) -> egui_kittest::Node<'a> {
    // The old dialog labels the same editable control Topics. Use it in the negative control too, so the manual
    // tests actually enter text and reach confirmation rather than stopping at the caption.
    h.query_all_by_label_contains("Topic")
        .find(|node| node.accesskit_node().role() == Role::TextInput && !node.accesskit_node().is_hidden())
        .expect("New Page Reference has an editable topic field")
}

fn type_topic(h: &mut egui_kittest::Harness<'static, test_window::Window>, topic: &str) {
    let at = topic_field(h).rect().center();
    test_window::click_at(h, at);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    if topic.is_empty() {
        h.key_press(egui::Key::Backspace);
    } else {
        h.event(egui::Event::Text(topic.to_owned()));
    }
    h.run_steps(4);
    assert_eq!(topic_field(h).accesskit_node().value().as_deref(), Some(topic), "the mounted field accepted the input before OK");
}

fn click_reference_button(h: &mut egui_kittest::Harness<'static, test_window::Window>, label: &str) {
    let at = h
        .query_all_by_role_and_label(Role::Button, label)
        .find(|node| !node.accesskit_node().is_hidden())
        .unwrap_or_else(|| panic!("no dialog button {label}"))
        .rect()
        .center();
    test_window::click_at(h, at);
}

fn index_references(h: &mut egui_kittest::Harness<'static, test_window::Window>) -> Value {
    h.state_mut().app.session.execute("index.list", &json!({})).unwrap()
}

fn assert_reference(h: &mut egui_kittest::Harness<'static, test_window::Window>, story: Value, topics: Value) {
    let list = index_references(h);
    let status = h.state().app.ui.dialog.as_ref().and_then(|d| d.fields.get("status"));
    assert_eq!(list.as_array().unwrap().len(), 1, "one reference was recorded; dialog status {status:?}");
    assert_eq!(list[0]["story"], story);
    assert_eq!(list[0]["topics"], topics);
    assert!(h.state().app.ui.dialog.is_none(), "a successful OK dismisses the dialog");
}

#[test]
fn index_page_reference_prefills_the_selected_word() {
    let (mut h, story) = index_page_reference_window("Kerning adjusts pairs.", "Kerning".len());
    open_index_page_reference(&mut h);
    assert_eq!(topic_field(&h).accesskit_node().value().as_deref(), Some("Kerning"), "the selected word appears in the mounted field");
    click_reference_button(&mut h, "OK");
    assert_reference(&mut h, story, json!(["Kerning"]));
}

#[test]
fn index_page_reference_accepts_a_typed_topic_at_a_caret() {
    let (mut h, story) = index_page_reference_window("Kerning adjusts pairs.", 0);
    open_index_page_reference(&mut h);
    type_topic(&mut h, "Measure");
    click_reference_button(&mut h, "Cancel");
    assert!(h.state().app.ui.dialog.is_none());
    assert_eq!(index_references(&mut h), json!([]), "Cancel does not add a reference");

    open_index_page_reference(&mut h);
    type_topic(&mut h, "Measure");
    click_reference_button(&mut h, "OK");
    assert_reference(&mut h, story, json!(["Measure"]));
}

#[test]
fn index_page_reference_takes_a_typed_sort_as_text() {
    let (mut h, story) = index_page_reference_window("Kerning adjusts pairs.", 0);
    open_index_page_reference(&mut h);
    type_topic(&mut h, "Beta");
    h.state_mut().app.ui.dialog.as_mut().unwrap().fields.insert("sort".into(), json!("null"));
    click_reference_button(&mut h, "OK");
    assert_reference(&mut h, story, json!(["Beta"]));
    assert_eq!(index_references(&mut h)[0]["sort"], json!(["null"]), "a sort key typed as null is kept as text");
}

#[test]
fn index_page_reference_uses_the_typed_topic_over_the_selection() {
    let (mut h, story) = index_page_reference_window("Kerning adjusts pairs.", "Kerning".len());
    open_index_page_reference(&mut h);
    type_topic(&mut h, "Tracking");
    click_reference_button(&mut h, "OK");
    assert_reference(&mut h, story, json!(["Tracking"]));
}

#[test]
fn index_page_reference_keeps_literal_text() {
    let (mut h, story) = index_page_reference_window("Type > Kerning", "Type > Kerning".len());
    open_index_page_reference(&mut h);
    assert_eq!(topic_field(&h).accesskit_node().value().as_deref(), Some("Type > Kerning"));
    click_reference_button(&mut h, "OK");
    assert_reference(&mut h, story, json!(["Type > Kerning"]));

    let (mut h, story) = index_page_reference_window("Kerning adjusts pairs.", 0);
    open_index_page_reference(&mut h);
    type_topic(&mut h, "2026");
    click_reference_button(&mut h, "OK");
    assert_reference(&mut h, story, json!(["2026"]));
}

#[test]
fn index_page_reference_does_not_retarget_an_open_draft_to_another_document() {
    let (mut h, origin_story) = index_page_reference_window("Kerning adjusts pairs.", "Kerning".len());
    let app = &mut h.state_mut().app;
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Kerning adjusts pairs."})).unwrap();
    app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": "Kerning".len()})).unwrap();
    app.run("file.activate", json!({"index": 0})).unwrap();
    h.run_steps(4);
    open_index_page_reference(&mut h);
    type_topic(&mut h, "Do not move this draft");
    h.state_mut().app.run("file.activate", json!({"index": 1})).unwrap();
    h.run_steps(4);
    click_reference_button(&mut h, "OK");
    assert_eq!(index_references(&mut h), json!([]), "OK must not write to the other document's valid selection");
    assert_eq!(topic_field(&h).accesskit_node().value().as_deref(), Some("Do not move this draft"), "rejection leaves the draft visible");
    h.state_mut().app.run("file.activate", json!({"index": 0})).unwrap();
    h.run_steps(4);
    assert_eq!(index_references(&mut h), json!([]), "refusal does not edit the originating document either");
    click_reference_button(&mut h, "OK");
    assert_reference(&mut h, origin_story, json!(["Do not move this draft"]));
}

#[test]
fn index_page_reference_refuses_a_reverted_document_with_the_same_selection() {
    let (mut h, story) = index_page_reference_window("Kerning adjusts pairs.", "Kerning".len());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Index draft.designcraft");
    let select = json!({"story": story, "anchor": 0, "focus": "Kerning".len()});
    let app = &mut h.state_mut().app;
    app.run("file.saveAs", json!({"path": path})).unwrap();
    app.run("frame.create", json!({"rect": [72, 400, 400, 500], "content": "text", "text": "Unsaved frame"})).unwrap();
    app.run("text.select", select.clone()).unwrap();
    h.run_steps(4);
    open_index_page_reference(&mut h);
    assert_eq!(topic_field(&h).accesskit_node().value().as_deref(), Some("Kerning"));
    type_topic(&mut h, "Draft for the unsaved version");
    let before = h.state().app.session.active().unwrap();
    assert!(path.is_file() && before.is_dirty());
    let (uid, epoch, selection) = (before.uid, before.identity_epoch, before.selection.text.unwrap());
    let text = before.doc.story(selection.story).unwrap().text.clone();

    // Revert through the real control dispatcher while the native menu's dialog is open.
    let (req, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "file.revert"}));
    let ctx = h.ctx.clone();
    let app = &mut h.state_mut().app;
    let crate::control::Outcome::Done(response) = crate::control::handle(app, &ctx, &req) else { panic!("expected a Revert response") };
    assert_eq!(response["ok"], true, "{response}");
    app.run("text.select", select).unwrap();
    h.run_steps(4);
    let restored = h.state().app.session.active().unwrap();
    assert_eq!(restored.uid, uid);
    assert_ne!(restored.identity_epoch, epoch);
    assert!(!restored.is_dirty());
    assert_eq!(restored.selection.text, Some(selection));
    assert_eq!(restored.doc.story(selection.story).unwrap().text, text);

    click_reference_button(&mut h, "OK");
    assert_eq!(index_references(&mut h), json!([]), "a draft must not write into the reverted document");
    assert_eq!(topic_field(&h).accesskit_node().value().as_deref(), Some("Draft for the unsaved version"));

    // A stale-draft error still explains why a blank draft cannot be used after Revert.
    type_topic(&mut h, "");
    click_reference_button(&mut h, "OK");
    assert_eq!(index_references(&mut h), json!([]));
    assert!(h.state().app.ui.dialog.as_ref().is_some_and(|d| d.s("status").contains("Reopen New Page Reference")));
    click_reference_button(&mut h, "Cancel");
    open_index_page_reference(&mut h);
    click_reference_button(&mut h, "OK");
    assert_reference(&mut h, story, json!(["Kerning"]));
}

fn assert_blank_topic_feedback(h: &egui_kittest::Harness<'static, test_window::Window>) {
    let status = h.state().app.ui.dialog.as_ref().expect("the draft stays open").s("status");
    assert!(status.starts_with("Enter a topic"), "the dialog should say how to fix the blank Topic, got {status:?}");
    assert!(h.query_all_by_label(&status).any(|node| !node.accesskit_node().is_hidden()), "the reason appears inline");
}

#[test]
fn index_page_reference_does_not_index_a_prefill_the_user_cleared() {
    let (mut h, story) = index_page_reference_window("Kerning adjusts pairs.", "Kerning".len());
    open_index_page_reference(&mut h);
    assert_eq!(topic_field(&h).accesskit_node().value().as_deref(), Some("Kerning"));
    type_topic(&mut h, "");
    click_reference_button(&mut h, "OK");
    assert_eq!(index_references(&mut h), json!([]), "a cleared Topic must not silently index the selection");
    assert_eq!(topic_field(&h).accesskit_node().value().as_deref(), Some(""), "refusal leaves the empty draft visible");
    assert_blank_topic_feedback(&h);
    type_topic(&mut h, "Pairs");
    click_reference_button(&mut h, "OK");
    assert_reference(&mut h, story, json!(["Pairs"]));
}

#[test]
fn index_page_reference_explains_a_whitespace_only_topic_at_a_caret() {
    let (mut h, _) = index_page_reference_window("Kerning adjusts pairs.", 0);
    open_index_page_reference(&mut h);
    type_topic(&mut h, "   ");
    click_reference_button(&mut h, "OK");
    assert_eq!(index_references(&mut h), json!([]), "whitespace cannot make a reference");
    assert_eq!(topic_field(&h).accesskit_node().value().as_deref(), Some("   "), "refusal leaves the draft visible");
    assert_blank_topic_feedback(&h);
}

#[test]
fn index_page_reference_refuses_a_moved_selection_in_the_same_document() {
    let (mut h, story) = index_page_reference_window("Kerning adjusts pairs.", "Kerning".len());
    open_index_page_reference(&mut h);
    type_topic(&mut h, "Pairs");
    h.state_mut().app.run("text.select", json!({"story": story, "anchor": 8, "focus": 15})).unwrap();
    h.run_steps(4);
    click_reference_button(&mut h, "OK");
    assert_eq!(index_references(&mut h), json!([]), "OK must not write at the moved selection in the same story");
    assert_eq!(topic_field(&h).accesskit_node().value().as_deref(), Some("Pairs"), "refusal leaves the draft visible");
    assert!(h.state().app.ui.dialog.as_ref().is_some_and(|d| d.s("status").contains("selection changed")), "the dialog explains why it refused");
    h.state_mut().app.run("text.select", json!({"story": story, "anchor": 0, "focus": "Kerning".len()})).unwrap();
    h.run_steps(4);
    click_reference_button(&mut h, "OK");
    assert_reference(&mut h, story, json!(["Pairs"]));
}
