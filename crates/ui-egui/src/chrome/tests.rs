/// A Control panel field is labelled by its icon, so assistive technology reads "Tracking"
/// (or "Font Size", …) with the value.
#[test]
fn icon_fields_are_labelled_by_their_icon() {
    use egui::accesskit::Role;
    let ctx = egui::Context::default();
    crate::theme::install_fonts(&ctx, "en");
    ctx.enable_accesskit();
    let mut update = None;
    for _ in 0..2 {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            icon_field(ui, "tracking", "Tracking", NumField::number("tracking_test", Some(0.0), "", 0));
        });
        out.textures_delta.clear();
        update = out.platform_output.accesskit_update;
    }
    let update = update.expect("an AccessKit tree");
    let named = |n: &egui::accesskit::Node| n.label() == Some("Tracking") || n.value() == Some("Tracking");
    let icon = update.nodes.iter().find(|(_, n)| named(n)).map(|(id, _)| *id).expect("the icon's node");
    assert!(update.nodes.iter().any(|(_, n)| n.role() == Role::TextInput && n.labelled_by().contains(&icon)), "the editor names its icon");
}
use egui::{pos2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};

use craft_ui_shell::shell::{CaptionFamily, Captions, Frame, MacInset};

use super::*;
use crate::test_window::{self, wheel};

/// The Control panel's last control with no text frame selected.
const LAST_CONTROL: &str = "Align bottom edges";
const FIRST_CONTROL: &str = "Rotate 90° Counterclockwise";

/// The start screen and Open Recent menu look a recent file up on disk at most every few
/// seconds, not every frame.
#[test]
fn recent_files_are_looked_up_on_disk_every_few_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.designcraft");
    std::fs::write(&path, b"x").unwrap();
    let path = path.to_string_lossy().to_string();
    let ctx = egui::Context::default();
    let first = super::recent_file_stat_at(&ctx, &path, 10_000.0);
    assert!(first.exists && first.modified.is_some());
    std::fs::remove_file(&path).unwrap();
    assert_eq!(super::recent_file_stat_at(&ctx, &path, 10_000.0 + super::RECENT_STAT_MS - 1.0), first, "cached");
    assert!(!super::recent_file_stat_at(&ctx, &path, 10_000.0 + super::RECENT_STAT_MS).exists, "looked up again");
}

fn app() -> crate::DesignApp {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.control_bar = true;
    app
}

/// A document with a rectangle selected, so the object controls are enabled.
fn app_with_selection() -> crate::DesignApp {
    let mut app = app();
    app.run("file.new", serde_json::json!({})).unwrap();
    app.run("frame.create", serde_json::json!({"rect": [72, 72, 300, 200]})).unwrap();
    app.run("edit.selectAll", serde_json::json!({})).unwrap();
    app
}

/// The rect of an object Control panel group.
fn group(h: &egui_kittest::Harness<'static, test_window::Window>, id: &str) -> egui::Rect {
    h.ctx.read_response(egui::Id::unique(("object_control", id))).unwrap().rect
}

/// The rect of the node with this label, preferring the one in the Control bar's row: the
/// Properties panel has buttons with the same names.
fn rect(h: &egui_kittest::Harness<'static, test_window::Window>, label: &str) -> egui::Rect {
    let bar = test_window::panel_rect(h, "control_bar");
    h.query_all_by_label(label).map(|n| n.rect()).find(|r| bar.y_range().contains(r.center().y)).unwrap_or_else(|| h.get_by_label(label).rect())
}

/// The application bar's search field (German interface).
fn search_node<'h>(h: &'h egui_kittest::Harness<'static, test_window::Window>) -> egui_kittest::Node<'h> {
    h.get_by(|n| n.role() == egui::accesskit::Role::TextInput && n.placeholder() == Some(crate::i18n::tr("de", "Search")))
}

/// A document with two frames, the Selection tool, German menus, and the search field clicked.
fn searching() -> egui_kittest::Harness<'static, test_window::Window> {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.language = "de".into();
    let mut h = test_window::open(app, vec2(1440.0, 900.0));
    let app = &mut h.state_mut().app;
    app.run("frame.create", serde_json::json!({"rect": [36, 36, 200, 200]})).unwrap();
    app.run("frame.create", serde_json::json!({"rect": [236, 36, 400, 200]})).unwrap();
    app.run("edit.deselectAll", serde_json::json!({})).unwrap();
    h.run_steps(4);
    let field = search_node(&h).rect();
    test_window::click_at(&mut h, field.center());
    assert!(craft_ui_widgets::runtime::focus::has(&h.ctx, super::search_id()), "a click gives the field the keyboard");
    h
}

/// A match in the search's list, whose accessible label ends in its shortcut.
fn row<'h>(h: &'h egui_kittest::Harness<'static, test_window::Window>, label: &'static str) -> Option<egui_kittest::Node<'h>> {
    h.query_by(move |n| n.label().is_some_and(|l| l == label || l.starts_with(&format!("{label} "))))
}

fn items(h: &egui_kittest::Harness<'static, test_window::Window>) -> (usize, usize) {
    let d = h.state().app.session.active().unwrap();
    (d.doc.spreads.iter().flat_map(|sp| &sp.items).count(), d.selection.items.len())
}

#[test]
fn the_search_field_finds_and_runs_menu_commands() {
    let mut h = searching();
    let group = crate::i18n::tr("de", "Group");
    h.event(egui::Event::Text(group.to_lowercase()));
    h.run_steps(4);
    assert!(row(&h, group).is_some(), "the German label is listed");
    // Nothing is selected, so Group is off and Return doesn't run it.
    assert!(row(&h, group).is_some_and(|n| n.accesskit_node().is_disabled()));
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(items(&h), (2, 0), "a disabled command doesn't run");
    // Select both frames, then ↓ ↑ Return runs the first match, as Object › Group would.
    h.state_mut().app.run("edit.selectAll", serde_json::json!({})).unwrap();
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(items(&h).0, 1, "the two frames are grouped");
    assert!(row(&h, group).is_none(), "the matches closed");
    assert!(!craft_ui_widgets::runtime::focus::has(&h.ctx, super::search_id()), "the field gave the keyboard back");
}

#[test]
fn keys_typed_in_the_search_field_stay_out_of_the_document() {
    let mut h = searching();
    h.state_mut().app.run("edit.selectAll", serde_json::json!({})).unwrap();
    // Escape would switch this tool back to the Selection tool.
    h.state_mut().app.run("tool.select", serde_json::json!({"tool": "rectangleFrame"})).unwrap();
    h.run_steps(2);
    // Tool keys, Delete and Backspace edit the query; the tool and the frames stay.
    for key in [egui::Key::P, egui::Key::T, egui::Key::M, egui::Key::Delete, egui::Key::Backspace] {
        h.key_press(key);
        h.run_steps(2);
    }
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    assert_eq!(h.state().app.session.tool_id(), "rectangleFrame");
    assert_eq!(items(&h), (2, 2), "nothing was deleted or deselected");
    h.event(egui::Event::Text("zz-no-such-command".into()));
    h.run_steps(4);
    assert!(h.query_by_label(crate::i18n::tr("de", "No matching commands")).is_some());
    // Escape closes the matches and clears the field without touching the document.
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(h.query_by_label(crate::i18n::tr("de", "No matching commands")).is_none());
    assert!(!craft_ui_widgets::runtime::focus::has(&h.ctx, super::search_id()), "the field gave the keyboard back");
    assert_eq!(h.state().app.session.tool_id(), "rectangleFrame");
    assert_eq!(items(&h), (2, 2));
    let field = search_node(&h);
    assert_eq!(field.value().unwrap_or_default(), "", "the query is cleared");
}

/// The centre of the status bar's preflight count: the control in the status bar that names Preflight or what it counts (the
/// dock's Preflight icon is a button of the same name above it).
fn preflight_count<S>(h: &egui_kittest::Harness<'static, S>) -> egui::Pos2 {
    let bar = status_bar_rect(h);
    h.query_all_by(|n| {
        n.role() != egui::accesskit::Role::Label && n.label().is_some_and(|l| l == "Preflight" || l.contains("error") || l.contains("Checking"))
    })
    .map(|n| n.rect())
    .filter(|r| bar.contains(r.center()))
    .min_by(|a, b| a.min.x.total_cmp(&b.min.x))
    .expect("the status bar's preflight count")
    .center()
}

/// The status bar's rect.
fn status_bar_rect<S>(h: &egui_kittest::Harness<'static, S>) -> egui::Rect {
    egui::containers::panel::PanelState::load(&h.ctx, h.ui_id().with("status_bar"))
        .map(|panel| panel.outer_rect)
        .expect("the status bar is shown at the bottom of the window")
}

/// The status bar's preflight count is a menu; its Preflight Panel entry shows the panel.
#[test]
fn status_bar_error_count_opens_the_preflight_panel() {
    let mut app = app();
    app.run("file.new", serde_json::json!({})).unwrap();
    app.ui.dock_tab = "properties".into();
    let mut h = test_window::open(app, vec2(1200.0, 700.0));
    let count = preflight_count(&h);
    click_in(&mut h, count);
    h.run_steps(3);
    let entry = h.get_by_label("Preflight Panel…").rect().center();
    click_in(&mut h, entry);
    // Preflight is in the iconic column: `window.panel` shows it.
    assert!(crate::panel_docking::showing(&h.state().app, "preflight"));
    assert!(h.query_all_by_label("Preflight").count() >= 2, "its icon and its tab in the flyout");
    // With the panel already showing, the entry keeps it open.
    let count = preflight_count(&h);
    click_in(&mut h, count);
    h.run_steps(3);
    let entry = h.get_by_label("Preflight Panel…").rect().center();
    click_in(&mut h, entry);
    assert!(crate::panel_docking::showing(&h.state().app, "preflight"));
}

/// The course's chapter 25: while a parent is shown, the status bar's page box names it
/// ("A-Parent"), as InDesign's. Its menu lists the pages, then the parents: a parent shows
/// that parent, a page leaves the parents for that page.
#[test]
fn the_page_box_names_the_parent_in_view_and_lists_the_parents() {
    use egui::accesskit::Role;
    fn page_box<'a>(h: &'a egui_kittest::Harness<'static, test_window::Window>) -> egui_kittest::Node<'a> {
        h.query_all_by(|n| n.role() == Role::ComboBox && n.label().as_deref() == Some("Page"))
            .max_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
            .expect("the status bar's page box")
    }
    let mut app = app();
    app.run("file.new", serde_json::json!({"pages": 4, "facingPages": true})).unwrap();
    app.run("layout.parents.new", serde_json::json!({"prefix": "B", "name": "Cover"})).unwrap();
    app.ui.dock_tab = "properties".into();
    let mut h = test_window::open(app, vec2(1200.0, 700.0));
    // The status bar's page box is the lowest select named Page (the Properties panel has one too).
    let shown = |h: &egui_kittest::Harness<'static, test_window::Window>| page_box(h).value().unwrap_or_default();
    assert_eq!(shown(&h), "1");
    h.state_mut().app.run("layout.parents.edit", serde_json::json!({"on": true})).unwrap();
    h.run_steps(6);
    assert_eq!(shown(&h), "A-Parent");
    // The menu: a parent.
    let at = page_box(&h).rect().center();
    click_in(&mut h, at);
    h.run_steps(3);
    for name in ["1", "2", "3", "4", "A-Parent"] {
        // The canvas or a panel may show the name too: the menu lists it.
        assert!(h.query_all_by_label(name).next().is_some(), "{name} is listed");
    }
    // The menu, drawn last, holds the last match.
    let at = h.get_all_by_label("B-Cover").last().unwrap().rect().center();
    click_in(&mut h, at);
    h.run_steps(6);
    assert_eq!(shown(&h), "B-Cover");
    assert_eq!(crate::canvas::current_parent_page(&h.state().app).map(|(i, _)| i), Some(1));
    // A page: the parents are left.
    let at = page_box(&h).rect().center();
    click_in(&mut h, at);
    h.run_steps(3);
    let at = h.get_all_by_label("3").last().unwrap().rect().center();
    click_in(&mut h, at);
    h.run_steps(6);
    assert!(!h.state().app.session.active().unwrap().editing_parents);
    assert_eq!(crate::canvas::current_page(&h.state().app), Some(2));
    assert_eq!(shown(&h), "3");
    // Its accessible name is in the interface's language.
    h.state_mut().app.ui.language = "de".into();
    h.run_steps(3);
    assert!(
        h.query_all_by(|n| n.role() == Role::ComboBox && n.label().as_deref() == Some(crate::i18n::tr("de", "Page"))).next().is_some(),
        "the page box is in German"
    );
}

/// As in InDesign, double-clicking the preflight count (or its light) shows the panel.
#[test]
fn double_clicking_the_status_bar_error_count_opens_the_preflight_panel() {
    let mut app = app();
    app.run("file.new", serde_json::json!({})).unwrap();
    app.ui.dock_tab = "properties".into();
    let mut h = test_window::open_stepped(app, vec2(1200.0, 700.0), 1.0, 1.0 / 60.0);
    let count = preflight_count(&h);
    click_in(&mut h, count);
    click_in(&mut h, count);
    h.run_steps(3);
    assert!(crate::panel_docking::showing(&h.state().app, "preflight"));
    assert!(h.query_all_by_label("Preflight").count() >= 2, "its icon and its tab in the flyout");
    // A closing menu keeps its nodes, hidden, while it fades out.
    h.run_steps(20);
    let left: Vec<String> = h.query_all_by_label("Preflight Panel…").map(|n| format!("{:?} {:?}", n.accesskit_node().role(), n.rect())).collect();
    assert!(left.is_empty(), "the menu isn't left open: {left:?}");
    // A double-click with the panel already showing keeps it open (the first click closes
    // its flyout, the double-click opens it again). Past the double-click time, so the
    // clicks are not counted with the ones before.
    h.run_steps(30);
    let count = preflight_count(&h);
    click_in(&mut h, count);
    click_in(&mut h, count);
    h.run_steps(3);
    assert!(crate::panel_docking::showing(&h.state().app, "preflight"));
}

/// Locate the status bar's zoom spin button (rect and accessible value) and its presets chevron button.
fn status_zoom_nodes<S>(h: &egui_kittest::Harness<'static, S>, label: &str) -> (egui::Rect, String, egui::Rect) {
    use egui::accesskit::Role;
    let bar = status_bar_rect(h);
    let (spin_rect, value) = h
        .query_all_by(|n| n.role() == Role::SpinButton && n.label().as_deref() == Some(label))
        .find(|n| bar.contains(n.rect().center()))
        .map(|n| (n.rect(), n.value().unwrap_or_default()))
        .expect("the status bar's zoom field");
    let chevron = h
        .query_all_by(|n| n.role() == Role::Button)
        .find(|n| bar.contains(n.rect().center()) && spin_rect.intersects(n.rect()))
        .expect("the status bar zoom presets button")
        .rect();
    (spin_rect, value, chevron)
}

#[test]
fn status_bar_zoom_field_edits_by_typing_and_picks_from_presets() {
    use egui::Key;
    let mut app = app();
    app.run("file.new", serde_json::json!({})).unwrap();
    let mut h = test_window::open(app, vec2(1200.0, 700.0));
    h.state_mut().app.run("view.zoom", serde_json::json!({"zoom": 1.0})).unwrap();
    h.run_steps(3);

    let bar = status_bar_rect(&h);
    let (spin_rect, value, _) = status_zoom_nodes(&h, "Zoom");
    assert_eq!(value, "100%");
    assert!(bar.min.x <= spin_rect.min.x && spin_rect.max.x <= bar.max.x && spin_rect.width() > 40.0, "{spin_rect:?} inside {bar:?}");
    let first_spread = h.get_by_label("First Spread").rect();
    assert!(spin_rect.max.x <= first_spread.min.x + 1.0, "zoom field {spin_rect:?} must not overlap {first_spread:?}");

    let type_zoom = |h: &mut egui_kittest::Harness<'static, test_window::Window>, text: &str, commit: Key| {
        let canvas = h.state().app.canvas_rect.expect("canvas rect");
        click_in(h, canvas.center());
        let (spin_rect, _, chevron_rect) = status_zoom_nodes(h, "Zoom");
        let number_area = pos2((spin_rect.min.x + chevron_rect.min.x) * 0.5, spin_rect.center().y);
        click_in(h, number_area);
        assert!(h.query_all_by_label("1600%").next().is_none(), "clicking the numbers must not open presets");
        h.event(egui::Event::Text(text.into()));
        h.key_press(commit);
        h.run_steps(4);
    };

    // Clicking the numeric text activates input without opening the presets list, and select_on_focus replaces it.
    type_zoom(&mut h, "150", Key::Enter);
    assert!((h.state().app.view().unwrap().zoom - 1.5).abs() < 1e-6);
    assert_eq!(status_zoom_nodes(&h, "Zoom").1, "150%");

    // Decimal percentage with '%' suffix works as well.
    type_zoom(&mut h, "12.5%", Key::Enter);
    assert!((h.state().app.view().unwrap().zoom - 0.125).abs() < 1e-6);
    assert_eq!(status_zoom_nodes(&h, "Zoom").1, "12.5%");

    // Out-of-range values clamp cleanly to 5%..=4000%.
    for (typed, expected_zoom, expected_text) in [("1", 0.05, "5%"), ("9999", 40.0, "4000%")] {
        type_zoom(&mut h, typed, Key::Enter);
        assert!((h.state().app.view().unwrap().zoom - expected_zoom).abs() < 1e-6, "typed {typed}");
        assert_eq!(status_zoom_nodes(&h, "Zoom").1, expected_text);
    }

    // Invalid input and Escape leave the zoom untouched.
    h.state_mut().app.run("view.zoom", serde_json::json!({"zoom": 1.0})).unwrap();
    h.run_steps(3);
    type_zoom(&mut h, "abc", Key::Enter);
    assert!((h.state().app.view().unwrap().zoom - 1.0).abs() < 1e-6);

    type_zoom(&mut h, "333", Key::Escape);
    assert!((h.state().app.view().unwrap().zoom - 1.0).abs() < 1e-6);

    // Clicking the dropdown arrow opens presets and picking one applies it.
    let (_, _, chevron_rect) = status_zoom_nodes(&h, "Zoom");
    click_in(&mut h, chevron_rect.center());
    for preset in ["5%", "12.5%", "200%", "1600%"] {
        assert!(h.query_all_by_label(preset).next().is_some(), "preset {preset} must be listed");
    }
    let pick = h.get_all_by_label("200%").last().unwrap().rect().center();
    click_in(&mut h, pick);
    assert!((h.state().app.view().unwrap().zoom - 2.0).abs() < 1e-6);
    assert_eq!(status_zoom_nodes(&h, "Zoom").1, "200%");
}

#[test]
fn status_bar_zoom_field_keyboard_accessibility_and_document_isolation() {
    use egui::{Key, Modifiers, accesskit::Role};
    let mut app = app();
    app.run("file.new", serde_json::json!({"title": "Doc 1"})).unwrap();
    let frame_id = designcraft_doc::ItemId(app.run("frame.create", serde_json::json!({"rect": [72, 72, 200, 200]})).unwrap()["id"].as_u64().unwrap());
    app.run("selection.set", serde_json::json!({"ids": [frame_id.0]})).unwrap();
    app.run("tool.select", serde_json::json!({"tool": "rectangleFrame"})).unwrap();
    app.run("file.new", serde_json::json!({"title": "Doc 2"})).unwrap();
    app.run("file.activate", serde_json::json!({"index": 0})).unwrap();

    let mut h = test_window::open(app, vec2(1200.0, 700.0));
    h.state_mut().app.run("view.zoom", serde_json::json!({"zoom": 1.0})).unwrap();
    h.run_steps(3);
    let frame_before = h.state().app.session.active().unwrap().doc.item(frame_id).unwrap().bounds();

    // Alt+Down opens presets from keyboard, ArrowDown + Enter selects a preset, and Escape closes without applying.
    let (spin_rect, _, chevron_rect) = status_zoom_nodes(&h, "Zoom");
    click_in(&mut h, pos2((spin_rect.min.x + chevron_rect.min.x) * 0.5, spin_rect.center().y));
    h.key_press_modifiers(Modifiers::ALT, Key::ArrowDown);
    h.run_steps(4);
    assert!(h.query_all_by_label("1600%").next().is_some(), "Alt+Down opens presets dropdown");
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!((h.state().app.view().unwrap().zoom - 2.0).abs() < 1e-6, "ArrowDown + Enter applies 200% preset");
    h.key_press_modifiers(Modifiers::ALT, Key::ArrowDown);
    h.run_steps(4);
    assert!(h.query_all_by_label("1600%").next().is_some(), "Alt+Down reopens presets dropdown");
    h.key_press(Key::Escape);
    h.run_steps(20);
    assert!(h.query_all_by_label("1600%").next().is_none(), "Escape closes presets dropdown");
    h.state_mut().app.run("view.zoom", serde_json::json!({"zoom": 1.0})).unwrap();
    h.run_steps(3);

    // Pressing a tool shortcut key while focused stays in the zoom field instead of switching tools.
    h.key_press(Key::V);
    h.run_steps(2);
    assert_eq!(h.state().app.session.tool_id(), "rectangleFrame", "tool shortcut must not leak while typing zoom");
    h.key_press(Key::Escape);
    h.run_steps(3);

    // ArrowUp steps zoom up without nudging the selected frame on the canvas.
    let (spin_rect, _, chevron_rect) = status_zoom_nodes(&h, "Zoom");
    click_in(&mut h, pos2((spin_rect.min.x + chevron_rect.min.x) * 0.5, spin_rect.center().y));
    h.key_press(Key::ArrowUp);
    h.run_steps(4);
    assert!(h.state().app.view().unwrap().zoom > 1.0, "ArrowUp steps zoom up");
    assert_eq!(h.state().app.session.active().unwrap().doc.item(frame_id).unwrap().bounds(), frame_before);

    // Tab moves focus out of the zoom field without trapping the keyboard.
    h.key_press(Key::Tab);
    h.run_steps(4);
    let bar = status_bar_rect(&h);
    assert!(
        !h.query_all_by(|n| n.is_focused() && n.role() == Role::SpinButton && n.label().as_deref() == Some("Zoom"))
            .any(|n| bar.contains(n.rect().center())),
        "Tab moves focus out of the zoom field"
    );

    // Initialize both documents at 100% zoom before creating a draft so switching to Doc 2
    // neither auto-fits nor resets any mistakenly committed draft.
    h.state_mut().app.run("file.activate", serde_json::json!({"index": 1})).unwrap();
    h.run_steps(3);
    h.state_mut().app.run("view.zoom", serde_json::json!({"zoom": 1.0})).unwrap();
    h.run_steps(2);
    assert!((h.state().app.view().unwrap().zoom - 1.0).abs() < 1e-6);
    h.state_mut().app.run("file.activate", serde_json::json!({"index": 0})).unwrap();
    h.run_steps(3);
    h.state_mut().app.run("view.zoom", serde_json::json!({"zoom": 1.0})).unwrap();
    h.run_steps(3);

    // Uncommitted zoom draft on Doc 1 must not commit to Doc 2 when switching documents.
    let (spin_rect, _, chevron_rect) = status_zoom_nodes(&h, "Zoom");
    click_in(&mut h, pos2((spin_rect.min.x + chevron_rect.min.x) * 0.5, spin_rect.center().y));
    h.event(egui::Event::Text("250".into()));
    h.run_steps(2);
    h.state_mut().app.run("file.activate", serde_json::json!({"index": 1})).unwrap();
    h.run_steps(3);
    assert!((h.state().app.view().unwrap().zoom - 1.0).abs() < 1e-6, "activating Doc 2 must not commit Doc 1's draft");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!((h.state().app.view().unwrap().zoom - 1.0).abs() < 1e-6, "Doc 2 must not receive Doc 1's stale draft on Enter");
    h.state_mut().app.run("file.activate", serde_json::json!({"index": 0})).unwrap();
    h.run_steps(3);
    assert!((h.state().app.view().unwrap().zoom - 1.0).abs() < 1e-6, "Doc 1's stale draft was discarded");
}

/// The window with the interface the shipping app draws: the framework's document tabs at the top, a new document per name.
fn tabs_window(titles: &[String], active: usize, size: egui::Vec2) -> egui_kittest::Harness<'static, Framed> {
    let mut app = app();
    for title in titles {
        app.run("file.new", serde_json::json!({ "title": title })).unwrap();
    }
    app.run("file.activate", serde_json::json!({"index": active})).unwrap();
    framed_window(app, Frame::Native, size)
}

/// The tab of the document `title`: a tab named by the title, the zoom and the view mode ("Doc 3 @ 100%"); its close button's name is "Close Doc 3".
fn tab_of<S>(h: &egui_kittest::Harness<'static, S>, title: &str) -> Option<egui::Rect> {
    h.query_all_by(|n| n.role() == egui::accesskit::Role::Tab && n.label().is_some_and(|l| l.contains(title))).map(|n| n.rect()).next()
}

fn app_with_docs(titles: &[&str]) -> crate::DesignApp {
    let mut app = app();
    for title in titles {
        app.run("file.new", serde_json::json!({"pages": 1, "title": title})).unwrap();
    }
    app
}

#[test]
fn detaching_a_document_moves_it_to_the_second_window_keeping_its_state() {
    let mut app = app_with_docs(&["Doc 1", "Doc 2", "Doc 3"]);
    let uids: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
    // Edit Doc 2 so it has content and unsaved changes, then return to Doc 1.
    app.run("file.activate", serde_json::json!({"index": 1})).unwrap();
    app.run("frame.create", serde_json::json!({"rect": [36, 36, 200, 200]})).unwrap();
    app.run("file.activate", serde_json::json!({"index": 0})).unwrap();
    assert_eq!(app.run("window.detachDocument", serde_json::json!({"uid": uids[1]})).unwrap(), serde_json::json!(true));
    assert_eq!(app.detached, Some(uids[1]));
    assert_eq!(app.session.active().map(|d| d.uid), Some(uids[0]), "the active document stays active");
    let doc2 = app.session.documents().iter().find(|d| d.uid == uids[1]).unwrap();
    assert!(doc2.is_dirty(), "the detached document keeps its dirty state");
    assert_eq!(doc2.doc.spreads.iter().flat_map(|sp| &sp.items).count(), 1, "and its content");
    assert_eq!(app.session.documents().len(), 3, "it stays open in the session");
}

#[test]
fn detaching_the_active_document_activates_its_neighbour_and_the_last_leaves_none() {
    let mut app = app_with_docs(&["Doc 1", "Doc 2", "Doc 3"]);
    let uids: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
    app.run("file.activate", serde_json::json!({"index": 1})).unwrap();
    assert_eq!(app.run("window.detachDocument", serde_json::json!({})).unwrap(), serde_json::json!(true));
    assert_eq!(app.detached, Some(uids[1]));
    assert_eq!(app.session.active().map(|d| d.uid), Some(uids[2]), "the next tab takes the active place");

    // Detaching the last tab moves active to the previous one.
    let mut last = app_with_docs(&["A", "B", "C"]);
    let luids: Vec<u64> = last.session.documents().iter().map(|d| d.uid).collect();
    last.run("window.detachDocument", serde_json::json!({})).unwrap();
    assert_eq!(last.detached, Some(luids[2]));
    assert_eq!(last.session.active().map(|d| d.uid), Some(luids[1]), "the previous tab takes the active place");

    // Detaching the only main-window document leaves none active; the document stays open.
    let mut single = app_with_docs(&["Only"]);
    let only = single.session.documents()[0].uid;
    assert_eq!(single.run("window.detachDocument", serde_json::json!({})).unwrap(), serde_json::json!(true));
    assert_eq!(single.detached, Some(only));
    assert_eq!(single.session.active_index(), None);
    assert_eq!(single.session.documents().len(), 1);
}

#[test]
fn detach_commands_refuse_unknown_documents_and_attach_restores_the_tab() {
    let mut app = app_with_docs(&["Doc 1", "Doc 2"]);
    let uids: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
    assert!(app.run("window.detachDocument", serde_json::json!({"uid": 999_999})).is_err());
    assert!(app.run("window.detachDocument", serde_json::json!({"index": 9})).is_err());
    assert_eq!(app.detached, None);
    assert_eq!(app.session.active().map(|d| d.uid), Some(uids[1]));
    let mut empty = app_with_docs(&[]);
    assert!(empty.run("window.detachDocument", serde_json::json!({})).is_err());

    // Dirty Doc 1, detach it, then attach: it becomes active with its content and dirty state.
    app.run("file.activate", serde_json::json!({"index": 0})).unwrap();
    app.run("frame.create", serde_json::json!({"rect": [36, 36, 100, 100]})).unwrap();
    app.run("window.detachDocument", serde_json::json!({"uid": uids[0]})).unwrap();
    assert!(app.session.documents().iter().find(|d| d.uid == uids[0]).is_some_and(|d| d.is_dirty()));
    assert_eq!(app.run("window.attachDocument", serde_json::json!({})).unwrap(), serde_json::json!(true));
    assert_eq!(app.detached, None);
    assert_eq!(app.session.active().map(|d| d.uid), Some(uids[0]));
    let doc = app.session.documents().iter().find(|d| d.uid == uids[0]).unwrap();
    assert!(doc.is_dirty(), "attaching keeps the dirty state");
    assert_eq!(doc.doc.spreads.iter().flat_map(|sp| &sp.items).count(), 1, "and the content");
    assert_eq!(app.run("window.attachDocument", serde_json::json!({})).unwrap(), serde_json::json!(false), "nothing detached: false");

    // New Window on returns the detached document to the tab strip.
    app.run("window.detachDocument", serde_json::json!({"uid": uids[0]})).unwrap();
    assert_eq!(app.detached, Some(uids[0]));
    assert_eq!(app.run("window.newWindow", serde_json::json!({"on": true})).unwrap(), serde_json::json!(true));
    assert_eq!(app.detached, None);
    app.run("window.newWindow", serde_json::json!({"on": false})).unwrap();
    // Split Window on clears it too.
    app.run("window.detachDocument", serde_json::json!({"uid": uids[1]})).unwrap();
    app.run("window.split", serde_json::json!({"on": true})).unwrap();
    assert_eq!(app.detached, None);
    app.run("window.split", serde_json::json!({"on": false})).unwrap();
}

#[test]
fn closing_the_detached_document_clears_detach() {
    let mut app = app_with_docs(&["Doc 1", "Doc 2"]);
    let uids: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
    app.run("window.detachDocument", serde_json::json!({"uid": uids[0]})).unwrap();
    let index = app.session.documents().iter().position(|d| d.uid == uids[0]).unwrap();
    app.run("file.close", serde_json::json!({"index": index})).unwrap();
    assert_eq!(app.session.documents().len(), 1);
    let mut h = test_window::open(app, vec2(1200.0, 800.0));
    h.run_steps(3);
    assert_eq!(h.state().app.detached, None, "closing the detached document clears it");
}

#[test]
fn detaching_a_tab_removes_it_from_the_main_strip_and_reordering_keeps_the_active_tab() {
    let mut h = tabs_window(&doc_names(3), 0, vec2(1200.0, 600.0));
    h.run_steps(4);
    let uids: Vec<u64> = h.state().app.session.documents().iter().map(|d| d.uid).collect();
    let active_uid = h.state().app.session.active().map(|d| d.uid);
    h.state_mut().app.run("window.detachDocument", serde_json::json!({"uid": uids[1]})).unwrap();
    h.run_steps(4);
    assert_eq!(tab_of(&h, "Doc 2 @"), None, "the detached document has no tab in the main strip");
    assert!(tab_of(&h, "Doc 1 @").is_some() && tab_of(&h, "Doc 3 @").is_some());
    // Reorder so Doc 3 precedes Doc 1; the main strip draws that order and the active document stays active.
    h.state_mut().app.run("file.reorder", serde_json::json!({"order": [uids[2], uids[0], uids[1]]})).unwrap();
    h.run_steps(4);
    let d1 = tab_of(&h, "Doc 1 @").expect("Doc 1 tab");
    let d3 = tab_of(&h, "Doc 3 @").expect("Doc 3 tab");
    assert!(d3.min.x < d1.min.x, "Doc 3's tab is drawn before Doc 1's");
    assert_eq!(tab_of(&h, "Doc 2 @"), None);
    assert_eq!(h.state().app.session.active().map(|d| d.uid), active_uid, "the active document stays active");
}

#[test]
fn a_dirty_document_tab_shows_its_modified_mark_and_keeps_it_across_detach() {
    let mut app = app_with_docs(&["Doc 1", "Doc 2"]);
    let uids: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
    app.run("file.activate", serde_json::json!({"index": 1})).unwrap();
    app.run("frame.create", serde_json::json!({"rect": [36, 36, 100, 100]})).unwrap();
    let modified_tab = |h: &egui_kittest::Harness<'static, Framed>, title: &str| {
        h.query_all_by(|n| n.role() == egui::accesskit::Role::Tab && n.label().is_some_and(|l| l.contains(title) && l.contains("modified")))
            .next()
            .is_some()
    };
    let mut h = framed_window(app, Frame::Native, vec2(1200.0, 600.0));
    h.run_steps(4);
    assert!(modified_tab(&h, "Doc 2"), "the dirty document's tab shows its modified mark");
    h.state_mut().app.run("window.detachDocument", serde_json::json!({"uid": uids[1]})).unwrap();
    h.run_steps(4);
    assert!(modified_tab(&h, "Doc 2"), "the detached document's tab keeps its modified mark");
    h.state_mut().app.run("window.attachDocument", serde_json::json!({})).unwrap();
    h.run_steps(4);
    assert!(tab_of(&h, "Doc 2 @").is_some() && modified_tab(&h, "Doc 2"), "the reattached tab still shows it");
}

#[test]
fn reorder_uids_places_moved_tabs_before_the_tab_they_sit_before() {
    assert_eq!(super::status_bar::reorder_uids(&[1, 2, 3, 4], None, &[4], Some(2)), vec![1, 4, 2, 3]);
    assert_eq!(super::status_bar::reorder_uids(&[1, 2, 3, 4], None, &[1, 3], None), vec![2, 4, 1, 3]);
    assert_eq!(super::status_bar::reorder_uids(&[1, 2, 3], None, &[2], Some(3)), vec![1, 2, 3]);
    assert_eq!(super::status_bar::reorder_uids(&[1, 2, 3], None, &[9], None), vec![1, 2, 3], "uids not open are ignored");
    // The detached document keeps its slot while the visible tabs reorder.
    assert_eq!(super::status_bar::reorder_uids(&[1, 2, 3, 4], Some(2), &[4], Some(1)), vec![4, 2, 1, 3]);
    assert_eq!(super::status_bar::reorder_uids(&[1, 2, 3, 4], Some(2), &[4, 1], None), vec![3, 2, 4, 1]);
}

#[test]
fn next_and_previous_document_skip_the_detached_document() {
    let mut app = app_with_docs(&["Doc 1", "Doc 2", "Doc 3"]);
    let uids: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
    app.run("file.activate", serde_json::json!({"index": 0})).unwrap();
    app.run("window.detachDocument", serde_json::json!({"uid": uids[1]})).unwrap();
    assert_eq!(app.session.active_index(), Some(0));
    app.run("window.nextDocument", serde_json::json!({})).unwrap();
    assert_eq!(app.session.active_index(), Some(2), "Doc 3 is next; the detached Doc 2 is skipped");
    app.run("window.nextDocument", serde_json::json!({})).unwrap();
    assert_eq!(app.session.active_index(), Some(0), "wraps among the visible documents");
    app.run("window.previousDocument", serde_json::json!({})).unwrap();
    assert_eq!(app.session.active_index(), Some(2));
    assert_ne!(app.session.active().map(|d| d.uid), Some(uids[1]), "the detached document never becomes active");
    // With fewer than two visible documents the active document stays as it is.
    let mut two = app_with_docs(&["A", "B"]);
    let auids: Vec<u64> = two.session.documents().iter().map(|d| d.uid).collect();
    two.run("window.detachDocument", serde_json::json!({"uid": auids[1]})).unwrap();
    let active = two.session.active_index();
    assert_eq!(active, Some(0));
    two.run("window.nextDocument", serde_json::json!({})).unwrap();
    assert_eq!(two.session.active_index(), active);
    two.run("window.previousDocument", serde_json::json!({})).unwrap();
    assert_eq!(two.session.active_index(), active);
}

#[test]
fn activating_the_detached_document_leaves_the_main_window_alone() {
    let mut app = app_with_docs(&["Doc 1", "Doc 2"]);
    let uids: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
    app.run("file.activate", serde_json::json!({"index": 0})).unwrap();
    app.run("window.detachDocument", serde_json::json!({"uid": uids[1]})).unwrap();
    assert_eq!(app.session.active_index(), Some(0));
    let r = app.run("file.activate", serde_json::json!({"index": 1})).unwrap();
    assert_eq!(app.session.active_index(), Some(0), "activating the detached document must not change the main window");
    assert_eq!(r["detached"], serde_json::json!(true));
    assert_eq!(r["active"], serde_json::json!(0));
    assert_eq!(app.detached, Some(uids[1]));
}

/// The names of twelve documents, "Doc 1" to "Doc 12".
fn doc_names(count: usize) -> Vec<String> {
    (1..=count).map(|n| format!("Doc {n}")).collect()
}

/// A very long document name made its tab grow past the window, hiding the close button
/// and the tabs after it (#603).
#[test]
fn long_document_names_keep_tabs_short_and_close_buttons_visible() {
    let latin = "Quarterly report with a very long file name ".repeat(6);
    let hebrew = "דוח רבעוני עם שם קובץ ארוך מאוד ".repeat(6);
    // Use the bundled or pinned test face; optional-input builds without either skip
    // the Hebrew tab explicitly instead of rendering tofu under the strict glyph policy.
    let hebrew_ok = test_window::install_test_hebrew_face();
    if !hebrew_ok {
        eprintln!("skipped the Hebrew tab: set DESIGNCRAFT_TEST_HEBREW_FONT to the pinned NotoSansHebrew.ttf");
    }
    let mut titles = vec![latin.clone()];
    if hebrew_ok {
        titles.push(hebrew.clone());
    }
    titles.push("Short".to_string());
    let h = tabs_window(&titles, 2.min(titles.len() - 1), vec2(1200.0, 600.0));
    let shown: Vec<&String> = titles.iter().take(titles.len() - 1).collect();
    for title in shown {
        let tab = tab_of(&h, title).unwrap_or_else(|| panic!("the tab of {title:?} is shown"));
        assert!(tab.width() <= super::DOC_TAB_MAX_W, "{title:?} tab is {} wide", tab.width());
        let close = h.get_by_label(&format!("Close {title}")).rect();
        assert!(tab.contains_rect(close), "close button {close:?} outside its tab {tab:?}");
    }
    let (first, short) = (tab_of(&h, &latin).unwrap(), tab_of(&h, "Short").expect("the short tab is shown"));
    assert!(short.min.x - first.min.x <= 2.0 * super::DOC_TAB_MAX_W, "the last tab {short:?} starts too far right");
}

/// Tabs past the bar are reached with the overflow menu, which lists every document.
#[test]
fn overflowing_document_tabs_are_reached_through_the_menu_that_lists_every_document() {
    let mut h = tabs_window(&doc_names(30), 0, vec2(1200.0, 600.0));
    h.run_steps(4);
    let window = h.ctx.content_rect();
    // No tab is cut by the bar: each one shown is whole, and the last one is not among them.
    assert!(tab_of(&h, "Doc 30 @").is_none_or(|r| !window.contains_rect(r)), "the last tab is past the bar");
    let tab = tab_of(&h, "Doc 1 @").expect("the first tab is shown");
    assert!(window.contains_rect(tab), "{tab:?} outside {window:?}");
    let more = h.get_by_label("More tabs").rect().center();
    click_in(&mut h, more);
    h.run_steps(3);
    for n in 1..=30 {
        assert!(h.query_all_by_label_contains(&format!("Doc {n} @")).next().is_some(), "Doc {n} is in the list");
    }
    // The chosen document's tab is brought into view.
    let strip = tab.y_range();
    for (n, index) in [(7_usize, 6_usize), (13, 12)] {
        let label = format!("Doc {n} @");
        let entry =
            h.query_all_by_label_contains(&label).find(|node| !strip.contains(node.rect().center().y)).unwrap_or_else(|| panic!("Doc {n} is listed"));
        let at = entry.rect().center();
        click_in(&mut h, at);
        assert_eq!(h.state().app.session.active_index(), Some(index));
        let tab = tab_of(&h, &format!("Doc {n} @")).unwrap_or_else(|| panic!("the chosen document's tab is shown"));
        assert!(window.contains_rect(tab), "{tab:?} outside {window:?}");
        if n == 7 {
            let more = h.get_by_label("More tabs").rect().center();
            click_in(&mut h, more);
            h.run_steps(3);
        }
    }
}

/// A narrower window must not leave the active tab hidden.
#[test]
fn the_active_document_tab_stays_in_view_when_the_window_shrinks() {
    let mut h = tabs_window(&doc_names(12), 11, vec2(1800.0, 600.0));
    h.run_steps(4);
    h.set_size(vec2(900.0, 600.0));
    h.run_steps(6);
    let window = h.ctx.content_rect();
    let tab = tab_of(&h, "Doc 12 @").expect("the active tab is shown");
    let close = h.get_by_label("Close Doc 12").rect();
    assert!(window.contains_rect(tab) && tab.contains_rect(close), "{tab:?} (close {close:?}) outside {window:?}");
}

/// The successor of a closed active tab takes its index, so identity decides what to reveal.
#[test]
fn closing_an_active_tab_scrolled_out_of_view_reveals_its_successor() {
    let mut h = tabs_window(&doc_names(30), 24, vec2(1200.0, 600.0));
    h.run_steps(4);
    let window = h.ctx.content_rect();
    let active = tab_of(&h, "Doc 25 @").expect("the active tab is kept in view past the others");
    assert!(window.contains_rect(active), "{active:?} outside {window:?}");
    crate::menus::close_document(&mut h.state_mut().app, Some(24));
    h.run_steps(6);
    // The next document takes the closed one's index, so only its identity tells them apart.
    assert_eq!(h.state().app.session.active_index(), Some(24));
    let tab = tab_of(&h, "Doc 26 @").expect("the successor's tab is shown");
    assert!(window.contains_rect(tab), "{tab:?} not in view in {window:?}");
}

/// Zero2Graphic's page layout video (0:48): with the Type tool, the Control panel's font size
/// has a list of sizes; the instructor picks 72 pt from it. Leading has the same list.
#[test]
fn the_type_control_panel_lists_font_sizes_and_leadings() {
    let mut app = app();
    app.run("file.new", serde_json::json!({})).unwrap();
    let f = app.run("frame.create", serde_json::json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Headline"})).unwrap();
    app.run("text.select", serde_json::json!({"story": f["story"], "anchor": 0, "focus": 8})).unwrap();
    app.session.set_tool("type");
    let mut h = test_window::open(app, vec2(1800.0, 700.0));
    let bar = test_window::panel_rect(&h, "control_bar");
    // The number fields of the Control panel are named by what they set.
    fn field<'h>(h: &'h egui_kittest::Harness<'static, test_window::Window>, bar: egui::Rect, label: &'h str) -> egui_kittest::Node<'h> {
        h.query_all_by_label(label)
            .filter(|n| matches!(n.accesskit_node().role(), egui::accesskit::Role::SpinButton | egui::accesskit::Role::TextInput))
            .find(|n| bar.y_range().contains(n.rect().center().y))
            .unwrap_or_else(|| panic!("no {label:?} field in the Control panel"))
    }
    // The field takes the keyboard as a screen reader gives it: the pointer would move the text selection with it.
    let focus = |h: &mut egui_kittest::Harness<'static, test_window::Window>, label: &str| {
        field(h, bar, label).focus();
        h.run_steps(2);
    };
    // Alt+Down opens a field's list of presets.
    let open_list = |h: &mut egui_kittest::Harness<'static, test_window::Window>, label: &str| {
        focus(h, label);
        h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::ArrowDown);
        h.run_steps(2);
    };
    let type_over = |h: &mut egui_kittest::Harness<'static, test_window::Window>, label: &str, text: &str, key: egui::Key| {
        focus(h, label);
        h.event(egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND });
        h.event(egui::Event::Text(text.into()));
        h.key_press(key);
        h.run_steps(3);
    };
    let sid = designcraft_doc::StoryId(f["story"].as_u64().unwrap());
    let size_of = |h: &egui_kittest::Harness<'static, test_window::Window>| {
        h.state().app.session.doc().unwrap().doc.story(sid).unwrap().format_after(0).over.size
    };
    let leading_of = |h: &egui_kittest::Harness<'static, test_window::Window>| {
        h.state().app.session.doc().unwrap().doc.story(sid).unwrap().format_after(0).over.leading
    };
    // The list only builds its visible rows. Wheel over the dropdown to reach later presets, then invoke the exact
    // option by accessibility action as a screen reader would.
    let pick_preset = |h: &mut egui_kittest::Harness<'static, test_window::Window>, field: &str, label: &str| {
        use egui::accesskit::Role;
        let list = h.get_by_role_and_label(Role::ListBox, field).rect();
        let visible = |node: &egui_kittest::Node<'_>| list.expand(0.5).contains_rect(node.rect());
        if !h.query_all_by_role_and_label(Role::ListBoxOption, label).any(|node| visible(&node)) {
            h.hover_at(list.center());
            h.run_steps(2);
            h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -400.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
                source: egui::MouseWheelSource::Unknown,
            });
            h.run_steps(4);
        }
        h.query_all_by_role_and_label(Role::ListBoxOption, label)
            .find(visible)
            .unwrap_or_else(|| panic!("{label:?} is not visible in the {field:?} presets list"))
            .click_accesskit();
        h.run_steps(3);
    };
    // The size's list opens; choosing 72 pt sets the size.
    open_list(&mut h, "Font Size");
    pick_preset(&mut h, "Font Size", "72 pt");
    let journal: Vec<String> = h.state().app.session.journal.iter().rev().take(4).map(|(id, params)| format!("{id} {params}")).collect();
    assert_eq!(size_of(&h), Some(72.0), "the last commands: {journal:?}");
    // Auto leading has the same list beside it.
    open_list(&mut h, "Leading");
    pick_preset(&mut h, "Leading", "60 pt");
    assert_eq!(leading_of(&h), Some(designcraft_doc::Leading::Points(60.0)));
    // The arrow keys step the size by a point.
    focus(&mut h, "Font Size");
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(3);
    assert_eq!(size_of(&h), Some(73.0));
    // Typing the automatic value itself over it fixes the leading at it (73 pt at 120% is 87.6 pt).
    h.state_mut().app.run("type.char", serde_json::json!({"attrs": {"leading": {"kind": "auto"}}})).unwrap();
    h.run_steps(3);
    type_over(&mut h, "Leading", "87.6", egui::Key::Enter);
    assert_eq!(leading_of(&h), Some(designcraft_doc::Leading::Points(87.6)));
    // Escape cancels: the same typing, then Escape, leaves the leading automatic.
    h.state_mut().app.run("type.char", serde_json::json!({"attrs": {"leading": {"kind": "auto"}}})).unwrap();
    h.run_steps(3);
    let auto = leading_of(&h);
    type_over(&mut h, "Leading", "87.6", egui::Key::Escape);
    assert_eq!(leading_of(&h), auto, "Escape leaves it automatic");
    // Escape also reverts a different number, in the leading field and in a plain one. (It
    // leaves the text too, so each try selects it again.)
    for (label, typed) in [("Leading", "20"), ("Font Size", "50")] {
        h.state_mut().app.run("text.select", serde_json::json!({"story": f["story"], "anchor": 0, "focus": 8})).unwrap();
        h.state_mut().app.session.set_tool("type");
        h.run_steps(3);
        type_over(&mut h, label, typed, egui::Key::Escape);
    }
    assert_eq!(leading_of(&h), auto, "still automatic");
    assert_eq!(size_of(&h), Some(73.0), "the size is unchanged");
}

/// The Control panel's ¶ mode on a First Line Only paragraph: Align to Baseline Grid shows
/// pressed, and a click turns alignment off instead of making it All Lines.
#[test]
fn the_control_panel_grid_button_keeps_first_line_only() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut app = app();
    app.run("file.new", serde_json::json!({})).unwrap();
    let f = app.run("frame.create", serde_json::json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Bulbs"})).unwrap();
    app.run("text.select", serde_json::json!({"story": f["story"], "anchor": 0, "focus": 5})).unwrap();
    app.run("type.para", serde_json::json!({"attrs": {"gridAlign": "firstLineOnly"}})).unwrap();
    app.session.set_tool("type");
    let mut h = test_window::open(app, vec2(2400.0, 700.0));
    let bar = test_window::panel_rect(&h, "control_bar");
    let in_bar = move |r: egui::Rect| bar.y_range().contains(r.center().y);
    let click = |h: &mut egui_kittest::Harness<'static, test_window::Window>, label: &str| {
        let r = h.query_all_by_label(label).map(|n| n.rect()).find(|r| in_bar(*r)).unwrap_or_else(|| panic!("no {label:?} in the Control panel"));
        h.hover_at(r.center());
        h.drag_at(r.center());
        h.drop_at(r.center());
        h.run_steps(3);
    };
    click(&mut h, "Paragraph Formatting Controls");
    let pressed = h.query_all_by_label("Align to Baseline Grid").find(|n| in_bar(n.rect())).map(|n| n.accesskit_node().toggled());
    assert_eq!(pressed, Some(Some(egui::accesskit::Toggled::True)), "a framework icon button shows its on state as pressed");
    assert_eq!(crate::panels::text_attrs(&mut h.state_mut().app).unwrap()["para"]["gridAlign"], "firstLineOnly");
    click(&mut h, "Align to Baseline Grid");
    assert_eq!(crate::panels::text_attrs(&mut h.state_mut().app).unwrap()["para"]["gridAlign"], "none");
}

/// The course's chapter 16: the text Control panel has InDesign's two modes. A shows the
/// Character Formatting Controls (the case buttons, kerning and tracking, the scales…), ¶ the
/// Paragraph Formatting Controls (alignment, indents, spacing, the drop cap…).
#[test]
fn the_type_control_panel_has_character_and_paragraph_modes() {
    let mut app = app();
    app.run("file.new", serde_json::json!({})).unwrap();
    let f = app.run("frame.create", serde_json::json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Bulbs"})).unwrap();
    app.run("text.select", serde_json::json!({"story": f["story"], "anchor": 0, "focus": 5})).unwrap();
    app.session.set_tool("type");
    let mut h = test_window::open(app, vec2(2400.0, 700.0));
    let bar = test_window::panel_rect(&h, "control_bar");
    let in_bar = move |r: egui::Rect| bar.y_range().contains(r.center().y);
    let click = |h: &mut egui_kittest::Harness<'static, test_window::Window>, label: &str| {
        let r = h.query_all_by_label(label).map(|n| n.rect()).find(|r| in_bar(*r)).unwrap_or_else(|| panic!("no {label:?} in the Control panel"));
        h.hover_at(r.center());
        h.drag_at(r.center());
        h.drop_at(r.center());
        h.run_steps(3);
    };
    let has = |h: &egui_kittest::Harness<'static, test_window::Window>, label: &str| h.query_all_by_label(label).any(|n| in_bar(n.rect()));
    // A wide window also shows paragraph controls after the character ones (see
    // `a_wide_type_control_panel_also_shows_paragraph_controls`).
    assert!(has(&h, "Small Caps") && has(&h, "Vertical Scale"));
    click(&mut h, "Small Caps");
    click(&mut h, "Paragraph Formatting Controls");
    assert!(has(&h, "Drop Cap Number of Lines") && has(&h, "Space Before") && !has(&h, "Small Caps"));
    click(&mut h, "Align to Baseline Grid");
    click(&mut h, "Align center");
    let a = crate::panels::text_attrs(&mut h.state_mut().app).unwrap();
    assert_eq!(a["chars"]["capitalization"], "smallCaps");
    assert_eq!(a["para"]["gridAlign"], "allLines");
    assert_eq!(a["para"]["align"], "center");
    click(&mut h, "Character Formatting Controls");
    assert!(has(&h, "Small Caps"));
}

/// Show Right-to-Left Features adds Left-to-Right and Right-to-Left Paragraph Direction buttons
/// to the ¶ Control panel; a click sets the direction and mirrors left alignment.
#[test]
fn the_paragraph_control_panel_has_direction_buttons_under_rtl_features() {
    let mut app = app();
    app.run("file.new", serde_json::json!({})).unwrap();
    let f = app.run("frame.create", serde_json::json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Bulbs"})).unwrap();
    app.run("text.select", serde_json::json!({"story": f["story"], "anchor": 0, "focus": 5})).unwrap();
    app.run("prefs.set", serde_json::json!({"rtlFeatures": false})).unwrap();
    app.session.set_tool("type");
    let mut h = test_window::open(app, vec2(2400.0, 700.0));
    let bar = test_window::panel_rect(&h, "control_bar");
    let in_bar = move |r: egui::Rect| bar.y_range().contains(r.center().y);
    let click = |h: &mut egui_kittest::Harness<'static, test_window::Window>, label: &str| {
        let r = h.query_all_by_label(label).map(|n| n.rect()).find(|r| in_bar(*r)).unwrap_or_else(|| panic!("no {label:?} in the Control panel"));
        h.hover_at(r.center());
        h.drag_at(r.center());
        h.drop_at(r.center());
        h.run_steps(3);
    };
    let has = |h: &egui_kittest::Harness<'static, test_window::Window>, label: &str| h.query_all_by_label(label).any(|n| in_bar(n.rect()));
    click(&mut h, "Paragraph Formatting Controls");
    assert!(has(&h, "Bulleted List") && !has(&h, "Right-to-Left Paragraph Direction"), "hidden while the preference is off");
    h.state_mut().app.run("prefs.set", serde_json::json!({"rtlFeatures": true})).unwrap();
    h.run_steps(3);
    assert!(has(&h, "Left-to-Right Paragraph Direction"));
    click(&mut h, "Right-to-Left Paragraph Direction");
    let p = crate::panels::text_attrs(&mut h.state_mut().app).unwrap()["para"].clone();
    assert_eq!((p["direction"].as_str(), p["align"].as_str()), (Some("rightToLeft"), Some("right")));
    // With the preference off in an English interface, a right-to-left paragraph still shows them.
    h.state_mut().app.run("prefs.set", serde_json::json!({"rtlFeatures": false})).unwrap();
    h.run_steps(3);
    assert!(has(&h, "Right-to-Left Paragraph Direction"), "shown for a right-to-left paragraph");
    // A left-to-right paragraph that holds Arabic text shows them too: that is where someone typing it looks.
    let app = &mut h.state_mut().app;
    let g = app.run("frame.create", serde_json::json!({"rect": [72, 320, 400, 500], "content": "text", "text": "الحمد لله."})).unwrap();
    app.run("text.select", serde_json::json!({"story": g["story"], "anchor": 0, "focus": 2})).unwrap();
    assert_eq!(crate::panels::text_attrs(app).unwrap()["para"]["direction"], "leftToRight");
    h.run_steps(3);
    assert!(has(&h, "Right-to-Left Paragraph Direction"), "shown for a paragraph with Arabic text");
}

/// In A mode, the paragraph controls follow the character controls as far as the window's width
/// leaves room, as whole groups and inside the bar, and act as they do in ¶ mode; a narrow
/// window shows the character controls only.
#[test]
fn a_wide_type_control_panel_also_shows_paragraph_controls() {
    let open = |width: f32| {
        let mut app = app();
        app.run("file.new", serde_json::json!({})).unwrap();
        let f = app.run("frame.create", serde_json::json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Bulbs"})).unwrap();
        app.run("text.select", serde_json::json!({"story": f["story"], "anchor": 0, "focus": 5})).unwrap();
        app.session.set_tool("type");
        test_window::open(app, vec2(width, 700.0))
    };
    let in_bar = |h: &egui_kittest::Harness<'static, test_window::Window>, label: &str| {
        let bar = test_window::panel_rect(h, "control_bar");
        h.query_all_by_label(label).map(|n| n.rect()).find(|r| bar.y_range().contains(r.center().y))
    };
    let narrow = open(1100.0);
    assert!(in_bar(&narrow, "Small Caps").is_some());
    assert!(in_bar(&narrow, "Align center").is_none(), "no room after the character controls");
    let mut wide = open(1920.0);
    let bar = test_window::panel_rect(&wide, "control_bar");
    assert!(in_bar(&wide, "Small Caps").is_some(), "still the character controls");
    let center = in_bar(&wide, "Align center").expect("the alignment after the character controls");
    // A group shows whole or not at all, and never past the bar's right edge.
    for label in ["Align center", "Align away from spine", "Space Before", "Space After", "Drop Cap Number of Lines"] {
        if let Some(r) = in_bar(&wide, label) {
            assert!(r.right() <= bar.right(), "{label} {r:?} lies inside the bar {bar:?}");
        }
    }
    assert_eq!(in_bar(&wide, "Space Before").is_some(), in_bar(&wide, "Space After").is_some());
    assert!(in_bar(&wide, "Skew (False Italic)").unwrap().right() < center.left(), "after the character controls");
    wide.hover_at(center.center());
    wide.drag_at(center.center());
    wide.drop_at(center.center());
    wide.run_steps(3);
    assert_eq!(crate::panels::text_attrs(&mut wide.state_mut().app).unwrap()["para"]["align"], "center");
}

/// The course's chapter 21: the ¶ Control panel has InDesign's Bulleted and Numbered List
/// buttons (with the default hanging indent), and Shading and Border with their colours and
/// the Paragraph Borders and Shading dialog.
#[test]
fn the_paragraph_control_panel_has_lists_shading_and_border() {
    let mut app = app();
    app.run("file.new", serde_json::json!({})).unwrap();
    let f = app
        .run(
            "frame.create",
            serde_json::json!({"rect": [72, 72, 400, 300], "content": "text", "text": "4 eggs
1 cup milk"}),
        )
        .unwrap();
    app.run("text.select", serde_json::json!({"story": f["story"], "anchor": 0, "focus": 15})).unwrap();
    app.session.set_tool("type");
    let mut h = test_window::open(app, vec2(2400.0, 700.0));
    let bar = test_window::panel_rect(&h, "control_bar");
    let in_bar = move |r: egui::Rect| bar.y_range().contains(r.center().y);
    let click = |h: &mut egui_kittest::Harness<'static, test_window::Window>, label: &str, nth: usize| {
        let r = h
            .query_all_by_label(label)
            .map(|n| n.rect())
            .filter(|r| in_bar(*r))
            .nth(nth)
            .unwrap_or_else(|| panic!("no {label:?} in the Control panel"));
        h.hover_at(r.center());
        h.drag_at(r.center());
        h.drop_at(r.center());
        h.run_steps(3);
    };
    click(&mut h, "Paragraph Formatting Controls", 0);
    click(&mut h, "Bulleted List", 0);
    let a = crate::panels::text_attrs(&mut h.state_mut().app).unwrap();
    assert_eq!(
        (a["para"]["listType"].as_str(), a["para"]["leftIndent"].as_f64(), a["para"]["firstLineIndent"].as_f64()),
        (Some("bullets"), Some(18.0), Some(-18.0))
    );
    click(&mut h, "Numbered List", 0);
    assert_eq!(crate::panels::text_attrs(&mut h.state_mut().app).unwrap()["para"]["listType"], "numbers");
    click(&mut h, "Shading", 0);
    click(&mut h, "Border", 0);
    let a = crate::panels::text_attrs(&mut h.state_mut().app).unwrap();
    assert_eq!((a["para"]["shadingOn"].as_bool(), a["para"]["borderOn"].as_bool()), (Some(true), Some(true)));
    assert!(h.query_all_by_label("Paragraph Shading").any(|n| in_bar(n.rect())), "the shading colour");
    // The icon beside Border opens the dialog on its Border tab.
    click(&mut h, "Paragraph Borders and Shading…", 1);
    let d = h.state().app.ui.dialog.clone().expect("the dialog");
    assert_eq!((d.id.as_str(), d.s("section").as_str()), ("paragraphLocal", "border"));
    // The Last Line Right Indent takes a negative value, as the First Line Left Indent does.
    h.state_mut().app.ui.dialog = None;
    h.state_mut().app.run("text.select", serde_json::json!({"story": f["story"], "anchor": 0, "focus": 15})).unwrap();
    h.state_mut().app.session.set_tool("type");
    h.run_steps(3);
    // The field is labelled by its icon.
    let at = h
        .query_all_by_label("Last Line Right Indent")
        .filter(|n| n.accesskit_node().role() == egui::accesskit::Role::TextInput)
        .map(|n| n.rect())
        .find(|r| in_bar(*r))
        .expect("the last line indent")
        .center();
    h.hover_at(at);
    h.drag_at(at);
    h.drop_at(at);
    h.run_steps(2);
    h.event(egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND });
    h.event(egui::Event::Text("-0p6".into()));
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(crate::panels::text_attrs(&mut h.state_mut().app).unwrap()["para"]["lastLineIndent"].as_f64(), Some(-6.0));
}

#[test]
fn the_page_tool_has_its_own_control_panel() {
    // Chris Cicchino's Page Tool and Liquid Layout video (1:02): with the Page tool, the
    // Control panel shows the page's size, preset, orientation and liquid page rule.
    let mut app = app();
    app.run("file.new", serde_json::json!({"width": 252, "height": 144, "facingPages": false})).unwrap();
    app.session.set_tool("page");
    let mut h = test_window::open(app, vec2(1800.0, 600.0));
    let _ = h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Liquid Page Rule:");
    // Pages don't move within their spread, so there is no "Objects Move with Page" option, and
    // no "Controlled by Parent" rule until parent pages have rules of their own.
    assert!(h.query_by_label("Objects Move with Page").is_none());
    assert!(!crate::panels::interactive::LIQUID_RULES.iter().any(|(r, _)| *r == designcraft_doc::LiquidRule::ControlledByParent));
    assert_eq!(crate::panels::properties::preset_name(252.0, 144.0), "US Business Card");
    h.get_by_label("Show Parent Page Overlay").click();
    h.run_steps(4);
    assert!(h.state().app.session.doc().unwrap().doc.spreads[0].pages[0].show_parent_overlay);
}

#[test]
fn a_narrow_window_scrolls_the_control_bar() {
    let w = 700.0;
    let mut h = test_window::open(app_with_selection(), vec2(w, 600.0));
    let bar = test_window::panel_rect(&h, "control_bar");
    // The layout, not the accessibility tree: AccessKit clips off-screen bounds to the window.
    assert!(group(&h, "align").max.x > w, "the controls are wider than the window");
    // A plain mouse wheel scrolls the bar sideways.
    let first = rect(&h, FIRST_CONTROL).center();
    wheel(&mut h, first, vec2(0.0, -3000.0));
    let last = rect(&h, LAST_CONTROL);
    let window = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(w, 600.0));
    assert!(window.contains_rect(last) && bar.contains_rect(last), "{last:?} outside the bar {bar:?}");
    assert_eq!(test_window::panel_rect(&h, "control_bar").height(), bar.height(), "the bar keeps its height");
    // A popup opened from a scrolled control opens at that control.
    let appearance = group(&h, "appearance");
    let fill = egui::Rect::from_min_size(appearance.min, vec2(30.0, crate::widgets::FIELD_H));
    let chip = pos2(fill.min.x + 9.0, fill.center().y);
    h.hover_at(chip);
    h.drag_at(chip);
    h.drop_at(chip);
    h.run_steps(4);
    let item = rect(&h, "[Black]");
    assert!(item.min.y > fill.max.y && (item.min.x - chip.x).abs() < 120.0, "popup item at {item:?}, control at {chip:?}");
}

#[test]
fn control_bar_docks_below_status_bar_and_switches_via_panel_menu() {
    use egui::accesskit::{Role, Toggled};
    let size = vec2(1200.0, 700.0);
    let window = egui::Rect::from_min_size(pos2(0.0, 0.0), size);
    let mut h = test_window::open(app_with_selection(), size);
    assert_eq!(h.state().app.ui.control_bar_dock, crate::ControlBarDock::Top);

    let top_bar = test_window::panel_rect(&h, "control_bar");
    let top_status = status_bar_rect(&h);
    let top_canvas = h.state().app.canvas_rect.expect("canvas rect");
    assert!(top_bar.max.y <= top_canvas.min.y + 1.0, "top control bar {top_bar:?} above canvas {top_canvas:?}");
    assert!(top_status.min.y >= top_canvas.max.y - 1.0 && window.contains_rect(top_status), "status bar below canvas: {top_status:?}");

    let menu_btn = |h: &egui_kittest::Harness<'static, test_window::Window>| {
        let bar = test_window::panel_rect(h, "control_bar");
        h.query_all_by_label("Control Panel Menu")
            .find(|n| n.accesskit_node().role() == Role::Button && bar.contains(n.rect().center()))
            .expect("Control Panel Menu button")
            .rect()
    };
    fn shown_menu_node<'a>(h: &'a egui_kittest::Harness<'static, test_window::Window>, label: &'a str) -> egui_kittest::Node<'a> {
        h.query_all_by_role_and_label(Role::MenuItemRadio, label)
            .find(|n| {
                let mut cur = Some(*n);
                while let Some(node) = cur {
                    if node.accesskit_node().is_hidden() {
                        return false;
                    }
                    cur = node.parent();
                }
                true
            })
            .unwrap_or_else(|| panic!("missing shown menu item {label:?}"))
    }

    // Switch to Bottom via Control Panel Menu.
    let btn_at = menu_btn(&h).center();
    click_in(&mut h, btn_at);
    let top_item = shown_menu_node(&h, "Dock at Top").rect();
    let bottom_item = shown_menu_node(&h, "Dock at Bottom").rect();
    assert!(window.contains_rect(top_item) && window.contains_rect(bottom_item), "menu items inside window: {top_item:?} {bottom_item:?}");
    click_in(&mut h, bottom_item.center());
    h.run_steps(20);

    assert_eq!(h.state().app.ui.control_bar_dock, crate::ControlBarDock::Bottom);
    let bar = test_window::panel_rect(&h, "control_bar");
    let status = status_bar_rect(&h);
    let canvas = h.state().app.canvas_rect.expect("canvas rect");
    assert!(status.min.y >= canvas.max.y - 1.0, "status bar {status:?} below canvas {canvas:?}");
    assert!(bar.min.y >= status.max.y - 1.0, "control bar {bar:?} below status bar {status:?}");
    assert!(bar.max.y >= top_status.max.y - 1.0, "control bar {bar:?} docked at window bottom edge (was {top_status:?})");
    assert!((bar.height() - top_bar.height()).abs() < 1.0, "control bar keeps height: {bar:?} vs {top_bar:?}");
    let dims = group(&h, "dimensions");
    assert!(bar.contains_rect(dims), "dimensions group {dims:?} inside bottom bar {bar:?}");

    // Popups in the bottom-docked bar open upward inside the window instead of clipping below it.
    let appearance = group(&h, "appearance");
    let fill = egui::Rect::from_min_size(appearance.min, vec2(30.0, crate::widgets::FIELD_H));
    let chip = pos2(fill.min.x + 9.0, fill.center().y);
    click_in(&mut h, chip);
    let swatch_item = h.get_all_by_label("[Black]").last().unwrap().rect();
    assert!(
        window.contains_rect(swatch_item) && swatch_item.max.y <= fill.min.y + 1.0,
        "bottom-bar swatch popup opens upward inside window: item={swatch_item:?}, fill={fill:?}"
    );
    h.key_press(egui::Key::Escape);
    h.run_steps(20);

    // Reopen Control Panel Menu at bottom: radio state reflects Bottom, menu opens upward inside window, and Dock at Top restores top docking.
    let btn_at = menu_btn(&h).center();
    click_in(&mut h, btn_at);
    let bottom_node = shown_menu_node(&h, "Dock at Bottom");
    assert_eq!(bottom_node.accesskit_node().toggled(), Some(Toggled::True));
    let top_item = shown_menu_node(&h, "Dock at Top").rect();
    assert!(window.contains_rect(top_item) && top_item.max.y <= bar.min.y + 1.0, "bottom panel menu opens upward: {top_item:?} vs {bar:?}");
    click_in(&mut h, top_item.center());
    h.run_steps(20);

    assert_eq!(h.state().app.ui.control_bar_dock, crate::ControlBarDock::Top);
    let restored_bar = test_window::panel_rect(&h, "control_bar");
    let restored_status = status_bar_rect(&h);
    let restored_canvas = h.state().app.canvas_rect.expect("canvas rect");
    assert!(restored_bar.max.y <= restored_canvas.min.y + 1.0, "control bar restored to top: {restored_bar:?}");
    assert!(restored_status.max.y >= top_status.max.y - 1.0, "status bar restored to window bottom: {restored_status:?}");
}

#[test]
fn control_bar_panel_menu_stays_visible_when_narrow_and_works_by_keyboard() {
    use egui::accesskit::Role;
    let size = vec2(700.0, 600.0);
    let window = egui::Rect::from_min_size(pos2(0.0, 0.0), size);
    let mut h = test_window::open(app_with_selection(), size);
    assert!(group(&h, "align").max.x > size.x, "the controls overflow horizontally");

    let bar = test_window::panel_rect(&h, "control_bar");
    let menu_node = h
        .query_all_by_label("Control Panel Menu")
        .find(|n| n.accesskit_node().role() == Role::Button && bar.contains(n.rect().center()))
        .expect("Control Panel Menu button");
    let btn_rect = menu_node.rect();
    assert!(window.contains_rect(btn_rect) && bar.contains_rect(btn_rect), "pinned menu button stays visible: {btn_rect:?} in {bar:?}");

    let shown_dock_item = |h: &egui_kittest::Harness<'static, test_window::Window>, label: &str| {
        h.query_all_by_role_and_label(Role::MenuItemRadio, label).any(|n| {
            let mut cur = Some(n);
            while let Some(node) = cur {
                if node.accesskit_node().is_hidden() {
                    return false;
                }
                cur = node.parent();
            }
            true
        })
    };

    // Focus the button, open by keyboard, close with Escape without changing dock.
    menu_node.focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(shown_dock_item(&h, "Dock at Bottom"), "Enter opens Control Panel Menu");
    h.key_press(egui::Key::Escape);
    h.run_steps(20);
    assert!(!shown_dock_item(&h, "Dock at Bottom"), "Escape closes Control Panel Menu");
    assert_eq!(h.state().app.ui.control_bar_dock, crate::ControlBarDock::Top);

    // Reopen by keyboard and choose Dock at Bottom with arrow keys + Enter.
    let btn = h
        .query_all_by_label("Control Panel Menu")
        .find(|n| n.accesskit_node().role() == Role::Button && bar.contains(n.rect().center()))
        .expect("Control Panel Menu button");
    btn.focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    for _ in 0..4 {
        if h.query_all_by_role_and_label(Role::MenuItemRadio, "Dock at Bottom").any(|n| n.is_focused()) {
            break;
        }
        h.key_press(egui::Key::ArrowDown);
        h.run_steps(2);
    }
    assert!(h.query_all_by_role_and_label(Role::MenuItemRadio, "Dock at Bottom").any(|n| n.is_focused()), "ArrowDown reaches Dock at Bottom");
    h.key_press(egui::Key::Enter);
    h.run_steps(20);
    assert_eq!(h.state().app.ui.control_bar_dock, crate::ControlBarDock::Bottom);
    let bottom_bar = test_window::panel_rect(&h, "control_bar");
    let status = status_bar_rect(&h);
    assert!(bottom_bar.min.y >= status.max.y - 1.0, "control bar {bottom_bar:?} sits below status bar {status:?}");
}

/// The Windows frame the app draws itself: Minimize, Maximize and Close at the right end.
fn integrated() -> Frame {
    Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft_window_sdk::Layout::default() })
}

/// The macOS frame: the traffic lights over the app's bar, in the standard geometry.
fn inset() -> (Frame, MacInset) {
    let lights = MacInset::default();
    (Frame::Inset(lights), lights)
}

/// The whole window, as `test_window::open` runs it, on a context whose window frame is `frame`.
struct Framed {
    app: DesignApp,
    ready: bool,
}

fn framed_window(mut app: DesignApp, frame: Frame, size: egui::Vec2) -> egui_kittest::Harness<'static, Framed> {
    match &frame {
        Frame::Integrated(_) => app.custom_titlebar = true,
        Frame::Inset(_) => app.integrated_titlebar = true,
        Frame::Native => {}
    }
    if app.session.active().is_none() {
        app.run("file.new", serde_json::json!({})).unwrap();
    }
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(true);
    app.install_framework(&ctx);
    craft_ui_widgets::runtime::frame::set_input(&ctx, app.frame_input());
    let mut h = egui_kittest::Harness::builder().with_context(ctx).with_size(size).with_max_steps(1000).with_step_dt(0.05).build_ui_state(
        |ui, w: &mut Framed| {
            // The builder runs a frame before the texture size can be raised: skip it.
            if !w.ready {
                return;
            }
            let ctx = ui.ctx().clone();
            w.app.logic(&ctx);
            w.app.ui(ui);
        },
        Framed { app, ready: false },
    );
    h.input_mut().max_texture_side = Some(8192);
    h.state_mut().ready = true;
    h.run_steps(6);
    h
}

/// Whether the window reports itself maximized, as the OS does in its viewport info.
fn set_maximized<S>(h: &mut egui_kittest::Harness<'static, S>, on: bool) {
    h.input_mut().viewports.entry(egui::ViewportId::ROOT).or_default().maximized = Some(on);
    h.run_steps(2);
}

/// The title bar: the application bar's top panel.
fn title_bar<S>(h: &egui_kittest::Harness<'static, S>) -> egui::Rect {
    egui::containers::panel::PanelState::load(&h.ctx, h.ui_id().with("app_bar"))
        .map(|panel| panel.outer_rect)
        .expect("the title bar is shown at the top of the window")
}

/// The rect of the title bar's control named `label`.
fn in_bar<S>(h: &egui_kittest::Harness<'static, S>, label: &str) -> egui::Rect {
    let bar = title_bar(h);
    h.query_all_by_label(label)
        .map(|n| n.rect())
        .find(|r| bar.y_range().contains(r.center().y))
        .unwrap_or_else(|| panic!("no {label} in the title bar {bar:?}"))
}

#[test]
fn the_mac_app_bar_centres_and_clears_the_traffic_lights() {
    let (frame, lights) = inset();
    let h = framed_window(app(), frame, vec2(1400.0, 900.0));
    // The bar's controls share one centre line (the lights' bar), start after the room the lights take and stay inside the bar.
    let bar = title_bar(&h);
    let home = in_bar(&h, "Home");
    assert!((home.center().y - bar.center().y).abs() <= 0.5, "Home {home:?} is not on the centre line of {bar:?}");
    assert!(home.min.y >= bar.min.y + 2.0 && home.min.x >= bar.min.x + lights.leading, "{home:?} in {bar:?}, lights take {}", lights.leading);
    for label in ["File", "Help", "Share"] {
        let r = in_bar(&h, label);
        assert!((r.center().y - bar.center().y).abs() <= 0.5 && r.max.y <= bar.max.y, "{label} at {r:?} in {bar:?}");
    }
}

fn press<S>(h: &egui_kittest::Harness<'static, S>, pos: egui::Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
}

/// The window commands the app sends over the next `steps` frames.
fn window_commands<S>(h: &mut egui_kittest::Harness<'static, S>, steps: usize) -> Vec<egui::ViewportCommand> {
    let mut out = Vec::new();
    for _ in 0..steps {
        h.step();
        if let Some(v) = h.output().viewport_output.get(&egui::ViewportId::ROOT) {
            out.extend(v.commands.iter().cloned());
        }
    }
    out
}

fn double_click<S>(h: &mut egui_kittest::Harness<'static, S>, pos: egui::Pos2) -> Vec<egui::ViewportCommand> {
    h.hover_at(pos);
    h.step();
    // One press and release a frame, 50 ms apart: closer together than a double-click allows.
    let mut out = Vec::new();
    for pressed in [true, false, true, false] {
        press(h, pos, pressed);
        out.extend(window_commands(h, 1));
    }
    out.extend(window_commands(h, 2));
    out
}

fn drag<S>(h: &mut egui_kittest::Harness<'static, S>, from: egui::Pos2) -> Vec<egui::ViewportCommand> {
    h.hover_at(from);
    h.step();
    press(h, from, true);
    let mut out = window_commands(h, 1);
    for i in 1..=6 {
        h.hover_at(from + vec2(8.0 * i as f32, 3.0));
        out.extend(window_commands(h, 1));
    }
    press(h, from + vec2(48.0, 3.0), false);
    out.extend(window_commands(h, 2));
    out
}

/// A primary click at `pos`, then a few frames.
fn click_in<S>(h: &mut egui_kittest::Harness<'static, S>, pos: egui::Pos2) {
    h.hover_at(pos);
    h.drag_at(pos);
    h.drop_at(pos);
    h.run_steps(4);
}

/// A click: the window commands it sends.
fn click_commands<S>(h: &mut egui_kittest::Harness<'static, S>, pos: egui::Pos2) -> Vec<egui::ViewportCommand> {
    h.hover_at(pos);
    h.step();
    press(h, pos, true);
    let mut out = window_commands(h, 1);
    press(h, pos, false);
    out.extend(window_commands(h, 2));
    out
}

#[test]
fn the_empty_mac_title_bar_zooms_and_moves_the_window() {
    use egui::ViewportCommand::{Maximized, Minimized, StartDrag};
    let (frame, lights) = inset();
    let mut h = framed_window(app(), frame, vec2(1400.0, 900.0));
    let bar = title_bar(&h);
    // Under the centred title, and between the traffic lights and the Home button.
    let empty = [pos2(bar.center().x, bar.center().y), pos2(bar.min.x + lights.leading - 4.0, bar.center().y)];
    for at in empty {
        // Tests read the setting as its default, zoom.
        let cmds = double_click(&mut h, at);
        assert!(cmds.contains(&Maximized(true)), "double-click at {at:?}: {cmds:?}");
        let cmds = drag(&mut h, at);
        assert!(cmds.contains(&StartDrag), "drag from {at:?}: {cmds:?}");
    }
    // The bar's controls keep their clicks and drags.
    for label in ["Home", "Share", "File"] {
        let at = in_bar(&h, label).center();
        let cmds = double_click(&mut h, at);
        assert!(!cmds.iter().any(|c| matches!(c, Maximized(_) | Minimized(_))), "double-click on {label}: {cmds:?}");
        if label == "Home" {
            assert_eq!(h.state().app.ui.status, "Home", "Home took its clicks");
        }
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        let cmds = drag(&mut h, at);
        assert!(!cmds.contains(&StartDrag), "drag from {label}: {cmds:?}");
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
    }
}

#[test]
fn the_mac_window_is_not_movable_on_the_title_bar_controls() {
    let (frame, lights) = inset();
    let mut h = framed_window(app(), frame, vec2(1400.0, 900.0));
    let bar = title_bar(&h);
    let search = h.get_by(|n| n.role() == egui::accesskit::Role::TextInput && n.placeholder() == Some("Search")).rect();
    let controls = [in_bar(&h, "Home").center(), in_bar(&h, "Share").center(), in_bar(&h, "File").center(), search.center()];
    // The OS moves the window (macOS `NSWindow.movable`) only where a press would go to the bar's free band, as the shell
    // writes it each pass: a press on a control never moves it.
    let mut movable_at = |at: egui::Pos2| {
        h.hover_at(at);
        h.run_steps(2);
        craft_ui_shell::shell::title_bar::window_movable(&h.ctx)
    };
    for at in [pos2(bar.center().x, bar.center().y), pos2(bar.min.x + lights.leading - 4.0, bar.center().y)] {
        assert!(movable_at(at), "empty title bar at {at:?}");
    }
    for at in controls {
        assert!(!movable_at(at), "control at {at:?}");
    }
}

#[test]
fn a_narrow_window_scrolls_the_app_bar() {
    // The framework's menu bar keeps the titles that fit and puts the rest into a trailing "…" menu, so in a narrow
    // window every menu is still reached and the workspace controls stay in view and clear of the menus.
    let w = 640.0;
    let mut h = test_window::open(app(), vec2(w, 600.0));
    let window = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(w, 600.0));
    let share = rect(&h, "Share");
    assert!(window.contains_rect(share), "{share:?} outside the window");
    let help = h.query_all_by_label("Help").map(|n| n.rect()).next();
    let menus_end = match help {
        Some(help) => help,
        None => {
            // Help does not fit: it is in the overflow menu, which is the last title of the bar.
            let more = h.query_all_by_label("…").map(|n| n.rect()).next().expect("the menus that do not fit are reached through the overflow title");
            assert!(more.max.x <= share.min.x, "the overflow title ({more:?}) and the workspace controls ({share:?}) overlap");
            test_window::click_at(&mut h, more.center());
            h.run_steps(3);
            assert!(h.query_all_by_label("Help").next().is_some(), "Help is listed in the overflow menu");
            more
        }
    };
    assert!(menus_end.max.x <= share.min.x, "the menus ({menus_end:?}) and the workspace controls ({share:?}) overlap");
}

#[test]
fn a_wide_window_does_not_scroll_the_bars() {
    let mut h = test_window::open(app(), vec2(1400.0, 900.0));
    let before = [rect(&h, FIRST_CONTROL), rect(&h, LAST_CONTROL), rect(&h, "Help"), rect(&h, "Share")];
    assert!(before.iter().all(|r| r.max.x <= 1400.0), "{before:?}");
    wheel(&mut h, before[0].center(), vec2(0.0, -3000.0));
    wheel(&mut h, before[2].center(), vec2(0.0, -3000.0));
    let after = [rect(&h, FIRST_CONTROL), rect(&h, LAST_CONTROL), rect(&h, "Help"), rect(&h, "Share")];
    assert_eq!(after, before);
}

/// At 115% the app bar fits a wide window exactly: it must not scroll sideways by a rounding error.
#[test]
fn the_app_bar_does_not_scroll_at_115_percent() {
    let w = 1400.0;
    let mut h = test_window::open_scaled(app(), vec2(w, 900.0), 1.15);
    assert_eq!(h.ctx.pixels_per_point(), 1.15);
    let before = [rect(&h, "Help"), rect(&h, "Share")];
    assert!(before.iter().all(|r| r.max.x <= w), "{before:?}");
    wheel(&mut h, before[0].center(), vec2(0.0, -3000.0));
    wheel(&mut h, before[0].center(), vec2(-3000.0, 0.0));
    let after = [rect(&h, "Help"), rect(&h, "Share")];
    assert_eq!(after, before, "the app bar scrolled sideways although everything fits");
}

#[test]
fn a_scrolled_bar_keeps_its_captions_on_one_line() {
    let mut app = app();
    app.run("file.new", serde_json::json!({})).unwrap();
    let f = app.run("frame.create", serde_json::json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Hello"})).unwrap();
    app.run("selection.set", serde_json::json!({"ids": [f["id"]]})).unwrap();
    let mut h = test_window::open(app, vec2(700.0, 600.0));
    let bar = test_window::panel_rect(&h, "control_bar").center();
    wheel(&mut h, bar, vec2(0.0, -3000.0));
    // The text frame's last group keeps its full size, not only what is left of the row.
    let columns = group(&h, "columns");
    assert!(columns.width() >= 48.0 && columns.max.x <= 700.0, "Columns group squeezed or off screen: {columns:?}");
}

/// The Windows window the app draws the frame of: the shell's title bar with its caption buttons.
fn integrated_window(size: egui::Vec2) -> egui_kittest::Harness<'static, Framed> {
    framed_window(app(), integrated(), size)
}

#[test]
fn caption_buttons_minimize_maximize_restore_and_close() {
    use egui::ViewportCommand::{Close, Maximized, Minimized};
    let mut h = integrated_window(vec2(1440.0, 900.0));
    for (label, command) in [("Minimize", Minimized(true)), ("Maximize", Maximized(true))] {
        let p = in_bar(&h, label).center();
        assert!(click_commands(&mut h, p).contains(&command), "{label}");
    }
    set_maximized(&mut h, true);
    let p = in_bar(&h, "Restore").center();
    assert!(click_commands(&mut h, p).contains(&Maximized(false)));
    let p = in_bar(&h, "Close").center();
    assert!(click_commands(&mut h, p).contains(&Close));
}

#[test]
fn title_area_drags_and_double_clicks_but_menus_do_not_drag() {
    use egui::ViewportCommand::{Maximized, StartDrag};
    let band = |h: &egui_kittest::Harness<'static, Framed>| {
        let bar = title_bar(h);
        pos2(bar.center().x, bar.center().y)
    };
    let mut h = integrated_window(vec2(1440.0, 900.0));
    let p = band(&h);
    assert!(drag(&mut h, p).contains(&StartDrag), "a drag from the free band moves the window");

    let mut h = integrated_window(vec2(1440.0, 900.0));
    let p = band(&h);
    assert!(double_click(&mut h, p).contains(&Maximized(true)), "a double click on the free band maximizes");

    let mut h = integrated_window(vec2(1440.0, 900.0));
    let file = in_bar(&h, "File").center();
    assert!(!drag(&mut h, file).contains(&StartDrag), "a menu title pressed and dragged doesn't move the window");
}

#[test]
fn edges_resize_only_when_the_window_is_restored() {
    use egui::ViewportCommand::BeginResize;
    let mut h = integrated_window(vec2(1440.0, 900.0));
    let p = pos2(1438.0, 400.0);
    h.hover_at(p);
    h.step();
    press(&h, p, true);
    let mut commands = window_commands(&mut h, 1);
    h.hover_at(p + vec2(-20.0, 0.0));
    commands.extend(window_commands(&mut h, 2));
    assert!(commands.contains(&BeginResize(egui::ResizeDirection::East)), "{commands:?}");
    press(&h, p + vec2(-20.0, 0.0), false);
    h.run_steps(2);

    let mut h = integrated_window(vec2(1440.0, 900.0));
    set_maximized(&mut h, true);
    h.hover_at(p);
    h.step();
    press(&h, p, true);
    let mut commands = window_commands(&mut h, 1);
    h.hover_at(p + vec2(-20.0, 0.0));
    commands.extend(window_commands(&mut h, 2));
    assert!(!commands.iter().any(|c| matches!(c, BeginResize(_))), "{commands:?}");
}

#[test]
fn native_window_actions_are_unavailable_without_custom_chrome() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    assert!(!crate::menus::enabled(&app, "window.close"));
    assert!(app.run("window.close", json!({})).is_err());
    assert!(app.pending_window_commands.is_empty());
    app.custom_titlebar = true;
    assert!(app.run("window.resize", json!({"edge": "invalid"})).is_err());
    assert!(app.pending_window_commands.is_empty());
}

#[test]
fn caption_buttons_stay_put_while_a_narrow_app_bar_scrolls() {
    use egui::ViewportCommand::Close;
    let mut h = integrated_window(vec2(640.0, 560.0));
    let close = in_bar(&h, "Close");
    assert!(close.left() >= 0.0 && close.right() <= 640.0, "{close:?}");
    // The wheel over the bar moves what the bar can scroll, never the caption buttons.
    let p = pos2(200.0, title_bar(&h).center().y);
    h.hover_at(p);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -3000.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Unknown,
    });
    h.run_steps(10);
    assert_eq!(in_bar(&h, "Close"), close, "the caption buttons did not move");
    assert!(click_commands(&mut h, close.center()).contains(&Close));
}

#[test]
fn the_window_drags_from_the_title_bar_at_the_minimum_width() {
    use egui::ViewportCommand::StartDrag;
    // At 900 px the menus and tools fill the bar's row; the bar's top edge, over its controls, still moves the window,
    // and the free band is not drawn over the caption buttons.
    let mut h = integrated_window(vec2(900.0, 560.0));
    let bar = title_bar(&h);
    let close = in_bar(&h, "Close");
    assert!(bar.max.x >= close.right() - 0.5, "{bar:?} {close:?}");
    let p = pos2(450.0, bar.min.y + 1.0);
    assert!(drag(&mut h, p).contains(&StartDrag), "a drag from the bar's top edge at {p:?}");
    assert!(!drag(&mut h, close.center()).contains(&StartDrag), "a drag from the Close button moves nothing");
}

#[test]
fn caption_buttons_fit_the_minimum_window_width() {
    let mut h = integrated_window(vec2(900.0, 560.0));
    for label in ["Minimize", "Maximize", "Close"] {
        let rect = in_bar(&h, label);
        assert!(rect.left() >= 0.0 && rect.right() <= 900.0, "{label}: {rect:?}");
        assert!(!click_commands(&mut h, rect.center()).is_empty(), "{label} remains clickable");
    }
}

fn painted_textures_in<S>(h: &egui_kittest::Harness<'static, S>, clip: egui::Rect) -> Vec<egui::Rect> {
    fn collect(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, clip, out)),
            egui::Shape::PaintChunk(chunk) => chunk.iter().for_each(|s| collect(&s.shape, clip, out)),
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                let bounds = mesh.calc_bounds();
                if clip.contains(bounds.center()) {
                    out.push(bounds);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in &h.output().shapes {
        collect(&clipped.shape, clip, &mut out);
    }
    out
}

#[test]
fn app_bar_shows_the_app_icon_before_home_without_adding_an_image_node() {
    let (_, lights) = inset();
    for (name, frame, min_left) in
        [("integrated", integrated(), None), ("inset", Frame::Inset(lights), Some(lights.leading)), ("native", Frame::Native, None)]
    {
        let mut h = framed_window(app(), frame, vec2(1400.0, 900.0));
        let bar = title_bar(&h);
        let home = in_bar(&h, "Home");
        let textures = painted_textures_in(&h, bar);
        let icon = textures
            .iter()
            .copied()
            .find(|r| r.width() > 0.0 && r.right() <= home.left())
            .unwrap_or_else(|| panic!("{name}: no textured app icon left of Home {home:?} in {bar:?} (textures: {textures:?})"));
        assert!((icon.width() - icon.height()).abs() <= 0.5, "{name}: app icon {icon:?} is not square");
        assert!(bar.contains_rect(icon), "{name}: app icon {icon:?} extends outside {bar:?}");
        assert!((icon.center().y - bar.center().y).abs() <= 1.0, "{name}: app icon {icon:?} is not vertically centred in {bar:?}");
        if let Some(leading) = min_left {
            assert!(icon.min.x >= bar.min.x + leading - 0.5, "{name}: app icon {icon:?} overlaps traffic lights ({leading}) in {bar:?}");
        }
        assert!(
            h.query_all_by(|n| n.role() == egui::accesskit::Role::Image).all(|n| !bar.contains(n.rect().center())),
            "{name}: decorative app icon must not add an Image node in the title bar"
        );
        click_in(&mut h, home.center());
        assert_eq!(h.state().app.ui.status, "Home", "{name}: Home stays clickable after the app icon");
    }
}

#[test]
fn app_bar_icon_decodes_distinct_rounded_tiles_for_stable_and_nightly() {
    let stable = super::app_bar::app_icon_image(crate::channel::Channel::Stable);
    let nightly = super::app_bar::app_icon_image(crate::channel::Channel::NightlyV1);
    for (name, img) in [("stable", &stable), ("nightly", &nightly)] {
        let [w, h] = img.size;
        assert!(w > 1 && w == h, "{name}: unexpected icon dimensions {:?}", img.size);
        assert_eq!(img.pixels[0].a(), 0, "{name}: rounded corner must remain transparent");
        assert_eq!(img.pixels[(h / 2) * w + w / 2].a(), 255, "{name}: centre pixel must be opaque");
    }
    let stable_edge = stable.pixels[2 * stable.size[0] + stable.size[0] / 2];
    let nightly_edge = nightly.pixels[2 * nightly.size[0] + nightly.size[0] / 2];
    assert_eq!(stable_edge.a(), 255);
    assert_eq!(nightly_edge.a(), 255);
    assert_ne!(stable_edge, nightly_edge, "stable and nightly tiles must keep distinct background fields");
}

#[test]
fn parent_resize_properties_keep_size_and_inline_parent_margins() {
    parent_resize_panel(true);
}

#[test]
fn parent_resize_control_changes_the_parent_not_document_page_zero() {
    parent_resize_panel(false);
}

fn parent_resize_panel(properties: bool) {
    {
        let mut app = app();
        app.run("file.new", serde_json::json!({"width": 400, "height": 600, "pages": 3, "facingPages": true})).unwrap();
        app.run("layout.parents.new", serde_json::json!({"prefix": "B"})).unwrap();
        app.run("layout.pages.applyParent", serde_json::json!({"pages": [0], "parent": "A"})).unwrap();
        if properties {
            app.run("layout.marginsAndColumns", json!({"parent": 1, "pages": [0], "margins": 24})).unwrap();
            app.run(
                "layout.marginsAndColumns",
                json!({"parent": 1, "pages": [1], "margins": {"top": 36, "bottom": 48, "inside": 60, "outside": 72}}),
            )
            .unwrap();
            app.run("layout.pages.applyParent", json!({"pages": [0, 1, 2], "parent": "B"})).unwrap();
            app.run("layout.marginsAndColumns", json!({"pages": [0], "margins": 90})).unwrap();
        }
        app.run("layout.parents.edit", serde_json::json!({"on": true, "parent": "A"})).unwrap();
        app.session.set_tool("page");
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0)));
        *app.view_mut().unwrap() = crate::View { zoom: 1.0, origin: designcraft_geom::Point::new(-600.0, 0.0), fitted: true, rotation: 0 };
        let before = app.session.doc().unwrap().doc.clone();
        let mut h = test_window::builder().with_size(vec2(1600.0, 900.0)).build_ui_state(
            move |ui, app: &mut DesignApp| {
                let id = egui::Id::unique("parent_resize_fonts");
                if ui.data(|d| d.get_temp::<bool>(id)).is_none() {
                    crate::theme::install_fonts(ui.ctx(), "");
                    ui.data_mut(|d| d.insert_temp(id, true));
                    return;
                }
                if properties {
                    panels::properties::show(app, ui);
                } else {
                    super::control_bar::control_page(app, ui);
                }
            },
            app,
        );
        h.run_steps(3);
        edit_parent_resize_field(&mut h, "33p4", "500 pt");
        let d = &h.state().session.doc().unwrap().doc;
        assert_eq!(d.parents[0].pages[0].width, 500.0, "the parent page in view must change");
        assert_eq!(d.spreads, before.spreads);
        assert_eq!(d.parents[1], before.parents[1]);
        let b = before.parents[1].id.0;
        h.state_mut().run("layout.selectParentPage", json!({"parent": b, "page": 1})).unwrap();
        h.run_steps(3);
        assert_eq!(crate::canvas::current_parent_page(h.state()), Some((1, 1)));
        if properties {
            h.state_mut().session.set_tool("selection");
        }
        h.run_steps(3);
        edit_parent_resize_field(&mut h, "50p0", "700 pt");
        edit_parent_resize_field(&mut h, "33p4", "560 pt");
        let d = &h.state().session.doc().unwrap().doc;
        assert_eq!((d.parents[1].pages[1].width, d.parents[1].pages[1].height), (560.0, 700.0));
        assert_eq!(d.parents[1].pages[0].width, 400.0);
        assert_eq!(d.parents[0].pages[0].width, 500.0);
        assert_eq!(d.spreads, before.spreads);
        let parents = d.parents.clone();
        if properties {
            let saved = d.clone();
            check_parent_margin_edits(&mut h);
            h.get_by_label("Back").click();
            h.run_steps(3);
            assert!(!h.state().session.doc().unwrap().editing_parents, "Back returns to document properties");
            assert_eq!(h.state().session.tool_id(), "selection");
            assert!(h.query_by_label("Back").is_none(), "the next frame must leave the page properties screen");
            assert!(std::sync::Arc::ptr_eq(&saved, &h.state().session.doc().unwrap().doc));
        }
        h.state_mut().run("layout.parents.edit", json!({"on": false})).unwrap();
        h.state_mut().session.set_tool("page");
        h.state_mut().run("layout.selectPage", json!({"page": 1})).unwrap();
        h.run_steps(3);
        edit_parent_resize_field(&mut h, "33p4", "530 pt");
        let d = &h.state().session.doc().unwrap().doc;
        assert_eq!(d.spreads[0].pages[0].width, 530.0);
        assert_eq!(d.parents, parents);
        if properties {
            let saved = d.clone();
            h.get_by_label("Back").click();
            h.run_steps(3);
            assert_eq!(h.state().session.tool_id(), "selection");
            assert!(h.query_by_label("Back").is_none());
            assert_eq!(h.state().session.doc().unwrap().selection.page, None);
            assert!(std::sync::Arc::ptr_eq(&saved, &h.state().session.doc().unwrap().doc));
        }
    }
}

fn check_parent_margin_edits(h: &mut egui_kittest::Harness<'_, DesignApp>) {
    let saved = h.state().session.doc().unwrap().doc.clone();
    assert_eq!(h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Top").value().as_deref(), Some("3p0"));
    edit_parent_resize_field(h, "3p0", "72 pt");
    let edited = &h.state().session.doc().unwrap().doc;
    assert_eq!(edited.parents[1].pages[1].margins, designcraft_doc::Margins::uniform(72.0));
    assert_eq!(edited.parents[1].pages[0], saved.parents[1].pages[0]);
    assert_eq!(edited.parents[0], saved.parents[0]);
    assert_eq!(edited.page(0), saved.page(0), "local document margins stay unchanged");
    assert_eq!(edited.page(1), saved.page(1), "the other parent page's inheritor stays unchanged");
    assert_eq!(edited.page(2).unwrap().margins, designcraft_doc::Margins::uniform(72.0));
    assert_eq!(edited.settings, saved.settings);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.doc().unwrap().doc, saved);
    h.get_by_label("Make all settings the same").click();
    h.run_steps(3);
    edit_parent_resize_field(h, "3p0", "84 pt");
    let edited = &h.state().session.doc().unwrap().doc;
    let margins = designcraft_doc::Margins { top: 84.0, bottom: 48.0, inside: 60.0, outside: 72.0 };
    assert_eq!(edited.parents[1].pages[1].margins, margins);
    assert_eq!(edited.parents[1].pages[0], saved.parents[1].pages[0]);
    assert_eq!(edited.parents[0], saved.parents[0]);
    assert_eq!(edited.page(0), saved.page(0));
    assert_eq!(edited.page(1), saved.page(1));
    assert_eq!(edited.page(2).unwrap().margins, margins);
    assert_eq!(edited.settings, saved.settings);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.doc().unwrap().doc, saved);
}

fn edit_parent_resize_field(h: &mut egui_kittest::Harness<'_, DesignApp>, value: &str, input: &str) {
    h.query_all_by(|n| n.role() == egui::accesskit::Role::TextInput && n.value().as_deref() == Some(value)).next().expect("page size field").click();
    h.run_steps(2);
    h.event(egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND });
    h.event(egui::Event::Text(input.into()));
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

/// Home with a document open shows the start screen over it until another document is opened or a tab is picked (#4415).
#[test]
fn home_shows_the_start_screen_over_an_open_document() {
    fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
            egui::Shape::PaintChunk(chunk) => chunk.iter().for_each(|s| texts(&s.shape, out)),
            egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
            _ => {}
        }
    }
    let welcome = |h: &egui_kittest::Harness<'static, Framed>| {
        let mut out = Vec::new();
        h.output().shapes.iter().for_each(|clipped| texts(&clipped.shape, &mut out));
        out.iter().any(|t| t == "Welcome to DesignCraft")
    };
    // `framed_window` opens a document.
    let mut h = framed_window(app(), Frame::Native, vec2(1400.0, 900.0));
    assert!(!welcome(&h), "an open document shows its canvas");
    let home = in_bar(&h, "Home");
    click_in(&mut h, home.center());
    assert!(welcome(&h), "Home shows the start screen with a document open");
    h.state_mut().app.run("file.new", json!({})).unwrap();
    h.run_steps(2);
    assert!(!welcome(&h), "a newly opened document leaves Home");
}

/// The in-window menu bar doubles "&" for the framework, so a name keeps its ampersand.
#[test]
fn the_in_window_menu_bar_keeps_ampersands_in_names() {
    let mut app = app();
    app.run("file.new", serde_json::json!({})).unwrap();
    let mut h = test_window::open(app, vec2(1600.0, 2000.0));
    let bar = test_window::panel_rect(&h, "app_bar");
    let title = h.query_all_by_label("Type").map(|n| n.rect()).find(|r| bar.contains(r.center())).expect("the Type menu title").center();
    click_in(&mut h, title);
    h.run_steps(3);
    for name in ["Hyperlinks & Cross-References", "Bulleted & Numbered Lists"] {
        assert!(h.query_all_by_label(name).next().is_some(), "{name}");
    }
}
