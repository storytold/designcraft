//! Select by Name in the panel on the installed framework, with the window's shortcuts running before it.

use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

use super::*;
use crate::list_select::{SELECT_BY_NAME, TYPE_A_NAME};

type Panel = Harness<'static, DesignApp>;

const ARMS: Modifiers = Modifiers::ALT.plus(Modifiers::COMMAND);

fn open(mut app: DesignApp) -> Panel {
    app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 800.0)));
    let ctx = egui::Context::default();
    app.install_framework(&ctx);
    app.raw_input_hook(&ctx, &mut egui::RawInput::default());
    let mut ready = false;
    let mut h = Harness::builder().with_context(ctx).with_size(vec2(280.0, 520.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut DesignApp| {
            if !ready {
                crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                ready = true;
                return;
            }
            let ctx = ui.ctx().clone();
            crate::menus::shortcuts(app, &ctx);
            show(app, ui);
            crate::menus::window_escape(app, &ctx);
        },
        app,
    );
    h.input_mut().max_texture_side = Some(8192);
    steps(&mut h, 4);
    h
}

fn frame(h: &mut Panel, events: Vec<Event>) {
    let mut raw = std::mem::take(h.input_mut());
    raw.events.extend(events);
    let ctx = h.ctx.clone();
    h.state_mut().raw_input_hook(&ctx, &mut raw);
    *h.input_mut() = raw;
    h.step();
}

fn steps(h: &mut Panel, count: usize) {
    for _ in 0..count {
        frame(h, Vec::new());
    }
}

/// A press at `from`, let go at `to`.
fn stroke(h: &mut Panel, from: egui::Pos2, to: egui::Pos2, button: PointerButton, modifiers: Modifiers) {
    frame(h, vec![Event::ModifiersChanged(modifiers), Event::PointerMoved(from)]);
    frame(h, vec![Event::PointerButton { pos: from, button, pressed: true, modifiers }]);
    for part in 1..=4 {
        frame(h, vec![Event::PointerMoved(from + (to - from) * (part as f32 / 4.0))]);
    }
    frame(h, vec![Event::PointerButton { pos: to, button, pressed: false, modifiers }]);
    frame(h, vec![Event::ModifiersChanged(Modifiers::NONE)]);
    steps(h, 4);
}

fn click(h: &mut Panel, label: &str, button: PointerButton, modifiers: Modifiers) {
    let at = h.get_by_label(label).rect().center();
    stroke(h, at, at, button, modifiers);
}

fn key(h: &mut Panel, key: Key, text: Option<&str>) {
    let press = |pressed| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE };
    let typed = text.map(|text| Event::Text(text.to_owned()));
    frame(h, std::iter::once(press(true)).chain(typed).collect());
    frame(h, vec![press(false)]);
    steps(h, 12);
}

/// Whether the caption shows, once the live region no longer carries the announcement of the same words (0.25 s).
fn armed(h: &mut Panel) -> bool {
    steps(h, 20);
    h.query_by_label(TYPE_A_NAME).is_some()
}

fn page_ids(h: &Panel) -> Vec<PageId> {
    h.state().session.doc().unwrap().doc.pages().map(|(_, _, page)| page.id).collect()
}

/// S14: an Alt+Cmd press on the thumbnails arms them and does nothing else; typed letters then select the page whose
/// label they start and scroll to it, while the target and the tool stay; after Escape letters are the tools' again.
#[test]
fn a_typed_label_selects_a_page_and_leaves_the_target_and_the_tool() {
    let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 40, "facingPages": false})).unwrap();
    app.run("layout.section", json!({"page": 31, "startNumber": 1, "style": "upperLetters"})).unwrap();
    app.select_tool("pen");
    let mut h = open(app);
    let (pages, target) = (page_ids(&h), crate::canvas::current_page(h.state()));
    assert!(target.is_some());
    assert!(h.query_by_label("Page C").is_none(), "the page starts out of view");

    // Both the drag, which would move or copy the page, and the click, which would select it.
    let [from, to] = ["Page 2", "Page 4"].map(|label| h.get_by_label(label).rect().center());
    for to in [to, from] {
        stroke(&mut h, from, to, PointerButton::Primary, ARMS);
        assert!(armed(&mut h), "the press arms the thumbnails");
        assert_eq!(page_ids(&h), pages, "and drags nothing");
        assert!(h.state().ui.pages_selection.is_none(), "and selects nothing");
    }

    key(&mut h, Key::C, Some("c"));
    let page = h.get_by_label("Page C");
    assert_eq!(page.accesskit_node().is_selected(), Some(true));
    let footer = h.get_by_label("Create new page").rect();
    assert!(page.rect().min.y >= 0.0 && page.rect().max.y <= footer.min.y, "the page is in view: {:?}", page.rect());
    assert_eq!(crate::canvas::current_page(h.state()), target);
    assert_eq!(h.state().session.tool_id(), "pen");

    key(&mut h, Key::Escape, None);
    assert!(!armed(&mut h), "Escape stops");
    assert_eq!(h.state().session.tool_id(), "pen", "and is used up by it");
    let picked = h.state().ui.pages_selection.as_ref().map(|selection| selection.pages.clone());
    key(&mut h, Key::C, Some("c"));
    assert_ne!(h.state().session.tool_id(), "pen", "the letter picks its tool");
    assert_eq!(h.state().ui.pages_selection.as_ref().map(|selection| selection.pages.clone()), picked);
}

/// Armed from a parent's menu, as a list and as tiles: a typed name selects the parent without opening it, and the
/// first letter of [None] and of the New Parent row, which makes a parent when it is picked, leaves the selected one.
#[test]
fn a_typed_name_selects_a_parent_and_never_makes_or_opens_one() {
    for vertical in [true, false] {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 2})).unwrap();
        app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
        app.ui.pages_panel.parents_vertical = vertical;
        let mut h = open(app);
        let parents: Vec<SpreadId> = h.state().session.doc().unwrap().doc.parents.iter().map(|parent| parent.id).collect();

        select_parent(h.state_mut(), parents.first().copied());
        click(&mut h, "A-Parent", PointerButton::Secondary, Modifiers::NONE);
        click(&mut h, SELECT_BY_NAME, PointerButton::Primary, Modifiers::NONE);
        assert!(armed(&mut h), "the menu's row arms them (list: {vertical})");
        key(&mut h, Key::N, Some("n"));
        assert_eq!(selected_parent(h.state()), parents.first().copied(), "list: {vertical}");

        // Longer than the framework keeps typed letters as one name.
        steps(&mut h, 80);
        key(&mut h, Key::B, Some("b"));
        assert_eq!(selected_parent(h.state()), parents.last().copied(), "list: {vertical}");
        let st = h.state().session.active().unwrap();
        assert!(!st.editing_parents);
        assert_eq!(st.doc.parents.len(), parents.len());
    }
}

/// The label under a spread is a cell of its own: an arming press that moves on it drags no pages either.
#[test]
fn an_arming_press_on_a_spreads_label_drags_nothing() {
    let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 6, "facingPages": false})).unwrap();
    let mut h = open(app);
    let pages = page_ids(&h);
    let from = h.get_by_label("2").rect().center();
    let to = h.get_by_label("Page 4").rect().right_center() + vec2(2.0, 0.0);
    stroke(&mut h, from, to, PointerButton::Primary, ARMS);
    assert!(armed(&mut h), "the press arms the thumbnails");
    assert_eq!(page_ids(&h), pages, "and moves or copies nothing");
}

/// While parents are edited, the row picked by a click or a typed name is the selected one, though the canvas still
/// shows another parent, so a repeated letter goes on from it.
#[test]
fn a_parent_picked_while_parents_are_edited_is_the_selected_row() {
    for vertical in [true, false] {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 2})).unwrap();
        for name in ["Chapter", "Opener"] {
            app.run("layout.parents.new", json!({"prefix": "B", "name": name})).unwrap();
        }
        app.ui.pages_panel.parents_vertical = vertical;
        // Room for every row.
        app.ui.pages_parents_height = Some([300.0, 400.0]);
        app.run("layout.parents.edit", json!({"on": true, "parent": "A"})).unwrap();
        let mut h = open(app);
        let selected = |h: &Panel| {
            let chosen = |label: &&str| h.get_by_label(label).accesskit_node().is_selected() == Some(true);
            ["A-Parent", "B-Chapter", "B-Opener"].into_iter().filter(chosen).collect::<Vec<_>>()
        };
        assert_eq!(selected(&h), ["A-Parent"], "the parent shown (list: {vertical})");
        click(&mut h, "B-Opener", PointerButton::Primary, Modifiers::NONE);
        assert_eq!(selected(&h), ["B-Opener"], "list: {vertical}");
        click(&mut h, "B-Opener", PointerButton::Secondary, Modifiers::NONE);
        click(&mut h, SELECT_BY_NAME, PointerButton::Primary, Modifiers::NONE);
        for wanted in ["B-Chapter", "B-Opener"] {
            key(&mut h, Key::B, Some("b"));
            assert_eq!(selected(&h), [wanted], "list: {vertical}");
        }
    }
}

/// Leaving Edit Parents without picking a page: the parent's row stays selected and the page commands act on the current
/// page; a page picked meanwhile stays selected.
#[test]
fn leaving_the_parents_gives_the_page_commands_the_current_page_back() {
    for pick in [false, true] {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 3, "facingPages": false})).unwrap();
        app.run("layout.parents.edit", json!({"on": true})).unwrap();
        let mut h = open(app);
        let app = h.state_mut();
        let doc = app.session.doc().unwrap().doc.clone();
        select_parent(app, Some(doc.parents[0].id));
        if pick {
            select_parent(app, None);
            select_single_page(app, &doc, 2);
        }
        app.run("layout.parents.edit", json!({"on": false})).unwrap();
        assert_eq!(explicit_selection(app, &doc), pick.then(|| vec![2]));
        assert_eq!(target_parent(app, &doc), (!pick).then(|| doc.parents[0].id));
    }
}
