//! Hidden spreads in a window: the canvas, the steps, Presentation and the alert.

use egui::accesskit::Role;
use egui_kittest::{Harness, kittest::Queryable as _};

use super::target_tests::{page_bounds, press, zoomed_out};
use super::*;

/// Pages 1 | 2-3 | 4-5 | 6-7 | 8 with 4-5 hidden and page `page` in the middle.
fn with_hidden_spread(page: usize) -> Harness<'static, DesignApp> {
    let mut h = zoomed_out(8);
    go_to_page(h.state_mut(), page - 1);
    h.state_mut().run("layout.spreadVisibility", json!({"pages": [4], "hidden": true})).unwrap();
    h.run_steps(2);
    h
}

fn is_hidden(app: &DesignApp, si: usize) -> bool {
    app.session.active().unwrap().doc.spreads[si].hidden
}

/// Where the centre of spread `si` is from the middle of the view, in canvas points down.
fn below_middle(app: &DesignApp, si: usize) -> f64 {
    let (v, r) = (app.view().unwrap(), app.canvas_rect.unwrap());
    let slot = *app.session.active().unwrap().canvas_layout().slot(SpreadRef::Doc(si)).unwrap();
    slot.bounds.center().y - (v.origin.y + r.height() as f64 / 2.0 / v.zoom)
}

fn answer(h: &mut Harness<'_, DesignApp>, button: &str) {
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, button).click();
    h.run_steps(3);
    assert!(!h.state().hidden_spreads.alert_open(), "{button} closes the alert");
}

#[test]
fn an_object_after_a_hidden_spread_is_hit_where_it_is_drawn() {
    let mut h = zoomed_out(8);
    let (si, page6) = page_bounds(h.state(), 5);
    let middle = page6.center();
    let rect = json!([middle.x - 100.0, middle.y - 100.0, middle.x + 100.0, middle.y + 100.0]);
    let made = h.state_mut().run("frame.create", json!({"spread": si, "rect": rect})).unwrap();
    h.state_mut().run("edit.deselectAll", json!({})).unwrap();
    h.state_mut().run("layout.spreadVisibility", json!({"pages": [4], "hidden": true})).unwrap();
    go_to_page(h.state_mut(), 5);
    h.run_steps(2);
    press(&mut h, si, middle);
    let picked = |app: &DesignApp| app.session.active().unwrap().selection.items.iter().map(|id| id.0).collect::<Vec<_>>();
    assert_eq!(picked(h.state()), [made["id"].as_u64().unwrap()]);
    assert_eq!(current_page(h.state()), Some(5));
}

#[test]
fn hiding_and_showing_keep_the_view_on_the_same_spread() {
    let mut h = zoomed_out(8);
    go_to_page(h.state_mut(), 6);
    h.run_steps(2);
    let before = below_middle(h.state(), 3);
    let same = |app: &DesignApp, what: &str| assert!((below_middle(app, 3) - before).abs() < 0.01, "{what}");
    let app = h.state_mut();
    app.run("layout.spreadVisibility", json!({"pages": [4], "hidden": true})).unwrap();
    same(app, "hide");
    assert!(app.session.active().unwrap().canvas_layout().slot(SpreadRef::Doc(2)).is_none());
    app.run("view.showHiddenSpreads", json!({})).unwrap();
    same(app, "show");
    assert!(app.session.active().unwrap().canvas_layout().slot(SpreadRef::Doc(2)).is_some());
    app.run("view.showHiddenSpreads", json!({"show": false})).unwrap();
    same(app, "stop showing");
    app.run("edit.undo", json!({})).unwrap();
    same(app, "undo");
    assert!(!is_hidden(app, 2), "the toggle was no undo step");
}

/// Unhiding can regroup pages, which gives their spreads new ids: the view still follows its page.
/// A page that only joins a hidden spread is no hidden spread.
#[test]
fn unhiding_a_spread_whose_pages_regroup_keeps_the_view_and_says_so() {
    let mut h = with_hidden_spread(6);
    let page = h.state().session.active().unwrap().doc.page(5).unwrap().id;
    let app = h.state_mut();
    // Pages 1 | 2-3 | 4 | (5) | (6) | 7 | 8-9.
    app.run("layout.pages.insert", json!({"after": 0})).unwrap();
    let home = |app: &DesignApp| app.session.active().unwrap().doc.spreads.iter().position(|sp| sp.pages.iter().any(|p| p.id == page)).unwrap();
    go_to_page(app, 6);
    let before = below_middle(app, home(app));
    let spreads = app.session.active().unwrap().doc.spreads.len();
    app.run("layout.spreadVisibility", json!({"pages": [5, 6], "hidden": false})).unwrap();
    assert!(app.session.active().unwrap().doc.spreads.len() < spreads, "the pages regrouped");
    assert!((below_middle(app, home(app)) - before).abs() < 0.01);
    assert_eq!(current_page(app), Some(6), "the page beside it is not in its place");
    assert_eq!(app.ui.status, "Spread shown");

    app.run("layout.spreadVisibility", json!({"spreads": [1], "hidden": true})).unwrap();
    app.run("layout.spreadShuffle", json!({"spreads": [1], "allow": false})).unwrap();
    app.status("");
    app.run("layout.pages.toSpread", json!({"pages": [1], "spread": 1})).unwrap();
    assert!(!app.ui.status.contains("Spread hidden"), "{}", app.ui.status);
}

/// The page hidden pairs with a hidden one, which is no page moved into a hidden spread.
#[test]
fn hiding_a_page_beside_a_hidden_one_says_so_and_so_does_undo() {
    let mut h = with_hidden_spread(6);
    let app = h.state_mut();
    // Pages 1 | 2-3 | 4 | (5) | (6) | 7 | 8-9.
    app.run("layout.pages.insert", json!({"after": 0})).unwrap();
    let spreads = app.session.active().unwrap().doc.spreads.len();
    app.status("");
    app.run("layout.spreadVisibility", json!({"pages": [4], "hidden": true})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.spreads.len(), spreads - 1, "4 and 5 share a spread");
    assert!(app.ui.status.contains("Show Hidden Spreads"), "{}", app.ui.status);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.ui.status, "Spread shown");
}

#[test]
fn hiding_the_spread_in_view_goes_to_the_next_one_and_deselects_what_was_on_it() {
    let mut h = zoomed_out(8);
    let app = h.state_mut();
    app.run("frame.create", json!({"spread": 2, "rect": [50, 50, 150, 150]})).unwrap();
    go_to_page(app, 3);
    app.run("layout.spreadVisibility", json!({"spreads": [2], "hidden": true})).unwrap();
    assert_eq!(current_spread(app), Some(SpreadRef::Doc(3)));
    assert!(app.session.active().unwrap().selection.is_empty());
    assert!(app.ui.status.contains("Show Hidden Spreads"), "{}", app.ui.status);
}

#[test]
fn the_steps_and_presentation_pass_over_hidden_spreads() {
    let mut h = with_hidden_spread(3);
    let app = h.state_mut();
    app.run("view.nextPage", json!({})).unwrap();
    assert_eq!(current_page(app), Some(5));
    app.run("view.previousPage", json!({})).unwrap();
    assert_eq!(current_page(app), Some(2));
    app.run("layout.spreadVisibility", json!({"pages": [8], "hidden": true})).unwrap();
    app.run("view.lastPage", json!({})).unwrap();
    assert_eq!((current_page(app), step_ends(app)), (Some(6), Some((false, true))));
    assert!(!app.hidden_spreads.alert_open());

    // Presentation starts at the next visible spread, although the view shows the hidden one.
    app.run("view.showHiddenSpreads", json!({"show": true})).unwrap();
    go_to_page(app, 3);
    let kept = *app.view().unwrap();
    app.run("view.screenMode", json!({"mode": "presentation"})).unwrap();
    assert_eq!(current_spread(app), Some(SpreadRef::Doc(3)));
    step_spread(app, -1);
    assert_eq!(current_spread(app), Some(SpreadRef::Doc(1)));
    step_spread(app, isize::MAX);
    assert_eq!(current_spread(app), Some(SpreadRef::Doc(3)));
    app.run("view.screenMode", json!({"mode": "normal"})).unwrap();
    assert_eq!((app.view().unwrap().origin, current_spread(app)), (kept.origin, Some(SpreadRef::Doc(2))), "the view comes back");
}

#[test]
fn the_alert_leaves_everything_shows_the_spreads_or_unhides_one() {
    let mut h = with_hidden_spread(1);
    h.state_mut().run("layout.spreadVisibility", json!({"pages": [6], "hidden": true})).unwrap();
    let before = h.state().view().unwrap().origin;
    let go = |h: &mut Harness<'_, DesignApp>| {
        h.state_mut().run("view.goToPage", json!({"page": "4"})).unwrap();
        assert!(h.state().hidden_spreads.alert_open());
        assert_eq!(h.state().view().unwrap().origin, before, "the view waits for the answer");
    };

    go(&mut h);
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::Button, "Cancel").is_focused());
    answer(&mut h, "Cancel");
    assert_eq!(h.state().view().unwrap().origin, before);
    assert!(is_hidden(h.state(), 2) && !shows_hidden_spreads(h.state()));

    go(&mut h);
    answer(&mut h, "Unhide Spread");
    assert_eq!(current_page(h.state()), Some(3));
    assert!(!is_hidden(h.state(), 2) && is_hidden(h.state(), 3), "only the page's spread");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert!(is_hidden(h.state(), 2), "one undo step");

    go_to_page(h.state_mut(), 0);
    h.run_steps(2);
    h.state_mut().run("view.goToPage", json!({"page": 4})).unwrap();
    answer(&mut h, "Show Hidden Spreads");
    assert_eq!(current_page(h.state()), Some(3));
    assert!(is_hidden(h.state(), 2) && shows_hidden_spreads(h.state()));
}

#[test]
fn automation_names_how_to_reach_a_hidden_page() {
    let mut h = with_hidden_spread(1);
    let app = h.state_mut();
    app.in_control = true;
    for page in [json!(4), json!("4")] {
        let e = app.run("view.goToPage", json!({"page": page})).unwrap_err();
        assert!(e.contains("page 4 is on a hidden spread") && e.contains("reveal"), "{e}");
    }
    assert!(!app.hidden_spreads.alert_open() && current_page(app) == Some(0));
    assert!(app.run("view.goToPage", json!({"page": 4, "reveal": "peek"})).is_err());
    app.run("view.goToPage", json!({"page": 4, "reveal": "unhide"})).unwrap();
    assert!(!is_hidden(app, 2) && current_page(app) == Some(3));
}

#[test]
fn undoing_an_unhide_keeps_the_page_in_view() {
    let mut h = with_hidden_spread(6);
    let app = h.state_mut();
    // Pages 1 | 2-3 | 4 | (5) | (6) | 7 | 8-9.
    app.run("layout.pages.insert", json!({"after": 0})).unwrap();
    app.run("view.showHiddenSpreads", json!({"show": true})).unwrap();
    app.run("layout.spreadVisibility", json!({"pages": [5, 6], "hidden": false})).unwrap();
    // Page 5 is now the right page of 4-5.
    go_to_page(app, 4);
    assert_eq!(current_page(app), Some(4));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(current_page(app), Some(4), "page 5 is laid out, on a spread of its own");
}

/// The view is on page 4 of 4-5, and page 5 is the target.
#[test]
fn the_view_follows_the_targeted_page_when_its_spread_is_split() {
    let mut h = with_hidden_spread(6);
    let app = h.state_mut();
    app.run("layout.pages.insert", json!({"after": 0})).unwrap();
    app.run("view.showHiddenSpreads", json!({"show": true})).unwrap();
    app.run("layout.spreadVisibility", json!({"pages": [5, 6], "hidden": false})).unwrap();
    go_to_page(app, 3);
    let fifth = app.session.active().unwrap().doc.page(4).unwrap().id;
    super::view::target_page(app, fifth);
    assert_eq!(current_page(app), Some(4));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(current_page(app), Some(4), "the view went with page 4");
}

fn selection(app: &DesignApp) -> designcraft_doc::Selection {
    app.session.active().unwrap().selection.clone()
}

/// A text frame saying `text` on the first page of spread `si`.
fn frame(app: &mut DesignApp, si: usize, text: &str) -> u64 {
    let (x, y) = {
        let page = app.session.active().unwrap().doc.spreads[si].pages[0].bounds();
        (page.x0, page.y0)
    };
    let rect = [x + 100.0, y + 100.0, x + 300.0, y + 300.0];
    let made = app.run("frame.create", json!({"spread": si, "rect": rect, "content": "text", "text": text})).unwrap();
    made["id"].as_u64().unwrap()
}

/// A search or a panel selects what it goes to. When that is on a hidden spread and the alert is closed without an answer,
/// what was selected before is again, Delete can't reach what nobody sees, and the next search goes on from there.
#[test]
fn what_an_action_selected_on_a_hidden_spread_goes_with_the_alert() {
    let jumps = [("find.next", json!({"find": "needle"})), ("find.nextObject", json!({"kind": "text"})), ("preflight", json!({}))];
    for (jump, params) in jumps {
        for close in ["Cancel", "Escape", "Show Hidden Spreads", "Unhide Spread"] {
            let mut h = zoomed_out(8);
            let app = h.state_mut();
            let shape = app.run("frame.create", json!({"spread": 0, "rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
            let (hidden, later) = (frame(app, 2, "a needle"), frame(app, 3, "a needle"));
            app.run("layout.spreadVisibility", json!({"spreads": [2], "hidden": true})).unwrap();
            app.run("selection.set", json!({"ids": [shape]})).unwrap();
            h.run_steps(2);
            let before = selection(h.state());
            let act = |app: &mut DesignApp| match jump {
                // As a Preflight row goes to its object.
                "preflight" => {
                    app.run("selection.set", json!({"ids": [hidden]})).unwrap();
                    go_to_page(app, 3);
                }
                _ => drop(app.run(jump, params.clone()).unwrap()),
            };
            act(h.state_mut());
            assert!(h.state().hidden_spreads.alert_open(), "{jump}");
            let hit = selection(h.state());
            assert_ne!(hit, before, "{jump}");
            h.run_steps(3);
            assert_eq!(selection(h.state()), hit, "{jump}: the selection waits for the answer");
            if close == "Escape" {
                h.key_press(egui::Key::Escape);
                h.run_steps(3);
                assert!(!h.state().hidden_spreads.alert_open());
            } else {
                answer(&mut h, close);
            }
            if matches!(close, "Show Hidden Spreads" | "Unhide Spread") {
                assert_eq!((selection(h.state()), current_spread(h.state())), (hit, Some(SpreadRef::Doc(2))), "{jump}, {close}");
                continue;
            }
            assert_eq!(selection(h.state()), before, "{jump}, {close}");
            if jump != "preflight" {
                act(h.state_mut());
                assert!(!h.state().hidden_spreads.alert_open(), "{jump}: the next one is in sight");
                let doc = h.state().session.active().unwrap().doc.clone();
                let made = selection(h.state());
                let found = made.items.first().map(|id| id.0).or_else(|| made.text.map(|t| doc.story(t.story).unwrap().frames[0].0));
                assert_eq!(found, Some(later), "{jump}");
                h.state_mut().run("selection.set", json!({"ids": [shape]})).unwrap();
            }
            h.key_press(egui::Key::Delete);
            h.run_steps(3);
            let doc = &h.state().session.active().unwrap().doc;
            assert!(doc.item(designcraft_doc::ItemId(hidden)).is_some(), "{jump}, {close}");
            assert!(doc.item(designcraft_doc::ItemId(shape)).is_none(), "{jump}, {close}: Delete took what was selected");
        }
    }
}

/// Whatever selects it or takes it out of sight, an object no view shows doesn't stay selected; automation can still
/// select it.
#[test]
fn objects_out_of_sight_are_not_selected() {
    type Case = (&'static str, fn(&mut DesignApp, u64, u64));
    let cases: [Case; 4] = [
        ("Find All", |app, _, _| drop(app.run("find.objects", json!({"kind": "text"})).unwrap())),
        ("Unlock All", |app, seen, unseen| {
            app.run("selection.set", json!({"ids": [seen, unseen]})).unwrap();
            app.run("object.lock", json!({})).unwrap();
            app.run("object.unlockAll", json!({})).unwrap();
        }),
        ("Undo", |app, seen, unseen| {
            app.run("view.showHiddenSpreads", json!({"show": true})).unwrap();
            app.run("selection.set", json!({"ids": [seen, unseen]})).unwrap();
            app.run("transform.move", json!({"dx": 10, "dy": 0})).unwrap();
            app.run("view.showHiddenSpreads", json!({"show": false})).unwrap();
            app.run("edit.undo", json!({})).unwrap();
        }),
        ("Go To Link", |app, seen, unseen| drop(app.run("selection.set", json!({"ids": [seen, unseen]})).unwrap())),
    ];
    for (case, select) in cases {
        let mut h = with_hidden_spread(1);
        let (seen, unseen) = (frame(h.state_mut(), 0, "seen"), frame(h.state_mut(), 2, "unseen"));
        h.run_steps(2);
        assert!(selection(h.state()).items.is_empty(), "made where no view shows it");
        select(h.state_mut(), seen, unseen);
        h.run_steps(2);
        assert_eq!(selection(h.state()).items, [designcraft_doc::ItemId(seen)], "{case}");
        assert!(!h.state().hidden_spreads.alert_open(), "{case}");

        let (reply, _answers) = std::sync::mpsc::channel();
        let request = crate::control::ControlRequest {
            method: "engine.execute".into(),
            params: json!({"id": "selection.set", "params": {"ids": [unseen]}}),
            reply,
            agent: None,
        };
        let ctx = h.ctx.clone();
        crate::control::handle(h.state_mut(), &ctx, &request);
        h.run_steps(2);
        assert_eq!(selection(h.state()).items, [designcraft_doc::ItemId(unseen)], "{case}, then automation");
    }
}
