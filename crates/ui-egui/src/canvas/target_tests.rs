//! The targeted page: what a press on the canvas and the page jumps make current, and when scrolling gives it up.

use egui_kittest::Harness;

use super::*;

/// `pages` facing pages in a window, zoomed out far enough to show several spreads.
pub(super) fn zoomed_out(pages: usize) -> Harness<'static, DesignApp> {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": pages, "facingPages": true})).unwrap();
    app.session.set_tool("selection");
    let mut h = crate::test_window::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(0.25).build_ui_state(
        |ui, app: &mut DesignApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    h.state_mut().run("view.zoom", json!({"zoom": 0.12})).unwrap();
    h.run_steps(2);
    h
}

/// Canvas point of `p`, in the coordinates of document spread `si`.
fn canvas_point(app: &DesignApp, si: usize, p: Point) -> Point {
    app.session.active().unwrap().canvas_layout().to_canvas(SpreadRef::Doc(si), p)
}

pub(super) fn press(h: &mut Harness<'_, DesignApp>, si: usize, p: Point) {
    let app = h.state();
    let rect = app.canvas_rect.unwrap();
    let at = Xf::new(rect, app.view().unwrap()).to_screen(canvas_point(app, si, p));
    assert!(rect.contains(at), "{at:?} is in view");
    h.hover_at(at);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
        h.step();
    }
    h.run_steps(2);
}

pub(super) fn page_bounds(app: &DesignApp, abs: usize) -> (usize, DRect) {
    let doc = &app.session.active().unwrap().doc;
    let (si, pi) = doc.page_loc(abs).unwrap();
    (si, doc.spreads[si].pages[pi].bounds())
}

#[test]
fn a_press_targets_its_page_until_the_view_goes_to_another_spread() {
    // Pages 1 | 2-3 | 4-5 | 6-7 | 8, page 4 in the middle.
    let mut h = zoomed_out(8);
    go_to_page(h.state_mut(), 3);
    h.run_steps(2);
    let before = *h.state().view().unwrap();
    let (si, page7) = page_bounds(h.state(), 6);
    press(&mut h, si, page7.center());
    assert_eq!(current_page(h.state()), Some(6));
    assert_eq!(h.state().view().unwrap().origin, before.origin, "the view stays");
    // The pasteboard beside a spread is its nearest page's.
    let (si, page6) = page_bounds(h.state(), 5);
    press(&mut h, si, Point::new(page6.x0 - 40.0, page6.center().y));
    assert_eq!(current_page(h.state()), Some(5));
    // Scrolling to spread 2-3 gives the target up, and scrolling back doesn't return it.
    let (si, page2) = page_bounds(h.state(), 1);
    let to = canvas_point(h.state(), si, page2.center());
    let r = h.state().canvas_rect.unwrap();
    let half = designcraft_geom::Vec2::new(r.width() as f64 / 2.0 / before.zoom, r.height() as f64 / 2.0 / before.zoom);
    h.state_mut().view_mut().unwrap().origin = to - half;
    h.run_steps(2);
    assert_eq!(current_page(h.state()), Some(1));
    h.state_mut().view_mut().unwrap().origin = before.origin;
    h.run_steps(2);
    assert_eq!(current_page(h.state()), Some(3));
}

/// Go to Page starts at the page the view shows most of, not at a page at its edge that was clicked.
#[test]
fn go_to_page_starts_at_the_page_most_in_view() {
    let mut h = zoomed_out(8);
    let starts_at = |h: &mut Harness<'static, DesignApp>| {
        h.state_mut().run("view.goToPage", json!({})).unwrap();
        h.state_mut().ui.dialog.take().unwrap().s("page")
    };
    go_to_page(h.state_mut(), 3);
    h.run_steps(2);
    // Zoomed in until page 5, beside page 4, only shows its edge.
    let (si, page4) = page_bounds(h.state(), 3);
    let centre = canvas_point(h.state(), si, page4.center());
    let r = h.state().canvas_rect.unwrap();
    let zoom = f64::from(r.width()) / (page4.width() * 1.3);
    let view = h.state_mut().view_mut().unwrap();
    view.zoom = zoom;
    view.origin = centre - designcraft_geom::Vec2::new(r.width() as f64 / 2.0 / zoom, r.height() as f64 / 2.0 / zoom);
    h.run_steps(2);
    let (si, page5) = page_bounds(h.state(), 4);
    press(&mut h, si, Point::new(page5.x0 + page5.width() * 0.05, page5.center().y));
    assert_eq!(current_page(h.state()), Some(4), "the press makes page 5 the current one");
    assert_eq!(starts_at(&mut h), "4");
    // With both pages wholly in view, the current one.
    h.state_mut().run("view.fitSpread", json!({})).unwrap();
    h.run_steps(2);
    let (si, page5) = page_bounds(h.state(), 4);
    press(&mut h, si, page5.center());
    assert_eq!(starts_at(&mut h), "5");
}

#[test]
fn a_press_on_an_object_targets_the_page_holding_its_centre() {
    let mut h = zoomed_out(8);
    let ((si, page4), (_, page5)) = (page_bounds(h.state(), 3), page_bounds(h.state(), 4));
    let x = page4.x1 - 100.0;
    h.state_mut().run("frame.create", json!({"spread": si, "rect": [x, 100, page5.x1 - 50.0, 300]})).unwrap();
    h.state_mut().run("edit.deselectAll", json!({})).unwrap();
    go_to_page(h.state_mut(), 3);
    h.run_steps(2);
    // The frame's left edge is on page 4; most of the frame is on page 5.
    press(&mut h, si, Point::new(x, 200.0));
    assert_eq!(h.state().session.active().unwrap().selection.items.len(), 1, "the press took the frame");
    assert_eq!(current_page(h.state()), Some(4));
}

#[test]
fn go_to_page_opens_a_parent_and_the_page_steps_then_walk_the_parents() {
    let mut h = zoomed_out(4);
    let app = h.state_mut();
    app.run("layout.parents.new", json!({"prefix": "B", "name": "Chapter Opener"})).unwrap();
    go_to_page(app, 2);
    let before = *app.view().unwrap();
    for page in [json!("x"), json!(0), json!(-1), json!(1.5), json!(5), json!(5.0), json!(1e300), json!(u64::MAX)] {
        assert!(app.run("view.goToPage", json!({"page": page})).is_err(), "{page}");
    }
    assert_eq!((current_page(app), app.view().unwrap().origin), (Some(2), before.origin), "a refused page goes nowhere");
    let opened = app.run("view.goToPage", json!({"page": "b"})).unwrap();
    h.run_steps(2);
    let app = h.state_mut();
    let parents: Vec<u64> = app.session.active().unwrap().doc.parents.iter().map(|p| p.id.0).collect();
    assert_eq!(opened["parent"].as_u64(), Some(parents[1]));
    assert_eq!(current_parent_page(app), Some((1, 0)), "its first page is the target");
    let zoom = app.view().unwrap().zoom;
    for (command, parent) in [("view.nextPage", 1), ("view.previousPage", 0), ("view.previousPage", 0), ("view.lastPage", 1)] {
        app.run(command, json!({})).unwrap();
        assert_eq!(current_parent_page(app).map(|(i, _)| i), Some(parent), "{command}");
    }
    assert_eq!(app.view().unwrap().zoom, zoom);
    // A whole number is a position however JSON writes it.
    app.run("view.goToPage", json!({"page": 1.0})).unwrap();
    assert_eq!(current_page(app), Some(0));
    app.run("view.goToPage", json!({"page": "3"})).unwrap();
    h.run_steps(2);
    assert!(!h.state().session.active().unwrap().editing_parents);
    assert_eq!(current_page(h.state()), Some(2));
}

/// A press on a page takes the place of what is selected in the Pages panel, a parent too: the current page is then what
/// the panel's commands act on.
#[test]
fn a_press_selects_its_page_in_the_pages_panel() {
    use crate::panels::pages::{explicit_selection, select_parent, selected_parent};
    let mut h = zoomed_out(8);
    let parent = h.state().session.active().unwrap().doc.parents[0].id;
    select_parent(h.state_mut(), Some(parent));
    let doc = h.state().session.active().unwrap().doc.clone();
    assert_eq!(explicit_selection(h.state(), &doc), Some(vec![]));
    let (si, page) = page_bounds(h.state(), 3);
    press(&mut h, si, page.center());
    assert_eq!((selected_parent(h.state()), explicit_selection(h.state(), &doc)), (None, None));
    assert_eq!(current_page(h.state()), Some(3));
}

/// Text pasted from another app lies on the targeted page, also when another spread is in the middle of the view.
#[test]
fn a_paste_lands_on_the_targeted_page_away_from_the_middle() {
    let mut h = zoomed_out(8);
    go_to_page(h.state_mut(), 3);
    h.run_steps(2);
    let (si, page7) = page_bounds(h.state(), 6);
    press(&mut h, si, page7.center());
    let count = |app: &DesignApp| app.session.active().unwrap().doc.spreads[si].items.len();
    let before = count(h.state());
    h.state_mut().run("edit.paste", json!({"text": "from another app"})).unwrap();
    assert_eq!(count(h.state()), before + 1);
    let doc = &h.state().session.active().unwrap().doc;
    let pasted = doc.spreads[si].items.iter().next_back().unwrap().bounds().center();
    assert!(page7.contains(pasted), "{pasted:?} on {page7:?}");
}

/// With only a part of the targeted page in view, what has no place of its own goes to the middle of that part; with the
/// page in the middle of the view, to that middle.
#[test]
fn the_middle_of_the_view_is_on_the_part_of_the_target_it_shows() {
    let mut h = zoomed_out(8);
    let (si, page3) = page_bounds(h.state(), 2);
    let app = h.state_mut();
    go_to_page(app, 2);
    app.run("view.zoom", json!({"zoom": 2.0})).unwrap();
    let centre = view_centre(app).unwrap();
    assert!((centre.1 - page3.center()).hypot() < 1.0, "{centre:?}");
    // The facing page 2 in the middle of the view, a strip of page 3 at its right.
    let r = app.canvas_rect.unwrap();
    let width = r.width() as f64 / 2.0;
    app.view_mut().unwrap().origin.x -= page3.width() / 2.0 + width / 4.0;
    assert_eq!(current_page(app), Some(2), "its spread is still in the middle");
    let (sr, at) = view_centre(app).unwrap();
    assert_eq!(sr, SpreadRef::Doc(si));
    assert!(page3.x0 < at.x && at.x < page3.x0 + width / 4.0, "{at:?} in the strip of {page3:?}");
}

/// A page of A stays selected by the Page tool while Next Page goes on to B: the page box names B, and the panel's
/// commands act on it.
#[test]
fn a_parent_step_goes_past_the_page_tools_selection() {
    let mut h = zoomed_out(4);
    let app = h.state_mut();
    app.run("layout.parents.new", json!({"prefix": "B", "name": "Cover"})).unwrap();
    app.run("layout.parents.edit", json!({"on": true})).unwrap();
    let parents: Vec<_> = app.session.active().unwrap().doc.parents.iter().map(|p| p.id).collect();
    app.run("layout.selectParentPage", json!({"parent": parents[0].0, "page": 0})).unwrap();
    crate::panels::pages::select_parent(app, Some(parents[0]));
    app.run("view.nextPage", json!({})).unwrap();
    h.run_steps(2);
    let app = h.state();
    assert_eq!(page_box(app).unwrap().current_name(), "B-Cover");
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(crate::panels::pages::target_parent(app, doc), Some(parents[1]));
}

/// First Page goes to the first page of the first parent also from its second one, which the Page tool holds.
#[test]
fn a_parent_step_takes_over_from_another_page_of_the_same_parent() {
    let mut h = zoomed_out(4);
    let app = h.state_mut();
    app.run("layout.parents.edit", json!({"on": true})).unwrap();
    let parent = app.session.active().unwrap().doc.parents[0].id;
    app.run("layout.selectParentPage", json!({"parent": parent.0, "page": 1})).unwrap();
    app.run("view.firstPage", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().selection.parent_page, None);
}

/// Power Zoom zooms out to the spread in the middle of the view, whichever page is targeted.
#[test]
fn power_zoom_starts_from_the_spread_in_the_middle() {
    let mut h = zoomed_out(8);
    go_to_page(h.state_mut(), 3);
    h.run_steps(2);
    let (si, page7) = page_bounds(h.state(), 6);
    press(&mut h, si, page7.center());
    let app = h.state_mut();
    apply_view_request(app, &json!({"powerZoom": "start"}));
    let (v, r) = (*app.view().unwrap(), app.canvas_rect.unwrap());
    let middle = v.origin + designcraft_geom::Vec2::new(r.width() as f64 / 2.0 / v.zoom, r.height() as f64 / 2.0 / v.zoom);
    let over = app.session.active().unwrap().canvas_layout().spread_containing(middle, 0.0).map(|(sr, _)| sr);
    assert_eq!(over, Some(SpreadRef::Doc(page_bounds(app, 3).0)));
}

/// A way to change which parent is shown or picked, or to leave it as it is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// A click on a row, an arrow key in the list and Select by Name all pick the row.
    PickRow,
    OpenRow,
    PageBox,
    GoToPage,
    NextPage,
    PreviousPage,
    LastPage,
    NextSpread,
    PreviousSpread,
    GoToRow,
    PageTool,
    Deselect,
    Press,
    Scroll,
    Zoom,
    GoBack,
    AddAndUndo,
    Redo,
    Delete,
    LeaveAndOpen,
    /// The split view's other pane, or the other window.
    OtherPane,
    OtherDocument,
    SelectPage,
    FitSelection,
    /// Fit Selection in Window over objects on two parents: the first selected one's is the current one.
    FitSelectionOnTwo,
    /// Go To Link, standing for every command that goes to an object by selecting it.
    GoToObject,
    /// The row of the parent whose page the Page tool holds.
    PickHeldRow,
    /// Started and left.
    Presentation,
}

impl Way {
    const ALL: [Way; 28] = [
        Way::PickRow,
        Way::OpenRow,
        Way::PageBox,
        Way::GoToPage,
        Way::NextPage,
        Way::PreviousPage,
        Way::LastPage,
        Way::NextSpread,
        Way::PreviousSpread,
        Way::GoToRow,
        Way::PageTool,
        Way::Deselect,
        Way::Press,
        Way::Scroll,
        Way::Zoom,
        Way::GoBack,
        Way::AddAndUndo,
        Way::Redo,
        Way::Delete,
        Way::LeaveAndOpen,
        Way::OtherPane,
        Way::OtherDocument,
        Way::SelectPage,
        Way::FitSelection,
        Way::FitSelectionOnTwo,
        Way::GoToObject,
        Way::PickHeldRow,
        Way::Presentation,
    ];

    /// Goes this way from parent `cur` of `count`, to another one where it can. The parent it must lead to; `None` where
    /// the readers only have to agree.
    fn go(self, h: &mut Harness<'_, DesignApp>, cur: usize, count: usize) -> Option<usize> {
        let to = (cur + 1) % count;
        let app = h.state_mut();
        let id = app.session.active().unwrap().doc.parents[to].id;
        let sr = SpreadRef::Parent(to);
        match self {
            Way::PickRow => crate::panels::pages::select_parent(app, Some(id)),
            Way::OpenRow => {
                crate::panels::pages::select_parent(app, Some(id));
                app.run("layout.parents.edit", json!({"on": true, "parent": id.0})).unwrap();
            }
            Way::PageBox => {
                let b = page_box(app).unwrap();
                page_box_go(app, &b, b.pages + to);
            }
            Way::GoToPage => {
                let label = app.session.active().unwrap().doc.parents[to].parent.as_ref().unwrap().label();
                app.run("view.goToPage", json!({"page": label})).unwrap();
            }
            Way::NextPage | Way::NextSpread => {
                app.run(if self == Way::NextPage { "view.nextPage" } else { "view.nextSpread" }, json!({})).unwrap();
                return Some((cur + 1).min(count - 1));
            }
            Way::PreviousPage | Way::PreviousSpread => {
                app.run(if self == Way::PreviousPage { "view.previousPage" } else { "view.previousSpread" }, json!({})).unwrap();
                return Some(cur.saturating_sub(1));
            }
            Way::LastPage => {
                app.run("view.lastPage", json!({})).unwrap();
                return Some(count - 1);
            }
            Way::GoToRow => go_to_spread_rect(app, sr, DRect::new(100.0, 100.0, 200.0, 120.0)),
            Way::PageTool => {
                let page = app.session.active().unwrap().doc.parents[to].pages.len() - 1;
                app.run("layout.selectParentPage", json!({"parent": id.0, "page": page})).unwrap();
            }
            Way::Deselect => {
                app.run("edit.deselectAll", json!({})).unwrap();
                return None;
            }
            Way::Press => {
                // Far enough out to see it.
                app.run("view.fitSpread", json!({})).unwrap();
                app.run("view.zoom", json!({"zoom": 0.08})).unwrap();
                let at = app.session.active().unwrap().canvas_layout().to_canvas(sr, Point::new(50.0, 50.0));
                super::view::target_pressed_page(app, at, None);
            }
            Way::Scroll => {
                let st = app.session.active().unwrap();
                let kept = app.view_key().and_then(|k| app.page_targets.get(&k)).is_some_and(|t| t.kept);
                let (r, layout) = (app.canvas_rect.unwrap(), st.canvas_layout());
                // Nor does the view go to another spread, which would give the current one up, when that is in the middle. The
                // current one's page then has to stay in view.
                let there = super::view::middle_slot(app, &layout).is_some_and(|i| layout.slots[i].spread == sr);
                let held = kept || st.selection.parent_page.is_some();
                let centre = layout.slot(sr).unwrap().bounds.center();
                let v = app.view_mut().unwrap();
                v.origin = centre - designcraft_geom::Vec2::new(r.width() as f64 / 2.0 / v.zoom, r.height() as f64 / 2.0 / v.zoom);
                return Some(if held || (there && targeted_page_shows(app, cur)) { cur } else { to });
            }
            Way::Zoom => {
                app.run("view.zoomIn", json!({})).unwrap();
                return None;
            }
            Way::GoBack => {
                app.run("view.goBack", json!({})).unwrap();
                return Some(cur);
            }
            Way::AddAndUndo => {
                app.run("layout.parents.new", json!({})).unwrap();
                app.run("edit.undo", json!({})).unwrap();
                return None;
            }
            Way::Redo => {
                for command in ["layout.parents.new", "edit.undo", "edit.redo"] {
                    app.run(command, json!({})).unwrap();
                }
                agreed(app, "with a parent added again");
                // Gone again, so that the walk keeps its three parents.
                let added = app.session.active().unwrap().doc.parents.last().unwrap().id;
                app.run("layout.parents.delete", json!({"id": added.0})).unwrap();
                return None;
            }
            Way::Delete => {
                app.run("layout.parents.new", json!({})).unwrap();
                app.run("layout.parents.delete", json!({"id": app.session.active().unwrap().doc.parents[cur].id.0})).unwrap();
                return None;
            }
            Way::LeaveAndOpen => {
                let left = app.session.active().unwrap().doc.parents[cur].id;
                let pages = app.ui.pages_selection.clone().filter(|s| !s.pages.is_empty());
                app.run("layout.parents.edit", json!({"on": false})).unwrap();
                let doc = app.session.active().unwrap().doc.clone();
                // Its row stays selected, or the pages picked meanwhile.
                assert_eq!(crate::panels::pages::target_parent(app, &doc), pages.is_none().then_some(left));
                assert_eq!(app.ui.pages_selection.as_ref().map(|s| &s.pages), pages.as_ref().map(|s| &s.pages));
                app.run("layout.parents.edit", json!({"on": true, "parent": id.0})).unwrap();
            }
            Way::OtherPane => {
                app.focus_pane = 1 - app.focus_pane;
                app.switch_pane(app.focus_pane);
                return None;
            }
            Way::OtherDocument => {
                app.run("file.activate", json!({"index": 1})).unwrap();
                h.step();
                h.state_mut().run("file.activate", json!({"index": 0})).unwrap();
                return Some(cur);
            }
            Way::SelectPage => {
                let st = app.session.active().unwrap();
                let page = st.doc.page(1).unwrap().id;
                let (uid, identity_epoch, removal_seq, checked_revision) = (st.uid, st.identity_epoch, st.page_removal_seq, st.revision);
                let selection =
                    crate::state::PagesSelection { uid, identity_epoch, removal_seq, checked_revision, pages: vec![page], anchor: Some(page) };
                crate::panels::pages::select_parent(app, None);
                app.ui.pages_selection = Some(selection);
                return Some(cur);
            }
            Way::FitSelection => {
                let spread = json!({"kind": "parent", "index": to});
                let frame = app.run("frame.create", json!({"spread": spread, "rect": [50, 50, 150, 150]})).unwrap();
                app.run("selection.set", json!({"ids": [frame["id"]]})).unwrap();
                app.run("view.fitSelection", json!({})).unwrap();
            }
            Way::FitSelectionOnTwo => {
                // As far apart as there is, for another parent to be in the middle of the view.
                let ids = [to, if to == 0 { count - 1 } else { 0 }].map(|index| {
                    let spread = json!({"kind": "parent", "index": index});
                    app.run("frame.create", json!({"spread": spread, "rect": [50, 50, 150, 150]})).unwrap()["id"].clone()
                });
                app.run("selection.set", json!({"ids": ids})).unwrap();
                app.run("view.fitSelection", json!({})).unwrap();
            }
            Way::GoToObject => {
                let text = json!({"spread": {"kind": "parent", "index": to}, "rect": [50, 50, 150, 150], "content": "text", "text": "word"});
                let frame = app.run("frame.create", text).unwrap();
                app.run("edit.deselectAll", json!({})).unwrap();
                app.run("links.goTo", json!({"story": frame["story"]})).unwrap();
                // The view stays, and a parent out of view isn't made the current one.
                if !(0..app.session.active().unwrap().doc.parents[to].pages.len()).any(|page| parent_page_shows(app, to, page)) {
                    return None;
                }
            }
            Way::PickHeldRow => {
                let held = app.session.active().unwrap().doc.parents[cur].clone();
                app.run("layout.selectParentPage", json!({"parent": held.id.0, "page": held.pages.len() - 1})).unwrap();
                crate::panels::pages::select_parent(app, Some(held.id));
                return Some(cur);
            }
            Way::Presentation => {
                let pane = app.focus_pane;
                app.run("view.screenMode", json!({"mode": "presentation"})).unwrap();
                h.step();
                let app = h.state_mut();
                assert!(app.focus_pane == pane && presents_the_focused_pane(app), "Presentation shows pane {pane}, which had the focus");
                agreed(app, "in Presentation");
                app.run("view.screenMode", json!({"mode": "normal"})).unwrap();
                h.step();
                return None;
            }
        }
        Some(to)
    }
}

/// The parent every reader names; the rulers and a dragged guide's readout alone measure the spread in the middle of the
/// view. The page commands act on
/// the pages picked in the panel, and on none without.
fn agreed(app: &mut DesignApp, after: &str) -> usize {
    assert_eq!(app.pane, app.focus_pane, "the panels and the commands act on one pane, {after}");
    let st = app.session.active().unwrap();
    let (doc, layout) = (st.doc.clone(), st.canvas_layout());
    let current = current_parent(app).unwrap_or_else(|| panic!("a parent is current {after}"));
    let (v, r) = (*app.view().unwrap(), app.canvas_rect.unwrap());
    let middle = &layout.slots[super::view::slot_near_centre(&v, r, &layout).unwrap()];
    let zero = doc.zero_point();
    let pieces = rulers::ruler_pieces_of(&doc, middle, zero);
    assert_eq!(ruler_pieces(app, &doc, &layout, zero), pieces, "the rulers, {after}");
    // A guide dragged beside every pasteboard, level with that spread, reads as the rulers do.
    let (xf, beside) = (Xf::new(r, &v), Point::new(-1e5, middle.bounds.center().y));
    let (orientation, mods) = (designcraft_doc::Orientation::Horizontal, egui::Modifiers::COMMAND);
    let guide = GuideDrag { orientation, from: None, at: Some(xf.to_screen(beside)), mods };
    let (_, reads, _) = guide_measure(app, &xf, &guide).unwrap();
    assert!((reads - (beside.y - pieces[0].2.y)).abs() < 0.1, "the guide's readout is {reads}, {after}");

    let index = |id| doc.parent_index(id).unwrap();
    let row = crate::panels::pages::target_parent(app, &doc).map(index);
    let mut menu: Vec<usize> = crate::panels::pages::menu_parents(app).into_iter().map(index).collect();
    menu.dedup();
    let b = page_box(app).unwrap();
    let properties = crate::panels::properties::margin_target(app, &doc).0.map(|(i, _)| i);
    let here = Some(SpreadRef::Parent(current));
    let (control_bar, paste) = (page_target(app).map(|(sr, _)| sr), view_centre(app).map(|(sr, _)| sr));
    crate::dialogs::open_margins_and_columns(app);
    let margins = app.ui.dialog.take().and_then(|d| d.fields.get("parent").and_then(Value::as_u64)).map(|i| i as usize);
    assert_eq!(
        (row, menu, b.current, properties, margins, control_bar, current_spread(app), paste),
        (Some(current), vec![current], b.pages + current, Some(current), Some(current), here, here, here),
        "row, panel menu, page box, Properties, Margins and Columns, Control bar, spread, Paste; {after}"
    );
    let picked = crate::panels::pages::explicit_selection(app, &doc).unwrap_or_else(|| panic!("no page picked is said so {after}"));
    assert_eq!(crate::panels::pages::pages_to_delete(app), [picked.clone(), picked], "the trash and Delete Page, {after}");
    current
}

/// Whether the view shows part of page `page` of parent `parent`.
fn parent_page_shows(app: &DesignApp, parent: usize, page: usize) -> bool {
    let st = app.session.active().unwrap();
    let (v, r) = (*app.view().unwrap(), app.canvas_rect.unwrap());
    let shown = DRect::from_origin_size(v.origin, (r.width() as f64 / v.zoom, r.height() as f64 / v.zoom));
    let layout = st.canvas_layout();
    let page = layout.slot(SpreadRef::Parent(parent)).unwrap().xf.transform_rect_bbox(st.doc.parents[parent].pages[page].bounds());
    let both = shown.intersect(page);
    both.width() > 0.0 && both.height() > 0.0
}

/// The same for the page of parent `parent` that is the target, if one is.
fn targeted_page_shows(app: &DesignApp, parent: usize) -> bool {
    let Some(target) = app.view_key().and_then(|k| app.page_targets.get(&k)) else { return false };
    let page = app.session.active().unwrap().doc.parents[parent].pages.iter().position(|p| p.id == target.page);
    page.is_some_and(|page| parent_page_shows(app, parent, page))
}

/// Goes every one of `ways` after every other, itself included, and compares the readers after each.
fn walk_every_pair(h: &mut Harness<'_, DesignApp>, ways: &[Way]) {
    // Each unordered pair there and back.
    let mut walk = Vec::new();
    for (i, a) in ways.iter().enumerate() {
        walk.push(*a);
        for b in &ways[i + 1..] {
            walk.extend([*a, *b]);
        }
    }
    walk.push(ways[0]);
    let followed: std::collections::HashSet<_> = walk.windows(2).map(|w| (w[0] as usize, w[1] as usize)).collect();
    assert_eq!(followed.len(), ways.len() * ways.len(), "the walk has every pair");

    let mut last = None;
    for way in walk {
        let after = format!("after {last:?} and {way:?}");
        let app = h.state_mut();
        let cur = agreed(app, &format!("before {way:?}, {after}"));
        let count = app.session.active().unwrap().doc.parents.len();
        let expected = way.go(h, cur, count);
        let reached = agreed(h.state_mut(), &after);
        if let Some(expected) = expected {
            assert_eq!(reached, expected, "{after}");
        }
        let stays = match last {
            Some(Way::PickRow | Way::PageTool) => matches!(way, Way::Scroll | Way::Zoom),
            Some(Way::PickHeldRow) => matches!(way, Way::Scroll | Way::Zoom | Way::Deselect),
            _ => false,
        };
        assert!(!stays || reached == cur, "a picked parent stays, {after}");
        h.step();
        assert_eq!(agreed(h.state_mut(), &format!("a pass {after}")), reached, "the pass keeps it, {after}");
        // The row that stays when the parents are left, which drawing the other pane doesn't change either.
        let app = h.state();
        if app.ui.pages_selection.as_ref().is_none_or(|picked| picked.pages.is_empty()) {
            let id = app.session.active().unwrap().doc.parents[reached].id;
            assert_eq!(crate::panels::pages::selected_parent(app), Some(id), "the row kept, {after}");
        }
        last = Some(way);
    }
}

/// `app` with Window > New Window, focused: the main window's document area and the second window side by side in one,
/// drawn in the app's order.
fn with_second_window(app: DesignApp) -> Harness<'static, DesignApp> {
    let mut h = crate::test_window::builder().with_size(vec2(1440.0, 900.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            if app.second_window {
                let presenting = app.ui.screen_mode == ScreenMode::Presentation;
                let (main, second) = ui.available_rect_before_wrap().split_left_right_at_fraction(0.5);
                ui.scope_builder(egui::UiBuilder::new().max_rect(main), |ui| app.canvas_area(ui, presenting));
                assert_eq!(app.pane, app.focus_pane, "the panels, drawn next, act on the pane the commands do");
                if !presenting {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(second), |ui| app.second_window_area(ui));
                    app.switch_pane(app.focus_pane);
                }
                return;
            }
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    let app = h.state_mut();
    let (key, view) = (app.view_key().unwrap() ^ (1 << 63), *app.view().unwrap());
    app.views.insert(key, view);
    app.second_window = true;
    app.focus_pane = 1;
    h.run_steps(2);
    h
}

fn three_parents(app: &mut DesignApp) {
    for name in ["Two", "Three"] {
        app.run("layout.parents.new", json!({"name": name})).unwrap();
    }
    app.run("layout.parents.edit", json!({"on": true})).unwrap();
}

/// While parents are edited, whatever shows the current parent or acts on it names the same one, after any way to change
/// it that follows any other, in a split view with a second document open.
#[test]
fn every_reader_names_the_same_parent_whatever_changed_it() {
    let mut h = zoomed_out(2);
    let app = h.state_mut();
    app.run("file.new", json!({})).unwrap();
    app.run("file.activate", json!({"index": 0})).unwrap();
    three_parents(app);
    app.run("window.split", json!({"on": true})).unwrap();
    h.run_steps(3);
    walk_every_pair(&mut h, &Way::ALL);
}

/// The same with a second window, whose canvas is drawn after the panels, for what differs there: picks, moves and which
/// window has the focus.
#[test]
fn every_reader_names_the_same_parent_with_a_second_window() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 2, "facingPages": true})).unwrap();
    three_parents(&mut app);
    let mut h = with_second_window(app);
    walk_every_pair(&mut h, &[Way::PickRow, Way::PageTool, Way::Deselect, Way::NextPage, Way::Scroll, Way::OtherPane, Way::Presentation]);
}

/// The zoom at which Presentation shows the current spread in the pane the commands act on.
fn presented_zoom(app: &DesignApp) -> f64 {
    let r = app.canvas_rect.unwrap();
    let b = app.session.active().unwrap().canvas_layout().slot(current_spread(app).unwrap()).unwrap().bounds;
    (r.width() as f64 / b.width()).min(r.height() as f64 / b.height())
}

/// Whether Presentation shows the pane the commands act on.
fn presents_the_focused_pane(app: &DesignApp) -> bool {
    app.pane == app.focus_pane && (app.view().unwrap().zoom - presented_zoom(app)).abs() < 1e-3
}

/// Presentation started from the second window, zoomed out so far that the larger canvas has another spread in its middle:
/// it shows the current spread, also when the screen changes size, and the arrow keys go on from there, also in a document
/// that window hasn't shown.
#[test]
fn presentation_shows_the_second_windows_view_and_the_keys_move_it() {
    let mut h = zoomed_out(8);
    let app = h.state_mut();
    go_to_page(app, 0);
    let (key, view, rect) = (app.view_key().unwrap() ^ (1 << 63), *app.view().unwrap(), app.canvas_rect);
    app.views.insert(key, view);
    app.second_window = true;
    app.focus_pane = 1;
    app.switch_pane(1);
    app.canvas_rect = rect;
    app.run("view.screenMode", json!({"mode": "presentation"})).unwrap();
    h.run_steps(2);
    assert_eq!(current_spread(h.state()), Some(SpreadRef::Doc(0)), "the current spread is presented");
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(2);
    assert_eq!(current_spread(h.state()), Some(SpreadRef::Doc(1)), "the key went to the next spread");
    assert!(presents_the_focused_pane(h.state()));
    h.set_size(vec2(1440.0, 2200.0));
    h.run_steps(2);
    assert_eq!(current_spread(h.state()), Some(SpreadRef::Doc(1)), "a larger screen shows the same spread");
    assert!(presents_the_focused_pane(h.state()));
    h.state_mut().run("file.new", json!({"pages": 1, "facingPages": false})).unwrap();
    h.run_steps(2);
    assert!(presents_the_focused_pane(h.state()), "the new document");
}

/// The split ended while its second pane is presented: the first pane is presented then, and both have their own views
/// back after Presentation.
#[test]
fn presentation_goes_on_in_the_first_pane_when_the_split_ends() {
    let mut h = zoomed_out(8);
    h.state_mut().run("window.split", json!({"on": true})).unwrap();
    h.state_mut().focus_pane = 1;
    h.run_steps(3);
    let uid = h.state().session.active().unwrap().uid;
    let views = |app: &DesignApp| [uid, uid ^ (1 << 63)].map(|key| (app.views[&key].zoom, app.views[&key].origin));
    let before = views(h.state());
    h.state_mut().run("view.screenMode", json!({"mode": "presentation"})).unwrap();
    h.run_steps(2);
    assert!(h.state().focus_pane == 1 && presents_the_focused_pane(h.state()));
    h.state_mut().run("window.split", json!({"on": false})).unwrap();
    h.run_steps(2);
    assert!(h.state().focus_pane == 0 && presents_the_focused_pane(h.state()));
    h.state_mut().run("view.screenMode", json!({"mode": "normal"})).unwrap();
    assert_eq!(views(h.state()), before);
}

/// Home covers the main window's document: the commands act on the second window's view, the one still shown, until the
/// main window shows the document again.
#[test]
fn home_leaves_the_commands_the_second_windows_view() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let mut h = with_second_window(app);
    h.state_mut().focus_pane = 0;
    h.step();
    assert_eq!((h.state().pane, h.state().focus_pane), (0, 0));
    let app = h.state_mut();
    app.home_over = app.session.active().map(|d| d.uid);
    h.step();
    assert_eq!((h.state().pane, h.state().focus_pane), (1, 1));
    h.state_mut().home_over = None;
    h.step();
    assert_eq!((h.state().pane, h.state().focus_pane), (0, 0));
}

/// The zero point lands where it is dropped, whichever parent is picked.
#[test]
fn the_zero_point_lands_on_the_parent_in_view() {
    let mut h = zoomed_out(2);
    let app = h.state_mut();
    three_parents(app);
    app.run("view.lastPage", json!({})).unwrap();
    let first = app.session.active().unwrap().doc.parents[0].id;
    crate::panels::pages::select_parent(app, Some(first));
    let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    let to = app.session.active().unwrap().canvas_layout().to_canvas(SpreadRef::Parent(2), Point::new(50.0, 50.0));
    let (_, at) = zero_point_at(app, &xf, xf.to_screen(to), egui::Modifiers::COMMAND).unwrap();
    assert!((at - to).hypot() < 1.0, "dropped at {to:?}, landed at {at:?}");
}

/// A caret put into a parent's text, as Find Next does, makes that parent current.
#[test]
fn a_caret_in_a_parents_text_makes_that_parent_current() {
    let mut h = zoomed_out(2);
    let app = h.state_mut();
    three_parents(app);
    let spread = json!({"kind": "parent", "index": 2});
    let frame = app.run("frame.create", json!({"spread": spread, "rect": [50, 50, 300, 300], "content": "text", "text": "word"})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();
    let first = app.session.active().unwrap().doc.parents[0].id;
    crate::panels::pages::select_parent(app, Some(first));
    h.run_steps(2);
    assert_eq!(current_parent(h.state()), Some(0));
    h.state_mut().run("text.select", json!({"story": frame["story"], "anchor": 1, "focus": 1})).unwrap();
    h.run_steps(2);
    assert_eq!(agreed(h.state_mut(), "after the caret moved"), 2);
    // Find Next does so at once, before the view follows the caret; scrolling on gives the parent up.
    let app = h.state_mut();
    app.run("edit.deselectAll", json!({})).unwrap();
    crate::panels::pages::select_parent(app, Some(first));
    app.run("find.next", json!({"find": "word"})).unwrap();
    assert_eq!(agreed(app, "after Find Next"), 2);
    h.run_steps(2);
    let app = h.state_mut();
    assert_eq!(agreed(app, "once the view followed"), 2);
    let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    let centre = app.session.active().unwrap().canvas_layout().slot(SpreadRef::Parent(0)).unwrap().bounds.center();
    let by = centre - xf.to_canvas(app.canvas_rect.unwrap().center());
    app.view_mut().unwrap().origin += by;
    h.run_steps(2);
    assert_eq!(agreed(h.state_mut(), "after scrolling away"), 0);
}

/// In a view turned by a quarter, a page is in view where the screen shows it.
#[test]
fn a_target_in_a_turned_view_holds_while_the_screen_shows_it() {
    // Spreads far enough from page 7 to be off one side of the view and on the other.
    let mut h = zoomed_out(14);
    h.state_mut().view_mut().unwrap().rotation = 1;
    h.run_steps(2);
    go_to_page(h.state_mut(), 6);
    h.run_steps(2);
    let app = h.state();
    let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    // The turned view's screen area: the unrotated one with its sides swapped.
    let screen = view_rect(app.canvas_rect.unwrap(), 1);
    // All but its own spread, which holds a target wherever its page is.
    for abs in (0..14).filter(|abs| ![5, 6].contains(abs)) {
        let app = h.state_mut();
        go_to_page(app, 6);
        let (si, b) = page_bounds(app, abs);
        let layout = app.session.active().unwrap().canvas_layout();
        super::view::target_pressed_page(app, layout.to_canvas(SpreadRef::Doc(si), b.center()), None);
        let shown = layout.slot(SpreadRef::Doc(si)).unwrap().xf.transform_rect_bbox(b);
        let on_screen = Rect::from_two_pos(xf.to_screen(Point::new(shown.x0, shown.y0)), xf.to_screen(Point::new(shown.x1, shown.y1)));
        assert_eq!(targeted_page(app).is_some(), on_screen.intersects(screen), "page {}", abs + 1);
    }
}

/// Find Next goes to a word on the next parent, whose line then stands at the edge of the view. Scrolled back to where
/// that parent is out of view, the parent shown is the current one again.
#[test]
fn a_parent_found_and_scrolled_out_of_view_is_given_up() {
    let mut h = zoomed_out(2);
    let app = h.state_mut();
    three_parents(app);
    let text = json!({"spread": {"kind": "parent", "index": 1}, "rect": [50, 50, 150, 150], "content": "text", "text": "word"});
    app.run("frame.create", text).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();
    super::view::show_spread(app, SpreadRef::Parent(0));
    app.run("view.zoom", json!({"zoom": 1.0})).unwrap();
    h.run_steps(2);
    let before = *h.state().view().unwrap();
    assert_eq!(current_spread(h.state()), Some(SpreadRef::Parent(0)));

    h.state_mut().run("find.next", json!({"find": "word"})).unwrap();
    h.run_steps(2);
    let app = h.state();
    let layout = app.session.active().unwrap().canvas_layout();
    let middle = super::view::middle_slot(app, &layout).map(|i| layout.slots[i].spread);
    assert_eq!(current_spread(app), Some(SpreadRef::Parent(1)), "the word's parent");
    assert_eq!(middle, Some(SpreadRef::Parent(0)), "the view scrolled no further than the line");
    assert_ne!(app.view().unwrap().origin, before.origin, "it did scroll");

    h.state_mut().view_mut().unwrap().origin = before.origin;
    h.run_steps(2);
    assert_eq!(current_spread(h.state()), Some(SpreadRef::Parent(0)), "the only parent in view");
}

/// Fit Selection over the first and third parent, then a zoom in on the one in the middle: that one is current once it is
/// the only one in view.
#[test]
fn a_parent_gone_to_is_given_up_by_a_zoom_that_leaves_it_out_of_view() {
    let mut h = zoomed_out(2);
    let app = h.state_mut();
    three_parents(app);
    let ids: Vec<Value> = [0, 2]
        .map(|i| app.run("frame.create", json!({"spread": {"kind": "parent", "index": i}, "rect": [50, 50, 150, 150]})).unwrap()["id"].clone())
        .into();
    app.run("selection.set", json!({"ids": ids})).unwrap();
    app.run("view.fitSelection", json!({})).unwrap();
    h.run_steps(2);
    h.state_mut().run("view.zoom", json!({"zoom": 3.0})).unwrap();
    h.run_steps(2);
    assert_eq!(current_spread(h.state()), Some(SpreadRef::Parent(1)), "the only parent in view");
}

fn centre_view_on(h: &mut Harness<'_, DesignApp>, abs: usize) {
    let (si, page) = page_bounds(h.state(), abs);
    let to = canvas_point(h.state(), si, page.center());
    let (r, zoom) = (h.state().canvas_rect.unwrap(), h.state().view().unwrap().zoom);
    let half = designcraft_geom::Vec2::new(r.width() as f64 / 2.0 / zoom, r.height() as f64 / 2.0 / zoom);
    h.state_mut().view_mut().unwrap().origin = to - half;
    h.run_steps(2);
}

/// Zoomed in on page 2, however it became the current one, the view goes on to another page of its spread.
#[test]
fn a_target_out_of_view_is_given_up_though_its_spread_is_in_the_middle() {
    for (together, to) in [(false, 2), (true, 4)] {
        for how in ["press", "go", "step"] {
            let mut h = zoomed_out(8);
            if together {
                // Pages 1 | 2-3-4-5 | 6-7 | 8.
                h.state_mut().run("layout.spreadShuffle", json!({"spreads": [1], "allow": false})).unwrap();
                for page in [4, 5] {
                    h.state_mut().run("layout.pages.toSpread", json!({"page": page, "spread": 1})).unwrap();
                }
            }
            go_to_page(h.state_mut(), 0);
            h.state_mut().run("view.zoom", json!({"zoom": 4.0})).unwrap();
            match how {
                "press" => {
                    centre_view_on(&mut h, 1);
                    let (si, page) = page_bounds(h.state(), 1);
                    press(&mut h, si, page.center());
                }
                "go" => go_to_page(h.state_mut(), 1),
                _ => drop(h.state_mut().run("view.nextPage", json!({})).unwrap()),
            }
            h.run_steps(2);
            assert_eq!(current_page(h.state()), Some(1), "{how}");
            centre_view_on(&mut h, to);
            let (si, page) = page_bounds(h.state(), to);
            assert_eq!((si, current_page(h.state())), (1, Some(to)), "{how}, together: {together}");
            h.state_mut().run("edit.paste", json!({"text": "pasted"})).unwrap();
            let doc = h.state().session.active().unwrap().doc.clone();
            let pasted = doc.spreads[si].items.last().unwrap().bounds();
            assert!(page.x0 < pasted.center().x && pasted.center().x < page.x1, "{how}, together: {together}: {pasted:?} on {page:?}");
        }
    }
}
