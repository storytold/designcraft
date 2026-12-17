//! Numeric drafts follow the edit target, not the displayed value. Selection commands change the target without
//! clicking out of the editor; the next frame carries a real Return key, as an asynchronous selection change can.

use crate::DesignApp;
use crate::test_window::{self, Window};
use designcraft_doc::{Item, ItemId};
use egui::{Event, Key, Modifiers, Pos2, Rect, accesskit::Role, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT as _, Queryable as _},
};
use serde_json::{Value, json};

type Test = Harness<'static, Window>;

fn document(units: &str) -> DesignApp {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.language = "en".into();
    app.run("file.new", json!({})).unwrap();
    app.run("document.preferences", json!({"horizontalUnits": units, "verticalUnits": units, "rulerOrigin": "spread"})).unwrap();
    app
}

fn frame(app: &mut DesignApp, x: i32) -> u64 {
    app.run("frame.create", json!({"rect": [x, 72, x + 100, 172], "shape": "rectangle"})).unwrap()["id"].as_u64().unwrap()
}

fn item(h: &Test, id: u64) -> &Item {
    h.state().app.session.active().unwrap().doc.item(ItemId(id)).unwrap()
}

fn undo_steps(h: &Test) -> usize {
    h.state().app.session.active().unwrap().history.undo.len()
}

fn field(h: &Test, name: &str, area: Rect) -> Pos2 {
    h.query_all_by_label(name)
        .find(|n| {
            let node = n.accesskit_node();
            matches!(node.role(), Role::SpinButton | Role::TextInput) && !node.is_disabled() && area.contains(n.rect().center())
        })
        .unwrap_or_else(|| panic!("no enabled numeric field named {name:?} in {area:?}"))
        .rect()
        .center()
}

/// The window under the Control bar docked at the top: Properties' fields, not the bar's fields of the same names.
fn below_control_bar(h: &Test) -> Rect {
    let window = h.ctx.content_rect();
    Rect::from_min_max(egui::pos2(window.left(), test_window::panel_rect(h, "control_bar").bottom()), window.max)
}

fn type_draft(h: &mut Test, at: Pos2, text: &str) {
    test_window::click_at(h, at);
    for pressed in [true, false] {
        h.event(Event::Key { key: Key::A, physical_key: None, pressed, repeat: false, modifiers: Modifiers::COMMAND });
    }
    h.event(Event::Text(text.into()));
    h.run_steps(3);
    assert!(
        h.query_all_by(|n| matches!(n.role(), Role::SpinButton | Role::TextInput))
            .any(|n| n.rect().contains(at) && n.value().as_deref() == Some(text)),
        "the editor holds {text:?} as a draft at {at:?}"
    );
}

fn enter(h: &mut Test) {
    h.key_press(Key::Enter);
    h.run_steps(3);
}

/// Both targets start at the same value, with the same panel and field in the same position. Exercise the same
/// real edit twice: the first must not escape its owner, and the second must survive redraws and commit once.
fn exercise(h: &mut Test, editor: impl Fn(&Test) -> Pos2, text: &str, switch: (&str, Value), values: impl Fn(&Test) -> [f64; 2], expected: f64) {
    let before = values(h);
    assert_eq!(before[0], before[1], "a target change must not be detectable from the value");
    let steps = undo_steps(h);
    let at = editor(h);
    type_draft(h, at, text);
    assert_eq!(values(h), before, "typing is only a draft");
    assert_eq!(undo_steps(h), steps);

    h.state_mut().app.run(switch.0, switch.1).unwrap();
    enter(h); // No focus-changing click and no blank frame before the stale Return.
    assert_eq!(values(h), before, "neither target receives the old draft");
    assert_eq!(undo_steps(h), steps, "discarding the draft does not write history");

    let at = editor(h);
    type_draft(h, at, text);
    assert_eq!(values(h), before, "the new draft is still pending through redraws");
    enter(h);
    let after = values(h);
    assert_eq!(after[0], before[0], "editing B leaves A alone");
    assert!((after[1] - expected).abs() < 1e-6, "the unchanged owner receives the new draft: {after:?}");
    assert_eq!(undo_steps(h), steps + 1, "one commit, one undo step");
    h.state_mut().app.run("edit.undo", json!({})).unwrap();
    assert_eq!(values(h), before, "one undo restores the model");
}

#[test]
fn control_bar_width_draft_stays_with_the_selected_frame() {
    let mut app = document("points");
    let ids = [frame(&mut app, 72), frame(&mut app, 220)];
    app.run("window.workspace", json!({"name": "Advanced"})).unwrap();
    app.run("selection.set", json!({"ids": [ids[0]]})).unwrap();
    let mut h = test_window::open(app, vec2(1440.0, 900.0));
    exercise(
        &mut h,
        |h| field(h, "W", test_window::panel_rect(h, "control_bar")),
        "150",
        ("selection.set", json!({"ids": [ids[1]]})),
        |h| ids.map(|id| item(h, id).bounds().width()),
        150.0,
    );
}

#[test]
fn properties_guide_draft_stays_with_the_selected_guide() {
    let mut app = document("points");
    for _ in 0..2 {
        app.run("guide.add", json!({"orientation": "horizontal", "position": 72, "page": 0})).unwrap();
    }
    app.run("guide.select", json!({"page": 0, "index": 0})).unwrap();
    let mut h = test_window::open(app, vec2(1440.0, 900.0));
    exercise(
        &mut h,
        |h| field(h, "Y", h.ctx.content_rect()),
        "120",
        ("guide.select", json!({"page": 0, "index": 1})),
        |h| {
            let guides = &h.state().app.session.active().unwrap().doc.spreads[0].pages[0].guides;
            [guides[0].position, guides[1].position]
        },
        120.0,
    );
}

#[test]
fn properties_anchor_draft_stays_with_the_point_when_its_frame_stays_selected() {
    // The two top anchors have the same Y. Picas exercise the app-spelled text-field fallback.
    let mut app = document("picas");
    let id = frame(&mut app, 72);
    app.run("selection.set", json!({"anchors": [[id, 0, 0]]})).unwrap();
    let mut h = test_window::open(app, vec2(1440.0, 900.0));
    exercise(
        &mut h,
        |h| field(h, "Y", below_control_bar(h)),
        "10p0",
        ("selection.set", json!({"anchors": [[id, 0, 1]]})),
        |h| {
            let frame = item(h, id);
            [0, 1].map(|i| (frame.xf * frame.path.subpaths[0].anchors[i].p).y)
        },
        120.0,
    );
}

#[test]
fn properties_wrap_offset_draft_stays_with_the_selected_frame() {
    let mut app = document("points");
    let ids = [frame(&mut app, 72), frame(&mut app, 220)];
    for id in ids {
        app.run("object.textWrap", json!({"mode": "boundingBox", "offset": [3, 4, 5, 6], "ids": [id]})).unwrap();
    }
    app.run("selection.set", json!({"ids": [ids[0]]})).unwrap();
    let mut h = test_window::open(app, vec2(1440.0, 1100.0));
    // The offsets are behind Text Wrap's •••.
    let heading = h.query_all_by_label("Text Wrap").find(|n| n.accesskit_node().role() == Role::Label).expect("the Text Wrap heading").rect();
    h.query_all_by_label("More Options")
        .filter(|n| n.rect().top() >= heading.bottom())
        .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("Text Wrap's More Options")
        .click();
    h.run_steps(3);
    exercise(
        &mut h,
        |h| field(h, "Top", h.ctx.content_rect()),
        "12",
        ("selection.set", json!({"ids": [ids[1]]})),
        |h| ids.map(|id| item(h, id).wrap.offsets[0]),
        12.0,
    );
}
