//! Hidden spreads in a window: the canvas, the steps, Presentation and the alert.

use designcraft_doc::ItemId;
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
    app.run("edit.undo", json!({})).unwrap();
    app.run("view.showHiddenSpreads", json!({"show": true})).unwrap();
    app.run("view.goToPage", json!({"page": 4, "reveal": "unhide"})).unwrap();
    assert!(!is_hidden(app, 2), "also when the view shows it");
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

/// Pages 1 | 2-3 | 4-5 | 6-7 | 8 with 4-5 hidden: a selected shape and another one in sight, and the word "needle" on the
/// hidden spread, on spread 3 and in a table on the hidden spread.
struct Scene {
    h: Harness<'static, DesignApp>,
    shape: ItemId,
    hidden: ItemId,
    later: ItemId,
    /// Go to Row as it opens for the table.
    row: crate::dialogs::Dialog,
}

fn scene() -> Scene {
    let mut h = zoomed_out(8);
    let app = h.state_mut();
    let mut square = |x: f64| ItemId(app.run("frame.create", json!({"spread": 0, "rect": [x, 100, x + 50.0, 150]})).unwrap()["id"].as_u64().unwrap());
    let (other, shape) = (square(100.0), square(200.0));
    let (hidden, later) = (ItemId(frame(app, 2, "a needle")), ItemId(frame(app, 3, "a needle")));
    let table = app.run("frame.create", json!({"spread": 2, "rect": [100, 400, 300, 600], "content": "text", "text": ""})).unwrap();
    app.run("text.select", json!({"story": table["story"], "anchor": 0, "focus": 0})).unwrap();
    app.run("table.insert", json!({"rows": 3, "cols": 2})).unwrap();
    app.run("table.select", json!({"rows": [1, 1]})).unwrap();
    crate::menus::activate(app, "table.goToRow", &Value::Null);
    let row = app.ui.dialog.take().unwrap();
    app.run("layout.spreadVisibility", json!({"spreads": [2], "hidden": true})).unwrap();
    // Two selections in a row: only the last one is what an action replaces.
    for id in [other, shape] {
        app.run("selection.set", json!({"ids": [id.0]})).unwrap();
    }
    go_to_page(app, 0);
    h.run_steps(2);
    Scene { h, shape, hidden, later, row }
}

/// A key of the active tool, in the same pass as whatever ran before it.
fn tool_key(app: &mut DesignApp, key: egui::Key) {
    let view = app.view_info();
    super::input::tool_key(app, key, egui::Modifiers::NONE, view);
}

fn has(app: &DesignApp, id: ItemId) -> bool {
    app.session.active().unwrap().doc.item(id).is_some()
}

/// An action selects what it goes to, and that is on a hidden spread. However the alert then ends, the selection is either
/// that, in sight, or what it was before the action, and nothing out of sight can be edited or deleted.
#[test]
fn what_an_action_selected_on_a_hidden_spread_goes_with_the_alert() {
    type Jump = (&'static str, fn(&mut DesignApp, &crate::dialogs::Dialog, ItemId));
    let jumps: [Jump; 6] = [
        ("Find Next", |app, _, _| drop(app.run("find.next", json!({"find": "needle"})).unwrap())),
        ("Find Next (Object)", |app, _, _| drop(app.run("find.nextObject", json!({"kind": "text"})).unwrap())),
        ("Go To Link", |app, _, hidden| {
            let story = app.session.active().unwrap().doc.item(hidden).unwrap().text_frame().unwrap().story;
            app.run("links.goTo", json!({"story": story.0})).unwrap();
        }),
        ("Preflight", |app, _, hidden| {
            let (item, page) = (Some(hidden.0), Some(3));
            let (category, rule) = ("text", "overset");
            let issue = designcraft_engine::cmd::preflight::Issue {
                severity: "warning",
                category,
                rule,
                kind: "overset",
                message: String::new(),
                item,
                page,
            };
            crate::panels::preflight::preflight_go_to(app, &issue);
        }),
        ("Go to Row", |app, row, _| {
            app.ui.dialog = Some(row.clone());
            crate::dialogs::confirm(app).unwrap();
        }),
        // It selects nothing: the selection has nothing to do with the alert.
        ("Go to Page", |app, _, _| go_to_page(app, 3)),
    ];
    let ends = ["Cancel", "Escape", "Show Hidden Spreads", "Unhide Spread", "a tool's key", "a command", "another document"];
    for (jump, go) in jumps {
        for end in ends {
            let case = format!("{jump}, then {end}");
            let Scene { mut h, shape, hidden, later, row } = scene();
            let before = selection(h.state());
            assert_eq!(before.items, [shape], "{case}");
            go(h.state_mut(), &row, hidden);
            assert!(h.state().hidden_spreads.alert_open(), "{case}");
            let hit = selection(h.state());
            assert_eq!(hit != before, jump != "Go to Page", "{case}");
            if !end.starts_with('a') {
                h.run_steps(3);
                assert_eq!(selection(h.state()), hit, "{case}: the selection waits for the answer");
            }
            let app = h.state_mut();
            match end {
                "Escape" => {
                    h.key_press(egui::Key::Escape);
                    h.run_steps(3);
                }
                "a tool's key" => tool_key(app, egui::Key::ArrowDown),
                "a command" => drop(app.run("transform.move", json!({"dx": 5, "dy": 0})).unwrap()),
                "another document" => {
                    app.run("file.new", json!({})).unwrap();
                    h.run_steps(3);
                    h.state_mut().run("file.activate", json!({"index": 0})).unwrap();
                }
                button => answer(&mut h, button),
            }
            let app = h.state_mut();
            assert!(!app.hidden_spreads.alert_open(), "{case}");
            if matches!(end, "Show Hidden Spreads" | "Unhide Spread") {
                assert_eq!((selection(app), current_spread(app)), (hit, Some(SpreadRef::Doc(2))), "{case}");
                continue;
            }
            assert_eq!(selection(app), before, "{case}");
            if jump.starts_with("Find Next") && end == "Cancel" {
                // The table's frame, the second object found, is on the hidden spread too.
                for _ in 0..2 {
                    go(app, &row, hidden);
                    if !app.hidden_spreads.alert_open() {
                        break;
                    }
                    hidden::cancel_alert(app);
                }
                let made = selection(app);
                let story = |id: ItemId| app.session.active().unwrap().doc.item(id).unwrap().text_frame().unwrap().story;
                assert!(made.items == [later] || made.text.is_some_and(|t| t.story == story(later)), "{case}");
                app.run("selection.set", json!({"ids": [shape.0]})).unwrap();
            }
            tool_key(app, egui::Key::Delete);
            assert!(has(app, hidden) && !has(app, shape), "{case}: Delete takes what is selected, and only that");
        }
    }
}

/// Whatever selects objects, those no view shows are not selected when it is done: the next key, which can come in the same
/// pass, would act on them.
#[test]
fn objects_out_of_sight_are_not_selected() {
    type Case = (&'static str, fn(&mut DesignApp, ItemId, ItemId));
    let cases: [Case; 5] = [
        ("Find All", |app, _, _| drop(app.run("find.objects", json!({"kind": "text"})).unwrap())),
        ("Unlock All", |app, seen, unseen| {
            app.run("view.showHiddenSpreads", json!({"show": true})).unwrap();
            app.run("selection.set", json!({"ids": [seen.0, unseen.0]})).unwrap();
            app.run("object.lock", json!({})).unwrap();
            app.run("view.showHiddenSpreads", json!({"show": false})).unwrap();
            app.run("object.unlockAll", json!({})).unwrap();
        }),
        ("Undo", |app, seen, unseen| {
            app.run("view.showHiddenSpreads", json!({"show": true})).unwrap();
            app.run("selection.set", json!({"ids": [seen.0, unseen.0]})).unwrap();
            app.run("transform.move", json!({"dx": 10, "dy": 0})).unwrap();
            app.run("view.showHiddenSpreads", json!({"show": false})).unwrap();
            app.run("edit.undo", json!({})).unwrap();
        }),
        ("Go To Link", |app, seen, unseen| {
            app.run("text.thread", json!({"from": seen.0, "to": unseen.0})).unwrap();
            let story = app.session.active().unwrap().doc.item(seen).unwrap().text_frame().unwrap().story;
            let shown = app.run("links.goTo", json!({"story": story.0})).unwrap();
            assert_eq!(shown["ids"], json!([seen.0, unseen.0]));
        }),
        ("a row", |app, seen, unseen| drop(app.run("selection.set", json!({"ids": [seen.0, unseen.0]})).unwrap())),
    ];
    for (case, select) in cases {
        let mut h = with_hidden_spread(1);
        let app = h.state_mut();
        let seen = ItemId(frame(app, 0, "seen"));
        let unseen =
            ItemId(app.run("frame.create", json!({"spread": 2, "rect": [100, 100, 200, 200], "content": "text"})).unwrap()["id"].as_u64().unwrap());
        assert!(selection(app).items.is_empty(), "made where no view shows it");
        select(app, seen, unseen);
        assert_eq!(selection(app).items, [seen], "{case}");
        assert!(!app.hidden_spreads.alert_open(), "{case}");
        tool_key(app, egui::Key::Delete);
        assert!(has(app, unseen) && !has(app, seen), "{case}");
        app.run("selection.set", json!({"ids": [unseen.0]})).unwrap();
        assert!(app.ui.status.contains("hidden spread"), "{case}: why a row selects nothing");
    }
}

/// Runs engine command `id` as automation does.
fn automate(h: &mut Harness<'_, DesignApp>, id: &str, params: Value) {
    let (reply, _answers) = std::sync::mpsc::channel();
    let request = crate::control::ControlRequest { method: "engine.execute".into(), params: json!({"id": id, "params": params}), reply, agent: None };
    let ctx = h.ctx.clone();
    crate::control::handle(h.state_mut(), &ctx, &request);
    h.run_steps(2);
}

/// Automation can select on a hidden spread, and keeps that selection while it works elsewhere, until a person acts.
#[test]
fn automation_keeps_what_it_selected_on_a_hidden_spread_until_a_person_acts() {
    let mut h = with_hidden_spread(1);
    let unseen = ItemId(frame(h.state_mut(), 2, "unseen"));
    h.run_steps(2);
    automate(&mut h, "selection.set", json!({"ids": [unseen.0]}));
    assert_eq!(selection(h.state()).items, [unseen]);
    automate(&mut h, "file.new", json!({}));
    automate(&mut h, "file.activate", json!({"index": 0}));
    assert_eq!(selection(h.state()).items, [unseen], "after work in another document");
    tool_key(h.state_mut(), egui::Key::Delete);
    assert!(has(h.state(), unseen) && selection(h.state()).items.is_empty(), "a person's Delete");
}

/// Find Next (Object) ends after its last hit also when that is on a hidden spread and the alert was cancelled.
#[test]
fn a_search_that_ends_on_a_hidden_spread_does_not_start_again() {
    let Scene { mut h, later, .. } = scene();
    let app = h.state_mut();
    app.run("selection.set", json!({"ids": [later.0]})).unwrap();
    app.run("edit.clear", json!({})).unwrap();
    let mut found = 0;
    for _ in 0..5 {
        let hit = app.run("find.nextObject", json!({"kind": "text"})).unwrap();
        assert_eq!(app.hidden_spreads.alert_open(), !hit.is_null());
        found += usize::from(!hit.is_null());
        hidden::cancel_alert(app);
    }
    assert_eq!(found, 2, "the two text frames on the hidden spread, once each");
}

fn find_next_object(app: &mut DesignApp) {
    app.run("find.nextObject", json!({"kind": "text"})).unwrap();
    assert!(app.hidden_spreads.alert_open());
}

/// A jump while the alert asks about an earlier one is another action: that alert closes as with Cancel, and the new one, if
/// the jump needs one, is about its own page.
#[test]
fn a_second_jump_asks_about_its_own_page() {
    type Jump = (&'static str, fn(&mut DesignApp, usize));
    let jumps: [Jump; 6] = [
        ("Pages panel, bookmark", go_to_page),
        ("page box", |app, abs| {
            let entries = page_box(app).unwrap();
            page_box_go(app, &entries, abs);
        }),
        ("Go to Page", |app, abs| {
            app.ui.dialog = Some(crate::dialogs::Dialog::new("goToPage", json!({"page": (abs + 1).to_string()})));
            crate::dialogs::confirm(app).unwrap();
        }),
        ("view.goToPage", |app, abs| drop(app.run("view.goToPage", json!({"page": abs + 1})).unwrap())),
        ("a place on a spread", |app, abs| {
            let (si, page) = page_bounds(app, abs);
            go_to_spread_rect(app, SpreadRef::Doc(si), page);
        }),
        ("Margins and Columns", |app, abs| {
            let doc = app.session.active().unwrap().doc.clone();
            let (si, page) = doc.page_loc(abs).unwrap();
            crate::panels::properties::margins_and_columns(app, &doc, SpreadRef::Doc(si), page);
        }),
    ];
    for (jump, go) in jumps {
        let Scene { mut h, .. } = scene();
        let app = h.state_mut();
        app.run("layout.spreadVisibility", json!({"spreads": [3], "hidden": true})).unwrap();
        let before = selection(app);
        find_next_object(app);
        go(app, 5);
        assert!(app.hidden_spreads.alert_open() && app.ui.dialog.is_none(), "{jump}");
        assert_eq!(selection(app), before, "{jump}: the first one is cancelled");
        answer(&mut h, "Unhide Spread");
        assert_eq!((is_hidden(h.state(), 2), is_hidden(h.state(), 3)), (true, false), "{jump}: the spread of the second page");
        assert_eq!(current_spread(h.state()), Some(SpreadRef::Doc(3)), "{jump}");
        let dialog = h.state_mut().ui.dialog.take();
        assert_eq!(dialog.is_some(), jump == "Margins and Columns", "{jump}: what was asked for goes on after the answer");

        let app = h.state_mut();
        find_next_object(app);
        go(app, 7);
        assert!(!app.hidden_spreads.alert_open(), "{jump}: a page in sight needs no alert");
        assert_eq!((selection(app), current_page(app)), (before, Some(7)), "{jump}");
        assert_eq!(app.ui.dialog.is_some(), jump == "Margins and Columns", "{jump}");
    }

    let Scene { mut h, .. } = scene();
    let app = h.state_mut();
    let before = selection(app);
    find_next_object(app);
    step_spread(app, 1);
    assert!(!app.hidden_spreads.alert_open() && selection(app) == before, "a step");
    app.run("layout.parents.edit", json!({"on": true})).unwrap();
    go_to_page(app, 3);
    assert!(app.hidden_spreads.alert_open());
    let doc = app.session.active().unwrap().doc.clone();
    crate::panels::properties::margins_and_columns(app, &doc, SpreadRef::Parent(0), 0);
    assert!(!app.hidden_spreads.alert_open() && app.ui.dialog.is_some(), "Margins and Columns for a parent");
}

/// Has the window save document `index` as if the save had waited for its linked files.
fn save_later(h: &mut Harness<'_, DesignApp>, index: usize, dir: &std::path::Path) {
    let app = h.state_mut();
    let uid = app.session.documents()[index].uid;
    let path = dir.join(format!("{uid}.designcraft"));
    let to = path.to_string_lossy().into_owned();
    let save = move |app: &mut DesignApp| app.run("file.saveAs", json!({"path": to}));
    app.waiting_save = Some(crate::WaitingSave { uid, roots: None, save: Box::new(save) });
    h.run_steps(3);
    assert!(h.state().waiting_save.is_none() && path.exists());
    std::fs::remove_file(path).unwrap();
}

/// No person acts when the window finishes something it was asked for earlier.
#[test]
fn what_the_window_finishes_by_itself_leaves_the_alert_and_what_automation_selected() {
    type Work = (&'static str, fn(&mut Harness<'_, DesignApp>, &std::path::Path));
    let works: [Work; 4] = [
        ("a save", |h, dir| save_later(h, 0, dir)),
        ("a save of another document", |h, dir| save_later(h, 1, dir)),
        ("links found", |h, dir| {
            let found = vec![(designcraft_doc::AssetId(1), dir.join("none.png"))];
            let search = designcraft_engine::cmd::MissingSearch { found, ..Default::default() };
            let ctx = h.ctx.clone();
            h.state_mut().relink_found(&search, &ctx, &None);
        }),
        ("a preview let go", |h, _| {
            h.state_mut().live_preview = crate::LivePreview { open: true, held: false };
            h.run_steps(2);
            assert!(!h.state().live_preview_open());
        }),
    ];
    let dir = tempfile::tempdir().unwrap();
    for (work, finish) in works {
        for automated in [false, true] {
            let case = format!("{work}, automated {automated}");
            let Scene { mut h, shape, hidden, .. } = scene();
            h.state_mut().run("file.new", json!({})).unwrap();
            h.state_mut().run("file.activate", json!({"index": 0})).unwrap();
            h.run_steps(2);
            if automated {
                automate(&mut h, "selection.set", json!({"ids": [hidden.0]}));
            } else {
                find_next_object(h.state_mut());
            }
            let made = selection(h.state());
            assert_eq!(made.items, [hidden], "{case}");
            finish(&mut h, dir.path());
            h.run_steps(3);
            assert_eq!((selection(h.state()), h.state().hidden_spreads.alert_open()), (made, !automated), "{case}");
            if !automated {
                answer(&mut h, "Cancel");
                assert_eq!(selection(h.state()).items, [shape], "{case}: Cancel gives the selection back");
            }
        }
    }

    let Scene { mut h, hidden, .. } = scene();
    hidden::unattended(h.state_mut(), |app| app.run("selection.set", json!({"ids": [hidden.0]}))).unwrap();
    assert!(selection(h.state()).items.is_empty(), "what it selects itself out of sight");
}

/// The first pane doesn't show hidden spreads and the second does: what a search found there is in sight.
#[test]
fn cancel_keeps_what_the_other_pane_shows() {
    for end in ["Cancel", "another document"] {
        let Scene { mut h, hidden, .. } = scene();
        h.state_mut().split = true;
        h.run_steps(3);
        h.state_mut().focus_pane = 1;
        h.run_steps(2);
        h.state_mut().run("view.showHiddenSpreads", json!({"show": true})).unwrap();
        h.state_mut().focus_pane = 0;
        h.run_steps(2);
        assert!(!shows_hidden_spreads(h.state()));
        find_next_object(h.state_mut());
        if end == "Cancel" {
            answer(&mut h, end);
        } else {
            h.state_mut().run("file.new", json!({})).unwrap();
            h.run_steps(3);
            h.state_mut().run("file.activate", json!({"index": 0})).unwrap();
        }
        assert!(!h.state().hidden_spreads.alert_open(), "{end}");
        assert_eq!(selection(h.state()).items, [hidden], "{end}");
    }
}

/// The New Window showed hidden spreads and was closed with its close button: nothing shows them any more.
#[test]
fn a_closed_new_window_shows_no_hidden_spreads() {
    let Scene { mut h, shape, hidden, .. } = scene();
    h.state_mut().run("window.newWindow", json!({})).unwrap();
    h.run_steps(3);
    h.state_mut().switch_pane(1);
    h.state_mut().run("view.showHiddenSpreads", json!({"show": true})).unwrap();
    h.state_mut().switch_pane(0);
    let app = h.state_mut();
    app.close_second_window();
    assert!(!app.second_window);
    find_next_object(app);
    hidden::cancel_alert(app);
    assert_eq!(selection(app).items, [shape]);
    tool_key(app, egui::Key::Delete);
    assert!(has(app, hidden) && !has(app, shape));
}

/// The caret was in a live caption, and links found while the alert asks change the caption's text: the caret that Cancel
/// gives back is between two characters.
#[test]
fn a_caret_given_back_fits_the_text_as_it_is_now() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = (dir.path().join("a".repeat(40)), dir.path().join("é".repeat(20)));
    for folder in [&old, &new] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("g.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#).unwrap();
    }
    for odd in [0, 1] {
        let Scene { mut h, hidden, .. } = scene();
        let app = h.state_mut();
        let place = json!({"path": old.join("g.svg").to_string_lossy(), "spread": 0, "rect": [100, 300, 200, 400]});
        let asset = app.session.execute("file.place", &place).unwrap()["asset"].as_u64().unwrap();
        let made = app.session.execute("object.caption", &json!({"text": "{path}", "live": true})).unwrap();
        let story_of = |app: &DesignApp, id: ItemId| app.session.active().unwrap().doc.item(id).unwrap().text_frame().unwrap().story;
        let story = story_of(app, ItemId(made["ids"][0].as_u64().unwrap()));
        let text = |app: &DesignApp| app.session.active().unwrap().doc.story(story).unwrap().text.clone();
        let at = text(app).find("aaaa").unwrap() + 6 + odd;
        app.run("text.select", json!({"story": story.0, "anchor": at, "focus": at})).unwrap();
        let to = story_of(app, hidden);
        app.run("links.goTo", json!({"story": to.0})).unwrap();
        assert!(app.hidden_spreads.alert_open());
        std::fs::remove_file(old.join("g.svg")).unwrap_or_default();
        let found = vec![(designcraft_doc::AssetId(asset), new.join("g.svg"))];
        let search = designcraft_engine::cmd::MissingSearch { found, ..Default::default() };
        let ctx = h.ctx.clone();
        let app = h.state_mut();
        app.relink_found(&search, &ctx, &None);
        assert!(text(app).contains('é'), "{odd}: the caption changed");
        hidden::cancel_alert(app);
        if let Some(caret) = selection(app).text {
            assert!(text(app).is_char_boundary(caret.focus) && text(app).is_char_boundary(caret.anchor), "{odd}");
        }
        std::fs::write(old.join("g.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#).unwrap();
    }
}

/// Turning the split off leaves the New Window, which is open instead of it, as it is.
#[test]
fn ending_a_split_keeps_what_the_new_window_shows() {
    let Scene { mut h, .. } = scene();
    h.state_mut().run("window.newWindow", json!({})).unwrap();
    h.run_steps(3);
    let app = h.state_mut();
    app.switch_pane(1);
    app.run("view.showHiddenSpreads", json!({"show": true})).unwrap();
    app.run("window.split", json!({"on": false})).unwrap();
    app.switch_pane(1);
    assert!(app.second_window && shows_hidden_spreads(app));
}

/// Cancel gives a caret back that the view had been scrolled away from: the view stays.
#[test]
fn a_caret_given_back_does_not_pull_the_view() {
    let Scene { mut h, later, .. } = scene();
    let app = h.state_mut();
    let story = app.session.active().unwrap().doc.item(later).unwrap().text_frame().unwrap().story;
    app.run("text.select", json!({"story": story.0, "anchor": 1, "focus": 1})).unwrap();
    h.run_steps(3);
    let v = h.state_mut().view_mut().unwrap();
    v.origin.y -= 20_000.0;
    let away = v.origin;
    h.run_steps(3);
    assert_eq!(h.state().view().unwrap().origin, away);
    find_next_object(h.state_mut());
    answer(&mut h, "Cancel");
    assert!(selection(h.state()).text.is_some(), "the caret is back");
    assert_eq!(h.state().view().unwrap().origin, away);
}

/// Unhiding pairs page 5 with page 6, which moves it on its spread: the view still goes to the place on it.
#[test]
fn a_place_on_a_page_that_unhiding_moves_is_still_gone_to() {
    let mut h = with_hidden_spread(1);
    // Pages 1 | 2-3 | 4 | (5) | (6) | 7 | 8-9.
    let app = h.state_mut();
    app.run("layout.pages.insert", json!({"after": 0})).unwrap();
    app.run("layout.spreadVisibility", json!({"pages": [5, 6], "hidden": true})).unwrap();
    for abs in [4, 5] {
        let app = h.state_mut();
        let page = app.session.active().unwrap().doc.page(abs).unwrap().id;
        let (si, bounds) = page_bounds(app, abs);
        app.view_mut().unwrap().zoom = 2.0;
        go_to_spread_rect(app, SpreadRef::Doc(si), bounds);
        assert!(app.hidden_spreads.alert_open());
        answer(&mut h, "Unhide Spread");
        let app = h.state_mut();
        let now = current_page(app).unwrap();
        assert_eq!(app.session.active().unwrap().doc.page(now).unwrap().id, page, "page {}", abs + 1);
        app.run("edit.undo", json!({})).unwrap();
        go_to_page(app, 0);
        h.run_steps(2);
    }
}
