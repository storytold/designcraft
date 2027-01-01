use super::{
    Action, Axis, CANVAS, Column, DesignApp, DockEdge, Layout, Node, PanelState, Placed, SplitSize, apply, cancel_gesture, close_visible,
    default_layout, dock_columns, icon_column, in_iconic_column, json, layout_of, modal_open, open_window_drops, set_iconic, showing, tab_group,
    valid, window_groups,
};
use craft_behavior::dock::StackEntry;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_kittest::{Harness, kittest::NodeT as _, kittest::Queryable};

/// The default window with a rail of several groups beside the Properties column, as these tests' docking needs;
/// Essentials has no rail (`essentials`).
fn app() -> DesignApp {
    let mut app = essentials();
    let rail: &[&[&str]] = &[&["swatches"], &["stroke", "color"], &["characterStyles", "paragraphStyles"], &["history"]];
    app.ui.rail = Some(rail.iter().map(|g| g.iter().map(ToString::to_string).collect()).collect());
    app
}

/// The default window: Essentials.
fn essentials() -> DesignApp {
    DesignApp::new(designcraft_engine::Session::new(), Default::default())
}

#[test]
fn restore_checks_saved_panel_identities() {
    let panel = "properties".to_string();
    let registered = default_layout(&Default::default()).location(&panel).unwrap();
    let known = |location| super::known(&Action::restore(panel.clone(), location));
    assert!(known(registered.clone()));

    let mut bad = registered.clone();
    bad.anchor = Some("not-a-panel".into());
    assert!(!known(bad));

    let mut bad = registered.clone();
    bad.sibling = vec!["not-a-panel".into()];
    assert!(!known(bad));

    let mut bad = registered;
    bad.closed_with = vec!["not-a-panel".into()];
    assert!(!known(bad));
}

// The framework's dock has no hit ids: a person finds each control by what the AccessKit tree calls it, and so do
// these helpers. A panel's tab is a `Tab` named for the panel, a dock icon a `Button` named for the panel, a group's
// drag band a `Button` named "Move tab group" level with the group's tabs, a floating window's title row a `Heading`
// right above its tab strip, and a divider a `Splitter` named "Resize panels".

/// The rect of the first node of `role` named `name`.
fn find<S>(h: &Harness<'static, S>, role: Role, name: &str) -> Option<Rect> {
    h.query_all_by_role_and_label(role, name).next().map(|node| node.rect())
}

/// Whether a node named `name`, of any role (a menu row, say), is shown: kittest's queries also return hidden nodes,
/// and a closing menu keeps its rows in the tree under a hidden root while it fades, so a row counts only when neither
/// it nor any node above it is hidden.
fn shown<S>(h: &Harness<'static, S>, name: &str) -> bool {
    h.query_all_by_label(name).any(|node| {
        let mut at = Some(node);
        while let Some(node) = at {
            if node.accesskit_node().is_hidden() {
                return false;
            }
            at = node.parent();
        }
        true
    })
}

/// The tab named `name`.
fn tab_named<S>(h: &Harness<'static, S>, name: &str) -> Rect {
    find(h, Role::Tab, name).unwrap_or_else(|| panic!("no {name} tab"))
}

/// The tab of dock panel `panel`, named in the interface language of the app.
fn tab_rect(h: &Harness<'static, DesignApp>, panel: &str) -> Rect {
    let language = h.state().ui.language.clone();
    tab_named(h, crate::i18n::tr(&language, crate::dock::panel_label(panel)))
}

/// The icon of dock panel `panel` in an iconic column.
fn icon_rect(h: &Harness<'static, DesignApp>, panel: &str) -> Rect {
    let language = h.state().ui.language.clone();
    let name = crate::i18n::tr(&language, crate::dock::panel_label(panel));
    find(h, Role::Button, name).unwrap_or_else(|| panic!("no {name} icon"))
}

/// The drag band of the group whose tab strip holds the tab of `panel`: the "Move tab group" button level with the tab.
fn bar_rect(h: &Harness<'static, DesignApp>, panel: &str) -> Rect {
    let tab = tab_rect(h, panel);
    let mut bars = h.query_all_by(|node| node.role() == Role::Button && node.label().is_some_and(|name| name.starts_with("Move tab group")));
    bars.find_map(|bar| Some(bar.rect()).filter(|rect| rect.y_range().contains(tab.center().y)))
        .unwrap_or_else(|| panic!("no drag band by the {panel} tab"))
}

/// The title row of the floating window that holds the tab `tab`: the heading that ends right above it.
fn title_rect<S>(h: &Harness<'static, S>, tab: Rect) -> Rect {
    let rows = h.query_all_by_role(Role::Heading).map(|node| node.rect());
    let above = rows.filter(|row| row.x_range().contains(tab.center().x) && row.bottom() <= tab.top() + 2.0);
    above.max_by(|a, b| a.bottom().total_cmp(&b.bottom())).unwrap_or_else(|| panic!("no title row above {tab:?}"))
}

/// A point on the title row clear of the double arrow and the close button at its end.
fn on_title(row: Rect) -> Pos2 {
    pos2(row.left() + 40.0, row.center().y)
}

/// Whether the framework's drag session carries the tab of `panel`.
fn dragging_tab(ctx: &egui::Context, panel: &str) -> bool {
    craft_ui::runtime::drag::active::<craft_ui::docking::PanelDrag>(ctx).is_some_and(|drag| drag.panel == craft_ui::docking::PanelKey::of(panel))
}

#[test]
fn panel_commands_group_split_reorder_float_and_restore_without_duplicate_ownership() {
    let mut app = app();
    app.run("window.panel.move", json!({"panel":"swatches", "anchor":"layers", "zone":"top"})).unwrap();
    app.run("window.panel.move", json!({"panel":"properties", "anchor":"swatches", "before":"swatches"})).unwrap();
    let before_float = app.ui.docking.clone().unwrap();
    app.run("window.panel.float", json!({"panel":"properties", "x":50,"y":70,"width":330,"height":410})).unwrap();
    assert!(app.ui.docking.as_ref().unwrap().floating.iter().flat_map(window_groups).any(|g| g.panels == ["properties"]));
    app.run("window.panel.dock", json!({"panel":"properties"})).unwrap();
    assert_eq!(app.ui.docking.as_ref().unwrap(), &before_float);
    app.run("window.panel.close", json!({"panel":"properties"})).unwrap();
    assert!(!app.ui.docking.as_ref().unwrap().contains(&"properties".into()));
    app.run("window.panel.activate", json!({"panel":"properties"})).unwrap();
    assert_eq!(app.ui.docking.as_ref().unwrap(), &before_float);
    let layout = app.ui.docking.as_ref().unwrap();
    assert!(valid(layout));
    let unique: std::collections::HashSet<_> = layout.panels().into_iter().collect();
    assert_eq!(unique.len(), layout.panels().len());
    let saved = serde_json::to_value(&app.ui).unwrap();
    let restored: crate::UiState = serde_json::from_value(saved).unwrap();
    assert_eq!(restored.docking, app.ui.docking);
    assert_eq!(restored.docking_hidden, app.ui.docking_hidden);
}

#[test]
fn invalid_panel_requests_are_atomic_and_do_not_enter_a_custom_workspace() {
    let mut app = app();
    for (id, params) in [
        ("window.panel.move", json!({"panel":"layers","anchor":"unknown"})),
        ("window.panel.move", json!({"panel":"layers","anchor":"properties","before":"unknown"})),
        ("window.panel.move", json!({"panel":"layers","anchor":"properties","zone":42})),
        ("window.panel.float", json!({"panel":"layers","width":-10})),
        ("window.panel.float", json!({"panel":"unknown"})),
        ("window.panel.float", json!({"panel":"layers","x":"invalid"})),
    ] {
        let old = app.ui.docking.clone();
        let hidden = app.ui.docking_hidden.clone();
        assert!(app.run(id, params).is_err(), "{id}");
        assert_eq!(app.ui.docking, old);
        assert_eq!(app.ui.docking_hidden, hidden);
    }
}

fn harness(app: DesignApp, size: egui::Vec2) -> Harness<'static, DesignApp> {
    let mut ready = false;
    let mut harness = crate::test_window::builder().with_size(size).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut DesignApp| {
            if !ready {
                crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                crate::theme::apply(ui.ctx(), &crate::theme::Tokens::for_brightness(crate::theme::Brightness::MediumDark));
                ready = true;
                return;
            }
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| crate::panel_docking::show(app, ui));
        },
        app,
    );
    // The framework's dock settles over a few more passes than egui's did: its tabs and menus are in the tree after them.
    harness.run_steps(6);
    harness
}

fn drag(h: &mut Harness<'static, DesignApp>, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=8 {
        h.event(Event::PointerMoved(from + (to - from) * (step as f32 / 8.0)));
        h.run_steps(1);
    }
    h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

#[test]
fn ordinary_panel_tab_drag_enters_shared_docking_and_can_redock_into_another_tab_group() {
    let mut h = harness(app(), vec2(1280.0, 800.0));
    let source = tab_rect(&h, "layers").center();
    drag(&mut h, source, egui::pos2(160.0, 140.0));
    let layout = h.state().ui.docking.as_ref().expect("ordinary tab drag starts shared docking");
    assert!(layout.floating.iter().flat_map(window_groups).any(|g| g.panels.contains(&"layers".into())), "{layout:?}");
    let source = tab_rect(&h, "layers").center();
    let destination = tab_rect(&h, "properties").center();
    drag(&mut h, source, destination);
    let layout = h.state().ui.docking.as_ref().unwrap();
    assert!(!layout.floating.iter().flat_map(window_groups).any(|g| g.panels.contains(&"layers".into())));
    assert!(valid(layout));
    assert_eq!(h.state().ui.docking_focused.as_deref(), Some("layers"), "the user's drag keeps the focus on the panel it moved");
}

#[test]
fn saved_workspace_restores_the_custom_tree_and_hidden_panel_placement() {
    let mut app = app();

    app.run("window.panel.move", json!({"panel":"swatches","anchor":"layers","zone":"top"})).unwrap();
    app.run("window.panel.float", json!({"panel":"properties","x":50,"y":80})).unwrap();
    app.run("window.panel.close", json!({"panel":"swatches"})).unwrap();
    let layout = app.ui.docking.clone();
    let hidden = app.ui.docking_hidden.clone();
    app.run("window.newWorkspace", json!({"name":"Custom docking"})).unwrap();
    app.run("window.workspace", json!({"name":"Essentials"})).unwrap();
    assert_eq!(app.ui.docking, layout, "Essentials keeps the changes made in it");
    app.run("window.resetWorkspace", json!({})).unwrap();
    assert!(app.ui.docking.is_none());
    app.run("window.workspace", json!({"name":"Custom docking"})).unwrap();
    assert_eq!(app.ui.docking, layout);
    assert_eq!(app.ui.docking_hidden, hidden);
}

/// Explicit offscreen evidence; this creates no native windows.
#[test]
fn capture_custom_panel_docking_visual_fixtures() {
    let Some(directory) = std::env::var_os("CRAFT_UI_DOCKING_FIXTURES").map(std::path::PathBuf::from) else { return };
    std::fs::create_dir_all(&directory).unwrap();
    for theme in crate::theme::Brightness::ALL {
        for width in [800.0, 1280.0] {
            for scale in [1.0, 1.5, 2.0] {
                let mut app = app();
                app.run("file.new", json!({})).unwrap();
                app.run("frame.create", json!({"rect":[40,40,280,180],"content":"text","text":"Synthetic layout — مرحبا"})).unwrap();
                let language = if width == 800.0 && scale == 1.0 { "ar" } else { "en" };
                app.run("app.language", json!({"lang":if language == "en" { "" } else { language }})).unwrap();
                app.run("window.panel.move", json!({"panel":"swatches", "anchor":"layers", "zone":"top"})).unwrap();
                app.run("window.panel.float", json!({"panel":"properties","x":30,"y":90,"width":300,"height":440})).unwrap();
                let mut ready = false;
                let mut harness = crate::test_window::builder().with_size(vec2(width, 800.0)).with_pixels_per_point(scale).wgpu().build_ui_state(
                    move |ui, app: &mut DesignApp| {
                        if !ready {
                            crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                            crate::theme::apply(ui.ctx(), &crate::theme::Tokens::for_brightness(theme));
                            ready = true;
                            return;
                        }
                        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| crate::panel_docking::show(app, ui));
                    },
                    app,
                );
                harness.input_mut().max_texture_side = Some(8192);
                harness.run_steps(5);
                assert!(valid(harness.state().ui.docking.as_ref().unwrap()));
                harness
                    .render()
                    .unwrap()
                    .save(directory.join(format!("designcraft-shared-docking-{}-{language}-{width}-{scale}x.png", theme.id())))
                    .unwrap();
                if language == "ar" {
                    let at = tab_rect(&harness, "swatches").center();
                    harness.input_mut().events.extend([
                        Event::PointerMoved(at),
                        Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE },
                    ]);
                    harness.run_steps(1);
                    harness.input_mut().events.push(Event::PointerButton {
                        pos: at,
                        button: PointerButton::Secondary,
                        pressed: false,
                        modifiers: Modifiers::NONE,
                    });
                    harness.run_steps(2);
                    // The group's menu is the framework's (a craft overlay, not an egui popup): it is open when its rows are in
                    // the tree. They are the framework's rows now: Float, Move Panel To and Close, for the old Float Panel,
                    // Group with and Close Panel.
                    for action in ["Float", "Move Panel To", "Close"] {
                        assert!(harness.query_all_by_label(crate::i18n::tr("ar", action)).count() >= 1, "the menu lists {action}");
                    }
                    harness.render().unwrap().save(directory.join(format!("designcraft-dock-context-{}-ar.png", theme.id()))).unwrap();
                }
            }
        }
    }
}

#[test]
fn escape_cancels_a_tab_drag_without_customizing_the_workspace() {
    let mut h = harness(app(), vec2(1280.0, 800.0));
    let source = tab_rect(&h, "layers").center();
    h.event(Event::PointerMoved(source));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    // The framework's tab selects its panel on the press (the legacy tab did on the click): that press may bring
    // Layers to the front of its group, and nothing else. What the drag and Escape do is measured from there.
    let mut selected = layout_of(h.state());
    apply(&mut selected, Action::activate("layers".to_string())).unwrap();
    let pressed = h.state().ui.docking.clone();
    assert!(pressed.is_none() || pressed.as_ref() == Some(&selected), "the press only selects the tab: {pressed:?}");
    h.event(Event::PointerMoved(source - vec2(90.0, 0.0)));
    h.run_steps(2);
    h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
    assert_eq!(h.state().ui.docking, pressed, "Escape ends the drag without a drop");
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(h.state().ui.docking, pressed, "the release after Escape drops nothing");
}

#[test]
fn serialized_layout_actions_cover_geometry_reorder_accordion_and_atomic_rejection() {
    let mut app = app();
    app.run("window.panel.move", json!({"panel":"swatches","anchor":"layers","zone":"top"})).unwrap();
    app.run("window.panel.layout", json!({"action":{"ResizeSplit":{"path":[],"size":{"Ratio":0.35}}}})).unwrap();
    assert!(matches!(app.ui.docking.as_ref().unwrap().root, Some(Node::Split { size: SplitSize::Ratio(value), .. }) if (value - 0.35).abs() < 0.001));
    app.run("window.panel.float", json!({"panel":"properties"})).unwrap();
    app.run("window.panel.layout", json!({"action":{"MoveFloating":{"panel":"properties","rect":[44,66,360,450]}}})).unwrap();
    // Rects are egui rects now, saved as [x, y, w, h].
    assert_eq!(
        app.ui.docking.as_ref().unwrap().floating.iter().find(|window| window.panels().any(|p| p == "properties")).unwrap().rect,
        Rect::from_min_size(pos2(44.0, 66.0), vec2(360.0, 450.0))
    );
    app.run("window.panel.layout", json!({"action":{"Move":{"panel":"properties","anchor":"swatches","placement":{"Tab":{"before":"swatches"}}}}}))
        .unwrap();
    assert_eq!(group_members_for_test(app.ui.docking.as_ref().unwrap(), "swatches"), ["properties", "swatches"]);
    let before = app.ui.docking.clone();
    let hidden = app.ui.docking_hidden.clone();
    for action in [
        json!({"MoveFloating":{"panel":"properties","rect":[0,0,-5,30]}}),
        json!({"ResizeSplit":{"path":[true,true,true],"size":{"Ratio":0.2}}}),
        json!({"Open":{"panel":"unknown","anchor":null}}),
        json!({"Move":{"panel":"properties","anchor":"swatches","placement":{"Tab":{"before":"unknown"}}}}),
    ] {
        assert!(app.run("window.panel.layout", json!({"action":action})).is_err());
        assert_eq!(app.ui.docking, before);
        assert_eq!(app.ui.docking_hidden, hidden);
    }
    let mut section = StackEntry::new("layers".to_string());
    section.height = Some(100.0);
    let stack = Node::stack(vec![section]);
    app.ui.docking = Some(Layout::new(Some(Node::split(Axis::X, SplitSize::Ratio(0.7), Node::tabs(vec![CANVAS.into()], 0), stack)), Vec::new()));
    app.run("window.panel.layout", json!({"action":{"SetStackOpen":{"panel":"layers","open":false}}})).unwrap();
    app.run("window.panel.layout", json!({"action":{"ResizeStack":{"panel":"layers","height":150}}})).unwrap();
    let Some(Node::Split { second, .. }) = &app.ui.docking.as_ref().unwrap().root else { panic!("expected split") };
    let Node::Stack { entries, .. } = &**second else { panic!("expected stack") };
    assert!(!entries[0].open);
    assert_eq!(entries[0].height, Some(150.0));
}

/// Dragging a flyout's side or top edge sends its new width and top; both are kept for a
/// registered panel and refused for an unknown one.
#[test]
fn flyout_width_and_top_actions_are_kept_for_registered_panels() {
    let mut app = app();
    assert!(in_iconic_column(&layout_of(&app), "stroke"));
    app.run("window.panel.layout", json!({"action":{"ResizeFlyoutWidth":{"panel":"stroke","width":320}}})).unwrap();
    app.run("window.panel.layout", json!({"action":{"MoveFlyoutTop":{"panel":"stroke","offset":-40}}})).unwrap();
    let layout = layout_of(&app);
    let group = dock_columns(&layout).into_iter().flat_map(|c| &c.groups).find(|g| g.panels.iter().any(|p| p == "stroke")).unwrap();
    assert_eq!(group.flyout_width, Some(320.0));
    assert_eq!(group.flyout_offset, Some(-40.0));
    let before = app.ui.docking.clone();
    for action in [json!({"ResizeFlyoutWidth":{"panel":"unknown","width":320}}), json!({"MoveFlyoutTop":{"panel":"unknown","offset":-40}})] {
        assert!(app.run("window.panel.layout", json!({"action":action})).is_err());
        assert_eq!(app.ui.docking, before);
    }
}

/// A group of an iconic column that floats as a whole and docks back keeps its flyout's width
/// and top.
#[test]
fn a_group_docked_back_keeps_its_flyout_width_and_top() {
    let mut app = app();
    let layout = layout_of(&app);
    let members = dock_columns(&layout)
        .into_iter()
        .filter(|c| c.iconic)
        .flat_map(|c| &c.groups)
        .find(|g| g.panels.len() > 1)
        .expect("an iconic column with a group of several panels")
        .panels
        .clone();
    let panel = members[0].clone();
    app.run("window.panel.layout", json!({"action":{"ResizeFlyoutWidth":{"panel":panel,"width":320}}})).unwrap();
    app.run("window.panel.layout", json!({"action":{"MoveFlyoutTop":{"panel":panel,"offset":-40}}})).unwrap();
    app.run("window.panel.float", json!({"panel": panel, "group": true, "x": 80, "y": 80, "width": 300, "height": 400})).unwrap();
    assert_eq!(app.ui.docking.as_ref().unwrap().floating.len(), 1);
    app.run("window.panel.dock", json!({"panel": panel})).unwrap();
    let layout = layout_of(&app);
    assert!(layout.floating.is_empty());
    let group = dock_columns(&layout).into_iter().flat_map(|c| &c.groups).find(|g| g.panels.contains(&panel)).unwrap();
    assert_eq!(group.panels, members);
    assert_eq!(group.flyout_width, Some(320.0));
    assert_eq!(group.flyout_offset, Some(-40.0));
}

fn group_members_for_test(layout: &Layout<String>, panel: &str) -> Vec<String> {
    tab_group(layout, panel)
}

#[test]
fn populated_canvas_keeps_a_real_stroke_edit_after_floating_and_redocking() {
    let mut app = app();
    app.run("file.new", json!({"width":480,"height":360})).unwrap();
    let id = app.run("frame.create", json!({"rect":[80,70,330,230],"content":"none"})).unwrap()["id"].as_u64().unwrap();
    app.run("object.fill", json!({"swatch":"C=100 M=0 Y=0 K=0"})).unwrap();
    app.run("object.stroke", json!({"weight":8})).unwrap();
    app.run("window.panel.float", json!({"panel":"stroke","x":40,"y":140,"width":310,"height":490})).unwrap();
    let directory = std::env::var_os("CRAFT_UI_DOCKING_FIXTURES").map(std::path::PathBuf::from);
    let builder = crate::test_window::builder().with_size(vec2(1280.0, 800.0));
    let builder = if directory.is_some() { builder.wgpu() } else { builder };
    let mut h = builder.build_ui_state(
        |ui, app: &mut DesignApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.input_mut().max_texture_side = Some(8192);
    h.run_steps(5);
    let at = h.get_by_label("Bevel").rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
    assert_eq!(h.state().session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().stroke.join, designcraft_doc::Join::Bevel);
    if let Some(directory) = &directory {
        std::fs::create_dir_all(directory).unwrap();
        h.render().unwrap().save(directory.join("designcraft-populated-stroke-floating.png")).unwrap();
    }
    let from = tab_rect(&h, "stroke").center();
    let to = tab_rect(&h, "properties").center();
    drag(&mut h, from, to);
    assert!(h.state().ui.docking.as_ref().unwrap().floating.is_empty());
    assert_eq!(h.state().session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().stroke.join, designcraft_doc::Join::Bevel);
    if let Some(directory) = &directory {
        h.render().unwrap().save(directory.join("designcraft-populated-stroke-redocked.png")).unwrap();
    }
}

#[test]
fn properties_stroke_link_opens_the_stroke_panel_in_a_custom_workspace() {
    let mut app = app();
    app.run("file.new", json!({"width":480,"height":360})).unwrap();
    app.run("frame.create", json!({"rect":[80,70,330,230],"content":"none"})).unwrap();
    app.run("window.panel.float", json!({"panel":"layers"})).unwrap();
    // Floating Layers leaves Pages the active tab beside Properties.
    app.run("window.panel", json!({"panel":"properties"})).unwrap();
    assert!(in_iconic_column(app.ui.docking.as_ref().unwrap(), "stroke"));
    let mut h = crate::test_window::builder().with_size(vec2(1280.0, 800.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    let at = h.get_by_role_and_label(egui::accesskit::Role::Link, "Stroke").rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
    // Stroke stays in the iconic column and opens as its flyout.
    assert!(in_iconic_column(h.state().ui.docking.as_ref().unwrap(), "stroke"));
    assert_eq!(h.state().ui.docking_flyout.as_deref(), Some("stroke"));
    assert!(showing(h.state(), "stroke"));
    assert_eq!(h.state().ui.docking_opened.as_deref(), Some("stroke"));
}

#[test]
fn changing_workspace_during_a_drag_cancels_the_stale_gesture() {
    let mut app = app();
    app.run("window.panel.move", json!({"panel":"swatches","anchor":"layers","zone":"top"})).unwrap();
    let destination = app.ui.docking.clone();
    app.run("window.newWorkspace", json!({"name":"Destination"})).unwrap();
    app.run("window.workspace", json!({"name":"Essentials"})).unwrap();
    let mut h = harness(app, vec2(1280.0, 800.0));
    let source = tab_rect(&h, "layers").center();
    h.event(Event::PointerMoved(source));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerMoved(source - vec2(90.0, 0.0)));
    h.run_steps(2);
    assert!(dragging_tab(&h.ctx, "layers"), "the Layers drag is under way before the switch");
    h.state_mut().run("window.workspace", json!({"name":"Destination"})).unwrap();
    h.run_steps(1);
    // The switch itself ends the drag: Escape is not sent, so nothing else can.
    assert!(!dragging_tab(&h.ctx, "layers"), "the switch ends the drag it replaced");
    // The release lands where a surviving drag would float Layers: the canvas takes no drop of its own, so the dock
    // floats a tab released there. Without the drag there is nothing to float, and the destination stays as saved.
    let canvas = egui::pos2(160.0, 140.0);
    h.event(Event::PointerMoved(canvas));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: canvas, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(h.state().ui.docking, destination, "the release drops nothing in the workspace that replaced the drag's");
}

#[test]
fn first_customization_keeps_the_panel_the_workspace_opened() {
    let mut app = app();
    app.ui.open_panel = Some("paragraphStyles".into());
    app.ui.dock_expanded = false;
    app.run("window.panel.float", json!({"panel":"layers"})).unwrap();
    let layout = app.ui.docking.as_ref().unwrap();
    assert!(layout.contains(&"paragraphStyles".into()));
    assert!(valid(layout));
    assert_eq!(layout.panels().iter().filter(|p| p.as_str() == "paragraphStyles").count(), 1);
}

#[test]
fn hiding_before_first_destination_frame_does_not_restore_an_old_drag_snapshot() {
    let mut app = app();
    app.run("window.panel.move", json!({"panel":"swatches","anchor":"layers","zone":"top"})).unwrap();
    app.run("window.newWorkspace", json!({"name":"Destination"})).unwrap();
    app.run("window.workspace", json!({"name":"Essentials"})).unwrap();
    let mut h = harness(app, vec2(1280.0, 800.0));
    let source = tab_rect(&h, "layers").center();
    h.event(Event::PointerMoved(source));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerMoved(source - vec2(90.0, 0.0)));
    h.run_steps(2);
    h.state_mut().run("window.workspace", json!({"name":"Destination"})).unwrap();
    let destination = h.state().ui.docking.clone();
    let open_panel = h.state().ui.open_panel.clone();
    let floating = h.state().ui.floating.clone();
    // The app calls this before dock rendering when panels are hidden or Presentation starts.
    let ctx = h.ctx.clone();
    cancel_gesture(&ctx);
    assert_eq!(h.state().ui.docking, destination);
    assert_eq!(h.state().ui.open_panel, open_panel);
    assert_eq!(h.state().ui.floating, floating);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(h.state().ui.docking, destination);
}

#[test]
fn table_and_control_visibility_work_after_customization_without_document_edits() {
    let mut app = app();
    app.run("file.new", json!({})).unwrap();
    let doc = serde_json::to_value(&app.session.active().unwrap().doc).unwrap();
    let undo = app.session.active().unwrap().history.undo.len();
    app.run("window.panel.float", json!({"panel":"layers"})).unwrap();
    app.run("app.tablePanel", json!({})).unwrap();
    assert!(showing(&app, "table"));
    // The Table flyout closes; Table stays in its icon group.
    app.run("app.tablePanel", json!({})).unwrap();
    assert!(!showing(&app, "table"));
    assert!(in_iconic_column(app.ui.docking.as_ref().unwrap(), "table"));
    app.run("app.tablePanel", json!({})).unwrap();
    assert!(showing(&app, "table"));
    let ctx = egui::Context::default();
    let (req, _) = crate::control::ControlRequest::new("ui.set", json!({"closePanel":true,"dockExpanded":false}));
    let crate::control::Outcome::Done(result) = crate::control::handle(&mut app, &ctx, &req) else { panic!("expected synchronous control result") };
    assert_eq!(result["ok"], true);
    assert!(!app.ui.dock_expanded);
    assert!(!app.ui.docking.as_ref().unwrap().contains(&"table".into()));
    app.run("window.panel", json!({"panel":"properties"})).unwrap();
    assert_eq!(app.ui.docking_flyout.as_deref(), Some("properties"), "it opens as a flyout from the collapsed dock");
    assert_eq!(app.ui.docking_raise.as_deref(), Some("properties"));
    set_iconic(&mut app, false).unwrap();
    assert_eq!(app.ui.docking_flyout, None, "expanding the column closes its flyout");
    assert_eq!(serde_json::to_value(&app.session.active().unwrap().doc).unwrap(), doc);
    assert_eq!(app.session.active().unwrap().history.undo.len(), undo);
}

#[test]
fn floating_activation_queues_one_transient_raise_and_workspace_switch_clears_it() {
    let mut app = app();
    app.run("window.panel.float", json!({"panel":"layers"})).unwrap();
    app.run("window.panel.activate", json!({"panel":"layers"})).unwrap();
    assert_eq!(app.ui.docking_raise.as_deref(), Some("layers"));
    assert!(serde_json::to_value(&app.ui).unwrap().get("docking_raise").is_none());
    app.run("window.workspace", json!({"name":"Typography"})).unwrap();
    assert!(app.ui.docking_raise.is_none());
}

#[test]
fn shaped_panel_label_keeps_the_logical_accessibility_text() {
    let ctx = egui::Context::default();
    let logical = "خصائص Pages";
    crate::theme::install_fonts(&ctx, "ar");
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let galley = crate::rtl::plain(ui.ctx(), logical, egui::FontId::proportional(12.0), egui::Color32::WHITE);
        assert_eq!(galley.job.text, logical);
    });
    output.textures_delta.clear();
}

#[test]
fn modal_overlay_blocks_a_real_tab_drag_release() {
    let mut app = app();
    app.run("window.panel.float", json!({"panel":"layers"})).unwrap();
    let mut h = harness(app, vec2(1280.0, 800.0));
    let source = tab_rect(&h, "properties").center();
    h.event(Event::PointerMoved(source));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerMoved(source - vec2(90.0, 0.0)));
    h.run_steps(2);
    assert!(dragging_tab(&h.ctx, "properties"), "test must start the owned tab gesture");
    let before = h.state().ui.docking.clone();
    h.state_mut().ui.dialog = Some(crate::dialogs::Dialog::new("newDocument", json!({})));
    let destination = egui::pos2(150.0, 150.0);
    h.event(Event::PointerMoved(destination));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: destination, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(h.state().ui.docking, before, "release under a modal must not float or dock the panel");
    h.state_mut().ui.dialog = None;
    h.run_steps(2);
    assert_eq!(h.state().ui.docking, before, "closing the overlay must not revive its blocked drag");
}

#[test]
fn shift_f9_toggles_table_after_customization_through_the_real_shortcut_path() {
    let mut app = app();
    app.run("file.new", json!({})).unwrap();
    app.run("window.panel.float", json!({"panel":"layers"})).unwrap();
    let before = serde_json::to_value(&app.session.active().unwrap().doc).unwrap();
    let mut h = crate::test_window::open(app, vec2(1440.0, 900.0));
    for visible in [true, false] {
        let modifiers = Modifiers { shift: true, ..Modifiers::NONE };
        h.event(Event::Key { key: egui::Key::F9, physical_key: None, pressed: true, repeat: false, modifiers });
        h.run_steps(1);
        h.event(Event::Key { key: egui::Key::F9, physical_key: None, pressed: false, repeat: false, modifiers });
        h.run_steps(2);
        assert_eq!(showing(&h.state().app, "table"), visible);
        assert!(h.state().app.ui.docking.as_ref().unwrap().contains(&"table".into()), "Table stays in its icon group");
    }
    assert_eq!(serde_json::to_value(&h.state().app.session.active().unwrap().doc).unwrap(), before);
}

#[test]
fn a_tab_released_over_the_story_editor_window_neither_joins_nor_moves_it() {
    let mut app = app();
    app.run("file.new", json!({})).unwrap();
    let story = app.run("frame.create", json!({"rect":[72,72,300,200],"content":"text","text":"Story editor overlay fixture"})).unwrap()["story"]
        .as_u64()
        .unwrap();
    app.run("window.panel.float", json!({"panel":"layers"})).unwrap();
    let doc = serde_json::to_value(&app.session.active().unwrap().doc).unwrap();
    let mut h = crate::test_window::open(app, vec2(1440.0, 900.0));
    let editor_key = crate::story_editor::PANEL.to_string();
    // The editor's floating window: the panels it holds and where it is.
    let editor_window = |h: &Harness<'static, crate::test_window::Window>| {
        layout_of(&h.state().app).floating.iter().find(|w| w.contains(&editor_key)).map(|w| (w.panels().cloned().collect::<Vec<_>>(), w.rect))
    };
    let from = tab_named(&h, "Properties").center();
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerMoved(from - vec2(90.0, 0.0)));
    h.run_steps(2);
    assert!(dragging_tab(&h.ctx, "properties"), "must own a real tab drag before opening editor");
    assert!(editor_window(&h).is_none());
    let frame_before = h.ctx.cumulative_frame_nr();
    h.state_mut().app.run("app.storyEditor", json!({"story":story})).unwrap();
    let opened = editor_window(&h).expect("the editor opens as a floating window of the dock");
    // Released over the editor in the frame its window first draws.
    let release = opened.1.center();
    h.input_mut().events.extend([
        Event::PointerMoved(release),
        Event::PointerButton { pos: release, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
    ]);
    h.run_steps(1);
    assert_eq!(h.ctx.cumulative_frame_nr() - frame_before, 1, "release must occur in the first editor frame");
    assert_eq!(editor_window(&h), Some((vec![editor_key.clone()], opened.1)), "the tab neither joins the editor's window nor moves it");
    assert_eq!(serde_json::to_value(&h.state().app.session.active().unwrap().doc).unwrap(), doc);
    h.run_steps(3);
    // A tab dragged over the drawn editor and released there leaves it alone too.
    let shown = editor_window(&h).expect("the editor stays open");
    let from = tab_named(&h, "Layers").center();
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerMoved(from - vec2(90.0, 0.0)));
    h.run_steps(2);
    assert!(dragging_tab(&h.ctx, "layers"));
    let over = shown.1.center();
    h.event(Event::PointerMoved(over));
    h.event(Event::PointerButton { pos: over, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(editor_window(&h), Some((vec![editor_key.clone()], shown.1)), "a drawn editor's window takes no tab and stays put");
    // A release outside the editor still docks or floats the tab as before.
    let screen = h.ctx.content_rect();
    let outside = [screen.left_bottom() + vec2(80.0, -80.0), screen.right_bottom() + vec2(-450.0, -80.0)]
        .into_iter()
        .find(|p| !shown.1.contains(*p))
        .expect("fixture has space outside editor");
    let before_outside = h.state().app.ui.docking.clone();
    let from = tab_named(&h, "Properties").center();
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerMoved(from - vec2(90.0, 0.0)));
    h.run_steps(2);
    // The message says where the windows and tabs were when the drag did not start, for tracing a failure.
    assert!(dragging_tab(&h.ctx, "properties"), "{}", tab_drag_diagnosis(&h, from));
    h.event(Event::PointerMoved(outside));
    h.event(Event::PointerButton { pos: outside, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert_ne!(h.state().app.ui.docking, before_outside, "a release outside the editor moves the tab");
    assert_eq!(editor_window(&h).map(|w| w.0), Some(vec![editor_key.clone()]), "and leaves the editor's window alone");
    // Closing the editor takes its window away and nothing else.
    let mut after = layout_of(&h.state().app);
    after.floating.retain(|w| !w.contains(&editor_key));
    h.state_mut().app.run("app.storyEditor", json!({"story":story})).unwrap();
    h.run_steps(3);
    assert_eq!(layout_of(&h.state().app), after, "closing the editor removes only its window");
    assert_eq!(serde_json::to_value(&h.state().app.session.active().unwrap().doc).unwrap(), doc);
}

#[test]
fn dock_menu_button_opens_the_active_panel_menu() {
    let mut app = app();
    app.run("file.new", json!({})).unwrap();
    app.ui.dock_tab = "pages".into();
    let pages = app.session.active().unwrap().doc.page_count();
    let mut h = harness(app, vec2(1280.0, 800.0));
    assert!(h.state().ui.docking.is_none());
    // The three-line button is the Pages panel's own menu button, ahead of its tab strip ("Pages Panel Menu"); its menu
    // is the framework's `Menu`, not an egui popup, so it is open while its rows are in the tree.
    let opener = find(&h, Role::Button, "Pages Panel Menu").expect("the Pages panel's menu button");
    click(&mut h, opener.center(), PointerButton::Primary);
    assert!(shown(&h, "Duplicate Spread"), "the three-line button must open a menu");
    h.get_by_label("Duplicate Spread").click();
    h.run_steps(3);
    assert_eq!(h.state().session.active().unwrap().doc.page_count(), pages + 1);
    assert!(!shown(&h, "Duplicate Spread"), "picking a row closes the menu");
}

/// With Pages in front, the Pages panel's own menu button stands before the tab strip and Properties · Pages · Links
/// still all show: the strip shrinks Properties to its readable least before Links goes to the overflow menu (scene
/// 82 of the port review, where the button at the standard size left the strip short of the three tabs' least).
#[test]
fn pages_menu_button_leaves_room_for_every_dock_tab() {
    let mut app = app();
    app.run("file.new", json!({})).unwrap();
    app.ui.dock_tab = "pages".into();
    let h = harness(app, vec2(1280.0, 800.0));
    let opener = find(&h, Role::Button, "Pages Panel Menu").expect("the Pages panel's menu button");
    let (properties, pages) = (tab_rect(&h, "properties"), tab_rect(&h, "pages"));
    let links = find(&h, Role::Tab, "Links").unwrap_or_else(|| panic!("Links went to the overflow menu: {:?}", named_nodes(&h, "More tabs")));
    assert!(opener.right() <= properties.left(), "the menu button stands before the tabs: {opener:?} {properties:?}");
    assert!(properties.right() <= pages.left() + 0.5 && pages.right() <= links.left() + 0.5, "{properties:?} {pages:?} {links:?}");
    assert!((links.center().y - pages.center().y).abs() < 1.0, "Links is in the same row: {pages:?} {links:?}");
    assert!(!shown(&h, "More tabs"), "no tab overflows");
}

/// InDesign's panel tab menu (Learn Skills Daily's InDesign course, 6:20): Close, Close Tab Group,
/// Minimize and Collapse to Icons. Close Tab Group hides the panels tabbed together.
#[test]
fn close_tab_group_hides_the_panels_tabbed_together() {
    let mut app = app();
    // The default dock: Properties, Pages and Links are one tab group.
    let r = app.run("window.panel.closeGroup", json!({"panel":"pages"})).unwrap();
    assert_eq!(r["closed"], json!(["properties", "pages", "links"]));
    let layout = app.ui.docking.clone().unwrap();
    assert!(layout.contains(&"layers".to_string()), "Layers is a group of its own");
    assert!(["properties", "pages", "links"].iter().all(|p| !layout.contains(&p.to_string())));
    // Window brings one back.
    app.run("window.panel.activate", json!({"panel":"pages"})).unwrap();
    assert!(app.ui.docking.as_ref().unwrap().contains(&"pages".to_string()));
    // A floating group goes as a whole; the dock keeps its own.
    app.run("window.panel.float", json!({"panel":"swatches","x":40,"y":60})).unwrap();
    app.run("window.panel.activate", json!({"panel":"color"})).unwrap();
    app.run("window.panel.move", json!({"panel":"color", "anchor":"swatches"})).unwrap();
    app.run("window.panel.closeGroup", json!({"panel":"color"})).unwrap();
    let layout = app.ui.docking.clone().unwrap();
    assert!(!layout.contains(&"color".to_string()) && !layout.contains(&"swatches".to_string()));
    assert!(layout.contains(&"pages".to_string()));
    assert!(app.run("window.panel.closeGroup", json!({"panel":"nope"})).is_err());
}

#[test]
fn collapse_to_icons_shrinks_the_dock_to_its_icons() {
    let mut app = app();
    assert!(app.ui.dock_expanded);
    app.run("window.collapseToIcons", json!({})).unwrap();
    assert!(!app.ui.dock_expanded);
    // A panel chosen from Window opens as a flyout beside its icon; the dock stays collapsed.
    app.run("window.panel", json!({"panel":"pages"})).unwrap();
    assert_eq!(app.ui.docking_flyout.as_deref(), Some("pages"));
    assert_eq!(app.ui.docking_raise.as_deref(), Some("pages"));
    assert!(showing(&app, "pages"));
    assert!(in_iconic_column(app.ui.docking.as_ref().unwrap(), "pages"));
    // Choosing it again closes the flyout, and a third time opens it again.
    app.run("window.panel", json!({"panel":"pages"})).unwrap();
    assert_eq!(app.ui.docking_flyout, None);
    assert!(!showing(&app, "pages"));
    app.run("window.panel", json!({"panel":"pages"})).unwrap();
    assert_eq!(app.ui.docking_flyout.as_deref(), Some("pages"));
}

#[test]
fn a_tabs_context_menu_lists_indesigns_tab_commands_and_close_works() {
    let mut h = harness(app(), vec2(1280.0, 800.0));
    let at = tab_rect(&h, "layers").center();
    click(&mut h, at, PointerButton::Secondary);
    // The group's menu is the framework's: Float, Move Panel To, Close and Close Tab Group (and Float Tab Group) in place
    // of the old Float Panel, Group with, Close and Close Tab Group, with Minimize (DesignCraft's dock turns on
    // `DockConfig::group_order_items`). Collapse to Icons is the column bar's menu (next test).
    for item in ["Close", "Close Tab Group", "Float", "Float Tab Group", "Move Panel To", "Minimize"] {
        assert!(shown(&h, item), "{item}");
    }
    assert!(!shown(&h, "Dock Panel"), "a docked panel has no Dock Panel");
    h.get_by_label("Close").click();
    h.run_steps(2);
    assert!(!h.state().ui.docking.as_ref().unwrap().contains(&"layers".to_string()));
}

/// Collapse to Icons is in the menu of the column's bar (a context request on it), where the framework's dock has it,
/// not in the tab menu: it collapses that column to icons.
#[test]
fn a_column_bars_context_menu_collapses_the_column_to_icons() {
    let mut h = harness(app(), vec2(1280.0, 800.0));
    let properties = tab_rect(&h, "properties");
    let bar = h
        .query_all_by_label("Move panel column")
        .map(|node| node.rect())
        .find(|bar| bar.x_range().contains(properties.center().x) && bar.bottom() <= properties.top() + 2.0)
        .expect("the Properties column's bar");
    click(&mut h, bar.center(), PointerButton::Secondary);
    assert!(shown(&h, "Auto-Collapse Iconic Panels"), "the bar's menu lists Auto-Collapse Iconic Panels");
    h.get_by_role_and_label(Role::MenuItem, "Collapse column to icons").click();
    h.run_steps(3);
    assert!(in_iconic_column(&layout_of(h.state()), "properties"), "the column collapsed to icons");
}

/// A floating panel's tab menu and three-line menu have Dock Panel, which puts it back where it
/// floated from.
#[test]
fn dock_panel_in_a_floating_panels_menus_returns_it_to_the_dock() {
    let mut app = app();
    app.run("window.panel.activate", json!({"panel":"layers"})).unwrap();
    let docked = app.ui.docking.clone().unwrap();
    app.run("window.panel.float", json!({"panel":"layers","x":200,"y":150})).unwrap();
    let mut h = harness(app, vec2(1280.0, 800.0));
    let tab = tab_rect(&h, "layers");
    click(&mut h, tab.center(), PointerButton::Secondary);
    h.get_by_label("Dock Panel").click();
    h.run_steps(3);
    assert_eq!(h.state().ui.docking.as_ref(), Some(&docked), "the tab menu docks it back in its group");
    let mut app = h.into_state();
    app.run("window.panel.float", json!({"panel":"layers","x":200,"y":150})).unwrap();
    // The framework's floating window has no three-line button (its title row is its column's bar, with the double
    // arrow and Close); the window's menu, Dock Panel included, opens on a context request on that bar.
    let mut h = harness(app, vec2(1280.0, 800.0));
    let row = title_rect(&h, tab_rect(&h, "layers"));
    click(&mut h, on_title(row), PointerButton::Secondary);
    h.get_by_label("Dock Panel").click();
    h.run_steps(3);
    assert_eq!(h.state().ui.docking.as_ref(), Some(&docked), "so does the window's title-row menu");
}

/// Window › Styles › Paragraph Styles opens InDesign's floating Character Styles | Paragraph Styles
/// group, which stays open while other panels open (Learn Skills Daily's InDesign course, 7:55).
#[test]
fn paragraph_styles_open_floating_with_character_styles() {
    let mut app = app();
    app.run("window.panel", json!({"panel":"paragraphStyles"})).unwrap();
    let layout = app.ui.docking.clone().unwrap();
    let group = layout.floating.iter().flat_map(window_groups).find(|g| g.panels.iter().any(|p| p == "paragraphStyles")).expect("a floating group");
    assert_eq!(group.panels, ["characterStyles", "paragraphStyles"]);
    assert_eq!(group.panels[group.active], "paragraphStyles", "the one chosen is in front");
    // The dock still shows Properties in front.
    assert_eq!(layout.panel_state(&"properties".to_string()), PanelState::Front, "{:?}", layout.root);
    assert_eq!(layout.floating.len(), 1, "one floating window holds both tabs");
    // Other panels from Window leave it open.
    app.run("window.panel", json!({"panel":"color"})).unwrap();
    app.run("window.panel", json!({"panel":"links"})).unwrap();
    let layout = app.ui.docking.clone().unwrap();
    assert!(layout.floating.iter().flat_map(window_groups).any(|g| g.panels == ["characterStyles", "paragraphStyles"]));
    // Once showing, Window › Character Styles brings that tab forward.
    app.run("window.panel", json!({"panel":"characterStyles"})).unwrap();
    let layout = app.ui.docking.clone().unwrap();
    let group = layout.floating.iter().flat_map(window_groups).find(|g| g.panels.iter().any(|p| p == "characterStyles")).unwrap();
    assert_eq!(group.panels[group.active], "characterStyles");
    assert_eq!(layout.panels().iter().filter(|p| p.as_str() == "characterStyles").count(), 1);
}

/// Window › Styles floats the styles icon group out of the iconic column; Dock Panel puts the
/// group back as one, at the same place in that column.
#[test]
fn dock_panel_returns_the_floated_styles_group_to_its_icon_group() {
    let mut app = app();
    let docked = app.ui.docking.clone().unwrap_or_else(|| default_layout(&app.ui));
    let styles = ["characterStyles", "paragraphStyles"].map(String::from).to_vec();
    let icon_groups = |layout: &Layout<String>| -> Vec<Vec<String>> {
        dock_columns(layout).into_iter().filter(|c| c.iconic).flat_map(|c| &c.groups).map(|g| g.panels.clone()).collect()
    };
    let before = icon_groups(&docked);
    let at = before.iter().position(|g| *g == styles).expect("the styles are an icon group");
    app.run("window.panel", json!({"panel":"paragraphStyles"})).unwrap();
    let layout = app.ui.docking.clone().unwrap();
    assert!(layout.floating.iter().flat_map(window_groups).any(|g| g.panels == styles), "{:?}", layout.floating);
    assert!(!icon_groups(&layout).contains(&styles));
    app.run("window.panel.dock", json!({"panel":"paragraphStyles"})).unwrap();
    let layout = app.ui.docking.clone().unwrap();
    assert!(layout.floating.is_empty(), "{:?}", layout.floating);
    assert_eq!(icon_groups(&layout), before, "both styles are back in their icon group, at the same place");
    assert_eq!(icon_groups(&layout).get(at), Some(&styles));
    assert!(valid(&layout));
}

/// Style panels the user docked and then closed come back in the dock, not floating.
#[test]
fn paragraph_styles_closed_from_the_dock_reopen_there() {
    let mut app = app();
    app.run("window.panel", json!({"panel":"paragraphStyles"})).unwrap();
    for panel in ["characterStyles", "paragraphStyles"] {
        app.run("window.panel.move", json!({"panel": panel, "anchor": "properties"})).unwrap();
    }
    for panel in ["characterStyles", "paragraphStyles"] {
        app.run("window.panel.close", json!({"panel": panel})).unwrap();
    }
    app.run("window.panel", json!({"panel":"paragraphStyles"})).unwrap();
    let layout = app.ui.docking.clone().unwrap();
    assert!(layout.contains(&"paragraphStyles".to_string()));
    assert!(layout.floating.iter().flat_map(window_groups).all(|g| !g.panels.iter().any(|p| p == "paragraphStyles")), "{:?}", layout.floating);
}

fn click(h: &mut Harness<'static, DesignApp>, at: Pos2, button: PointerButton) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
}

/// Window › Paragraph Styles switches to the docking layout. After Window › Pages the Pages panel
/// keeps its three-line panel menu, and its tab menu lists InDesign's tab commands.
#[test]
fn pages_keeps_its_panel_menu_in_the_docking_layout() {
    let mut app = app();
    app.run("file.new", json!({})).unwrap();
    app.run("window.panel", json!({"panel":"paragraphStyles"})).unwrap();
    app.run("window.panel", json!({"panel":"pages"})).unwrap();
    assert!(app.ui.docking.is_some());
    let mut h = harness(app, vec2(1280.0, 800.0));
    // The Pages panel's menu button holds the panel's own commands; the dock's rows are the group's menu (below), where
    // the framework's dock keeps them, so the three-line menu no longer lists Close Tab Group and Float.
    let opener = find(&h, Role::Button, "Pages Panel Menu").expect("the Pages panel's menu button");
    click(&mut h, opener.center(), PointerButton::Primary);
    for item in ["Numbering & Section Options…", "Panel Options…"] {
        // The message says what the tree and the app held around the menu, for tracing a failure.
        assert!(shown(&h, item), "{item}: {}", pages_menu_diagnosis(&h, item));
    }
    h.get_by_label("Panel Options…").click();
    h.run_steps(3);
    assert!(h.state().ui.dialog.as_ref().is_some_and(|d| d.id == "pagesPanelOptions"));
    h.state_mut().ui.dialog = None;
    h.run_steps(2);

    let tab = tab_rect(&h, "pages");
    click(&mut h, tab.center(), PointerButton::Secondary);
    // The framework's group menu: Float, Move Panel To, Close and Close Tab Group for the old Float Panel, Group with,
    // Close and Close Tab Group; Minimize and Collapse to Icons are not rows of it (see the tab menu test).
    for item in ["Close", "Close Tab Group", "Float", "Float Tab Group", "Move Panel To"] {
        assert!(shown(&h, item), "{item}");
    }
    assert!(!shown(&h, "Close Panel"));
    assert!(!shown(&h, "Panel Options…"), "the panel's own commands stay in its panel menu");
}

/// The nodes named `name`: role, rect and whether each is hidden itself.
fn named_nodes<S>(h: &Harness<'static, S>, name: &str) -> Vec<(Role, Rect, bool)> {
    h.query_all_by_label(name).map(|node| (node.accesskit_node().role(), node.rect(), node.accesskit_node().is_hidden())).collect()
}

/// The floating windows of the layout in use: each group's panels, the one shown, and the window's rect.
fn floating_windows(app: &DesignApp) -> Vec<(Vec<(Vec<String>, usize)>, Rect)> {
    layout_of(app).floating.iter().map(|w| (window_groups(w).into_iter().map(|g| (g.panels, g.active)).collect(), w.rect)).collect()
}

/// What the tree and the app held around the Pages Panel Menu when its row `item` is not shown: the opener and the
/// menu (both named "Pages Panel Menu"), the row, whether the menu's first rows show, the open layers and what can close
/// the menu (a dialog, the journal), and the floating windows.
fn pages_menu_diagnosis(h: &Harness<'static, DesignApp>, item: &str) -> String {
    use craft_ui_widgets::runtime::overlay::{OpenFilter, any_open};
    let app = h.state();
    format!(
        "named Pages Panel Menu {:?}; {item} {:?}; Insert Pages… shown {}; Duplicate Spread shown {}; a layer open {}; an egui popup open {}; \
         dialog {:?}; journal {}; focused {:?}; floating {:?}",
        named_nodes(h, "Pages Panel Menu"),
        named_nodes(h, item),
        shown(h, "Insert Pages…"),
        shown(h, "Duplicate Spread"),
        any_open(&h.ctx, OpenFilter::Any),
        egui::Popup::is_any_open(&h.ctx),
        app.ui.dialog.as_ref().map(|d| d.id.clone()),
        app.session.journal.len(),
        app.ui.docking_focused,
        floating_windows(app),
    )
}

/// What the tree and the app held when a tab pressed at `from` and dragged did not start a panel drag: every tab with
/// its rect and hidden flag, the floating windows, the drag under way, and what cancels a dock gesture (a modal, an egui
/// popup).
fn tab_drag_diagnosis(h: &Harness<'static, crate::test_window::Window>, from: Pos2) -> String {
    let app = &h.state().app;
    let tabs: Vec<(Option<String>, Rect, bool)> =
        h.query_all_by_role(Role::Tab).map(|node| (node.accesskit_node().label(), node.rect(), node.accesskit_node().is_hidden())).collect();
    let drag = craft_ui::runtime::drag::active::<craft_ui::docking::PanelDrag>(&h.ctx).map(|drag| drag.panel);
    format!(
        "pressed at {from:?}; tabs {tabs:?}; floating {:?}; panel drag {drag:?}; modal {}; an egui popup open {}; egui focus {:?}",
        floating_windows(app),
        modal_open(app),
        egui::Popup::is_any_open(&h.ctx),
        h.ctx.memory(|memory| memory.focused()),
    )
}

fn group_with(layout: &Layout<String>, panel: &str) -> (bool, Vec<String>, usize) {
    if let Some(g) = layout.floating.iter().flat_map(window_groups).find(|g| g.panels.iter().any(|p| p == panel)) {
        return (true, g.panels, g.active);
    }
    let mut visit: Vec<&Node<String>> = layout.root.iter().collect();
    while let Some(node) = visit.pop() {
        match node {
            Node::Split { first, second, .. } => visit.extend([&**first, &**second]),
            Node::Tabs { panels, active, .. } if panels.iter().any(|p| p == panel) => return (false, panels.clone(), *active),
            Node::Dock { columns, .. } => {
                if let Some(g) = columns.iter().flat_map(|c| &c.groups).find(|g| g.panels.iter().any(|p| p == panel)) {
                    return (false, g.panels.clone(), g.active);
                }
            }
            _ => {}
        }
    }
    panic!("{panel} is not in {layout:?}");
}

/// The docked Character Styles | Paragraph Styles group moves as one by its drag bar: dropped on
/// the canvas it floats, dropped on another strip it joins as tabs. Order and the tab in front
/// are kept.
#[test]
fn dragging_a_docked_group_by_its_bar_moves_every_tab() {
    let mut app = app();
    app.run("window.panel", json!({"panel":"paragraphStyles"})).unwrap();
    let below = json!({"MoveGroup": {"panel": "characterStyles", "to": {"At": {"anchor": "properties", "placement": {"Group": {"below": true}}}}}});
    app.run("window.panel.layout", json!({"action": below})).unwrap();
    let styles = ["characterStyles", "paragraphStyles"];
    assert_eq!(group_with(app.ui.docking.as_ref().unwrap(), "characterStyles"), (false, styles.map(String::from).to_vec(), 1));

    let mut h = harness(app, vec2(1280.0, 800.0));
    let bar = bar_rect(&h, "characterStyles");
    drag(&mut h, bar.center(), egui::pos2(400.0, 400.0));
    let layout = h.state().ui.docking.as_ref().unwrap();
    assert_eq!(group_with(layout, "paragraphStyles"), (true, styles.map(String::from).to_vec(), 1), "{layout:?}");
    assert!(valid(layout));

    // A floating window has no drag band of its own: its title row, over the group's tabs, drags the whole window, and
    // a drop on another strip docks the window there.
    let row = title_rect(&h, tab_rect(&h, "characterStyles"));
    let properties = tab_rect(&h, "properties").center();
    drag(&mut h, on_title(row), properties);
    let layout = h.state().ui.docking.as_ref().unwrap();
    let (floating, panels, active) = group_with(layout, "characterStyles");
    assert!(!floating, "{layout:?}");
    let at = panels.iter().position(|p| p == "characterStyles").unwrap();
    assert_eq!(panels.get(at + 1).map(String::as_str), Some("paragraphStyles"), "{panels:?}");
    assert_eq!(panels[active], "paragraphStyles");
    assert!(layout.floating.is_empty(), "{:?}", layout.floating);
}

fn dock_of(layout: &Layout<String>) -> (DockEdge, &[Column<String>]) {
    let Some(Node::Split { first, second, .. }) = &layout.root else { panic!("root is not a split: {layout:?}") };
    assert!(matches!(&**first, Node::Tabs { panels, .. } if panels == &[CANVAS.to_string()]), "{layout:?}");
    let Node::Dock { side, columns, .. } = &**second else { panic!("second is not a dock: {layout:?}") };
    (*side, columns)
}

#[test]
fn default_workspaces_are_the_canvas_beside_an_end_dock() {
    let mut app = essentials();
    let layout = default_layout(&app.ui);
    assert!(valid(&layout));
    let (side, columns) = dock_of(&layout);
    assert_eq!(side, DockEdge::End);
    let [outer] = columns else { panic!("{columns:?}") };
    assert!(!outer.iconic);
    let groups: Vec<&[String]> = outer.groups.iter().map(|g| g.panels.as_slice()).collect();
    assert_eq!(groups, [&["properties", "pages", "links"][..], &["layers"]], "Essentials: the open column and no rail");
    // Essentials Classic: the open column beside its named icon groups, without the open column's panels.
    app.run("window.workspace", json!({"name": "Essentials Classic"})).unwrap();
    let layout = default_layout(&app.ui);
    assert!(valid(&layout));
    let (_, columns) = dock_of(&layout);
    let [outer, column] = columns else { panic!("{columns:?}") };
    assert!(!outer.iconic && column.iconic);
    let open: Vec<&String> = outer.groups.iter().flat_map(|g| &g.panels).collect();
    let expected: Vec<Vec<String>> = app.ui.icon_groups.clone().unwrap();
    let groups: Vec<Vec<String>> = column.groups.iter().map(|g| g.panels.clone()).collect();
    assert!(groups.iter().all(|g| !g.is_empty()));
    assert!(groups.iter().flatten().all(|p| !open.contains(&p) && expected.iter().flatten().any(|e| e == p)));
}

/// Every panel a built-in workspace puts on its icon rail is a dock panel, once: a misspelt or
/// float-only id would leave the rail without it.
#[test]
fn every_rail_panel_is_a_dock_panel_once() {
    let dock_panel = |id: &str| crate::dock::DOCK_TABS.iter().chain(crate::dock::ICON_PANELS).any(|p| p.0 == id);
    let named = |groups: &[&[&str]]| -> Vec<Vec<String>> { groups.iter().map(|g| g.iter().map(ToString::to_string).collect()).collect() };
    let rails: Vec<(String, Vec<Vec<String>>)> = crate::menus::WORKSPACES
        .iter()
        .map(|name| ((*name).to_string(), crate::menus::workspace_groups(name).map_or_else(Vec::new, named)))
        .collect();
    for (name, rail) in rails {
        let ids: Vec<&String> = rail.iter().flatten().collect();
        for id in &ids {
            assert!(dock_panel(id), "{name}: {id} is not a dock panel");
            assert_eq!(ids.iter().filter(|p| *p == id).count(), 1, "{name}: {id}");
        }
    }
}

/// In Essentials, which has no rail, Window › a panel opens it as a group of its own below Layers, and Properties stays
/// in front.
#[test]
fn without_a_rail_a_panel_opens_below_layers() {
    let mut app = essentials();
    app.run("window.panel", json!({"panel": "effects"})).unwrap();
    let layout = layout_of(&app);
    assert_eq!(tab_group(&layout, "effects"), ["effects"]);
    assert_eq!(tab_group(&layout, "pages"), ["properties", "pages", "links"]);
    let column = dock_columns(&layout).into_iter().find(|c| !c.iconic).unwrap();
    let at = |panel: &str| column.groups.iter().position(|g| g.panels.iter().any(|p| p == panel));
    assert!(at("effects") > at("layers"), "{:?}", column.groups);
    assert!(showing(&app, "effects") && showing(&app, "properties"));
}

/// Window › a panel on neither the Properties column nor the rail docks it in the rail as a group of
/// its own, open as a flyout, and leaves the Properties column as it was.
#[test]
fn a_panel_off_the_rail_opens_docked_in_the_rail() {
    let mut app = app();
    assert!(!layout_of(&app).contains(&"effects".to_string()));
    let outer_before = dock_columns(&layout_of(&app)).into_iter().find(|c| !c.iconic).cloned().unwrap();
    app.run("window.panel", json!({"panel": "effects"})).unwrap();
    let layout = layout_of(&app);
    assert!(in_iconic_column(&layout, "effects"));
    assert_eq!(tab_group(&layout, "effects"), ["effects"], "a group of its own");
    assert!(showing(&app, "effects"));
    let outer_after = dock_columns(&layout).into_iter().find(|c| !c.iconic).cloned().unwrap();
    assert_eq!(outer_after.groups, outer_before.groups);

    // The same with the rail expanded: the panel joins the rail, not the Properties column.
    let mut app = self::app();
    let mut layout = layout_of(&app);
    apply(&mut layout, Action::set_iconic("swatches".to_string(), false)).unwrap();
    app.ui.docking = Some(layout);
    let holds = |c: &&Column<String>, panel: &str| c.groups.iter().any(|g| g.panels.iter().any(|p| p == panel));
    let properties_before = dock_columns(&layout_of(&app)).into_iter().find(|c| holds(c, "properties")).cloned().unwrap();
    app.run("window.panel", json!({"panel": "effects"})).unwrap();
    let layout = layout_of(&app);
    let rail = dock_columns(&layout).into_iter().find(|c| holds(c, "effects")).unwrap();
    assert!(!rail.iconic && holds(&rail, "swatches"), "the expanded rail holds it");
    assert_eq!(tab_group(&layout, "effects"), ["effects"], "a group of its own");
    let properties_after = dock_columns(&layout).into_iter().find(|c| holds(c, "properties")).cloned().unwrap();
    assert_eq!(properties_after.groups, properties_before.groups);
}

/// A panel the workspace places elsewhere leaves its icon group; a group it empties goes.
#[test]
fn placed_panels_leave_their_icon_groups() {
    let mut placed = Placed::default();
    for id in ["properties", "pages", "layers", "swatches", "effects"] {
        placed.take(id);
    }
    let rail: Vec<Vec<String>> =
        [&["swatches"][..], &["stroke", "color"], &["effects"]].iter().map(|g| g.iter().map(ToString::to_string).collect()).collect();
    let column = icon_column(None, Some(&rail), &[], &mut placed).unwrap();
    let groups: Vec<Vec<&str>> = column.groups.iter().map(|g| g.panels.iter().map(String::as_str).collect()).collect();
    assert_eq!(groups, [["stroke", "color"]]);
    // Essentials has no rail.
    assert!(icon_column(None, None, &[], &mut placed).is_none());
}

#[test]
fn the_dock_is_at_the_right_in_english_and_the_left_in_arabic() {
    let h = harness(app(), vec2(1280.0, 800.0));
    assert!(tab_rect(&h, "properties").left() > 640.0, "{:?}", tab_rect(&h, "properties"));
    let mut arabic = app();
    arabic.ui.language = "ar".into();
    let h = harness(arabic, vec2(1280.0, 800.0));
    assert!(tab_rect(&h, "properties").right() < 640.0, "{:?}", tab_rect(&h, "properties"));
}

#[test]
fn ui_docking_reports_the_layout_and_the_focused_panel() {
    let mut h = harness(app(), vec2(1280.0, 800.0));
    let ctx = h.ctx.clone();
    let docking = |app: &mut DesignApp| {
        let (req, _rx) = crate::control::ControlRequest::new("ui.docking", json!({}));
        match crate::control::handle(app, &ctx, &req) {
            crate::control::Outcome::Done(v) => v,
            crate::control::Outcome::Screenshot { .. } => panic!("ui.docking took a screenshot"),
        }
    };
    let v = docking(h.state_mut());
    assert_eq!(v["ok"], true, "{v}");
    let result = &v["result"];
    assert_eq!(result["customized"], false);
    assert_eq!(result["rightToLeft"], false);
    assert!(result["focused"].is_null());
    let layout: Layout<String> = serde_json::from_value(result["layout"].clone()).unwrap();
    assert_eq!(layout, default_layout(&h.state().ui));
    let at = tab_rect(&h, "layers").center();
    click(&mut h, at, PointerButton::Primary);
    let v = docking(h.state_mut());
    assert_eq!(v["result"]["focused"], "layers", "{v}");
    // Closing the focused panel releases the focus.
    h.state_mut().run("window.panel.close", json!({"panel": "layers"})).unwrap();
    let v = docking(h.state_mut());
    assert!(v["result"]["focused"].is_null(), "{v}");
    assert_eq!(v["result"]["customized"], true);
    assert_eq!(v["result"]["hidden"], json!(["layers"]));
}

/// A reset replaces the panels: none of them stays focused, opened for `ui.set closePanel` or
/// queued to raise.
#[test]
fn workspace_reset_forgets_the_focused_opened_and_raised_panel() {
    let mut app = app();
    app.run("window.panel.float", json!({"panel": "layers"})).unwrap();
    app.ui.docking_focused = Some("layers".into());
    assert_eq!(app.ui.docking_opened.as_deref(), Some("layers"));
    assert_eq!(app.ui.docking_raise.as_deref(), Some("layers"));
    app.run("window.workspace.reset", json!({})).unwrap();
    assert_eq!(app.ui.docking_focused, None);
    assert_eq!(app.ui.docking_opened, None);
    assert_eq!(app.ui.docking_raise, None);
    close_visible(&mut app).unwrap();
    assert!(layout_of(&app).contains(&"layers".to_string()), "closePanel after a reset closes nothing");
}

/// A command that moves the focused panel takes the focus away and leaves it the panel last
/// opened; one that closes it forgets both.
#[test]
fn moving_or_closing_the_focused_panel_by_command_updates_the_panel_state() {
    let mut app = app();
    app.ui.docking_focused = Some("layers".into());
    app.run("window.panel.activate", json!({"panel": "pages"})).unwrap();
    assert_eq!(app.ui.docking_focused.as_deref(), Some("layers"), "a command that leaves Layers in place keeps its focus");
    app.ui.docking_opened = Some("layers".into());
    app.run("window.panel.move", json!({"panel": "layers", "anchor": "swatches", "zone": "tab"})).unwrap();
    assert_eq!(app.ui.docking_focused, None);
    assert_eq!(app.ui.docking_opened.as_deref(), Some("layers"));
    app.ui.docking_focused = Some("layers".into());
    app.run("window.panel.close", json!({"panel": "layers"})).unwrap();
    assert_eq!(app.ui.docking_focused, None);
    assert_eq!(app.ui.docking_opened, None);
    assert_eq!(app.ui.docking_raise, None);
}

/// A divider dragged with the pointer gives the keyboard back: the next arrow key nudges the
/// selection and leaves the dock's size alone.
#[test]
fn arrow_after_dragging_a_dock_divider_nudges_the_selection_not_the_dock() {
    let mut app = app();
    app.run("file.new", json!({"width":480,"height":360})).unwrap();
    let id = app.run("frame.create", json!({"rect":[80,70,330,230],"content":"none"})).unwrap()["id"].as_u64().unwrap();
    let mut h = crate::test_window::builder().with_size(vec2(1280.0, 800.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    // The main dock column's divider is its inner edge: the vertical "Resize panels" splitter nearest the left of its tabs.
    let properties = tab_rect(&h, "properties");
    let divider = h
        .query_all_by_role_and_label(Role::Splitter, "Resize panels")
        .map(|node| node.rect())
        .filter(|rect| rect.height() > rect.width())
        .min_by(|a, b| (a.center().x - properties.left()).abs().total_cmp(&(b.center().x - properties.left()).abs()))
        .expect("the main dock column's divider");
    drag(&mut h, divider.center(), divider.center() - vec2(40.0, 0.0));
    let resized = h.state().ui.docking.clone().expect("the drag customizes the layout");
    let bounds = |h: &Harness<'static, DesignApp>| h.state().session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();
    let before = bounds(&h);
    h.event(Event::Key { key: egui::Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::Key { key: egui::Key::ArrowRight, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(bounds(&h).x0 > before.x0, "the arrow nudges the selection");
    assert_eq!(h.state().ui.docking.as_ref(), Some(&resized), "the arrow doesn't resize the dock");
}

/// `window.panel.*` ids and DesignCraft's aliases go through the app's `DockCommand` layer over the framework's dock model.
#[test]
fn shared_panel_commands_float_dock_and_reject_atomically() {
    let mut app = app();
    let docked = default_layout(&app.ui);
    app.run("window.floatPanel", json!({"panel": "Pages", "x": 60, "y": 90})).unwrap();
    let layout = app.ui.docking.clone().unwrap();
    let window = layout.floating.iter().find(|w| w.contains(&"pages".to_string())).expect("Pages floats");
    assert_eq!(window.rect, Rect::from_min_size(pos2(60.0, 90.0), vec2(300.0, 420.0)), "at the given place, at its own size");
    app.run("window.dockPanel", json!({"panel": "pages"})).unwrap();
    let layout = app.ui.docking.clone().unwrap();
    assert!(layout.floating.is_empty());
    assert_eq!(
        layout.root,
        docked.root.map(|mut root| {
            // Back in its place, in front of its group.
            if let Node::Split { second, .. } = &mut root
                && let Node::Dock { columns, .. } = &mut **second
                && let Some(group) = columns.first_mut().and_then(|c| c.groups.first_mut())
            {
                group.active = 1;
            }
            root
        }),
        "Dock Panel returns it where it floated from"
    );
    // A docked panel that shares its group leaves it for a new dock at the start edge.
    let mut tabbed = self::app();
    tabbed.run("window.panel.dock", json!({"panel": "links", "side": "Start"})).unwrap();
    let layout = tabbed.ui.docking.clone().unwrap();
    assert_eq!(tab_group(&layout, "pages"), ["properties", "pages"]);
    assert!(matches!(&layout.root, Some(Node::Split { first, .. }) if matches!(&**first, Node::Dock { side: DockEdge::Start, .. })));
    assert_eq!(tab_group(&layout, "links"), ["links"]);
    // A whole group, by any of its panels, then into a new column of the end dock.
    app.run("window.panel.float", json!({"panel": "pages", "group": true, "x": 80, "y": 80, "width": 300, "height": 400})).unwrap();
    let layout = app.ui.docking.clone().unwrap();
    assert_eq!(layout.floating.len(), 1);
    assert_eq!(window_groups(&layout.floating[0])[0].panels, ["properties", "pages", "links"]);
    app.run("window.panel.dock", json!({"panel": "pages", "group": true, "side": "End"})).unwrap();
    let layout = app.ui.docking.clone().unwrap();
    assert!(layout.floating.is_empty());
    assert_eq!(tab_group(&layout, "pages"), ["properties", "pages", "links"]);
    // A lone panel to a new dock at the start edge.
    app.run("window.panel.float", json!({"panel": "stroke"})).unwrap();
    app.run("window.panel.dock", json!({"panel": "stroke", "side": "Start"})).unwrap();
    assert!(
        matches!(&app.ui.docking.as_ref().unwrap().root, Some(Node::Split { first, .. }) if matches!(&**first, Node::Dock { side: DockEdge::Start, .. }))
    );
    // Docking it at that side again leaves it where it is.
    let before = app.ui.docking.clone();
    app.run("window.panel.dock", json!({"panel": "stroke", "side": "Start"})).unwrap();
    assert_eq!(app.ui.docking, before, "it already leads the start dock's last column");
    // Close Others and Minimize are shared commands too.
    app.run("window.panel.closeOthers", json!({"panel": "pages"})).unwrap();
    assert_eq!(tab_group(app.ui.docking.as_ref().unwrap(), "pages"), ["pages"]);
    assert!(app.ui.docking_hidden.contains_key("properties") && app.ui.docking_hidden.contains_key("links"));
    app.run("window.panel.minimize", json!({"panel": "pages"})).unwrap();
    let location = app.ui.docking.as_ref().unwrap().location(&"pages".to_string()).unwrap();
    assert!(location.group.is_some_and(|g| g.minimized));
    // Rejected commands change nothing.
    let before = (app.ui.docking.clone(), app.ui.docking_hidden.clone());
    for (id, params) in [
        ("window.workspace.lock", json!({})),
        ("window.panel.window", json!({"panel": "pages"})),
        ("window.panel.move", json!({"panel": "stroke", "anchor": "pages", "zone": "left", "before": "pages"})),
        ("window.panel.dock", json!({"panel": "stroke", "side": "Middle"})),
        ("window.panel.dock", json!({"panel": "stroke", "zone": "left"})),
        ("window.dockPanel", json!({"panel": "properties", "zone": "bottom"})),
    ] {
        assert!(app.run(id, params).is_err(), "{id}");
        assert_eq!((app.ui.docking.clone(), app.ui.docking_hidden.clone()), before, "{id}");
    }
    // A zone is a side of an anchor; the error names the two ways to say where.
    let error = app.run("window.panel.dock", json!({"panel": "stroke", "zone": "right"})).unwrap_err();
    assert!(error.contains("anchor") && error.contains("side"), "{error}");
    // Every shared id is registered for the command list and MCP.
    for id in super::DockCommand::<String>::IDS {
        assert!(crate::menus::UI_COMMANDS.iter().any(|c| c.0 == *id), "{id} is not registered");
    }
}

/// A tab released over the canvas floats there (craft-ui: the protected canvas takes no tabs or
/// splits); a lone panel released in the window's left edge band makes a new dock there.
#[test]
fn tabs_dropped_on_the_canvas_float_and_at_the_far_edge_make_a_dock() {
    let mut h = harness(app(), vec2(1280.0, 800.0));
    let layers = tab_rect(&h, "layers");
    drag(&mut h, layers.center(), egui::pos2(500.0, 400.0));
    let layout = h.state().ui.docking.clone().unwrap();
    assert!(layout.floating.iter().any(|w| w.contains(&"layers".to_string())), "{layout:?}");
    // A new dock takes a panel that is alone in its group: the floating Layers, by its title bar.
    let title = title_rect(&h, tab_rect(&h, "layers"));
    drag(&mut h, on_title(title), egui::pos2(12.0, 400.0));
    let layout = h.state().ui.docking.clone().unwrap();
    assert!(valid(&layout));
    let mut docks = Vec::new();
    let mut nodes: Vec<&Node<String>> = layout.root.iter().collect();
    while let Some(node) = nodes.pop() {
        match node {
            Node::Split { first, second, .. } => nodes.extend([&**first, &**second]),
            Node::Dock { side, columns, .. } => {
                docks.push((*side, columns.iter().flat_map(|c| &c.groups).flat_map(|g| g.panels.clone()).collect::<Vec<_>>()))
            }
            _ => {}
        }
    }
    assert!(docks.iter().any(|(side, panels)| *side == DockEdge::Start && panels == &["layers"]), "{docks:?} {:?}", layout.floating);
}

/// Legacy `ui.docking` listed where each gesture starts (`hitRects`: tabs, drag bars and the iconic column's icons). The
/// framework's dock has no hit rects, and `inspect` no longer reports them; the same gestures are the controls the
/// AccessKit tree names, which is where a person (and assistive technology) finds them.
#[test]
fn the_docks_gesture_controls_are_named_in_the_accessibility_tree() {
    let h = harness(app(), vec2(1280.0, 800.0));
    let v = crate::panel_docking::inspect(h.state(), &h.ctx);
    assert!(v.get("hitRects").is_none(), "ui.docking reports no hit rects: {v}");
    let tab = tab_rect(&h, "pages");
    let bar = bar_rect(&h, "properties");
    let icon = icon_rect(&h, "stroke");
    assert!(tab.width() > 20.0 && bar.width() >= 24.0 && icon.width() > 20.0, "{tab:?} {bar:?} {icon:?}");
    assert!(bar.y_range().contains(tab.center().y), "the bar is in the tab strip");
    assert!(icon.left() > 640.0, "the iconic column is at the end edge");
}

/// Clicking an icon in the iconic column opens its panel as a flyout on the canvas side; a
/// second click closes it.
#[test]
fn clicking_an_iconic_column_icon_opens_its_flyout() {
    let mut h = harness(app(), vec2(1280.0, 800.0));
    let icon = icon_rect(&h, "swatches");
    click(&mut h, icon.center(), PointerButton::Primary);
    assert_eq!(h.state().ui.docking_flyout.as_deref(), Some("swatches"));
    let tab = tab_rect(&h, "swatches");
    assert!(tab.right() <= icon.left() + 1.0, "the flyout is beside the column, on the canvas side: {tab:?} {icon:?}");
    assert!(showing(h.state(), "swatches"));
    click(&mut h, icon.center(), PointerButton::Primary);
    assert!(h.state().ui.docking_flyout.is_none());
}

/// Auto-Collapse Iconic Panels is off by default, also for preferences saved while it was on by
/// default: working on the canvas leaves an open flyout open.
#[test]
fn a_canvas_click_leaves_an_open_flyout_open() {
    let mut h = harness(app(), vec2(1280.0, 800.0));
    assert!(!h.state().ui.dock_auto_collapse);
    let icon = icon_rect(&h, "swatches");
    click(&mut h, icon.center(), PointerButton::Primary);
    assert_eq!(h.state().ui.docking_flyout.as_deref(), Some("swatches"));
    click(&mut h, egui::pos2(400.0, 400.0), PointerButton::Primary);
    assert_eq!(h.state().ui.docking_flyout.as_deref(), Some("swatches"), "the flyout stays open");
    assert!(showing(h.state(), "swatches"));
    let saved = crate::UiState::from_preferences_json(br#"{"dockAutoCollapse": true}"#).unwrap();
    assert!(!saved.dock_auto_collapse, "the older key is not read");
}

/// Iconic columns paint each panel's icon from its spec (the legacy `DockContent::paint_icon`): every panel names its
/// icon in DesignCraft's SVG set, which paints shapes, and a panel without an icon, the canvas, has none.
#[test]
fn panel_icons_come_from_the_app_icon_set() {
    use super::PanelSpecs as _;
    use craft_ui::primitives::IconSource;
    let specs = super::Specs { language: "en".into(), titles: Vec::new() };
    for (panel, _, icon) in crate::dock::all_panels() {
        let source = specs.spec(&panel.to_string()).icon.map(|spec| spec.source);
        assert_eq!(source, Some(IconSource::Svg(crate::icons::boxed_id(icon))), "{panel}");
    }
    assert!(specs.spec(&CANVAS.to_string()).icon.is_none(), "the canvas has none");
    let pages = specs.spec(&"pages".to_string()).icon.expect("Pages has an icon");
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let painter = ui.ctx().layer_painter(egui::LayerId::background());
        let env = craft_ui_widgets::runtime::env::Env::of(ui);
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(20.0, 20.0));
        craft_ui::primitives::paint_icon(&painter, &env.tokens, craft_ui_widgets::runtime::env::Direction::Ltr, rect, &pages);
    });
    output.textures_delta.clear();
    assert!(!output.shapes.is_empty(), "the Pages icon paints nothing");
}

/// With DesignCraft's title bar under macOS's transparent one, a floating window saved in the
/// title-bar strip is drawn below it, where its title bar can't move the app window.
///
/// The dock area starts below the app bar in the whole window and the framework keeps a window inside its area, so this
/// runs on the whole window (a dock-only harness has no bar, and no strip) and reads where the window's title row is
/// drawn instead of the legacy layer's rect.
#[test]
fn a_floating_window_saved_in_the_title_bar_strip_is_drawn_below_it() {
    let mut app = app();
    app.integrated_titlebar = true;
    app.run("window.panel.float", json!({"panel":"properties"})).unwrap();
    let window = app.ui.docking.as_mut().unwrap().floating.iter_mut().find(|w| w.panels().any(|p| p == "properties")).unwrap();
    window.rect = Rect::from_min_size(pos2(200.0, 0.0), vec2(280.0, 360.0));
    let h = crate::test_window::open(app, vec2(1400.0, 900.0));
    let row = title_rect(&h, tab_named(&h, "Properties"));
    assert!(row.min.y >= crate::chrome::MAC_APP_BAR - 0.5, "{row:?}");
}

/// A floating window stacks groups like a dock column does: a panel docked below another one in the window becomes a
/// group of its own (the legacy window split its tree instead), the divider between the groups drags, and the new size
/// is saved as the group's height (the legacy split saved a ratio).
#[test]
fn a_split_inside_a_floating_window_resizes_and_is_saved() {
    let mut app = app();
    app.run("window.panel.float", json!({"panel":"swatches", "x":300, "y":120, "width":300, "height":500})).unwrap();
    app.run("window.panel.move", json!({"panel":"color", "anchor":"swatches", "zone":"bottom"})).unwrap();
    let window = |app: &DesignApp| app.ui.docking.as_ref().unwrap().floating.iter().find(|w| w.contains("swatches")).cloned().unwrap();
    assert_eq!(window_groups(&window(&app)).into_iter().map(|g| g.panels).collect::<Vec<_>>(), [["swatches"], ["color"]]);
    let mut h = harness(app, vec2(1400.0, 900.0));
    // The first group's height, with its tab strip: from its tab to the next group's tab.
    let stacked = |h: &Harness<'static, DesignApp>| (tab_rect(h, "swatches"), tab_rect(h, "color"));
    let (swatches, color) = stacked(&h);
    let before = color.top() - swatches.top();
    let divider = h
        .query_all_by_role_and_label(Role::Splitter, "Resize panels")
        .map(|node| node.rect())
        .find(|rect| {
            rect.width() > rect.height()
                && rect.x_range().contains(swatches.center().x)
                && rect.center().y > swatches.center().y
                && rect.center().y < color.center().y
        })
        .expect("the window's divider");
    drag(&mut h, divider.center(), divider.center() + vec2(0.0, 60.0));
    let (swatches, color) = stacked(&h);
    let after = color.top() - swatches.top();
    assert!(after > before + 30.0, "{before} -> {after}");
    assert!(window(h.state()).groups()[0].height.is_some(), "the first group's new height is kept in the layout");
    let saved = serde_json::to_vec(&h.state().ui).unwrap();
    let loaded = crate::UiState::from_preferences_json(&saved).unwrap();
    assert_eq!(loaded.docking, h.state().ui.docking);
}

/// The default layout is rebuilt every frame: its floating windows keep their ids, so their
/// native windows aren't opened again each frame.
#[test]
fn default_layout_floats_keep_their_window_ids() {
    let mut app = app();
    app.ui.floating = vec![("swatches".to_string(), [10.0, 20.0])];
    let ids = |app: &DesignApp| default_layout(&app.ui).floating.iter().map(|w| w.id).collect::<Vec<_>>();
    let first = ids(&app);
    assert_eq!(first.len(), 1, "Swatches floats");
    assert_eq!(ids(&app), first);
}

#[test]
fn wayland_keeps_the_floating_character_panel_in_the_main_window() {
    use craft_host::target::{Backend, WindowChrome};
    use craft_ui_widgets::runtime::{env::RootEnv, frame};

    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    crate::framework_transform::install_with(&ctx, WindowChrome::Native, Backend::Wayland);
    frame::set_input(&ctx, frame::FrameInput::new(RootEnv::new()));

    let mut app = app();
    app.run("file.new", json!({})).unwrap();
    app.run("window.panel.float", json!({"panel": "character", "x": 200, "y": 160})).unwrap();
    let language = app.ui.language.clone();
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_context_setup(move |ctx| {
            crate::theme::install_fonts(ctx, &language);
        })
        .with_size(vec2(1280.0, 800.0))
        .build_ui_state(|ui, app| super::show(app, ui), app);
    h.state_mut().run("app.characterPanel", json!({})).unwrap();
    h.run_steps(6);

    assert!(super::native_viewports(h.state(), &h.ctx).is_empty());
    assert!(h.ctx.content_rect().contains(tab_rect(&h, "character").center()));
}

#[test]
fn dialogs_about_and_quick_apply_block_native_floating_windows() {
    let mut app = app();
    assert!(!modal_open(&app));
    app.ui.dialog = Some(crate::dialogs::Dialog::new("newDocument", json!({})));
    assert!(modal_open(&app), "dialog");
    app.ui.dialog = None;
    app.run("help.about", json!({})).unwrap();
    assert!(modal_open(&app), "About");
    app.run("help.about", json!({"open": false})).unwrap();
    assert!(!modal_open(&app));
    app.ui.palette = Some(String::new());
    assert!(modal_open(&app), "Quick Apply");
    app.ui.palette = None;
    assert!(!modal_open(&app));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[allow(clippy::field_reassign_with_default, reason = "OsFile is non-exhaustive: it has no struct expression outside its crate")]
fn a_document_dropped_on_a_floating_panel_window_opens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dropped.designcraft");
    let mut saved = app();
    saved.run("file.new", json!({})).unwrap();
    saved.run("file.save", json!({"path": path})).unwrap();

    let mut app = app();
    assert!(app.session.documents().is_empty());
    // The files the floating panel window's OS window reports dropped: the framework's `OsFile`, by path.
    let mut file = craft_ui::runtime::drag::OsFile::default();
    file.name = "dropped.designcraft".to_owned();
    file.path = Some(path.clone());
    open_window_drops(&mut app, &[file]);
    assert_eq!(app.session.documents().len(), 1, "the dropped document opens");
}

/// Type › Tabs is a float-only panel: it opens as a floating window of the layout of its own, takes no other panel's
/// tab, places itself over the text column it edits, and Dock Panel closes it. It replaces the native egui window
/// `dock::float_only_windows` drew; `panels_float_and_dock` (menus) checks the commands' answers.
#[test]
fn tabs_floats_alone_in_the_layout_takes_no_tab_and_moves_to_its_place() {
    let mut app = app();
    app.run("window.floatPanel", json!({"panel": "tabs", "x": 120, "y": 90})).unwrap();
    let layout = layout_of(&app);
    let window = layout.floating.iter().find(|w| w.contains(&"tabs".to_string())).cloned().expect("Tabs floats");
    assert_eq!(window.panels().cloned().collect::<Vec<_>>(), ["tabs"]);
    assert_eq!([window.rect.min.x, window.rect.min.y], [120.0, 90.0]);
    assert!(valid(&layout), "the layout with Tabs is valid");
    // Another panel cannot join its window as a tab: the float-only rights refuse it.
    let mut tried = layout.clone();
    let into_tabs = super::Target::at("tabs".to_string(), super::DockPlacement::tab(None));
    assert!(apply(&mut tried, Action::move_panel("swatches".to_string(), into_tabs)).is_err());
    // The Tabs panel asks to move over its column (`tabs::PanelState::place`): the next frame takes that place and width.
    app.ui.tabs_panel.place = Some((pos2(300.0, 200.0), 480.0));
    let mut h = harness(app, vec2(1280.0, 800.0));
    h.run_steps(2);
    let rect = super::floating_rect(h.state(), "tabs").expect("still floating");
    assert_eq!((rect.min, rect.width()), (pos2(300.0, 200.0), 480.0));
    assert!(h.state().ui.tabs_panel.place.is_none(), "the request is taken once");
    // Dock Panel closes it: it has no dock place to go back to.
    h.state_mut().run("window.dockPanel", json!({"panel": "tabs"})).unwrap();
    assert!(!layout_of(h.state()).contains(&"tabs".to_string()));
}

/// A Tabs window listed in `UiState::floating` by an earlier version, beside a customized layout, joins the layout.
#[test]
fn a_saved_float_only_entry_joins_a_customized_layout() {
    let mut app = app();
    app.run("window.floatPanel", json!({"panel": "swatches", "x": 50, "y": 60})).unwrap();
    assert!(app.ui.docking.is_some(), "customized");
    app.ui.floating = vec![("tabs".to_string(), [10.0, 20.0])];
    let h = harness(app, vec2(1280.0, 800.0));
    assert!(h.state().ui.floating.is_empty());
    let rect = super::floating_rect(h.state(), "tabs").expect("Tabs joined the layout");
    assert_eq!([rect.min.x, rect.min.y], [10.0, 20.0]);
}

/// Dock Panel on a Tabs window an earlier version listed in `UiState::floating`, before the dock has drawn once: the
/// close takes the window the default layout shows, and the list's entry does not bring it back.
#[test]
fn docking_a_saved_float_only_entry_before_the_first_draw_closes_it() {
    let mut app = app();
    app.ui.floating = vec![("tabs".to_string(), [10.0, 20.0])];
    assert!(app.ui.docking.is_none(), "no custom layout: the default layout floats the entry");
    assert!(super::floating_rect(&app, "tabs").is_some(), "the default layout shows the entry as a window");
    app.run("window.dockPanel", json!({"panel": "tabs"})).unwrap();
    let h = harness(app, vec2(1280.0, 800.0));
    assert!(super::floating_rect(h.state(), "tabs").is_none(), "the closed window does not come back when the dock draws");
    assert!(h.state().ui.floating.is_empty(), "the entry is spent");
}

/// A command for another panel keeps a saved float-only entry floating where it was: the entry joins the layout with the
/// command's own change, and the list empties.
#[test]
fn a_command_for_another_panel_keeps_a_saved_float_only_entry() {
    let mut app = app();
    app.ui.floating = vec![("tabs".to_string(), [10.0, 20.0])];
    app.run("window.panel.float", json!({"panel": "swatches", "x": 50, "y": 60})).unwrap();
    let layout = app.ui.docking.as_ref().expect("customized");
    assert!(layout.floating.iter().any(|window| window.contains(&"tabs".to_string())), "Tabs still floats");
    let rect = super::floating_rect(&app, "tabs").expect("Tabs still floats");
    assert_eq!([rect.min.x, rect.min.y], [10.0, 20.0], "where the entry saved it");
    assert!(app.ui.floating.is_empty(), "the entry joined the layout");
}

/// A command the model refuses leaves a saved float-only entry, and the workspace, as they were: the entry joins only
/// the layout a command commits.
#[test]
fn a_rejected_command_keeps_a_saved_float_only_entry() {
    let mut app = app();
    app.ui.floating = vec![("tabs".to_string(), [10.0, 20.0])];
    let rejected = json!({"action": {"MoveFloating": {"panel": "properties", "rect": [0, 0, -5, 30]}}});
    assert!(app.run("window.panel.layout", rejected).is_err());
    assert!(app.ui.docking.is_none(), "no layout is committed");
    assert_eq!(app.ui.floating, [("tabs".to_string(), [10.0, 20.0])], "the entry still waits to join a layout");
    let h = harness(app, vec2(1280.0, 800.0));
    assert!(super::floating_rect(h.state(), "tabs").is_some(), "Tabs still floats in the default layout");
}

/// A panel's title can change while it is open (the Story Editor's word count): the spec model shows the changing title
/// in place of the panel's name, and the dock gets a new model only when the language or a title changed.
#[test]
fn a_changing_panel_title_makes_a_new_spec_model_only_when_it_changes() {
    use super::PanelSpecs as _;
    let titles = vec![("tabs".to_string(), "Tabs · 3 stops".to_string())];
    let specs = super::specs("en", titles.clone());
    assert!(format!("{:?}", specs.spec(&"tabs".to_string()).label).contains("Tabs · 3 stops"), "the changing title shows");
    assert!(format!("{:?}", specs.spec(&"pages".to_string()).label).contains("Pages"), "other panels keep their names");
    assert!(std::sync::Arc::ptr_eq(&specs, &super::specs("en", titles)), "the same titles keep the same model");
    let changed = super::specs("en", vec![("tabs".to_string(), "Tabs · 4 stops".to_string())]);
    assert!(!std::sync::Arc::ptr_eq(&specs, &changed), "a changed title makes a new model");
    assert!(format!("{:?}", changed.spec(&"tabs".to_string()).label).contains("Tabs · 4 stops"));
    let plain = super::specs("en", Vec::new());
    assert!(!std::sync::Arc::ptr_eq(&changed, &plain), "and so does a title that ends");
    assert!(format!("{:?}", plain.spec(&"tabs".to_string()).label).contains("Tabs"));
}

/// The flyout of a low icon (Attributes, near the bottom of the iconic column) opens whole inside the window: its tab
/// strip and its body, as tall as the panel's content, lie inside the window, and the body is not cut, so the last
/// Attributes check box is inside the flyout. A flyout that would pass the window's bottom below its icon moves up by
/// what it overflows (the framework's `Flyout`), instead of sitting at its icon with only its first line above the
/// window's bottom edge (the visual review's "Attributes panel clipped at the bottom of the window").
///
/// This test used to ask that the tab's top plus `OPEN_PANEL_HEIGHT` fit, from when every flyout asked for that docked
/// height. Flyouts are content-tall now (`FlyoutHeight::Content` in `Specs::spec`); only docked groups keep their
/// `DockHeights`, so the room a flyout needs is what its content measures, and that is what is checked.
#[test]
fn a_low_icons_flyout_opens_with_its_room_inside_the_window() {
    let mut app = app();
    // An object selected, so the panel shows its check boxes (with none it shows one line, "Select an object.").
    app.run("file.new", json!({"width":480,"height":360})).unwrap();
    app.run("frame.create", json!({"rect":[80,70,330,230],"content":"none"})).unwrap();
    app.run("window.panel", json!({"panel": "attributes"})).unwrap();
    assert!(in_iconic_column(&layout_of(&app), "attributes"));
    assert_eq!(app.ui.docking_flyout.as_deref(), Some("attributes"));
    // This harness shows the dock alone over the whole window (no status bar), so the window is the dock's room.
    let size = vec2(1280.0, 900.0);
    let window = Rect::from_min_size(Pos2::ZERO, size);
    let mut h = harness(app, size);
    h.run_steps(2);
    let language = h.state().ui.language.clone();
    let tab = h
        .query_all_by_role_and_label(Role::Tab, crate::i18n::tr(&language, crate::dock::panel_label("attributes")))
        .next()
        .expect("the Attributes tab");
    // The panel's last control: Overprint Gap, at the end of the check boxes' bottom row (`attribute_rows`).
    let last =
        h.query_all_by_role_and_label(Role::CheckBox, crate::i18n::tr(&language, "Overprint Gap")).next().expect("the Overprint Gap check box");
    // The flyout is the nearest node with bounds holding both its tab strip and its body's last control: the flyout's
    // group. (Not every node above them has bounds, and `rect` wants them.)
    let mut holders = Vec::new();
    let mut at = tab.parent();
    while let Some(node) = at {
        holders.push(node.accesskit_node().id());
        at = node.parent();
    }
    let mut at = last.parent();
    let flyout = loop {
        let node = at.expect("the tab and the last control share the flyout");
        if holders.contains(&node.accesskit_node().id()) && node.accesskit_node().bounding_box().is_some() {
            break node.rect();
        }
        at = node.parent();
    };
    // Probe: that node is the flyout beside the column, not the window's root.
    assert!(flyout.width() < size.x / 2.0, "the flyout's node: {flyout:?}");
    assert!(window.expand(0.5).contains_rect(flyout), "the flyout {flyout:?} passes the window {window:?}");
    assert!(flyout.top() <= tab.rect().top() + 0.5, "the flyout {flyout:?} holds its tab strip {:?}", tab.rect());
    let rect = last.rect();
    assert!(flyout.expand(0.5).contains_rect(rect), "the last Attributes control {rect:?} is cut from the flyout {flyout:?}");
}

/// The History flyout is as tall as its rows and footer: with a few states every one shows and the list does not scroll;
/// with more than the window holds it scrolls, and the footer stays inside the window. An open flyout at rest asks for no
/// more frames.
#[test]
fn the_history_flyout_is_as_tall_as_its_states() {
    let size = vec2(1280.0, 900.0);
    // The height from the flyout's tab to the end of its last button, and how far the wheel moves the list.
    let open = |frames: usize| {
        let mut app = app();
        app.run("file.new", json!({"width":480,"height":360})).unwrap();
        for k in 0..frames {
            app.run("frame.create", json!({"rect":[10 + k * 5, 10, 50 + k * 5, 50]})).unwrap();
        }
        app.run("window.panel", json!({"panel": "history"})).unwrap();
        assert_eq!(app.ui.docking_flyout.as_deref(), Some("history"));
        let mut h = harness(app, size);
        h.run_steps(20);
        assert!(h.output().viewport_output.values().all(|view| view.repaint_delay == std::time::Duration::MAX), "{frames} frames: it draws on");
        let last = find(&h, Role::Button, "New Document").expect("the footer's last button");
        assert!(last.bottom() <= size.y, "the footer's {last:?} is inside the window");
        let height = last.bottom() - tab_rect(&h, "history").top();
        let row = |h: &Harness<'static, DesignApp>| h.query_all_by_label("Create Frame").next().expect("a state's row").rect();
        let before = row(&h);
        h.event(Event::PointerMoved(before.center()));
        h.run_steps(2);
        h.event(Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, -200.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        });
        h.run_steps(20);
        (height, before.top() - row(&h).top())
    };
    let (few, more, many) = (open(2), open(8), open(80));
    assert!(few.0 < size.y / 2.0, "a few states make a flyout {} tall", few.0);
    assert!(few.0 < more.0 && more.0 < many.0, "more states make it taller: {few:?}, {more:?}, {many:?}");
    assert_eq!((few.1, more.1), (0.0, 0.0), "lists that fit do not scroll");
    assert!(many.1 > 0.0, "a list longer than the window scrolls");
}

/// The flyout measures its panel before it draws it; the measuring run doesn't use up the announcement of a bad page range.
#[test]
fn the_preflight_flyout_announces_a_page_range_it_does_not_understand() {
    let mut app = essentials();
    app.ui.rail = Some(vec![vec!["preflight".to_string()]]);
    app.run("file.new", json!({})).unwrap();
    app.run("window.panel", json!({"panel": "preflight"})).unwrap();
    assert_eq!(app.ui.docking_flyout.as_deref(), Some("preflight"));
    let mut h = harness(app, vec2(1280.0, 900.0));
    h.run_steps(20);
    assert!(h.state_mut().run("app.preflightPageRange", json!({"text": "abc"})).is_err());
    let said = |h: &Harness<'static, DesignApp>| h.query_by_role_and_label(Role::Status, "Page range not understood: abc").is_some();
    let announced = (0..10).any(|_| {
        h.run_steps(1);
        said(&h)
    });
    assert!(announced);
}

/// A tab group with History in front floats at the same height with a few states as with many: its list fills the window.
#[test]
fn a_floated_history_group_is_as_tall_with_few_states_as_with_many() {
    let height = |frames: usize| {
        let mut app = app();
        app.run("file.new", json!({"width":480,"height":360})).unwrap();
        for k in 0..frames {
            app.run("frame.create", json!({"rect":[10 + k * 5, 10, 50 + k * 5, 50]})).unwrap();
        }
        let below = json!({"MoveGroup": {"panel": "history", "to": {"At": {"anchor": "properties", "placement": {"Group": {"below": true}}}}}});
        app.run("window.panel.layout", json!({"action": below})).unwrap();
        let mut h = harness(app, vec2(1280.0, 800.0));
        let bar = bar_rect(&h, "history");
        drag(&mut h, bar.center(), egui::pos2(400.0, 200.0));
        window_of(&h, "history").height()
    };
    assert_eq!(height(2), height(40));
}

/// The rect of the floating window that holds `panel`.
fn window_of(h: &Harness<'static, DesignApp>, panel: &str) -> Rect {
    let key = panel.to_string();
    layout_of(h.state()).floating.iter().find(|w| w.contains(&key)).map(|w| w.rect).unwrap_or_else(|| panic!("{panel} floats"))
}

/// Window › a panel whose column is collapsed to icons opens its flyout in front of a floating window over that place,
/// as InDesign brings a panel it shows to the front (the leftover Story Editor hid Tags and Scripts); a press on the
/// window brings the window back in front of the flyout.
///
/// Probe: the flyout stands in the floating windows' own order now (the framework's `Flyout`), so the window and the
/// flyout are drawn in one order and the check reads which of them is on top at that point, where it used to read the
/// layer the app switched for the flyout. The outcome is the same: the panel the Window menu just showed is on top.
#[test]
fn a_flyout_the_window_menu_opens_stands_in_front_of_a_floating_window() {
    let mut h = harness(app(), vec2(1280.0, 800.0));
    // Where the Swatches flyout shows its tab.
    h.state_mut().run("window.panel", json!({"panel": "swatches"})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.docking_flyout.as_deref(), Some("swatches"));
    let tab = tab_rect(&h, "swatches");
    h.state_mut().run("window.panel", json!({"panel": "swatches"})).unwrap();
    // The flyout's layer fades out over the theme's open motion (150 ms, nine frames of the harness's 1/60 s), and egui
    // raises a layer only when it was not shown in the pass before (`Area::show`); the framework's reopen resets what the
    // layer remembers but asks no raise. A flyout shown again inside that fade is no first show, so it keeps the place it
    // had below the window: wait the exit out, as Window › Swatches taken after the fade is a fresh open.
    h.run_steps(12);
    assert!(h.state().ui.docking_flyout.is_none());
    // A floating window over that place, reaching well past the flyout's start.
    let at = json!({"panel": "layers", "x": tab.left() - 320.0, "y": tab.top() - 80.0, "width": 420.0, "height": 320.0});
    h.state_mut().run("window.panel.float", at).unwrap();
    h.run_steps(4);
    // Probe: the place asked for starts above the dock (the Swatches flyout opens at the column's top), and the
    // framework draws a floating window clamped into its float bounds while the layout keeps the place asked for
    // (`DockArea`, `FloatingGroup::bounds`). So the press goes to the window's title row where it is drawn, and the
    // window's rect is its layout size with its top at that row.
    let asked = window_of(&h, "layers");
    let row = title_rect(&h, tab_rect(&h, "layers"));
    let window = Rect::from_min_size(pos2(asked.left(), row.top()), asked.size());
    let clear = on_title(row);
    let window_layer = h.ctx.layer_id_at(clear).expect("the window is drawn");
    // Window › Swatches: the flyout opens over the window.
    h.state_mut().run("window.panel", json!({"panel": "swatches"})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.docking_flyout.as_deref(), Some("swatches"));
    let tab = tab_rect(&h, "swatches");
    assert!(window.contains(tab.center()), "the window {window:?} covers the flyout's tab {tab:?}");
    // Probe: far left of the Swatches tab, past the flyout's left edge, so clear of the flyout. With the window drawn at
    // the dock's top its title row can be level with the flyout's tabs, so the distance above the tab no longer counts.
    assert!(clear.x < tab.left() - 240.0, "the press point {clear:?} is clear of the flyout at {tab:?}");
    // Probe: the two areas share the floating windows' order, so the one opened last is the top layer at the tab.
    let top = h.ctx.layer_id_at(tab.center());
    assert!(top.is_some_and(|layer| layer != window_layer), "the Swatches flyout is the top layer at its tab, not the window: {top:?}");
    // A press on the window takes it back to the front; the flyout stays open below it.
    click(&mut h, clear, PointerButton::Primary);
    assert_eq!(h.state().ui.docking_flyout.as_deref(), Some("swatches"), "the flyout stays open");
    assert_eq!(h.ctx.layer_id_at(tab.center()), Some(window_layer), "the window is in front again");
}

/// Window › a floating panel brings its window in front of the floating window over it.
#[test]
fn the_window_menu_brings_a_floating_panels_window_to_the_front() {
    let mut app = app();
    app.run("window.panel.float", json!({"panel": "layers", "x": 200, "y": 160, "width": 320, "height": 300})).unwrap();
    app.run("window.panel.float", json!({"panel": "pages", "x": 360, "y": 220, "width": 320, "height": 300})).unwrap();
    let mut h = harness(app, vec2(1280.0, 800.0));
    let (layers, pages) = (window_of(&h, "layers"), window_of(&h, "pages"));
    let overlap = layers.intersect(pages);
    assert!(overlap.width() > 40.0 && overlap.height() > 40.0, "{layers:?} {pages:?}");
    // Each window's title row, clear of the other window.
    let layers_layer = h.ctx.layer_id_at(pos2(layers.left() + 24.0, layers.top() + 12.0)).expect("Layers is drawn");
    let pages_layer = h.ctx.layer_id_at(pos2(pages.right() - 24.0, pages.top() + 12.0)).expect("Pages is drawn");
    assert_ne!(layers_layer, pages_layer);
    for (panel, layer) in [("pages", pages_layer), ("layers", layers_layer), ("pages", pages_layer)] {
        h.state_mut().run("window.panel", json!({"panel": panel})).unwrap();
        h.run_steps(3);
        assert_eq!(h.ctx.layer_id_at(overlap.center()), Some(layer), "Window › {panel} brings its window to the front");
    }
}

/// The Special Characters panel's menu has List and Grid rows ahead of the dock's own, and the command they run sets the
/// view.
#[test]
fn special_characters_panel_menu_has_list_and_grid() {
    let mut app = app();
    app.run("file.new", json!({})).unwrap();
    // Clear of the toolbox and the Control bar, so the window is drawn where the layout puts it.
    app.run("window.panel.float", json!({"panel": "specialCharacters", "x": 150, "y": 170, "width": 330, "height": 410})).unwrap();
    // The whole window, whose frames hand the framework the app's command catalog the rows are resolved from.
    let mut h = crate::test_window::open(app, vec2(1280.0, 800.0));
    h.run_steps(6);
    let window = floating_windows(&h.state().app).into_iter().next().expect("the floating window").1;
    let opener = h
        .query_all_by_role_and_label(Role::Button, "Panel Menu")
        .map(|node| node.rect())
        .find(|r| window.contains(r.center()))
        .unwrap_or_else(|| panic!("a Panel Menu button in {window:?}: {:?}", named_nodes(&h, "Panel Menu")));
    h.event(Event::PointerMoved(opener.center()));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: opener.center(), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
    assert!(
        shown(&h, "List") && shown(&h, "Grid"),
        "the menu has the view rows: List {:?}; Grid {:?}",
        named_nodes(&h, "List"),
        named_nodes(&h, "Grid")
    );
    // `run_ui` is what the app runs for the row's fired command.
    assert!(!h.state().app.ui.special_characters_grid, "the list is the default view");
    crate::menus::run_ui(&mut h.state_mut().app, "window.specialCharactersView", &json!({"view": "grid"})).unwrap().unwrap();
    assert!(h.state().app.ui.special_characters_grid);
}
/// A window driven as the shipping one is, a frame every 50 ms: the app's input hook runs before each pass (it runs what the framework
/// fired and sets the framework's frame input from the app), and nothing runs after the pass.
///
/// The hook sees the events pushed to the harness's input. Those sent with the harness's own functions (`event`, a node's
/// `focus`) reach a pass behind it, each in a pass of its own.
struct Shipping {
    app: DesignApp,
    ready: bool,
}

fn shipping_window(mut app: DesignApp) -> Harness<'static, Shipping> {
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(true);
    app.install_framework(&ctx);
    let mut h = Harness::builder().with_context(ctx).with_size(vec2(1280.0, 800.0)).with_step_dt(0.05).build_ui_state(
        |ui, w: &mut Shipping| {
            // The builder runs a frame before the texture size can be raised: skip it.
            if w.ready {
                let ctx = ui.ctx().clone();
                w.app.logic(&ctx);
                w.app.ui(ui);
            }
        },
        Shipping { app, ready: false },
    );
    h.input_mut().max_texture_side = Some(8192);
    h.state_mut().ready = true;
    shipping_steps(&mut h, 6);
    h
}

fn shipping_steps(h: &mut Harness<'static, Shipping>, count: usize) {
    for _ in 0..count {
        let mut raw = std::mem::take(h.input_mut());
        let ctx = h.ctx.clone();
        h.state_mut().app.raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
}

/// The node named `name` that is shown (see [`shown`]).
fn shown_node<'a, S>(h: &'a Harness<'static, S>, name: &'a str) -> Option<egui_kittest::Node<'a>> {
    h.query_all_by_label(name).find(|node| {
        if node.accesskit_node().is_hidden() {
            return false;
        }
        let mut at = node.parent();
        while let Some(node) = at {
            if node.accesskit_node().is_hidden() {
                return false;
            }
            at = node.parent();
        }
        true
    })
}

/// The Paragraph panel's menu is the one on its group's tab strip, open or minimized: it lists the panel menu's rows
/// under their own names with their checks, a row picked there sets the paragraph, and the panel's content has no menu
/// button of its own.
#[test]
fn paragraph_panel_menu_is_on_its_tab_strip() {
    use egui::accesskit::Toggled;
    let mut app = app();
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Hello"})).unwrap();
    app.run("selection.set", json!({"ids": [frame["id"]]})).unwrap();
    app.run("window.panel.float", json!({"panel": "paragraph", "x": 150, "y": 170, "width": 300, "height": 380})).unwrap();
    let mut h = shipping_window(app);
    let window = floating_windows(&h.state().app)
        .into_iter()
        .find(|(groups, _)| groups.iter().any(|(panels, _)| panels.iter().any(|p| p == "paragraph")))
        .expect("the Paragraph window")
        .1;
    let composer =
        |h: &mut Harness<'static, Shipping>| crate::panels::text_attrs(&mut h.state_mut().app).expect("text is selected")["para"]["composer"].clone();
    assert_ne!(composer(&mut h), json!("singleLine"));
    let in_window = |h: &Harness<'static, Shipping>, role: Role, name: &str| {
        h.query_all_by_role_and_label(role, name).map(|node| node.rect()).find(|r| window.contains(r.center()))
    };
    assert!(in_window(&h, Role::Button, "Align left").is_some(), "the panel's content is drawn: {:?}", named_nodes(&h, "Align left"));
    assert!(in_window(&h, Role::Button, "Paragraph").is_none(), "no menu button in the panel: {:?}", named_nodes(&h, "Paragraph"));
    let click = |h: &mut Harness<'static, Shipping>, at: Pos2| {
        h.event(Event::PointerMoved(at));
        shipping_steps(h, 1);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            shipping_steps(h, 1);
        }
        shipping_steps(h, 2);
    };
    let open_menu = |h: &mut Harness<'static, Shipping>| {
        let opener = in_window(h, Role::Button, "Panel Menu").unwrap_or_else(|| panic!("a Panel Menu button: {:?}", named_nodes(h, "Panel Menu")));
        click(h, opener.center());
    };
    open_menu(&mut h);
    let row = shown_node(&h, "Single-line Composer")
        .unwrap_or_else(|| panic!("the menu lists the composers: {:?}", named_nodes(&h, "Single-line Composer")));
    assert_eq!(row.accesskit_node().toggled(), Some(Toggled::False));
    let at = row.rect().center();
    click(&mut h, at);
    assert_eq!(composer(&mut h), json!("singleLine"), "the row set the paragraph's composer");
    // A minimized group keeps its menu: the rows keep their names and the composer picked is checked.
    h.state_mut().app.run("window.panel.layout", json!({"action": Action::set_minimized("paragraph".to_string(), true)})).unwrap();
    shipping_steps(&mut h, 4);
    open_menu(&mut h);
    let row = shown_node(&h, "Single-line Composer")
        .unwrap_or_else(|| panic!("the minimized group's menu lists the composers: {:?}", named_nodes(&h, "Single-line Composer")));
    assert_eq!(row.accesskit_node().toggled(), Some(Toggled::True), "the composer in use is checked");
    let convert = shown_node(&h, "Convert Bullets and Numbering to Text").expect("the menu lists Convert Bullets and Numbering to Text");
    assert!(convert.accesskit_node().is_disabled(), "a row the app does not do yet is disabled");
}

/// A column of named icon groups is wide enough to show its longest panel name in full, in a language whose names are
/// longer than English's.
#[test]
fn named_icon_groups_show_their_longest_name_in_full() {
    fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
            egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            _ => {}
        }
    }
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.language = "de".into();
    app.run("window.workspace", json!({"name": "Digital Publishing"})).unwrap();
    let mut h = crate::test_window::open(app, vec2(1440.0, 900.0));
    h.run_steps(4);
    let mut shown = Vec::new();
    for clipped in &h.output().shapes {
        texts(&clipped.shape, &mut shown);
    }
    let longest = crate::i18n::tr("de", "Buttons and Forms");
    assert!(shown.iter().any(|t| t == longest), "{longest} is shown in full: {shown:?}");
}

/// A key as the window gives it: the press, the text it types, the release.
fn type_key(h: &mut Harness<'static, Shipping>, key: egui::Key, text: Option<&str>) {
    type_chord(h, Modifiers::NONE, key, text);
}

fn type_chord(h: &mut Harness<'static, Shipping>, modifiers: Modifiers, key: egui::Key, text: Option<&str>) {
    let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
    h.input_mut().events.push(event(true));
    if let Some(text) = text {
        h.input_mut().events.push(Event::Text(text.to_owned()));
    }
    shipping_steps(h, 2);
    h.input_mut().events.push(event(false));
    shipping_steps(h, 1);
}

/// A window with "Words" selected by the Type tool and `panel` open as the flyout of its icon.
fn typing_beside_a_flyout(panel: &str) -> (Harness<'static, Shipping>, designcraft_doc::StoryId) {
    typing_beside_icons(&[&[panel]])
}

/// A window with "Words" selected by the Type tool and a column of icons, the first panel of which is open as a flyout.
/// The other panels and the Control bar are closed: a frame of the whole window takes several times as long.
fn typing_beside_icons(groups: &[&[&str]]) -> (Harness<'static, Shipping>, designcraft_doc::StoryId) {
    let panel = groups[0][0];
    let mut app = essentials();
    app.ui.rail = Some(groups.iter().map(|group| group.iter().map(ToString::to_string).collect()).collect());
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Words"})).unwrap();
    for name in ["Alpha", "Beta"] {
        app.run("style.paragraph.create", json!({"name": name})).unwrap();
    }
    app.run("tool.select", json!({"tool": "type"})).unwrap();
    app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 5})).unwrap();
    app.run("window.panel", json!({"panel": panel})).unwrap();
    for other in ["properties", "pages", "links", "layers"] {
        app.run("window.panel.close", json!({"panel": other})).unwrap();
    }
    app.ui.control_bar = false;
    assert!(in_iconic_column(&layout_of(&app), panel));
    assert_eq!(app.ui.docking_flyout.as_deref(), Some(panel));
    (shipping_window(app), designcraft_doc::StoryId(frame["story"].as_u64().unwrap()))
}

fn story_text(h: &Harness<'static, Shipping>, story: designcraft_doc::StoryId) -> String {
    h.state().app.session.doc().unwrap().doc.story(story).unwrap().text.to_string()
}

/// A click of the mouse at `at`.
fn click_at(h: &mut Harness<'static, Shipping>, at: Pos2) {
    click_with(h, PointerButton::Primary, at);
}

fn click_with(h: &mut Harness<'static, Shipping>, button: PointerButton, at: Pos2) {
    h.input_mut().events.push(Event::PointerMoved(at));
    shipping_steps(h, 1);
    for pressed in [true, false] {
        h.input_mut().events.push(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        shipping_steps(h, 2);
    }
}

/// Whether the focus is in the open flyout.
fn in_flyout(h: &Harness<'static, Shipping>) -> bool {
    let flyouts = craft_ui::runtime::overlay::open_popups(&h.ctx);
    flyouts.iter().any(|(layer, ..)| craft_ui::runtime::focus::focus_in_scope(&h.ctx, *layer) == Some(true))
}

/// Goes to a control of the open flyout with the keyboard alone: F6 to the panel, Tab to the control whose node `is`.
fn reach(h: &mut Harness<'static, Shipping>, what: &str, is: fn(&egui::accesskit::Role, &str) -> bool) {
    let there = |h: &Harness<'static, Shipping>| {
        h.query_all_by(|node| node.is_focused()).any(|node| is(&node.accesskit_node().role(), &node.accesskit_node().label().unwrap_or_default()))
    };
    let mut way = Vec::new();
    for _ in 0..6 {
        type_key(h, egui::Key::F6, None);
        for _ in 0..16 {
            let focused = h.query_all_by(|node| node.is_focused()).next().map(|node| (node.accesskit_node().role(), node.accesskit_node().label()));
            way.push(format!("{focused:?}, flyout {:?}", flyout(h)));
            if !in_flyout(h) {
                break;
            }
            if there(h) {
                // The focus stays past the time a click takes to settle.
                shipping_steps(h, 12);
                assert!(there(h), "{what} keeps the focus the keyboard gave it");
                return;
            }
            type_key(h, egui::Key::Tab, None);
        }
    }
    panic!("F6 and Tab reach {what}; they went over:\n{}", way.join("\n"));
}

/// A kind of control in a docked panel.
struct Control {
    what: &'static str,
    panel: &'static str,
    /// Where the mouse clicks it.
    at: fn(&Harness<'static, Shipping>) -> Pos2,
    /// Whether the node with this role and name is the control, when it has the focus.
    is: fn(&Role, &str) -> bool,
    /// The keys that make it act, and the text each types.
    keys: &'static [(egui::Key, Option<&'static str>)],
    /// What the key changes.
    state: fn(&Harness<'static, Shipping>) -> String,
}

/// The middle of the control of `role` named `name`: in the open flyout, or beside the canvas when none is open.
fn center(h: &Harness<'static, Shipping>, role: Role, name: &str) -> Pos2 {
    let beside = Rect::everything_right_of(h.state().app.canvas_rect.expect("the canvas").right());
    let panels = craft_ui::runtime::overlay::open_popups(&h.ctx).first().map_or(beside, |(_, _, rect)| *rect);
    let at = h.query_all_by_role_and_label(role, name).map(|node| node.rect().center()).find(|at| panels.contains(*at));
    at.unwrap_or_else(|| panic!("no {name} in {panels:?}: {:?}", named_nodes(h, name)))
}

fn optical_margins(h: &Harness<'static, Shipping>) -> String {
    format!("{:?}", h.state().app.session.doc().unwrap().doc.stories.iter().map(|(_, story)| story.optical_margin.on).collect::<Vec<_>>())
}

const CONTROLS: &[Control] = &[
    Control {
        what: "a list row",
        panel: "paragraphStyles",
        at: |h| center(h, Role::TreeItem, "Beta"),
        is: |role, _| matches!(role, Role::List | Role::Tree | Role::TreeItem),
        keys: &[(egui::Key::ArrowDown, None)],
        state: |h| {
            let rows = h.query_all_by_role(Role::TreeItem);
            format!(
                "{:?}",
                rows.filter(|row| row.accesskit_node().is_selected() == Some(true)).map(|row| row.accesskit_node().label()).collect::<Vec<_>>()
            )
        },
    },
    Control {
        what: "a check box",
        panel: "story",
        at: |h| center(h, Role::CheckBox, "Optical Margin Alignment"),
        is: |role, name| *role == Role::CheckBox && name == "Optical Margin Alignment",
        keys: &[(egui::Key::Space, Some(" "))],
        state: optical_margins,
    },
    Control {
        what: "a button",
        panel: "paragraph",
        at: |h| center(h, Role::Button, "Align center"),
        is: |role, name| *role == Role::Button && name == "Align center",
        keys: &[(egui::Key::Space, Some(" "))],
        state: |h| {
            let doc = &h.state().app.session.doc().unwrap().doc;
            format!("{:?}", doc.stories.iter().map(|(_, story)| story.paras.clone()).collect::<Vec<_>>())
        },
    },
    Control {
        what: "a segmented control",
        panel: "color",
        at: |h| center(h, Role::RadioButton, "Wheel"),
        is: |role, name| *role == Role::RadioButton && name == "Spectrum",
        keys: &[(egui::Key::ArrowRight, None), (egui::Key::Space, Some(" "))],
        state: |h| h.state().app.ui.color_panel_wheel.to_string(),
    },
    Control {
        what: "a control drawn with egui alone",
        panel: "history",
        at: |h| {
            let strip = find(h, Role::Tab, "History").expect("the History tab");
            let mut rows = h.query_all_by_role(Role::Button).filter(|row| row.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True));
            rows.find(|row| row.rect().x_range().contains(strip.center().x) && row.rect().top() > strip.bottom())
                .expect("the current state's row")
                .rect()
                .center()
        },
        is: |role, name| *role == Role::Button && name == "Step Backward",
        keys: &[(egui::Key::Enter, None)],
        state: optical_margins,
    },
];

/// What the mouse does in a docked panel.
#[derive(Clone, Copy)]
enum Use {
    /// One click there.
    Click(fn(&Harness<'static, Shipping>) -> Pos2),
    /// A list that the first opens, and a click on its entry at the second; the next key comes in the very next frame.
    Pick(fn(&mut Harness<'static, Shipping>), fn(&Harness<'static, Shipping>) -> Pos2),
    /// A list that the first opens, and a key that closes it; the next key comes in the very next frame.
    Close(fn(&mut Harness<'static, Shipping>), egui::Key),
    /// More than a click, up to the key or click that ends it.
    Act(fn(&mut Harness<'static, Shipping>)),
}

/// A use of a docked panel with the mouse.
struct MouseUse {
    what: &'static str,
    panel: &'static str,
    does: Use,
}

/// The menu of the row Beta, opened by a right-click.
fn open_row_menu(h: &mut Harness<'static, Shipping>) {
    let at = center(h, Role::TreeItem, "Beta");
    click_with(h, PointerButton::Secondary, at);
    shipping_steps(h, 5);
    assert!(h.query_all_by_role(Role::MenuItem).count() > 2, "the row's menu is open");
}

fn open_color_modes(h: &mut Harness<'static, Shipping>) {
    let at = center(h, Role::ComboBox, "Color Mode");
    click_at(h, at);
    shipping_steps(h, 5);
}

fn color_mode(h: &Harness<'static, Shipping>) -> Option<String> {
    h.query_all_by_role_and_label(Role::ComboBox, "Color Mode").next().and_then(|node| node.accesskit_node().value())
}

/// An entry of the open list of color modes that is not the mode in use.
fn other_color_mode(h: &Harness<'static, Shipping>) -> Pos2 {
    let mode = color_mode(h);
    let entry = h.query_all_by_role(Role::ListBoxOption).find(|node| node.accesskit_node().label() != mode);
    entry.unwrap_or_else(|| panic!("an entry other than {mode:?}")).rect().center()
}

/// A click whose next key comes in the frame after its release.
fn pick_at(h: &mut Harness<'static, Shipping>, at: Pos2) {
    h.input_mut().events.push(Event::PointerMoved(at));
    shipping_steps(h, 1);
    for pressed in [true, false] {
        h.input_mut().events.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        shipping_steps(h, 1);
    }
}

/// A key pressed and released in one frame, the next key following in the frame after it.
fn tap(h: &mut Harness<'static, Shipping>, key: egui::Key) {
    for pressed in [true, false] {
        h.input_mut().events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
    }
    shipping_steps(h, 1);
}

/// The name of the swatch `name` in its row.
fn swatch(h: &Harness<'static, Shipping>, name: &str) -> Pos2 {
    let row = h.query_all_by(|node| node.label().is_some_and(|label| crate::panels::swatches::names_swatch(&label, name))).next();
    row.expect("the swatch's row").rect().left_center() + vec2(40.0, 0.0)
}

const MOUSE_USES: &[MouseUse] = &[
    MouseUse { what: "a click on a row that a slow second click renames", panel: "swatches", does: Use::Click(|h| swatch(h, "[Black]")) },
    MouseUse {
        what: "the menu of such a row, closed by Escape",
        panel: "swatches",
        does: Use::Act(|h| {
            let at = swatch(h, "[Black]");
            click_with(h, PointerButton::Secondary, at);
            shipping_steps(h, 5);
            assert!(h.query_all_by_role(Role::MenuItem).count() > 2, "the row's menu is open");
            type_key(h, egui::Key::Escape, None);
        }),
    },
    MouseUse { what: "a right-click whose menu Escape closes", panel: "paragraphStyles", does: Use::Close(open_row_menu, egui::Key::Escape) },
    MouseUse {
        what: "a menu row picked with the mouse",
        panel: "paragraphStyles",
        does: Use::Pick(open_row_menu, |h| h.get_by_role_and_label(Role::MenuItem, "Apply \"Beta\"").rect().center()),
    },
    MouseUse {
        what: "a menu row picked after a screen reader scrolled the list",
        panel: "paragraphStyles",
        does: Use::Act(|h| {
            let row = center(h, Role::TreeItem, "Beta");
            open_row_menu(h);
            assist(h, egui::accesskit::Action::ScrollIntoView, Role::TreeItem, "Beta", row);
            let at = h.get_by_role_and_label(Role::MenuItem, "Apply \"Beta\"").rect().center();
            click_at(h, at);
        }),
    },
    MouseUse { what: "a drop-down whose entry the mouse picks", panel: "color", does: Use::Pick(open_color_modes, other_color_mode) },
    MouseUse {
        what: "a Tab while the button is held on a check box",
        panel: "story",
        does: Use::Act(|h| {
            let at = center(h, Role::CheckBox, "Optical Margin Alignment");
            h.input_mut().events.push(Event::PointerMoved(at));
            shipping_steps(h, 1);
            h.input_mut().events.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
            shipping_steps(h, 2);
            type_key(h, egui::Key::Tab, None);
            h.input_mut().events.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
            shipping_steps(h, 2);
        }),
    },
    MouseUse {
        what: "a menu row picked with the keyboard",
        panel: "paragraphStyles",
        does: Use::Close(
            |h| {
                open_row_menu(h);
                let on = |h: &Harness<'static, Shipping>| {
                    h.query_all_by(|node| node.is_focused()).any(|node| node.accesskit_node().label().is_some_and(|label| label == "Apply \"Beta\""))
                };
                for _ in 0..8 {
                    if !on(h) {
                        type_key(h, egui::Key::ArrowDown, None);
                    }
                }
                assert!(on(h), "the arrows reach the row");
            },
            egui::Key::Enter,
        ),
    },
    MouseUse {
        what: "a drop-down whose entry the keyboard picks",
        panel: "color",
        does: Use::Act(|h| {
            let before = color_mode(h);
            open_color_modes(h);
            // The last entry leads on to none.
            type_key(h, egui::Key::ArrowDown, None);
            type_key(h, egui::Key::Enter, None);
            if color_mode(h) == before {
                open_color_modes(h);
                type_key(h, egui::Key::ArrowUp, None);
                type_key(h, egui::Key::Enter, None);
            }
            assert_ne!(color_mode(h), before, "the keyboard picks a mode");
        }),
    },
    MouseUse { what: "a drop-down that Escape closes", panel: "color", does: Use::Close(open_color_modes, egui::Key::Escape) },
    MouseUse {
        what: "a dialog used and closed with the keyboard",
        panel: "paragraphStyles",
        does: Use::Act(|h| {
            let at = center(h, Role::TreeItem, "Beta");
            h.input_mut().events.push(Event::PointerMoved(at));
            for pressed in [true, false, true, false] {
                h.input_mut().events.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
                shipping_steps(h, 1);
            }
            shipping_steps(h, 5);
            assert!(h.state().app.ui.dialog.is_some(), "a double-click opens the style's options");
            for key in [egui::Key::Tab, egui::Key::Tab, egui::Key::Escape] {
                type_key(h, key, None);
            }
            assert!(h.state().app.ui.dialog.is_none(), "Escape closes them");
        }),
    },
    MouseUse {
        what: "a field left for a row",
        panel: "story",
        does: Use::Act(|h| {
            h.state_mut().app.run("story.options", json!({"opticalMargin": true})).unwrap();
            shipping_steps(h, 2);
            let field =
                h.query_all_by_label("Optical Margin Size").find(|node| is_field(&node.accesskit_node().role())).map(|node| node.rect().center());
            click_at(h, field.expect("the size field"));
            assert!(in_a_field(h));
            let at = center(h, Role::CheckBox, "Optical Margin Alignment");
            click_at(h, at);
        }),
    },
    MouseUse {
        what: "the panel's menu, closed by Escape",
        panel: "paragraphStyles",
        does: Use::Act(|h| {
            let at = center(h, Role::Button, "Panel Menu");
            click_at(h, at);
            shipping_steps(h, 5);
            assert!(h.query_all_by_role(Role::MenuItem).count() > 2, "the panel's menu is open");
            type_key(h, egui::Key::Escape, None);
        }),
    },
    MouseUse {
        what: "a drop-down left with Tab",
        panel: "color",
        does: Use::Act(|h| {
            open_color_modes(h);
            type_key(h, egui::Key::Tab, None);
        }),
    },
];

/// What a key does to the text that is edited.
struct Typed {
    key: &'static str,
    press: fn(&mut Harness<'static, Shipping>),
    /// Whether it did, given the text and the number of undo steps before.
    reached: fn(&mut Harness<'static, Shipping>, &str, usize) -> bool,
}

const TYPED: &[Typed] = &[
    Typed { key: "Tab", press: |h| type_key(h, egui::Key::Tab, None), reached: |_, text, _| text == "\t" },
    Typed { key: "Delete", press: |h| type_key(h, egui::Key::Delete, None), reached: |_, text, _| text.is_empty() },
    Typed { key: "Backspace", press: |h| type_key(h, egui::Key::Backspace, None), reached: |_, text, _| text.is_empty() },
    Typed { key: "typing", press: |h| type_key(h, egui::Key::A, Some("a")), reached: |_, text, _| text == "a" },
    Typed { key: "Space", press: |h| type_key(h, egui::Key::Space, Some(" ")), reached: |_, text, _| text == " " },
    Typed { key: "Enter", press: |h| type_key(h, egui::Key::Enter, None), reached: |_, text, _| !text.is_empty() && text.trim().is_empty() },
    Typed {
        key: "an arrow",
        press: |h| type_key(h, egui::Key::ArrowLeft, None),
        reached: |h, text, _| text == "Words" && h.state().app.session.active().unwrap().selection.text.is_some_and(|t| t.is_caret()),
    },
    Typed { key: "Escape", press: |h| type_key(h, egui::Key::Escape, None), reached: |h, _, _| !h.state_mut().app.session.wants_text() },
    Typed {
        key: "Copy",
        press: |h| {
            h.input_mut().events.push(Event::Copy);
            shipping_steps(h, 1);
        },
        reached: |h, text, _| text == "Words" && h.state().app.session.text_clipboard.is_some(),
    },
    Typed {
        key: "Cut",
        press: |h| {
            h.input_mut().events.push(Event::Cut);
            shipping_steps(h, 1);
        },
        reached: |_, text, _| text.is_empty(),
    },
    Typed {
        key: "Paste",
        press: |h| {
            h.input_mut().events.push(Event::Paste("pasted".into()));
            shipping_steps(h, 1);
        },
        reached: |_, text, _| text == "pasted",
    },
    Typed { key: "Undo", press: |h| type_chord(h, Modifiers::COMMAND, egui::Key::Z, None), reached: |h, _, steps| undo_steps(h) + 1 == steps },
    Typed {
        key: "an input method",
        press: |h| {
            h.input_mut().events.push(Event::Ime(egui::ImeEvent::Preedit { text: "ni".into(), active_range_chars: None }));
            shipping_steps(h, 1);
            h.input_mut().events.push(Event::Ime(egui::ImeEvent::Commit("\u{306b}".into())));
            shipping_steps(h, 1);
        },
        reached: |_, text, _| text == "\u{306b}",
    },
];

fn undo_steps(h: &Harness<'static, Shipping>) -> usize {
    h.state().app.session.doc().unwrap().history.undo.len()
}

/// Where a docked panel shows, and how it got there.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shows {
    FlyoutByCommand,
    FlyoutByIcon,
    Expanded,
}

fn flyout<'a>(h: &'a Harness<'static, Shipping>) -> Option<&'a str> {
    h.state().app.ui.docking_flyout.as_deref()
}

fn close_flyout(h: &mut Harness<'static, Shipping>) {
    h.state_mut().app.ui.docking_flyout = None;
    shipping_steps(h, 5);
}

/// The middle of the icon of `panel` in its collapsed column.
fn icon(h: &Harness<'static, Shipping>, panel: &str) -> Pos2 {
    let name = crate::dock::panel_label(panel);
    let beside = Rect::everything_right_of(h.state().app.canvas_rect.expect("the canvas").right());
    let flyouts = craft_ui::runtime::overlay::open_popups(&h.ctx);
    let mut icons = h.query_all_by_role_and_label(Role::Button, name).map(|node| node.rect().center());
    icons.find(|at| beside.contains(*at) && !flyouts.iter().any(|(_, _, rect)| rect.contains(*at))).unwrap_or_else(|| panic!("the icon of {name}"))
}

/// Opens the flyout of `panel`, or closes the open one, as `shows` says.
fn toggle_flyout(h: &mut Harness<'static, Shipping>, shows: Shows, panel: &str) {
    if shows == Shows::FlyoutByIcon {
        let at = icon(h, panel);
        click_at(h, at);
    } else {
        h.state_mut().app.run("window.panel", json!({"panel": panel})).unwrap();
    }
    shipping_steps(h, 4);
}

/// Selects the text "Words", alone in its story, with the Type tool.
fn select_words(h: &mut Harness<'static, Shipping>, story: designcraft_doc::StoryId) {
    let all = story_text(h, story).len();
    let app = &mut h.state_mut().app;
    app.run("tool.select", json!({"tool": "type"})).unwrap();
    app.run("text.select", json!({"story": story.0, "anchor": 0, "focus": all})).unwrap();
    app.run("text.insert", json!({"text": "Words"})).unwrap();
    app.run("text.select", json!({"story": story.0, "anchor": 0, "focus": 5})).unwrap();
    app.session.text_clipboard = None;
    shipping_steps(h, 2);
}

/// Shows `panel` as `place` says, with "Words" selected.
fn prepare(h: &mut Harness<'static, Shipping>, story: designcraft_doc::StoryId, panel: &str, (shows, auto_collapse): (Shows, bool)) {
    let app = &mut h.state_mut().app;
    app.ui.dock_auto_collapse = auto_collapse;
    let expanded = shows == Shows::Expanded;
    if in_iconic_column(&layout_of(app), panel) == expanded {
        app.run("window.panel.layout", json!({"action": Action::set_iconic(panel.to_owned(), !expanded)})).unwrap();
        app.ui.docking_flyout = None;
        shipping_steps(h, 2);
    }
    select_words(h, story);
    if !expanded && flyout(h).is_none() {
        toggle_flyout(h, shows, panel);
        assert_eq!(flyout(h), Some(panel), "{shows:?}");
    }
}

/// The uses that every key follows.
#[derive(Clone, Copy, PartialEq)]
enum Every {
    Click,
    Pick,
}

/// The rule of `canvas::panel_focus` over every use of the mouse in a docked panel that shows as `place` says: the next key
/// goes to the text that is edited, and an open flyout stays open.
///
/// Every key follows the uses that `every` names: after a click they come straight away or once the time of a double-click
/// has passed (the keys take turns), after a pick in the very next frame. `next` follows the other uses: in the very next
/// frame where the use says so, else two frames later.
fn keys_go_to_the_text(place: (Shows, bool), next: &str, every: Option<Every>) {
    let mut uses: Vec<(&str, &str, Use)> = CONTROLS.iter().map(|control| (control.what, control.panel, Use::Click(control.at))).collect();
    uses.extend(MOUSE_USES.iter().map(|each| (each.what, each.panel, each.does)));
    let panels: std::collections::BTreeSet<&str> = uses.iter().map(|(_, panel, _)| *panel).collect();
    let first = uses[0].0;
    let next = TYPED.iter().find(|typed| typed.key == next).expect("a key");
    let mut failed = Vec::new();
    for panel in panels {
        let open = || {
            let (mut h, story) = typing_beside_a_flyout(panel);
            close_flyout(&mut h);
            (h, story)
        };
        let (mut h, mut story) = open();
        for (what, _, does) in uses.iter().filter(|(_, of, _)| *of == panel) {
            let at_once = matches!(does, Use::Pick(..) | Use::Close(..));
            let keys: Vec<(&Typed, usize)> = if every == Some(Every::Click) && *what == first {
                let wait = |nth: usize| if nth.is_multiple_of(2) { 0 } else { 8 };
                TYPED.iter().enumerate().map(|(nth, typed)| (typed, wait(nth))).collect()
            } else if every == Some(Every::Pick) && matches!(does, Use::Pick(..)) {
                TYPED.iter().map(|typed| (typed, 0)).collect()
            } else {
                vec![(next, if at_once { 0 } else { 2 })]
            };
            for (typed, wait) in keys {
                prepare(&mut h, story, panel, place);
                match does {
                    Use::Click(at) => {
                        let at = at(&h);
                        click_at(&mut h, at);
                    }
                    Use::Pick(list, entry) => {
                        list(&mut h);
                        let at = entry(&h);
                        pick_at(&mut h, at);
                    }
                    Use::Close(list, key) => {
                        list(&mut h);
                        tap(&mut h, *key);
                    }
                    Use::Act(act) => act(&mut h),
                }
                shipping_steps(&mut h, wait);
                let (key, steps) = (typed.key, undo_steps(&h));
                (typed.press)(&mut h);
                shipping_steps(&mut h, if at_once { 2 } else { 0 });
                let text = story_text(&h, story);
                let shown = place.0 == Shows::Expanded || flyout(&h) == Some(panel);
                if !(typed.reached)(&mut h, &text, steps) || !shown {
                    failed.push(format!("{key} {wait} frames after {what}: {text:?}, the panel open: {shown}"));
                    // A key that went elsewhere may have left a menu, a dialog or a name open.
                    (h, story) = open();
                }
            }
        }
    }
    assert!(failed.is_empty(), "{place:?}: {} keys went elsewhere:\n{}", failed.len(), failed.join("\n"));
}

#[test]
fn every_key_goes_to_the_text_after_any_mouse_use_of_a_flyout() {
    keys_go_to_the_text((Shows::FlyoutByCommand, false), "Tab", Some(Every::Click));
}

#[test]
fn every_key_goes_to_the_text_after_any_mouse_use_of_an_auto_collapse_flyout() {
    keys_go_to_the_text((Shows::FlyoutByCommand, true), "Tab", Some(Every::Pick));
}

#[test]
fn a_key_goes_to_the_text_after_any_mouse_use_of_an_auto_collapse_flyout_its_icon_opened() {
    keys_go_to_the_text((Shows::FlyoutByIcon, true), "Delete", None);
}

#[test]
fn a_key_goes_to_the_text_after_any_mouse_use_of_an_expanded_panel() {
    keys_go_to_the_text((Shows::Expanded, true), "Delete", Some(Every::Pick));
}

/// While text is edited, a control of a docked panel reached with the keyboard gets its key, and the text none of it. With
/// Auto-Collapse Iconic Panels, Escape closes the flyout, and the text has the keyboard again.
#[test]
fn a_control_reached_by_keyboard_gets_its_key_while_text_is_edited() {
    for control in CONTROLS {
        let what = control.what;
        for auto_collapse in [false, true] {
            let (mut h, story) = typing_beside_a_flyout(control.panel);
            let app = &mut h.state_mut().app;
            app.ui.dock_auto_collapse = auto_collapse;
            app.run("story.options", json!({"opticalMargin": true})).unwrap();
            shipping_steps(&mut h, 3);
            reach(&mut h, what, control.is);
            assert_eq!(story_text(&h, story), "Words", "the way to {what} types nothing");
            let before = (control.state)(&h);
            for (key, text) in control.keys {
                type_key(&mut h, *key, *text);
            }
            assert_ne!((control.state)(&h), before, "{what} gets its key, Auto-Collapse {auto_collapse}");
            assert_eq!(story_text(&h, story), "Words", "the key of {what} types nothing");
            assert_eq!(flyout(&h), Some(control.panel), "Auto-Collapse {auto_collapse}");
            if auto_collapse {
                // The first Escape in a list clears its selection.
                for _ in 0..2 {
                    if flyout(&h).is_some() {
                        type_key(&mut h, egui::Key::Escape, None);
                    }
                }
                assert_eq!(flyout(&h), None, "Escape on {what} closes the flyout");
                // Step Backward took the caret too.
                select_words(&mut h, story);
                type_key(&mut h, egui::Key::Tab, None);
                assert_eq!(story_text(&h, story), "\t", "Tab goes to the text after Escape on {what}");
            }
        }
    }
}

fn is_field(role: &Role) -> bool {
    matches!(role, Role::TextInput | Role::SpinButton | Role::NumberInput)
}

/// Whether a text or number field has the focus.
fn in_a_field(h: &Harness<'static, Shipping>) -> bool {
    h.query_all_by(|node| node.is_focused()).any(|node| is_field(&node.accesskit_node().role()))
}

/// A clicked number field takes the typing.
#[test]
fn a_clicked_field_in_a_panel_takes_the_typing() {
    use egui::Key;
    let (mut h, story) = typing_beside_a_flyout("story");
    let field = h
        .query_all_by_label("Optical Margin Size")
        .find(|node| is_field(&node.accesskit_node().role()))
        .unwrap_or_else(|| panic!("no size field: {:?}", named_nodes(&h, "Optical Margin Size")))
        .rect()
        .center();
    h.state_mut().app.run("story.options", json!({"opticalMargin": true})).unwrap();
    shipping_steps(&mut h, 2);
    click_at(&mut h, field);
    shipping_steps(&mut h, 40);
    assert!(in_a_field(&h), "the clicked field keeps the focus");
    type_key(&mut h, Key::Num9, Some("9"));
    assert_eq!(story_text(&h, story), "Words", "its typing stays out of the text");
}

/// A second, slow click on a swatch renames it while text is edited; after Enter typing goes on in the text.
#[test]
fn a_slow_second_click_renames_a_row_while_text_is_edited() {
    use egui::Key;
    let (mut h, story) = typing_beside_a_flyout("swatches");
    h.state_mut().app.run("swatch.create", json!({"name": "Brand", "color": {"c": 14, "m": 8, "y": 95, "k": 0}})).unwrap();
    shipping_steps(&mut h, 2);
    let name = swatch(&h, "Brand");
    for _ in 0..2 {
        click_at(&mut h, name);
        shipping_steps(&mut h, 40);
    }
    assert!(in_a_field(&h), "the second click opens the name");
    h.input_mut().events.push(Event::Text("Lemon".into()));
    shipping_steps(&mut h, 1);
    type_key(&mut h, Key::Enter, None);
    assert!(h.state().app.session.doc().unwrap().doc.swatch("Lemon").is_some(), "Enter renames the swatch");
    type_key(&mut h, Key::A, Some("a"));
    assert_eq!(story_text(&h, story), "a", "typing goes on after the rename");
}

/// A flyout opens beside the text, which keeps the keyboard: by its icon and by command, with Auto-Collapse Iconic Panels
/// off and on. Another tab of it, a second flyout and closing it leave the keyboard to the text too.
#[test]
fn an_opened_flyout_leaves_the_keyboard_to_the_text() {
    let (mut h, story) = typing_beside_icons(&[&["paragraphStyles", "swatches"], &["story"]]);
    for (shows, auto_collapse) in
        [(Shows::FlyoutByCommand, false), (Shows::FlyoutByCommand, true), (Shows::FlyoutByIcon, false), (Shows::FlyoutByIcon, true)]
    {
        let place = (shows, auto_collapse);
        close_flyout(&mut h);
        let typed = |h: &mut Harness<'static, Shipping>, when: &str, open: Option<&str>| {
            type_key(h, egui::Key::Tab, None);
            assert_eq!(story_text(h, story), "\t", "{place:?}: Tab goes to the text after {when}");
            assert_eq!(flyout(h), open, "{place:?}: the flyout after {when}");
            select_words(h, story);
        };
        prepare(&mut h, story, "paragraphStyles", place);
        typed(&mut h, "it opened", Some("paragraphStyles"));
        let at = center(&h, Role::TreeItem, "Alpha");
        click_at(&mut h, at);
        typed(&mut h, "a click in it", Some("paragraphStyles"));
        let at = center(&h, Role::Tab, "Swatches");
        click_at(&mut h, at);
        typed(&mut h, "a click on its other tab", Some("swatches"));
        toggle_flyout(&mut h, shows, "story");
        typed(&mut h, "a second flyout opened", Some("story"));
        let at = center(&h, Role::CheckBox, "Optical Margin Alignment");
        click_at(&mut h, at);
        typed(&mut h, "a click in the second", Some("story"));
        toggle_flyout(&mut h, shows, "story");
        typed(&mut h, "it closed the way it opened", None);
        if auto_collapse {
            toggle_flyout(&mut h, shows, "story");
            let at = center(&h, Role::CheckBox, "Optical Margin Alignment");
            click_at(&mut h, at);
            click_page(&mut h);
            typed(&mut h, "a press on the page closed it", None);
        }
    }
}

/// A floating panel keeps the keyboard that the mouse gave it, by a click or a pick in its menu or drop-down, in front of an
/// open flyout too. A flyout in front of it leaves the keyboard to the text. The test window draws the floating panel inside
/// the main window.
#[test]
fn a_floating_panel_used_with_the_mouse_keeps_the_keyboard() {
    let uses: [(&str, &str, fn(&mut Harness<'static, Shipping>, Rect, Rect)); 3] = [
        ("paragraphStyles", "a click on a row", |h, window, behind| {
            let at = in_rect(h, window.intersect(behind), Role::TreeItem, "Alpha");
            click_at(h, at);
        }),
        ("paragraphStyles", "a pick in a row's menu", |h, window, behind| {
            let at = in_rect(h, window.intersect(behind), Role::TreeItem, "Beta");
            click_with(h, PointerButton::Secondary, at);
            shipping_steps(h, 5);
            let at = h.get_by_role_and_label(Role::MenuItem, "Apply \"Beta\"").rect().center();
            click_at(h, at);
        }),
        ("color", "a pick in a drop-down", |h, window, behind| {
            let at = in_rect(h, window.intersect(behind), Role::ComboBox, "Color Mode");
            click_at(h, at);
            shipping_steps(h, 5);
            let at = other_color_mode(h);
            click_at(h, at);
        }),
    ];
    for panel in ["paragraphStyles", "color"] {
        let (mut h, story) = typing_beside_a_flyout("swatches");
        let behind = flyout_rect(&h).expect("the flyout");
        // Its tab lies left of the flyout, and the middle of its rows over it. Floating a panel closes the flyout.
        let at = behind.left_top() - vec2(100.0, 0.0);
        h.state_mut().app.run("window.panel.float", json!({"panel": panel, "x": at.x, "y": at.y, "width": 260, "height": 300})).unwrap();
        shipping_steps(&mut h, 4);
        let window = floating_windows(&h.state().app)
            .into_iter()
            .find(|(groups, _)| groups.iter().any(|(panels, _)| panels.iter().any(|p| p == panel)))
            .expect("the floating window")
            .1;
        for (_, what, does) in uses.iter().filter(|(of, ..)| *of == panel) {
            for auto_collapse in [false, true] {
                // The page takes the keyboard back.
                click_page(&mut h);
                select_words(&mut h, story);
                h.state_mut().app.ui.dock_auto_collapse = auto_collapse;
                if flyout(&h).is_none() {
                    toggle_flyout(&mut h, Shows::FlyoutByCommand, "swatches");
                }
                let tab = in_rect(&h, window, Role::Tab, crate::dock::panel_label(panel));
                assert!(!behind.contains(tab), "the tab of {panel} lies beside the flyout");
                click_at(&mut h, tab);
                // With Auto-Collapse that press closes the flyout.
                assert_eq!(flyout_rect(&h), (!auto_collapse).then_some(behind), "the flyout behind {panel}");
                does(&mut h, window, behind);
                shipping_steps(&mut h, 12);
                type_key(&mut h, egui::Key::Tab, None);
                assert_eq!(story_text(&h, story), "Words", "Auto-Collapse {auto_collapse}: Tab stays in the floating panel after {what}");
            }
        }
        click_page(&mut h);
        select_words(&mut h, story);
        h.state_mut().app.ui.dock_auto_collapse = false;
        close_flyout(&mut h);
        toggle_flyout(&mut h, Shows::FlyoutByCommand, "swatches");
        let at = swatch(&h, "[Black]");
        assert!(window.contains(at), "the swatch lies over {panel}");
        click_at(&mut h, at);
        shipping_steps(&mut h, 12);
        type_key(&mut h, egui::Key::Tab, None);
        assert_eq!(story_text(&h, story), "\t", "Tab goes to the text after a click in a flyout in front of {panel}");
    }
}

/// A floating panel is where it is drawn: one whose saved place is outside the window is drawn moved back into it, and keeps
/// the keyboard the mouse gave it there. One minimized to its title row is no larger than that.
#[test]
fn a_floating_panel_moved_back_into_the_window_keeps_the_keyboard() {
    let (mut h, story) = typing_beside_a_flyout("swatches");
    close_flyout(&mut h);
    let place = json!({"panel": "paragraphStyles", "x": 500, "y": -300, "width": 260, "height": 300});
    h.state_mut().app.run("window.panel.float", place).unwrap();
    shipping_steps(&mut h, 4);
    let saved = layout_of(&h.state().app).floating[0].rect;
    let row = h.query_all_by_role_and_label(Role::TreeItem, "Alpha").next().expect("the row").rect().center();
    assert!(!saved.contains(row), "{row:?} is drawn outside the saved {saved:?}");
    click_page(&mut h);
    select_words(&mut h, story);
    click_at(&mut h, row);
    shipping_steps(&mut h, 12);
    type_key(&mut h, egui::Key::Tab, None);
    assert_eq!(story_text(&h, story), "Words", "Tab stays in the floating panel");
    h.state_mut().app.run("window.panel.minimize", json!({"panel": "paragraphStyles", "minimized": true})).unwrap();
    shipping_steps(&mut h, 12);
    let tab = h.query_all_by_role_and_label(Role::Tab, "Paragraph Styles").next().expect("the tab").rect().center();
    assert!(super::in_floating_window(&h.ctx, tab), "{tab:?} is in the title row");
    assert!(!super::in_floating_window(&h.ctx, row), "{row:?} is beside it");
    h.state_mut().app.run("window.panel.minimize", json!({"panel": "paragraphStyles", "minimized": false})).unwrap();
    h.state_mut().app.run("window.panel.layout", json!({"action": Action::set_iconic("paragraphStyles".to_owned(), true)})).unwrap();
    shipping_steps(&mut h, 12);
    let icon = h.query_all_by_role_and_label(Role::Button, "Paragraph Styles").next().map(|node| node.rect().center());
    let icon = icon.unwrap_or_else(|| panic!("the icon: {:?}", named_nodes(&h, "Paragraph Styles")));
    assert!(super::in_floating_window(&h.ctx, icon), "{icon:?} is in a window collapsed to icons");
}

/// The Contextual Task Bar is no floating panel, also where it covers the title row of one: after a click on a control in it the
/// text has the keyboard again.
#[test]
fn the_task_bar_over_a_floating_panels_title_row_gives_the_keyboard_back() {
    let (mut h, story) = typing_beside_a_flyout("swatches");
    close_flyout(&mut h);
    let canvas = h.state().app.canvas_rect.expect("the canvas");
    let place = json!({"panel": "paragraphStyles", "x": canvas.left() + 20.0, "y": canvas.top() + 204.0, "width": 220, "height": 200});
    h.state_mut().app.run("window.panel.float", place).unwrap();
    shipping_steps(&mut h, 4);
    // The title row is as wide as the panel, above its tabs.
    let tabs = h.query_all_by_role_and_label(Role::Tab, "Paragraph Styles").next().expect("the tab").rect();
    let title = Rect::from_x_y_ranges(canvas.left() + 20.0..=canvas.left() + 240.0, tabs.top() - 24.0..=tabs.top() - 1.0);
    assert!(super::in_floating_window(&h.ctx, title.center()), "the title row before the bar covers it");
    click_page(&mut h);
    select_words(&mut h, story);
    h.state_mut().app.ui.task_bar = true;
    h.state_mut().app.ui.task_bar_pin = Some([10.0, 200.0]);
    shipping_steps(&mut h, 4);
    let bar = egui::LayerId::new(egui::Order::Middle, egui::Id::unique(("task_bar", h.ctx.viewport_id(), h.state().app.pane)));
    let drawn = h.ctx.memory(|memory| memory.area_rect(bar.id)).expect("the bar");
    assert!(drawn.contains_rect(title) && h.ctx.layer_id_at(title.center()) == Some(bar), "{drawn:?} covers {title:?}");
    assert!(!super::in_floating_window(&h.ctx, title.center()), "the bar over the title row");
    let below = pos2(title.center().x, drawn.bottom() + 40.0);
    assert!(super::in_floating_window(&h.ctx, below), "{below:?} is in the panel below the bar");
    let opener = in_rect(&h, drawn, Role::Button, "Paragraph alignment");
    assert!(!super::in_floating_window(&h.ctx, opener), "{opener:?} is in the bar");
    click_at(&mut h, opener);
    shipping_steps(&mut h, 5);
    let choice = h.query_all_by_label("Align Center").next().expect("the menu of alignments").rect().center();
    click_at(&mut h, choice);
    shipping_steps(&mut h, 12);
    assert!(h.query_all_by_label("Align Center").next().is_none(), "the menu is closed");
    type_key(&mut h, egui::Key::X, Some("x"));
    assert_eq!(story_text(&h, story), "x", "the letter goes to the text; the focus is on {:?}", control_in_focus(&h));
}

fn flyout_rect(h: &Harness<'static, Shipping>) -> Option<Rect> {
    flyout(h).and_then(|_| craft_ui::runtime::overlay::open_popups(&h.ctx).first().map(|(_, _, rect)| *rect))
}

/// The middle of the control of `role` named `name` inside `rect`.
fn in_rect(h: &Harness<'static, Shipping>, rect: Rect, role: Role, name: &str) -> Pos2 {
    let at = h.query_all_by_role_and_label(role, name).map(|node| node.rect().center()).find(|at| rect.contains(*at));
    at.unwrap_or_else(|| panic!("no {name} in {rect:?}: {:?}", named_nodes(h, name)))
}

/// A click on the empty page beside the text.
fn click_page(h: &mut Harness<'static, Shipping>) {
    let page = h.state().app.canvas_rect.expect("the canvas").left_bottom() + vec2(60.0, -60.0);
    click_at(h, page);
}

/// Assistive technology's `action` on the control of `role` named `name` at `at`.
fn assist(h: &mut Harness<'static, Shipping>, action: egui::accesskit::Action, role: Role, name: &str, at: Pos2) {
    let node = h.query_all_by_role_and_label(role, name).find(|node| node.rect().contains(at)).map(|node| node.accesskit_node().locate());
    let (target_node, target_tree) = node.unwrap_or_else(|| panic!("{name} at {at:?}"));
    let request = egui::accesskit::ActionRequest { action, target_tree, target_node, data: None };
    h.input_mut().events.push(Event::AccessKitActionRequest(request));
    shipping_steps(h, 2);
}

fn assist_icon(h: &mut Harness<'static, Shipping>, action: egui::accesskit::Action) {
    let at = icon(h, "paragraphStyles");
    assist(h, action, Role::Button, "Paragraph Styles", at);
}

/// Goes into the open flyout with F6.
fn enter_flyout(h: &mut Harness<'static, Shipping>) {
    for _ in 0..6 {
        if !in_flyout(h) {
            type_key(h, egui::Key::F6, None);
            shipping_steps(h, 3);
        }
    }
    assert!(in_flyout(h), "F6 reaches the flyout");
}

fn escape_menu(h: &mut Harness<'static, Shipping>) {
    shipping_steps(h, 5);
    assert!(h.query_all_by_role(Role::MenuItem).count() > 2, "the panel's menu is open");
    type_key(h, egui::Key::Escape, None);
}

/// Opens Quick Apply with the command of the Paragraph Styles panel found.
fn open_quick_apply(h: &mut Harness<'static, Shipping>) {
    type_chord(h, Modifiers::COMMAND, egui::Key::Enter, None);
    shipping_steps(h, 3);
    assert!(h.state().app.ui.palette.is_some(), "Quick Apply is open");
    h.input_mut().events.push(Event::Text("Paragraph Styles".into()));
    shipping_steps(h, 3);
}

/// Something that moves the keyboard out of the text while the flyout of Paragraph Styles opens, or after it did.
struct Cause {
    what: &'static str,
    moves: fn(&mut Harness<'static, Shipping>),
    /// Whether the panel keeps the keyboard.
    keeps: bool,
}

const CAUSES: &[Cause] = &[
    Cause { what: "a click on its icon", keeps: false, moves: |h| toggle_flyout(h, Shows::FlyoutByIcon, "paragraphStyles") },
    Cause { what: "a command", keeps: false, moves: |h| toggle_flyout(h, Shows::FlyoutByCommand, "paragraphStyles") },
    Cause { what: "a shortcut", keeps: false, moves: |h| type_key(h, egui::Key::F11, None) },
    Cause {
        what: "Quick Apply",
        keeps: false,
        moves: |h| {
            open_quick_apply(h);
            type_key(h, egui::Key::Enter, None);
        },
    },
    Cause {
        what: "the menu bar, used with the keyboard",
        keeps: false,
        moves: |h| {
            type_key(h, egui::Key::F10, None);
            for (row, step) in [("Window", egui::Key::ArrowRight), ("Styles", egui::Key::ArrowDown), ("Paragraph Styles", egui::Key::ArrowDown)] {
                let on = |h: &Harness<'static, Shipping>| {
                    h.query_all_by(|node| node.is_focused()).any(|node| node.accesskit_node().label().is_some_and(|label| label == row))
                };
                for _ in 0..40 {
                    if !on(h) {
                        type_key(h, step, None);
                    }
                }
                assert!(on(h), "the arrows reach {row}");
                type_key(h, if row == "Styles" { egui::Key::ArrowRight } else { egui::Key::Enter }, None);
                shipping_steps(h, 3);
            }
        },
    },
    Cause {
        what: "a command after the keyboard left the panel",
        keeps: false,
        moves: |h| {
            toggle_flyout(h, Shows::FlyoutByCommand, "paragraphStyles");
            enter_flyout(h);
            for _ in 0..3 {
                if flyout(h).is_some() {
                    type_key(h, egui::Key::Escape, None);
                    shipping_steps(h, 3);
                }
            }
            toggle_flyout(h, Shows::FlyoutByCommand, "paragraphStyles");
        },
    },
    Cause {
        what: "a command after a screen reader's Click",
        keeps: false,
        moves: |h| {
            assist_icon(h, egui::accesskit::Action::Click);
            shipping_steps(h, 4);
            assist_icon(h, egui::accesskit::Action::Click);
            shipping_steps(h, 4);
            assert_eq!(flyout(h), None, "the second Click closes the flyout");
            click_page(h);
            let story = h.state().app.session.doc().unwrap().doc.stories.iter().next().expect("the text's story").0;
            select_words(h, *story);
            toggle_flyout(h, Shows::FlyoutByCommand, "paragraphStyles");
        },
    },
    Cause {
        what: "Enter on its focused icon",
        keeps: true,
        moves: |h| {
            assist_icon(h, egui::accesskit::Action::Focus);
            type_key(h, egui::Key::Enter, None);
        },
    },
    Cause { what: "a screen reader's Click on its icon", keeps: true, moves: |h| assist_icon(h, egui::accesskit::Action::Click) },
    Cause {
        what: "a screen reader's Focus and Click on its icon",
        keeps: true,
        moves: |h| {
            assist_icon(h, egui::accesskit::Action::Focus);
            assist_icon(h, egui::accesskit::Action::Click);
        },
    },
    Cause {
        what: "F6",
        keeps: true,
        moves: |h| {
            toggle_flyout(h, Shows::FlyoutByCommand, "paragraphStyles");
            enter_flyout(h);
        },
    },
    Cause {
        what: "a command while the keyboard is in the panel",
        keeps: true,
        moves: |h| {
            toggle_flyout(h, Shows::FlyoutByCommand, "paragraphStyles");
            enter_flyout(h);
            toggle_flyout(h, Shows::FlyoutByCommand, "story");
        },
    },
    Cause {
        what: "the panel's menu, opened and closed with the keyboard",
        keeps: true,
        moves: |h| {
            toggle_flyout(h, Shows::FlyoutByIcon, "paragraphStyles");
            reach(h, "Panel Menu", |role, name| *role == Role::Button && name == "Panel Menu");
            type_key(h, egui::Key::Enter, None);
            escape_menu(h);
        },
    },
    Cause {
        what: "the panel's menu, opened by a screen reader and closed by Escape",
        keeps: true,
        moves: |h| {
            toggle_flyout(h, Shows::FlyoutByIcon, "paragraphStyles");
            let at = center(h, Role::Button, "Panel Menu");
            assist(h, egui::accesskit::Action::Click, Role::Button, "Panel Menu", at);
            escape_menu(h);
        },
    },
];

/// The rule of `canvas::panel_focus` over what moved the keyboard out of the text: the text has it again after the mouse and
/// after a command that opened the flyout; the panel keeps it from the keyboard and from assistive technology.
fn what_moved_the_keyboard_decides(auto_collapse: bool) {
    let (mut h, story) = typing_beside_icons(&[&["paragraphStyles"], &["story"]]);
    let mut failed = Vec::new();
    h.state_mut().app.ui.dock_auto_collapse = auto_collapse;
    for Cause { what, moves, keeps } in CAUSES {
        close_flyout(&mut h);
        click_page(&mut h);
        select_words(&mut h, story);
        moves(&mut h);
        shipping_steps(&mut h, 12);
        let (shown, there) = (flyout(&h).is_some(), in_flyout(&h));
        type_key(&mut h, egui::Key::Tab, None);
        let text = story_text(&h, story);
        if !shown || there != *keeps || in_flyout(&h) != *keeps || text != if *keeps { "Words" } else { "\t" } {
            failed.push(format!("{what}, Auto-Collapse {auto_collapse}: open {shown}, in the flyout {there}, then Tab: {text:?}"));
        }
    }
    assert!(failed.is_empty(), "the keyboard went the wrong way after:\n{}", failed.join("\n"));
}

#[test]
fn what_moved_the_keyboard_decides_who_has_it() {
    what_moved_the_keyboard_decides(false);
}

#[test]
fn what_moved_the_keyboard_decides_who_has_it_with_auto_collapse() {
    what_moved_the_keyboard_decides(true);
}

/// A key in each of the first frames after a command opened the flyout goes to the text.
#[test]
fn a_key_right_after_a_command_opens_a_flyout_goes_to_the_text() {
    use egui::Key;
    let opens: [(&str, fn(&mut Harness<'static, Shipping>)); 3] = [
        ("a command", |h| {
            h.state_mut().app.run("window.panel", json!({"panel": "paragraphStyles"})).unwrap();
        }),
        ("a shortcut", |h| tap(h, Key::F11)),
        ("Quick Apply", |h| {
            open_quick_apply(h);
            tap(h, Key::Enter);
        }),
    ];
    let (mut h, story) = typing_beside_a_flyout("paragraphStyles");
    let mut failed = Vec::new();
    for auto_collapse in [false, true] {
        h.state_mut().app.ui.dock_auto_collapse = auto_collapse;
        for (what, open) in opens {
            for wait in 0..3 {
                close_flyout(&mut h);
                click_page(&mut h);
                select_words(&mut h, story);
                shipping_steps(&mut h, 3);
                open(&mut h);
                shipping_steps(&mut h, wait);
                tap(&mut h, Key::Tab);
                shipping_steps(&mut h, 8);
                let (text, shown) = (story_text(&h, story), flyout(&h).is_some());
                if !shown || text != "\t" {
                    failed.push(format!("Tab {wait} frames after {what}, Auto-Collapse {auto_collapse}: {text:?}, open {shown}"));
                }
            }
        }
    }
    assert!(failed.is_empty(), "keys went the wrong way:\n{}", failed.join("\n"));
}

/// Keys that wait for the focus to come back to the text run one frame's keys after another's, as they were typed: a shortcut
/// among them acts on the letters before it. What the mouse does meanwhile comes behind them, and its way holds nothing up.
#[test]
fn keys_that_wait_run_in_the_order_they_were_typed() {
    use egui::Key;
    let (mut h, story) = typing_beside_a_flyout("paragraphStyles");
    close_flyout(&mut h);
    let key = |key, modifiers, text: Option<&str>| {
        let press = Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let typed = text.map(|text| Event::Text(text.to_owned()));
        let release = Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers };
        [Some(press), typed, Some(release)].into_iter().flatten().collect::<Vec<_>>()
    };
    let page = h.state().app.canvas_rect.expect("the canvas").left_bottom() + vec2(60.0, -60.0);
    let button = |pressed| vec![Event::PointerButton { pos: page, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }];
    let typed = || vec![key(Key::Z, Modifiers::NONE, Some("z")), key(Key::Z, Modifiers::COMMAND, None), key(Key::Y, Modifiers::NONE, Some("y"))];
    let clicked = || [typed(), vec![button(true), button(false)]].concat();
    for (what, frames) in [("typing", &typed as &dyn Fn() -> Vec<Vec<Event>>), ("typing, then a click on the page", &clicked)] {
        for moving in [false, true] {
            // Once as slow as the focus needs, then in the frames after the pick.
            let mut run = |slow: usize| {
                prepare(&mut h, story, "paragraphStyles", (Shows::FlyoutByCommand, false));
                open_row_menu(&mut h);
                let at = h.get_by_role_and_label(Role::MenuItem, "Apply \"Beta\"").rect().center();
                pick_at(&mut h, at);
                shipping_steps(&mut h, slow);
                for (nth, mut events) in frames().into_iter().enumerate() {
                    if moving {
                        events.insert(0, Event::PointerMoved(page - vec2(0.0, nth as f32)));
                    }
                    h.input_mut().events.extend(events);
                    shipping_steps(&mut h, 1 + slow);
                }
                for nth in 0..8 {
                    if moving {
                        h.input_mut().events.push(Event::PointerMoved(page + vec2(nth as f32, 0.0)));
                    }
                    shipping_steps(&mut h, 1);
                }
                // The blinking caret asks for frames too.
                let causes = h.ctx.repaint_causes();
                assert!(!causes.iter().any(|cause| cause.file.ends_with("panel_focus.rs")), "{what}: no key waits any more: {causes:?}");
                (story_text(&h, story), h.state_mut().app.session.wants_text())
            };
            let slow = run(8);
            assert!(slow.0.contains('y') && !slow.0.contains('z'), "{what}: {slow:?}");
            assert_eq!(run(0), slow, "{what}, the mouse moving {moving}");
        }
    }
}

/// A key as the window gives it: the press, the text it types, the release.
fn key_events(key: egui::Key, modifiers: Modifiers, text: Option<&str>) -> Vec<Event> {
    let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
    [Some(event(true)), text.map(|text| Event::Text(text.to_owned())), Some(event(false))].into_iter().flatten().collect()
}

/// What reaches the window after keys that wait runs after them and before the keys that come later, also when one comes in
/// every frame: a command of the native menu bar, which the window hears of beside its input, and synthetic keys. Here the
/// native menu bar's command comes from the test.
#[test]
fn a_native_command_and_synthetic_keys_keep_their_place_among_the_keys_that_wait() {
    use egui::Key;
    let (mut h, story) = typing_beside_a_flyout("paragraphStyles");
    close_flyout(&mut h);
    let letter = |key, text| key_events(key, Modifiers::NONE, Some(text));
    let undo = || key_events(Key::Z, Modifiers::COMMAND, None);
    type Frames = Vec<Vec<Event>>;
    let one = || vec![letter(Key::B, "b")];
    let two = || vec![letter(Key::B, "b"), letter(Key::C, "c")];
    let many = || -> Frames {
        let keys = [(Key::B, "b"), (Key::C, "c"), (Key::E, "e"), (Key::F, "f"), (Key::G, "g"), (Key::H, "h"), (Key::I, "i"), (Key::J, "j")];
        keys.into_iter().map(|(key, text)| letter(key, text)).collect()
    };
    // What is typed, after how many frames of it the rest comes, the native menu bar's command, and the synthetic keys.
    let cases: [(&str, Frames, usize, Option<&str>, Vec<Event>); 8] = [
        ("a letter, then the native Undo", one(), 1, Some("edit.undo"), Vec::new()),
        ("two letters, then the native Undo", two(), 2, Some("edit.undo"), Vec::new()),
        ("a letter, then a synthetic one", one(), 1, None, letter(Key::D, "d")),
        ("two letters, then a synthetic one", two(), 2, None, letter(Key::D, "d")),
        ("two letters, then a synthetic Undo", two(), 2, None, undo()),
        ("the native Select All among letters", many(), 3, Some("edit.selectAll"), Vec::new()),
        ("a synthetic letter among letters", many(), 3, None, letter(Key::D, "d")),
        ("a synthetic letter and the native Select All among letters", many(), 3, Some("edit.selectAll"), letter(Key::D, "d")),
    ];
    let mut failed = Vec::new();
    for (what, typed, at, native, synthetic) in &cases {
        // Once as slow as the focus needs, then with the first key in each of the first frames after the pick.
        let mut run = |wait: usize, slow: usize| {
            prepare(&mut h, story, "paragraphStyles", (Shows::FlyoutByCommand, false));
            open_row_menu(&mut h);
            let entry = h.get_by_role_and_label(Role::MenuItem, "Apply \"Beta\"").rect().center();
            pick_at(&mut h, entry);
            shipping_steps(&mut h, wait);
            let mut chosen = native.map(|id| (id.to_owned(), serde_json::Value::Null));
            // Right after the pick the keys wait, and a letter comes in every frame: the command comes in the frame of the
            // last one before it. Later nothing may wait, and it comes in a frame of its own.
            let apart = wait > 0 || *at == typed.len();
            let mut frames = typed.clone();
            if apart {
                frames.insert(*at, Vec::new());
            }
            for nth in 0..frames.len() + 8 {
                if let Some(events) = frames.get(nth) {
                    h.input_mut().events.extend(events.iter().cloned());
                }
                let mut raw = std::mem::take(h.input_mut());
                let ctx = h.ctx.clone();
                h.state_mut().app.raw_input_hook(&ctx, &mut raw);
                *h.input_mut() = raw;
                if nth + 1 == *at {
                    h.state_mut().app.synthetic.extend(synthetic.iter().cloned());
                }
                // The window polls the menu bar before it shows its panels.
                h.state_mut().app.poll_native_actions(&ctx, || if nth + usize::from(!apart) >= *at { chosen.take() } else { None });
                h.step();
                shipping_steps(&mut h, slow);
            }
            story_text(&h, story)
        };
        let slow = run(8, 4);
        for wait in 0..3 {
            let text = run(wait, 0);
            if text != slow {
                failed.push(format!("{what}, {wait} frames after the pick: {text:?}, typed slowly {slow:?}"));
            }
        }
    }
    assert!(failed.is_empty(), "out of order:\n{}", failed.join("\n"));
}

/// The control that has the focus, unless it is the canvas.
fn control_in_focus(h: &Harness<'static, Shipping>) -> Option<String> {
    craft_ui::runtime::focus::focused_rec(&h.ctx).filter(|rec| !rec.stop.host)?;
    h.query_all_by(|node| node.is_focused()).next().map(|node| format!("{:?} {:?}", node.accesskit_node().role(), node.accesskit_node().label()))
}

/// F10 and F6 in the frame of a click or a command, or in one of the first after it, move the keyboard where they do later,
/// and it stays there.
#[test]
fn a_key_that_leaves_the_text_works_right_after_a_click_or_a_command() {
    use egui::Key;
    let button = |at: Pos2, pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let press = move |h: &mut Harness<'static, Shipping>, at: Pos2| {
        h.input_mut().events.push(Event::PointerMoved(at));
        shipping_steps(h, 1);
        h.input_mut().events.push(button(at, true));
        shipping_steps(h, 1);
        h.input_mut().events.push(button(at, false));
    };
    let acts: [(&str, &str, &dyn Fn(&mut Harness<'static, Shipping>)); 2] = [
        ("a click on a row", "paragraphStyles", &|h| press(h, center(h, Role::TreeItem, "Alpha"))),
        ("a shortcut that opens a flyout", "", &|h| {
            for pressed in [true, false] {
                h.input_mut().events.push(Event::Key { key: Key::F11, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
            }
        }),
    ];
    let (mut h, story) = typing_beside_a_flyout("paragraphStyles");
    let mut failed = Vec::new();
    for (what, panel, act) in acts {
        for key in [Key::F10, Key::F6] {
            // Where the key goes once everything has settled, the first wait.
            let mut later = None;
            for wait in [12, 2, 1, 0] {
                close_flyout(&mut h);
                click_page(&mut h);
                select_words(&mut h, story);
                if !panel.is_empty() {
                    toggle_flyout(&mut h, Shows::FlyoutByCommand, panel);
                }
                shipping_steps(&mut h, 4);
                act(&mut h);
                shipping_steps(&mut h, wait);
                tap(&mut h, key);
                shipping_steps(&mut h, 12);
                let there = control_in_focus(&h);
                let expected = later.get_or_insert_with(|| there.clone()).clone();
                type_key(&mut h, Key::Tab, None);
                let text = story_text(&h, story);
                if there.is_none() || there != expected || text != "Words" {
                    failed.push(format!("{key:?} {wait} frames after {what}: on {there:?}, later on {expected:?}, then Tab: {text:?}"));
                }
            }
        }
    }
    assert!(failed.is_empty(), "keys went the wrong way:\n{}", failed.join("\n"));
}

/// The focus a screen reader gives a control while text is edited stays there, after the mouse was used in the panel too,
/// and a control it presses without a Focus acts while nothing reaches the text.
#[test]
fn a_screen_readers_focus_stays_in_the_panel() {
    use egui::Key;
    use egui::accesskit::Action;
    const BOX: &str = "Optical Margin Alignment";
    let (mut h, story) = typing_beside_a_flyout("story");
    for auto_collapse in [false, true] {
        h.state_mut().app.ui.dock_auto_collapse = auto_collapse;
        shipping_steps(&mut h, 4);
        let at = center(&h, Role::CheckBox, BOX);
        click_at(&mut h, at);
        for action in [Action::Focus, Action::Click] {
            let before = optical_margins(&h);
            assist(&mut h, action, Role::CheckBox, BOX, at);
            shipping_steps(&mut h, 40);
            if action == Action::Focus {
                type_key(&mut h, Key::Space, Some(" "));
            }
            assert_ne!(optical_margins(&h), before, "the control acts on {action:?}, Auto-Collapse {auto_collapse}");
            assert_eq!(story_text(&h, story), "Words");
            assert_eq!(flyout(&h), Some("story"), "Auto-Collapse {auto_collapse}");
        }
    }
}

/// Without a text caret a clicked list keeps the keyboard.
#[test]
fn a_clicked_list_keeps_the_keyboard_while_no_text_is_edited() {
    for auto_collapse in [false, true] {
        let (mut h, _) = typing_beside_a_flyout("paragraphStyles");
        let app = &mut h.state_mut().app;
        app.ui.dock_auto_collapse = auto_collapse;
        app.run("tool.select", json!({"tool": "selection"})).unwrap();
        shipping_steps(&mut h, 2);
        let at = center(&h, Role::TreeItem, "Alpha");
        click_at(&mut h, at);
        shipping_steps(&mut h, 40);
        assert!(craft_ui::runtime::focus::focused_rec(&h.ctx).is_some_and(|rec| !rec.stop.host), "the list has the keyboard");
        assert_eq!(flyout(&h), Some("paragraphStyles"), "Auto-Collapse {auto_collapse}");
    }
}
