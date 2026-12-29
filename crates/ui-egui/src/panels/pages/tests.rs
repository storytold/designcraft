use egui::{Event, Modifiers, PointerButton};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

use super::*;
use crate::test_window;
use egui::vec2;

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_panicking_thumbnail_leaves_its_row_undrawn_and_the_worker_alive() {
    // A renderer bug on one document must not end the thread: its slot would stay reserved, and
    // four of them would stop the panel from drawing any thumbnail again.
    let (drawn, panicked) = super::worker::contained(|| -> Option<u32> { panic!("a renderer bug") });
    assert!(drawn.is_none() && panicked);
    assert_eq!(super::worker::contained(|| Some(7)), (Some(7), false), "the next row draws");
    // The worker's own loop contains the panic and still draws the row queued after it.
    let (jobs, job_rx) = std::sync::mpsc::channel();
    let (results, result_rx) = std::sync::mpsc::channel();
    let of = ThumbOf::Page(PageId(1));
    let doc = std::sync::Arc::new(Document::new(&designcraft_doc::build::NewDocument::default()));
    let cache = std::sync::Arc::new(designcraft_compose::Cache::new());
    let job = |rev: u64| super::worker::Job { key: (1, of, 16), rev, images: 0, at: 0.0, doc: doc.clone(), cache: cache.clone(), px: 16.0 };
    jobs.send(job(1)).unwrap();
    jobs.send(job(2)).unwrap();
    drop(jobs);
    let mut first = true;
    super::worker::serve(
        job_rx,
        results,
        |_, _| {
            if std::mem::replace(&mut first, false) {
                panic!("a renderer bug");
            }
            None
        },
        || {},
    );
    let got: Vec<_> = result_rx.try_iter().collect();
    assert_eq!(got.len(), 2, "the panic is contained and the next row is drawn");
    assert_eq!(got[0].rev, 1, "the row that panicked reports first");
    assert!(got[0].drawn.is_none(), "the row that panicked is left undrawn");
    assert_eq!(got[1].rev, 2, "the worker is still alive");
}

#[test]
fn double_clicking_a_parent_shows_that_parent() {
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    for prefix in ["B", "C", "D"] {
        app.run("layout.parents.new", json!({"prefix": prefix})).unwrap();
    }
    app.ui.dock_tab = "pages".into();
    let mut h = test_window::open(app, vec2(1400.0, 900.0));
    let names = ["A-Parent", "B-Parent", "C-Parent", "D-Parent"];
    for name in names {
        assert_ne!(h.get_by_label(name).accesskit_node().is_selected(), Some(true), "{name} is not selected yet");
    }
    // Both clicks in one frame: the harness's event queue spaces events too far apart for a
    // double click.
    let at = h.get_by_label("C-Parent").rect().center();
    h.input_mut().events.push(Event::PointerMoved(at));
    for pressed in [true, false, true, false] {
        h.input_mut().events.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(4);
    let app = &h.state().app;
    assert!(app.session.active().unwrap().editing_parents);
    let st = app.session.active().unwrap();
    let layout = designcraft_tools::CanvasLayout::new(&st.doc, true);
    let slot = crate::canvas::current_slot(app, &layout).unwrap();
    assert_eq!(layout.slots[slot].spread, designcraft_doc::SpreadRef::Parent(2));
    for name in names {
        assert_eq!(h.get_by_label(name).accesskit_node().is_selected() == Some(true), name == "C-Parent", "{name}");
    }
    // Parent rows show a rendered thumbnail (of the revision before the double click until the
    // document has been unchanged for THUMB_QUIET_SECS).
    let id = st.doc.parents[2].id;
    let thumbs = super::THUMBS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(thumbs.as_ref().unwrap().keys().any(|k| k.0 == st.uid && k.1 == super::ThumbOf::Parent(id)));
}

/// As InDesign's: the footer stays at the bottom however many pages there are, and the
/// divider between parents and pages shows more or fewer parents.
#[test]
fn the_footer_stays_put_and_the_divider_resizes_the_parents() {
    use egui::{Event, Modifiers, PointerButton};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 60, "facingPages": true})).unwrap();
    for prefix in ["B", "C", "D", "E", "F", "G"] {
        app.run("layout.parents.new", json!({"prefix": prefix})).unwrap();
    }
    app.ui.dock_tab = "pages".into();
    let mut h = crate::test_window::open(app, vec2(1400.0, 900.0));
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1400.0, 900.0));
    for label in ["60 Pages in 31 Spreads", "Create new page", "Delete selected pages"] {
        assert!(window.contains_rect(h.get_by_label(label).rect()), "{label} is on screen");
    }
    // Seven parent rows: four and a half show at first; the rest scroll.
    let divider_node = h.get_by_label("Parents and pages divider");
    assert_eq!(divider_node.accesskit_node().role(), egui::accesskit::Role::Splitter, "the divider is a splitter, not an unknown node");
    let divider = divider_node.rect();
    let before = divider.center().y;
    assert!(h.query_by_label("G-Parent").is_none_or(|n| n.rect().top() > divider.top()), "the last parent is scrolled away");
    let (a, b) = (divider.center(), divider.center() + vec2(0.0, 80.0));
    h.input_mut().events.push(Event::PointerMoved(a));
    h.input_mut().events.push(Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.step();
    for k in 1..=4 {
        h.input_mut().events.push(Event::PointerMoved(a + (b - a) * (k as f32 / 4.0)));
        h.step();
    }
    h.input_mut().events.push(Event::PointerButton { pos: b, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    let after = h.get_by_label("Parents and pages divider").rect().center().y;
    assert!(after > before + 40.0, "the divider moved down: {before} → {after}");
    assert!(h.state().app.ui.pages_parents_height.is_some());
    assert!(window.contains_rect(h.get_by_label("Create new page").rect()), "the footer is still there");
}

/// InDesign's Panel Options: thumbnail sizes, blank pages without thumbnails, parents side by
/// side, pages on top.
#[test]
fn panel_options_size_and_arrange_the_panel() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 6, "facingPages": true})).unwrap();
    app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
    app.ui.dock_tab = "pages".into();
    // The whole column, so the panel has an empty part below the pages.
    app.run("window.panel.close", json!({"panel": "layers"})).unwrap();
    let mut h = crate::test_window::open(app, vec2(1400.0, 900.0));
    let page = |h: &Harness<'_, crate::test_window::Window>| h.get_by_label("Page 1").rect();
    let medium = page(&h).height();
    // The right-click menu on the panel's empty part leads to Panel Options.
    let empty = h.get_by_label("Create new page").rect().center() - vec2(0.0, 60.0);
    h.input_mut().events.push(egui::Event::PointerMoved(empty));
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: empty,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run_steps(3);
    h.get_by_label("Panel Options…").click();
    h.run_steps(3);
    let d = h.state().app.ui.dialog.clone().unwrap();
    assert_eq!(
        (d.id.as_str(), d.fields["pageSize"].clone(), d.fields["parentSize"].clone(), d.fields["layout"].clone()),
        ("pagesPanelOptions", json!("medium"), json!("small"), json!("parentsOnTop"))
    );
    // Jumbo pages, parents side by side, pages on top.
    let set = |h: &mut Harness<'_, crate::test_window::Window>, k: &str, v: serde_json::Value| {
        h.state_mut().app.ui.dialog.as_mut().unwrap().fields.insert(k.into(), v);
    };
    set(&mut h, "pageSize", json!("jumbo"));
    set(&mut h, "parentsVertical", json!(false));
    set(&mut h, "layout", json!("pagesOnTop"));
    crate::dialogs::confirm(&mut h.state_mut().app).unwrap();
    h.run_steps(4);
    assert!(page(&h).height() > 2.5 * medium, "Jumbo: {} vs {medium}", page(&h).height());
    let o = &h.state().app.ui.pages_panel;
    assert_eq!((o.page_size, o.parents_vertical, o.pages_on_top), (IconSize::Jumbo, false, true));
    // Pages on top: the parents come after the pages; side by side: [None] and A sit in one row.
    let (none, a) = (h.get_by_label("[None]").rect(), h.get_by_label("A-Parent").rect());
    assert!(none.top() > page(&h).top(), "parents below the pages");
    assert!((none.top() - a.top()).abs() < 1.0 && a.left() > none.right(), "side by side");
    // Extra Small: no thumbnails, just pages.
    crate::panels::pages::open_panel_options(&mut h.state_mut().app);
    set(&mut h, "pageSize", json!("extraSmall"));
    crate::dialogs::confirm(&mut h.state_mut().app).unwrap();
    h.run_steps(4);
    assert!(page(&h).height() < 0.5 * medium);
}

/// Panel Options' parent size sets the height of the parents' rendered thumbnails (cached per
/// parent and size), and Show Thumbnails off leaves them blank.
#[test]
fn parent_thumbnails_follow_panel_options() {
    let parent_thumb_heights = |thumbnails: bool| {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.ui.dock_tab = "pages".into();
        app.ui.pages_panel.parent_size = IconSize::Large;
        app.ui.pages_panel.parent_thumbnails = thumbnails;
        let h = crate::test_window::open(app, vec2(1400.0, 900.0));
        let st = h.state().app.session.active().unwrap();
        let id = st.doc.parents[0].id;
        let thumbs = super::THUMBS.lock().unwrap();
        let keys = thumbs.as_ref().map(|m| m.keys().copied().collect::<Vec<_>>()).unwrap_or_default();
        keys.into_iter().filter(|k| k.0 == st.uid && k.1 == super::ThumbOf::Parent(id)).map(|k| k.2).collect::<Vec<_>>()
    };
    assert_eq!(parent_thumb_heights(true), vec![IconSize::Large.row_h() as u32 - 5]);
    assert_eq!(parent_thumb_heights(false), Vec::<u32>::new());
}

/// A long document draws thumbnails for the rows on screen, not for every page: the first frame
/// of a 190-page catalogue used to render all 190 on the interface thread (a 40-second freeze,
/// repeated on every edit).
#[test]
fn only_visible_pages_get_thumbnails() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 120, "facingPages": false})).unwrap();
    app.ui.dock_tab = "pages".into();
    let h = crate::test_window::open(app, vec2(1400.0, 900.0));
    let st = h.state().app.session.active().unwrap();
    let uid = st.uid;
    let last = st.doc.page(119).expect("120th page").id;
    let thumbs = super::THUMBS.lock().unwrap();
    let drawn = thumbs.as_ref().map_or(0, |m| m.keys().filter(|k| k.0 == uid && matches!(k.1, super::ThumbOf::Page(_))).count());
    assert!(drawn > 0, "the rows on screen are drawn");
    assert!(drawn < 40, "120 pages, but only the visible rows are drawn: {drawn}");
    assert!(
        !thumbs.as_ref().is_some_and(|m| m.keys().any(|k| k.0 == uid && k.1 == super::ThumbOf::Page(last))),
        "the last page is far below the panel"
    );
}

/// Background slots are capped, so a fast scroll across a long document queues a few thumbnails
/// rather than every page.
#[test]
fn background_thumbnails_are_capped() {
    let keys: Vec<ThumbKey> = (0..10).map(|i| (u64::MAX - 1, ThumbOf::Page(designcraft_doc::PageId(i)), 24)).collect();
    let taken = keys.iter().filter(|k| begin(**k)).count();
    assert_eq!(taken, super::MAX_IN_FLIGHT);
    assert!(!begin(keys[0]), "a slot is reserved once");
    for k in &keys {
        ended(*k);
    }
    assert!(begin(keys[0]), "released slots are free again");
    ended(keys[0]);
}

/// The panel caches a thumbnail by the page's stable id, so an insert, delete or move cannot make
/// a row show the picture of whatever page used to sit at that index.
#[test]
fn page_thumbnails_are_keyed_by_the_page_not_its_index() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 3, "facingPages": false})).unwrap();
    app.ui.dock_tab = "pages".into();
    let mut h = crate::test_window::open(app, vec2(1400.0, 900.0));
    let (uid, ids): (u64, Vec<designcraft_doc::PageId>) = {
        let st = h.state().app.session.active().unwrap();
        (st.uid, (0..3).map(|i| st.doc.page(i).expect("page").id).collect())
    };
    {
        let thumbs = super::THUMBS.lock().unwrap();
        let map = thumbs.as_ref().expect("the visible rows drew");
        for id in &ids {
            assert!(map.keys().any(|k| k.0 == uid && k.1 == super::ThumbOf::Page(*id)), "page {id} is cached by its id");
        }
    }
    // Move the first page to the end: its picture follows the page, not the index it left.
    h.state_mut().app.run("layout.pages.move", json!({"from": 0, "to": 2})).unwrap();
    h.run_steps(2);
    let moved = h.state().app.session.active().unwrap().doc.page(2).expect("page").id;
    assert_eq!(moved, ids[0], "the moved page keeps its id");
    let thumbs = super::THUMBS.lock().unwrap();
    let map = thumbs.as_ref().expect("thumbnails");
    assert!(map.keys().any(|k| k.0 == uid && k.1 == super::ThumbOf::Page(moved)), "the moved page keeps its own cache entry");
}

#[test]
fn renaming_an_alternate_layout_keeps_its_page_sizes() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 1, "width": 600, "height": 800, "facingPages": false})).unwrap();
    app.run("layout.createAlternate", json!({"name": "Wide", "width": 900, "height": 600})).unwrap();
    app.run("layout.pages.insert", json!({"after": 1, "count": 1})).unwrap();
    app.run("layout.pageSize", json!({"pages": [3], "width": 400, "height": 400})).unwrap();
    let sizes = |app: &DesignApp| (1..3).map(|i| app.session.doc().unwrap().doc.page(i).map(|p| (p.width, p.height))).collect::<Vec<_>>();
    let open = |app: &mut DesignApp| {
        let doc = app.session.doc().unwrap().doc.clone();
        crate::panels::pages::open_layout_options(app, &doc, &doc.layouts(), 1);
    };
    // The dialog shows the first page's size (900 × 600); renaming leaves the 400 × 400 page.
    open(&mut app);
    app.ui.dialog.as_mut().unwrap().fields.insert("name".into(), json!("Landscape"));
    crate::dialogs::confirm(&mut app).unwrap();
    assert_eq!(sizes(&app), vec![Some((900.0, 600.0)), Some((400.0, 400.0))]);
    assert_eq!(app.session.doc().unwrap().doc.layouts()[1].name, "Landscape");
    // A changed width still resizes the layout's pages.
    open(&mut app);
    app.ui.dialog.as_mut().unwrap().fields.insert("width".into(), json!("1000"));
    crate::dialogs::confirm(&mut app).unwrap();
    assert!(sizes(&app).iter().all(|s| s.is_some_and(|(w, _)| (w - 1000.0).abs() < 1e-6)), "{:?}", sizes(&app));
}

#[test]
fn layout_menu_options_open_the_pages_panel_dialogs() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 2, "facingPages": false})).unwrap();
    app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
    app.run("app.parentOptions", json!({})).unwrap();
    assert!(app.ui.dialog.as_ref().is_some_and(|d| d.id == "parentOptions" && d.s("prefix") == "A"), "no selection: the first parent");
    let b = app.session.doc().unwrap().doc.parents[1].id;
    select_parent(&mut app, Some(b));
    app.run("app.parentOptions", json!({})).unwrap();
    assert!(app.ui.dialog.as_ref().is_some_and(|d| d.s("prefix") == "B"));
    // A prefix the engine refuses (A is taken): the dialog stays, with what was typed and why.
    if let Some(d) = app.ui.dialog.as_mut() {
        d.fields.insert("prefix".into(), json!("A"));
    }
    assert!(crate::dialogs::confirm(&mut app).is_err());
    let d = app.ui.dialog.as_ref().expect("the dialog stays open");
    assert!(d.id == "parentOptions" && d.s("prefix") == "A" && !d.s("status").is_empty());
    app.ui.dialog = None;
    app.run("layout.createAlternate", json!({"name": "Wide", "width": 900, "height": 600})).unwrap();
    app.run("app.alternateLayoutOptions", json!({})).unwrap();
    assert!(app.ui.dialog.as_ref().is_some_and(|d| d.id == "cmd:layout.alternate.options" && d.s("layout") == "Layout 1"));
    // A selection belongs to its document.
    app.run("file.new", json!({"pages": 1})).unwrap();
    assert_eq!(selected_parent(&app), None);
}

/// The panel on the installed framework, driven by real pointer and key events through the app's own input hook.
mod framework_path {
    use std::sync::Arc;

    use egui::Key;

    use super::*;

    type Installed = Harness<'static, DesignApp>;

    fn app_with(pages: u32, facing: bool) -> DesignApp {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": pages, "facingPages": facing})).unwrap();
        app
    }

    /// The panel on the installed framework, with a canvas for its clicks to move.
    fn open(mut app: DesignApp, size: egui::Vec2) -> Installed {
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 800.0)));
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(size).with_step_dt(1.0 / 60.0).build_ui_state(
            move |ui, app: &mut DesignApp| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                    ready = true;
                    return;
                }
                show(app, ui);
            },
            app,
        );
        h.input_mut().max_texture_side = Some(8192);
        steps(&mut h, 4);
        h
    }

    fn event(h: &mut Installed, event: Event, modifiers: Modifiers) {
        let mut raw = std::mem::take(h.input_mut());
        raw.events.push(Event::ModifiersChanged(modifiers));
        raw.events.push(event);
        let ctx = h.ctx.clone();
        h.state_mut().raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }

    fn steps(h: &mut Installed, count: usize) {
        for _ in 0..count {
            let mut raw = std::mem::take(h.input_mut());
            let ctx = h.ctx.clone();
            h.state_mut().raw_input_hook(&ctx, &mut raw);
            *h.input_mut() = raw;
            h.step();
        }
    }

    fn press(h: &mut Installed, at: egui::Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) {
        event(h, Event::PointerButton { pos: at, button, pressed, modifiers }, modifiers);
    }

    fn click_at(h: &mut Installed, at: egui::Pos2, button: PointerButton) {
        event(h, Event::PointerMoved(at), Modifiers::NONE);
        for pressed in [true, false] {
            press(h, at, button, pressed, Modifiers::NONE);
        }
        steps(h, 4);
    }

    fn pos_of(h: &Installed, label: &str) -> egui::Pos2 {
        h.get_by_label(label).rect().center()
    }

    fn click(h: &mut Installed, label: &str) {
        let at = pos_of(h, label);
        click_at(h, at, PointerButton::Primary);
    }

    fn click_mods(h: &mut Installed, label: &str, modifiers: Modifiers) {
        let at = pos_of(h, label);
        event(h, Event::PointerMoved(at), modifiers);
        for pressed in [true, false] {
            press(h, at, PointerButton::Primary, pressed, modifiers);
        }
        steps(h, 4);
    }

    fn right_click(h: &mut Installed, label: &str) {
        let at = pos_of(h, label);
        click_at(h, at, PointerButton::Secondary);
    }

    fn double_click(h: &mut Installed, label: &str) {
        let at = pos_of(h, label);
        event(h, Event::PointerMoved(at), Modifiers::NONE);
        for pressed in [true, false, true, false] {
            press(h, at, PointerButton::Primary, pressed, Modifiers::NONE);
        }
        steps(h, 4);
    }

    /// A press on `from` that moves past the drag slop, follows the pointer to `to` and is released there.
    fn drag(h: &mut Installed, from: egui::Pos2, to: egui::Pos2, modifiers: Modifiers) {
        event(h, Event::PointerMoved(from), modifiers);
        press(h, from, PointerButton::Primary, true, modifiers);
        event(h, Event::PointerMoved(from + vec2(12.0, 0.0)), modifiers);
        steps(h, 2);
        for n in 1..=5 {
            event(h, Event::PointerMoved(from + (to - from) * (n as f32 / 5.0)), modifiers);
        }
        press(h, to, PointerButton::Primary, false, modifiers);
        steps(h, 4);
    }

    fn key_mods(h: &mut Installed, k: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            event(h, Event::Key { key: k, physical_key: None, pressed, repeat: false, modifiers }, modifiers);
        }
        steps(h, 3);
    }

    fn key(h: &mut Installed, k: Key) {
        key_mods(h, k, Modifiers::NONE);
    }

    fn document(h: &Installed) -> Arc<designcraft_doc::Document> {
        h.state().session.doc().unwrap().doc.clone()
    }

    fn journal_from(h: &Installed, start: usize) -> Vec<(String, serde_json::Value)> {
        h.state().session.journal[start..].to_vec()
    }

    fn selected(h: &Installed, label: &str) -> bool {
        h.get_by_label(label).accesskit_node().is_selected() == Some(true)
    }

    /// A right-click on a parent offers the parent commands of that parent, whichever way the parents are laid out.
    #[test]
    fn the_parent_menu_deletes_the_clicked_id_even_with_a_shared_prefix() {
        for vertical in [true, false] {
            let mut app = app_with(2, false);
            app.ui.pages_panel.parents_vertical = vertical;
            let original = app.session.doc().unwrap().doc.parents[0].id;
            let added = app.run("layout.parents.new", json!({"prefix": "A", "name": "Other"})).unwrap()["id"].as_u64().unwrap();
            let mut h = open(app, vec2(280.0, 520.0));
            right_click(&mut h, "A-Other");
            click(&mut h, "Delete Parent");
            let doc = document(&h);
            assert_eq!(doc.parents.len(), 1, "vertical: {vertical}");
            assert_eq!(doc.parents[0].id, original);
            assert!(doc.parents.iter().all(|p| p.id.0 != added));
            assert_eq!(doc.page_count(), 2, "document pages are not deleted");
            h.state_mut().run("edit.undo", json!({})).unwrap();
            assert_eq!(h.state().session.doc().unwrap().doc.parents.len(), 2);
        }
    }

    /// A double click on a parent edits that parent; its row is the selected one.
    #[test]
    fn double_clicking_a_parent_shows_that_parent() {
        for vertical in [true, false] {
            let mut app = app_with(2, false);
            app.ui.pages_panel.parents_vertical = vertical;
            for prefix in ["B", "C", "D"] {
                app.run("layout.parents.new", json!({"prefix": prefix})).unwrap();
            }
            let wanted = app.session.doc().unwrap().doc.parents[2].id;
            let mut h = open(app, vec2(400.0, 520.0));
            assert!(!selected(&h, "C-Parent"), "not selected yet");
            let start = h.state().session.journal.len();
            double_click(&mut h, "C-Parent");
            assert!(h.state().session.active().unwrap().editing_parents, "vertical: {vertical}");
            assert_eq!(journal_from(&h, start).last(), Some(&("layout.parents.edit".to_owned(), json!({"on": true, "parent": wanted.0}))));
            // Parent rows show a rendered thumbnail.
            let uid = h.state().session.active().unwrap().uid;
            let thumbs = super::super::THUMBS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            assert!(thumbs.as_ref().unwrap().keys().any(|k| k.0 == uid && k.1 == super::super::ThumbOf::Parent(wanted)));
        }
    }

    /// The menu of a page in a spread offers Delete Page and Delete Spread; an empty page goes at once, a page with
    /// objects asks first.
    #[test]
    fn a_page_menu_offers_delete_page_and_delete_spread() {
        let mut app = app_with(5, true);
        let doc = app.session.doc().unwrap().doc.clone();
        let (si, pi) = doc.page_loc(2).unwrap();
        assert_eq!(doc.spreads[si].pages.len(), 2);
        let x = doc.spreads[si].pages[pi].x;
        app.run("frame.create", json!({"spread": si, "rect": [x + 36.0, 36.0, x + 200.0, 200.0]})).unwrap();
        let mut h = open(app, vec2(300.0, 700.0));
        right_click(&mut h, "Page 3");
        assert!(h.query_by_label("Delete Spread").is_some());
        click(&mut h, "Delete Page");
        assert_eq!(document(&h).page_count(), 5, "a page with objects asks first");
        let d = h.state().ui.dialog.clone().unwrap();
        assert_eq!((d.id.as_str(), d.fields["pages"].clone()), ("deletePages", json!([2])));
        crate::dialogs::cancel(h.state_mut());
        right_click(&mut h, "Page 3");
        click(&mut h, "Delete Spread");
        assert_eq!(h.state().ui.dialog.as_ref().unwrap().fields["pages"], json!([1, 2]));
        crate::dialogs::cancel(h.state_mut());
        // An empty page goes without a question.
        right_click(&mut h, "Page 1");
        assert!(h.query_by_label("Delete Spread").is_none(), "a single-page spread has no Delete Spread");
        click(&mut h, "Delete Page");
        assert_eq!(document(&h).page_count(), 4);
        assert!(h.state().ui.dialog.is_none());
    }

    /// The panel menu follows InDesign's order.
    #[test]
    fn the_page_menu_follows_indesigns_order() {
        let mut h = open(app_with(2, false), vec2(320.0, 700.0));
        right_click(&mut h, "Page 1");
        let ys: Vec<f32> = ["Insert Pages…", "Move Pages…", "Duplicate Spread", "Duplicate Spread at End of Document", "Delete Page", "New Parent…"]
            .iter()
            .map(|label| h.get_by_label(label).rect().center().y)
            .collect();
        assert!(ys.windows(2).all(|w| w[0] < w[1]), "{ys:?}");
        click(&mut h, "Duplicate Spread at End of Document");
        assert_eq!(document(&h).page_count(), 3);
        right_click(&mut h, "Page 1");
        click(&mut h, "Insert Pages…");
        assert!(h.state().ui.dialog.as_ref().is_some_and(|d| d.id == "insertPages"));
    }

    /// Switching to a document whose thumbnails are all current stores that document in the clock, so the next frames do not
    /// scan the whole cache again.
    #[test]
    fn switching_to_a_cached_document_stores_it_in_the_clock() {
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        let mut h = open(app, vec2(280.0, 520.0));
        for _ in 0..2 {
            h.state_mut().run("file.new", json!({"pages": 2, "facingPages": false})).unwrap();
            steps(&mut h, 4);
        }
        h.state_mut().session.set_active(0);
        let st = h.state().session.active().unwrap();
        let first = (st.uid, st.revision);
        let before = super::super::THUMB_RENDERS.with(std::cell::Cell::get);
        steps(&mut h, 1);
        assert_eq!(super::super::THUMB_RENDERS.with(std::cell::Cell::get), before, "the first document's thumbnails are current");
        let clock = h.ctx.data(|d| d.get_temp::<super::super::ThumbClock>(egui::Id::unique("pages_thumb_clock"))).unwrap();
        assert_eq!(clock.doc, first);
    }

    /// The page menu names the selected parent in its parent commands, or lists the parents as submenus when none is selected.
    #[test]
    fn the_panel_menu_names_the_selected_parent_or_lists_the_parents() {
        let mut h = open(app_with(2, false), vec2(320.0, 700.0));
        right_click(&mut h, "Page 1");
        assert!(h.query_by_label("Parent Options").is_some(), "no parent selected: a submenu of the parents");
        let mut app = app_with(2, false);
        let first = app.session.doc().unwrap().doc.parents[0].id;
        select_parent(&mut app, Some(first));
        let mut h = open(app, vec2(320.0, 700.0));
        right_click(&mut h, "Page 1");
        assert!(h.query_by_label("Delete Parent “A-Parent”").is_some());
        click(&mut h, "Duplicate Parent Spread “A-Parent”");
        assert_eq!(document(&h).parents.len(), 2);
        // Duplicating selected the copy, so the menu now names it.
        right_click(&mut h, "Page 1");
        assert!(h.query_by_label("Parent Options “B-Parent”…").is_some());
        click(&mut h, "Parent Options “B-Parent”…");
        assert!(h.state().ui.dialog.as_ref().is_some_and(|d| d.id == "parentOptions" && d.s("prefix") == "B"));
    }

    /// As InDesign's: the footer stays at the bottom however many pages there are, and the divider between parents and
    /// pages shows more or fewer parents.
    #[test]
    fn the_footer_stays_put_and_the_divider_resizes_the_parents() {
        let mut app = app_with(60, true);
        for prefix in ["B", "C", "D", "E", "F", "G"] {
            app.run("layout.parents.new", json!({"prefix": prefix})).unwrap();
        }
        let mut h = open(app, vec2(320.0, 900.0));
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, 900.0));
        for label in ["60 Pages in 31 Spreads", "Create new page", "Delete selected pages"] {
            assert!(window.contains_rect(h.get_by_label(label).rect()), "{label} is on screen");
        }
        let divider_node = h.get_by_label("Parents and pages divider");
        assert_eq!(divider_node.accesskit_node().role(), egui::accesskit::Role::Splitter, "the divider is a splitter");
        let divider = divider_node.rect();
        let before = divider.center().y;
        assert!(h.query_by_label("G-Parent").is_none_or(|n| n.rect().top() > divider.top()), "the last parent is scrolled away");
        let from = divider.center();
        drag(&mut h, from, from + vec2(0.0, 80.0), Modifiers::NONE);
        let after = h.get_by_label("Parents and pages divider").rect().center().y;
        assert!(after > before + 40.0, "the divider moved down: {before} → {after}");
        assert!(h.state().ui.pages_parents_height.is_some());
        assert!(window.contains_rect(h.get_by_label("Create new page").rect()), "the footer is still there");
    }

    /// Panel Options' sizes and arrangement reach the installed panel, from the menu on its empty part.
    #[test]
    fn panel_options_size_and_arrange_the_panel() {
        let mut app = app_with(6, true);
        app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
        let mut h = open(app, vec2(400.0, 900.0));
        let page = |h: &Installed| h.get_by_label("Page 1").rect();
        let medium = page(&h).height();
        let empty = pos_of(&h, "Create new page") - vec2(0.0, 40.0);
        click_at(&mut h, empty, PointerButton::Secondary);
        click(&mut h, "Panel Options…");
        let d = h.state().ui.dialog.clone().unwrap();
        assert_eq!(
            (d.id.as_str(), d.fields["pageSize"].clone(), d.fields["parentSize"].clone(), d.fields["layout"].clone()),
            ("pagesPanelOptions", json!("medium"), json!("small"), json!("parentsOnTop"))
        );
        let set = |h: &mut Installed, k: &str, v: serde_json::Value| {
            h.state_mut().ui.dialog.as_mut().unwrap().fields.insert(k.into(), v);
        };
        set(&mut h, "pageSize", json!("jumbo"));
        set(&mut h, "parentsVertical", json!(false));
        set(&mut h, "layout", json!("pagesOnTop"));
        crate::dialogs::confirm(h.state_mut()).unwrap();
        steps(&mut h, 4);
        assert!(page(&h).height() > 2.5 * medium, "Jumbo: {} vs {medium}", page(&h).height());
        let o = &h.state().ui.pages_panel;
        assert_eq!((o.page_size, o.parents_vertical, o.pages_on_top), (IconSize::Jumbo, false, true));
        // Pages on top: the parents come after the pages; side by side: [None] and A sit in one row.
        let (none, a) = (h.get_by_label("[None]").rect(), h.get_by_label("A-Parent").rect());
        assert!(none.top() > page(&h).top(), "parents below the pages");
        assert!((none.top() - a.top()).abs() < 1.0 && a.left() > none.right(), "side by side");
        crate::panels::pages::open_panel_options(h.state_mut());
        set(&mut h, "pageSize", json!("extraSmall"));
        crate::dialogs::confirm(h.state_mut()).unwrap();
        steps(&mut h, 4);
        assert!(page(&h).height() < 0.5 * medium);
    }

    /// Parent rows taller than the room left for the parents draw and drag without a panic.
    #[test]
    fn large_parent_rows_in_a_short_panel_do_not_panic() {
        for size in [IconSize::ExtraLarge, IconSize::Jumbo] {
            for vertical in [true, false] {
                let mut app = app_with(4, false);
                app.ui.pages_panel.parent_size = size;
                app.ui.pages_panel.parents_vertical = vertical;
                let mut h = open(app, vec2(260.0, 160.0));
                let a = pos_of(&h, "Parents and pages divider");
                for dy in [20.0, 40.0, -60.0] {
                    drag(&mut h, a, a + vec2(0.0, dy), Modifiers::NONE);
                }
                assert!(h.state().ui.pages_parents_height.is_some(), "{size:?}: the divider was dragged");
            }
        }
    }

    /// Panel Options' parent size sets the height of the parents' rendered thumbnails, and Show Thumbnails off leaves
    /// them blank.
    #[test]
    fn parent_thumbnails_follow_panel_options() {
        let heights = |thumbnails: bool| {
            let mut app = app_with(1, false);
            app.ui.pages_panel.parent_size = IconSize::Large;
            app.ui.pages_panel.parent_thumbnails = thumbnails;
            let h = open(app, vec2(400.0, 900.0));
            let st = h.state().session.active().unwrap();
            let id = st.doc.parents[0].id;
            let thumbs = super::super::THUMBS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let keys = thumbs.as_ref().map(|m| m.keys().copied().collect::<Vec<_>>()).unwrap_or_default();
            keys.into_iter().filter(|k| k.0 == st.uid && k.1 == super::super::ThumbOf::Parent(id)).map(|k| k.2).collect::<Vec<_>>()
        };
        assert_eq!(heights(true), vec![IconSize::Large.row_h() as u32 - 5]);
        assert_eq!(heights(false), Vec::<u32>::new());
    }

    /// Thumbnails of pages are rendered only for the pages in view, and an unchanged document renders nothing more.
    #[test]
    fn only_the_thumbnails_in_view_are_rendered() {
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let before = THUMB_RENDERS.with(std::cell::Cell::get);
        let mut h = open(app_with(60, false), vec2(280.0, 520.0));
        steps(&mut h, 8);
        let shown = THUMB_RENDERS.with(std::cell::Cell::get) - before;
        assert!(shown > 0 && shown < 60, "only the rows in view are rendered: {shown}");
        let settled = THUMB_RENDERS.with(std::cell::Cell::get);
        steps(&mut h, 8);
        assert_eq!(THUMB_RENDERS.with(std::cell::Cell::get), settled, "an unchanged document renders nothing");
    }

    /// Thumbnails are drawn again when the colour settings change, with and without a new revision of the document.
    #[test]
    fn thumbnails_are_drawn_again_in_new_colour_settings() {
        use designcraft_color::cms;
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let mut h = open(app_with(3, false), vec2(280.0, 900.0));
        let renders = || THUMB_RENDERS.with(std::cell::Cell::get);
        let mut time = 0.0;
        let mut redraws = |h: &mut Installed| {
            let before = renders();
            for quiet in [0.0, THUMB_QUIET_SECS + 0.01] {
                time += quiet + 1.0;
                h.input_mut().time = Some(time);
                steps(h, 8);
            }
            renders() - before
        };
        redraws(&mut h);
        let (key, st) = (h.state().session.active().unwrap().uid, super::super::THUMBS.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        let shown = st.as_ref().unwrap().keys().filter(|k| k.0 == key).count();
        drop(st);
        assert!(shown > 1);
        for (rgb, select) in [(cms::ADOBE_RGB, false), (cms::SRGB, true)] {
            h.state_mut().run("color.settings", json!({"rgb": rgb})).unwrap();
            assert_eq!(cms::active_settings().rgb, rgb);
            if select {
                h.state_mut().run("edit.selectAll", json!({})).unwrap();
            }
            assert_eq!(redraws(&mut h), shown, "{rgb}");
            assert_eq!(redraws(&mut h), 0, "{rgb}: current once drawn");
        }
    }

    /// Thumbnails drawn while images were still decoding are drawn again once more have finished, though the document
    /// has not changed since.
    #[test]
    fn thumbnails_are_drawn_again_when_their_images_finish_decoding() {
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let mut h = open(app_with(3, false), vec2(280.0, 900.0));
        steps(&mut h, 8);
        let uid = h.state().session.active().unwrap().uid;
        let earlier = designcraft_render::images::generation().wrapping_sub(1);
        let mut waiting = 0;
        for (_, thumb) in super::super::THUMBS.lock().unwrap().as_mut().unwrap().iter_mut().filter(|(k, _)| k.0 == uid) {
            thumb.1 = Some((earlier, 0.0));
            waiting += 1;
        }
        assert!(waiting > 1);
        let before = THUMB_RENDERS.with(std::cell::Cell::get);
        h.input_mut().time = Some(10.0);
        steps(&mut h, waiting + 2);
        assert_eq!(THUMB_RENDERS.with(std::cell::Cell::get) - before, waiting);
    }

    /// Moving the caret or selecting changes the document's revision but nothing a thumbnail shows,
    /// and typing on one page leaves the other pages as they were: only the edited page's thumbnail
    /// is drawn again (#2735).
    #[test]
    fn caret_moves_redraw_no_thumbnails_and_typing_only_its_page() {
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let mut app = app_with(12, false);
        let r = app
            .run("frame.create", json!({"spread": 1, "rect": [36, 36, 400, 300], "content": "text", "text": "Some words to move through."}))
            .unwrap();
        let story = r["story"].as_u64().unwrap();
        let opened = THUMB_RENDERS.with(std::cell::Cell::get);
        let mut h = open(app, vec2(280.0, 900.0));
        // Frames at a set time, and the thumbnails they rendered.
        let frames = |h: &mut Installed, time: f64, n: usize| {
            let before = THUMB_RENDERS.with(std::cell::Cell::get);
            for _ in 0..n {
                h.input_mut().time = Some(time);
                steps(h, 1);
            }
            THUMB_RENDERS.with(std::cell::Cell::get) - before
        };
        frames(&mut h, 0.0, 4);
        let shown = THUMB_RENDERS.with(std::cell::Cell::get) - opened;
        assert!(shown > 2, "several pages are in view: {shown}");
        // Typing: the frames before the pause compare no thumbnail with the edited document.
        h.state_mut().run("text.select", json!({"story": story, "anchor": 3})).unwrap();
        h.state_mut().run("text.insert", json!({"text": "y"})).unwrap();
        let compared = THUMB_COMPARISONS.with(std::cell::Cell::get);
        assert_eq!(frames(&mut h, 1.0, 3), 0);
        assert_eq!(THUMB_COMPARISONS.with(std::cell::Cell::get), compared, "a keystroke's frames compare nothing");
        frames(&mut h, 1.0 + THUMB_QUIET_SECS + 0.01, shown + 1);
        let mut time = 1.0;
        // The frame after each command, then frames past THUMB_QUIET_SECS, one per thumbnail in view.
        let mut redraws_after = |h: &mut Installed, id: &str, params: serde_json::Value| {
            let revision = h.state().session.active().unwrap().revision;
            h.state_mut().run(id, params).unwrap();
            assert_ne!(h.state().session.active().unwrap().revision, revision, "{id} gives a new revision");
            time += 10.0;
            frames(h, time, 1) + frames(h, time + THUMB_QUIET_SECS + 0.01, shown + 1)
        };
        assert_eq!(redraws_after(&mut h, "text.select", json!({"story": story, "anchor": 3})), 0);
        assert_eq!(redraws_after(&mut h, "text.move", json!({"dir": "right"})), 0);
        assert_eq!(redraws_after(&mut h, "text.move", json!({"dir": "right", "word": true})), 0);
        let compared = THUMB_COMPARISONS.with(std::cell::Cell::get);
        assert_eq!(redraws_after(&mut h, "text.insert", json!({"text": "x"})), 1, "only the page with the text");
        let compared = THUMB_COMPARISONS.with(std::cell::Cell::get) - compared;
        assert!(compared == 1 && shown > 1, "the thumbnails in view share one comparison over all frames: {compared}");
        assert_eq!(redraws_after(&mut h, "text.move", json!({"dir": "left"})), 0);
        // Hiding a condition changes no story, only what its text shows: every thumbnail is drawn again.
        h.state_mut().run("condition.new", json!({"name": "EU"})).unwrap();
        h.state_mut().run("text.select", json!({"story": story, "anchor": 0, "focus": 4})).unwrap();
        h.state_mut().run("condition.apply", json!({"name": "EU"})).unwrap();
        redraws_after(&mut h, "text.move", json!({"dir": "left"}));
        assert_eq!(redraws_after(&mut h, "condition.options", json!({"name": "EU", "visible": false})), shown);
        // Hyphenation exceptions and endnote options are document-level inputs damage doesn't compare.
        assert_eq!(redraws_after(&mut h, "hyphenation.addException", json!({"word": "ex~am~ple"})), shown);
        assert_eq!(redraws_after(&mut h, "endnote.options", json!({"startAt": 2})), shown);
        // Reloaded fonts compose the same document again: every thumbnail is drawn again.
        assert_eq!(redraws_after(&mut h, "font.reload", json!({})), shown);
    }

    /// New Parent adds the next parent and selects it, its menu duplicates it, and Parent Options… opens for it.
    #[test]
    fn parents_are_added_duplicated_and_given_options_from_the_panel() {
        let mut h = open(app_with(2, false), vec2(300.0, 520.0));
        click(&mut h, "New Parent");
        let doc = document(&h);
        let b = doc.parents.iter().find(|p| p.parent.as_ref().is_some_and(|i| i.label() == "B-Parent")).map(|p| p.id);
        assert!(b.is_some());
        assert_eq!(selected_parent(h.state()), b);
        right_click(&mut h, "B-Parent");
        click(&mut h, "Duplicate Parent Spread");
        let labels: Vec<String> = h.state().session.doc().unwrap().doc.parents.iter().filter_map(|p| p.parent.as_ref().map(|i| i.label())).collect();
        assert_eq!(labels, ["A-Parent", "B-Parent", "C-Parent"]);
        right_click(&mut h, "C-Parent");
        click(&mut h, "Parent Options…");
        let d = h.state().ui.dialog.clone().unwrap();
        assert_eq!((d.id.as_str(), d.s("prefix"), d.s("name")), ("parentOptions", "C".into(), "Parent".into()));
    }

    /// Alternate layouts stand side by side, each with its own header and menu.
    #[test]
    fn alternate_layouts_show_as_columns_with_their_own_menus() {
        let mut app = app_with(2, false);
        app.run("layout.createAlternate", json!({"name": "Tablet H", "width": 1024, "height": 768})).unwrap();
        let mut h = open(app, vec2(600.0, 520.0));
        let (a, b) = (h.get_by_label("Layout 1").rect(), h.get_by_label("Tablet H").rect());
        assert!(b.min.x > a.max.x - 1.0, "the alternate layout is a column to the right: {a:?} {b:?}");
        click(&mut h, "Create Alternate Layout…");
        let d = h.state().ui.dialog.clone().unwrap();
        assert_eq!((d.id.as_str(), d.s("from")), ("cmd:layout.createAlternate", "Layout 1".into()));
        h.state_mut().ui.dialog = None;
        click(&mut h, "Layout Options: Tablet H");
        click(&mut h, "Duplicate Alternate Layout");
        assert_eq!(document(&h).layouts().len(), 3);
        click(&mut h, "Layout Options: Tablet H");
        click(&mut h, "Delete Alternate Layout");
        let names: Vec<String> = document(&h).layouts().into_iter().map(|l| l.name).collect();
        assert_eq!(names, ["Layout 1", "Tablet H copy"]);
        // A double click on a header opens its options.
        double_click(&mut h, "Layout 1");
        assert!(h.state().ui.dialog.as_ref().is_some_and(|d| d.id == "cmd:layout.alternate.options" && d.s("layout") == "Layout 1"));
    }

    /// Layout columns wider than the panel show a scroll bar under the pages, wherever they are scrolled to; columns that
    /// fit show none.
    #[test]
    fn layout_columns_wider_than_the_panel_show_a_scroll_bar() {
        // The flat bars painted below the thumbnails: each one's place, and the part of it that shows.
        fn bars(h: &Installed, below: f32) -> Vec<(egui::Rect, egui::Rect)> {
            fn walk(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<(egui::Rect, egui::Rect)>) {
                match shape {
                    egui::Shape::Rect(r) if (0.5..=12.0).contains(&r.rect.height()) && r.rect.width() > 30.0 && r.fill.a() > 0 => {
                        out.push((r.rect, r.rect.intersect(clip)));
                    }
                    egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, clip, out)),
                    _ => {}
                }
            }
            let mut out = vec![];
            h.output().shapes.iter().for_each(|s| walk(&s.shape, s.clip_rect, &mut out));
            out.retain(|(rect, _)| rect.min.y > below);
            out
        }
        let mut app = app_with(2, false);
        app.run("layout.createAlternate", json!({"name": "Tablet H", "width": 1024, "height": 768})).unwrap();
        let mut h = open(app, vec2(300.0, 520.0));
        let below = h.get_by_label("Tablet H").rect().max.y + 100.0;
        assert_eq!(bars(&h, below), [], "two columns fit");

        h.state_mut().run("layout.createAlternate", json!({"name": "Phone H", "width": 844, "height": 390})).unwrap();
        steps(&mut h, 4);
        for across in [0.0, -60.0, -2000.0] {
            event(&mut h, Event::PointerMoved(egui::pos2(100.0, 300.0)), Modifiers::NONE);
            let (unit, phase, source) = (egui::MouseWheelUnit::Point, egui::TouchPhase::Move, egui::MouseWheelSource::Unknown);
            let wheel = Event::MouseWheel { unit, delta: vec2(across, 0.0), phase, modifiers: Modifiers::NONE, source };
            event(&mut h, wheel, Modifiers::NONE);
            // The bar stays when the pointer leaves the panel.
            event(&mut h, Event::PointerGone, Modifiers::NONE);
            steps(&mut h, 60);
            let all = bars(&h, below);
            let shown = all.iter().filter(|(_, shown)| shown.is_positive() && shown.height() >= 1.5).count();
            assert_eq!(shown, 1, "scrolled by {across}: {all:?}");
        }
    }

    /// A page dragged onto another page moves there; with Alt, a page that is a spread of its own is copied.
    #[test]
    fn a_page_dragged_onto_a_page_moves_and_with_alt_copies_it() {
        let mut h = open(app_with(4, false), vec2(300.0, 700.0));
        let start = h.state().session.journal.len();
        let (from, to) = (pos_of(&h, "Page 1"), pos_of(&h, "Page 3"));
        drag(&mut h, from, to, Modifiers::NONE);
        assert_eq!(journal_from(&h, start), [("layout.pages.move".to_owned(), json!({"from": 0, "to": 2}))]);
        let start = h.state().session.journal.len();
        let (from, to) = (pos_of(&h, "Page 2"), pos_of(&h, "Page 4") - vec2(4.0, 0.0));
        drag(&mut h, from, to, Modifiers::ALT);
        assert_eq!(journal_from(&h, start), [("layout.pages.duplicateSpread".to_owned(), json!({"spread": 1, "to": 3}))]);
        assert_eq!(document(&h).page_count(), 5);
        // A page dropped on itself changes nothing.
        let start = h.state().session.journal.len();
        let at = pos_of(&h, "Page 1");
        drag(&mut h, at, at + vec2(1.0, 0.0), Modifiers::NONE);
        assert_eq!(h.state().session.journal.len(), start);
    }

    /// A parent dragged from the list, or from a tile, onto a page applies to that page.
    #[test]
    fn a_parent_dragged_onto_a_page_applies_it() {
        for vertical in [true, false] {
            let mut app = app_with(3, false);
            app.ui.pages_panel.parents_vertical = vertical;
            let parent = app.run("layout.parents.new", json!({"prefix": "B"})).unwrap()["id"].as_u64().unwrap();
            let mut h = open(app, vec2(300.0, 700.0));
            let start = h.state().session.journal.len();
            let (from, to) = (pos_of(&h, "B-Parent"), pos_of(&h, "Page 2"));
            drag(&mut h, from, to, Modifiers::NONE);
            assert_eq!(
                journal_from(&h, start),
                [("layout.pages.applyParent".to_owned(), json!({"pages": [1], "parent": parent}))],
                "vertical: {vertical}"
            );
            // [None] applies no parent.
            let start = h.state().session.journal.len();
            let (from, to) = (pos_of(&h, "[None]"), pos_of(&h, "Page 3"));
            drag(&mut h, from, to, Modifiers::NONE);
            assert_eq!(journal_from(&h, start), [("layout.pages.applyParent".to_owned(), json!({"pages": [2], "parent": null}))]);
        }
    }

    /// A page dropped on Create new page is duplicated at the end of the document.
    #[test]
    fn a_page_dropped_on_create_new_page_is_duplicated_at_the_end() {
        // Chris Cicchino's Page Tool video (2:06): "click and drag onto my plus sign I can duplicate that".
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 252, "height": 144, "facingPages": false})).unwrap();
        app.run("layout.pages.insert", json!({"count": 1})).unwrap();
        app.run("layout.pageSize", json!({"pages": [2], "width": 612, "height": 792})).unwrap();
        let mut h = open(app, vec2(280.0, 520.0));
        let (from, plus) = (pos_of(&h, "Page 2"), pos_of(&h, "Create new page"));
        drag(&mut h, from, plus, Modifiers::NONE);
        let d = document(&h);
        assert_eq!(d.page_count(), 3);
        let (si, pi) = d.page_loc(2).unwrap();
        assert_eq!(d.spreads[si].pages[pi].width, 612.0, "a copy of the letterhead");
        // A parent dropped on it adds no page.
        let mut app = app_with(2, false);
        app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
        let mut h = open(app, vec2(280.0, 520.0));
        let (from, plus) = (pos_of(&h, "B-Parent"), pos_of(&h, "Create new page"));
        drag(&mut h, from, plus, Modifiers::NONE);
        assert_eq!(document(&h).page_count(), 2);
    }

    /// A section marker opens its page's numbering options on a double click or from the keyboard, not on one click, and
    /// leaves parent editing without editing the document.
    #[test]
    fn a_section_marker_opens_its_options_from_a_double_click_or_the_keyboard_but_not_on_one_click() {
        let mut app = app_with(9, true);
        app.run("layout.section", json!({"page": 1, "startNumber": 1, "style": "lowerRoman"})).unwrap();
        app.run("layout.section", json!({"page": 3, "startNumber": 5})).unwrap();
        app.run("layout.parents.edit", json!({"on": true})).unwrap();
        let mut h = open(app, vec2(280.0, 900.0));
        let before = document(&h);
        click(&mut h, "Numbering & Section Options: 5");
        assert!(h.state().ui.dialog.is_none(), "one pointer click doesn't open the options");
        double_click(&mut h, "Numbering & Section Options: 5");
        let dialog = h.state().ui.dialog.as_ref().unwrap();
        assert_eq!((dialog.id.as_str(), dialog.fields.get("page")), ("numberingSection", Some(&json!(3))));
        assert!(!h.state().session.active().unwrap().editing_parents);
        assert!(Arc::ptr_eq(&h.state().session.doc().unwrap().doc, &before), "opening options does not edit the section");
        h.state_mut().ui.dialog = None;
        h.get_by_label("Numbering & Section Options: 5").click_accesskit();
        steps(&mut h, 3);
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("numberingSection"));
    }

    /// A spread's label is a button that goes to the spread, also from Edit Parents; each page is named for screen readers.
    #[test]
    fn a_spread_label_goes_to_its_spread_and_leaves_edit_parents() {
        let mut app = app_with(9, true);
        app.run("layout.section", json!({"page": 3, "startNumber": 1})).unwrap();
        app.run("layout.parents.edit", json!({"on": true})).unwrap();
        let mut h = open(app, vec2(260.0, 900.0));
        let _ = h.get_by(|n| n.role() == egui::accesskit::Role::Button && n.label().as_deref() == Some("2, 1"));
        assert_eq!(h.query_all_by_label("Page 1").count(), 2, "two pages are numbered 1");
        if let Some(view) = h.state_mut().view_mut() {
            view.fitted = true;
        }
        click(&mut h, "2–3");
        assert!(!h.state().session.active().unwrap().editing_parents);
        assert!(!h.state().view().unwrap().fitted);
        assert_eq!(document(&h).page_loc(crate::canvas::current_page(h.state()).unwrap()).unwrap().0, 2);
    }

    /// A page is reached by Tab and gone to with Enter, as every control of the framework is.
    #[test]
    fn a_page_is_reached_by_tab_and_gone_to_with_enter() {
        let mut h = open(app_with(4, false), vec2(300.0, 700.0));
        let mut tries = 0;
        while !h.get_by_label("Page 3").accesskit_node().is_focused() {
            key(&mut h, Key::Tab);
            tries += 1;
            assert!(tries < 40, "Tab reaches Page 3");
        }
        key(&mut h, Key::Enter);
        assert_eq!(crate::canvas::current_page(h.state()), Some(2));
        assert!(selected(&h, "Page 3"));
    }

    /// The pages area is the framework's scroll region: the wheel over it scrolls the spreads, and pages out of view are
    /// not built until they scroll in.
    #[test]
    fn the_pages_area_scrolls_with_the_wheel() {
        let mut h = open(app_with(60, false), vec2(280.0, 520.0));
        assert!(h.query_by_label("Page 50").is_none(), "Page 50 starts out of view");
        let over = pos_of(&h, "Page 1");
        event(&mut h, Event::PointerMoved(over), Modifiers::NONE);
        // Wheel in small notches until Page 50 comes into view: how far one notch goes is the scroll region's, so the
        // test does not depend on it, only on the wheel bringing later pages in.
        let mut notches = 0;
        while h.query_by_label("Page 50").is_none() && notches < 600 {
            event(
                &mut h,
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0.0, -40.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: Modifiers::NONE,
                    source: egui::MouseWheelSource::Wheel,
                },
                Modifiers::NONE,
            );
            notches += 1;
        }
        assert!(h.query_by_label("Page 50").is_some(), "Page 50 scrolled into view");
        assert!(h.query_by_label("Page 1").is_none(), "Page 1 scrolled out of it");
    }

    /// The wheel stops at the end of the list: the last page stays in view, and the first too when all fit.
    #[test]
    fn the_pages_area_does_not_scroll_past_the_last_page() {
        for (pages, all_fit) in [(2, true), (30, false)] {
            let mut h = open(app_with(pages, false), vec2(280.0, 520.0));
            let over = pos_of(&h, "Page 1");
            event(&mut h, Event::PointerMoved(over), Modifiers::NONE);
            for _ in 0..150 {
                event(
                    &mut h,
                    Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: vec2(0.0, -400.0),
                        phase: egui::TouchPhase::Move,
                        modifiers: Modifiers::NONE,
                        source: egui::MouseWheelSource::Wheel,
                    },
                    Modifiers::NONE,
                );
            }
            // The accessible rectangle of a page is what the list shows of it.
            let shown = |label: &str| h.query_by_label(label).map(|page| page.rect()).is_some_and(|r| r.width() > 1.0 && r.height() > 1.0);
            assert!(shown(&format!("Page {pages}")), "the last of {pages} pages stays in view");
            assert_eq!(shown("Page 1"), all_fit, "{pages} pages");
        }
    }

    /// Alternate layouts stand side by side in an area that scrolls both ways: when all fit, the wheel moves it neither
    /// down nor sideways.
    #[test]
    fn alternate_layouts_that_fit_do_not_scroll() {
        let mut app = app_with(1, false);
        app.run("layout.createAlternate", json!({"name": "Tablet H", "width": 1024, "height": 768})).unwrap();
        let mut h = open(app, vec2(600.0, 520.0));
        let first = |h: &Installed| h.query_all_by_label("Page 1").map(|page| page.rect()).min_by(|a, b| a.min.x.total_cmp(&b.min.x));
        let before = first(&h).expect("page 1 shows");
        event(&mut h, Event::PointerMoved(before.center()), Modifiers::NONE);
        for delta in [vec2(0.0, -40.0), vec2(-40.0, 0.0)] {
            for _ in 0..5 {
                let wheel = Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta,
                    phase: egui::TouchPhase::Move,
                    modifiers: Modifiers::NONE,
                    source: egui::MouseWheelSource::Wheel,
                };
                event(&mut h, wheel, Modifiers::NONE);
            }
            steps(&mut h, 10);
            assert_eq!(first(&h), Some(before), "wheel {delta:?}");
        }
    }

    /// The area follows the current page: going to a page far down brings its spread into view, once.
    #[test]
    fn the_pages_area_follows_the_current_page() {
        let mut h = open(app_with(60, false), vec2(280.0, 520.0));
        assert!(h.query_by_label("Page 45").is_none(), "Page 45 starts out of view");
        let canvas = h.state().canvas_rect;
        assert!(canvas.is_some());
        crate::canvas::go_to_page(h.state_mut(), 44);
        steps(&mut h, 12);
        let page = h.query_by_label("Page 45").expect("the current page's spread was scrolled into view").rect();
        assert!(page.min.y >= 0.0 && page.max.y <= 520.0, "the page lies inside the panel: {page:?}");
    }

    /// Numbering & Section Options from a page's menu is for the page that was right-clicked, not the page in view.
    #[test]
    fn the_page_menu_section_options_are_for_the_page_clicked() {
        let mut h = open(app_with(4, false), vec2(300.0, 700.0));
        assert_eq!(crate::canvas::current_page(h.state()), Some(0), "the first page is in view");
        right_click(&mut h, "Page 3");
        click(&mut h, "Numbering & Section Options…");
        let dialog = h.state().ui.dialog.as_ref().expect("the section options opened");
        assert_eq!((dialog.id.as_str(), dialog.fields.get("page")), ("numberingSection", Some(&json!(3))));
        assert_eq!(crate::canvas::current_page(h.state()), Some(2), "the clicked page came into view");
    }

    /// Apply Parent to Pages… opens from a page's context menu, the Pages panel menu, and the Layout menu prefilled
    /// with the page and applies the chosen parent to a 1-based range.
    #[test]
    fn apply_parent_to_pages_opens_from_page_panel_and_layout_menus() {
        let mut app = app_with(5, false);
        app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
        let a = app.session.doc().unwrap().doc.parents[0].id;
        let b = app.session.doc().unwrap().doc.parents[1].id;
        let mut h = open(app, vec2(320.0, 700.0));

        right_click(&mut h, "Page 3");
        click(&mut h, "Apply Parent to Pages…");
        let d = h.state().ui.dialog.as_ref().expect("applyParent opened from page context menu");
        assert_eq!((d.id.as_str(), d.s("pages").as_str(), d.s("parent").as_str()), ("applyParent", "3", a.0.to_string().as_str()));
        crate::dialogs::cancel(h.state_mut());

        select_parent(h.state_mut(), Some(b));
        crate::menus::activate(h.state_mut(), "layout.pages.applyParent", &serde_json::Value::Null);
        let d = h.state().ui.dialog.as_ref().expect("applyParent opened from Layout menu");
        assert_eq!((d.id.as_str(), d.s("pages").as_str(), d.s("parent").as_str()), ("applyParent", "1", b.0.to_string().as_str()));
        crate::dialogs::cancel(h.state_mut());

        h.state_mut().run("layout.selectPage", json!({"page": 4})).unwrap();
        crate::menus::activate(h.state_mut(), "layout.pages.applyParent", &serde_json::Value::Null);
        let d = h.state().ui.dialog.as_ref().expect("applyParent uses selected page");
        assert_eq!(d.s("pages"), "4");
        crate::dialogs::cancel(h.state_mut());

        // Right-clicking a page keeps the clicked page rather than selection.page.
        right_click(&mut h, "Page 3");
        click(&mut h, "Apply Parent to Pages…");
        let d = h.state().ui.dialog.as_ref().expect("page context menu keeps clicked page");
        assert_eq!(d.s("pages"), "3");
        crate::dialogs::cancel(h.state_mut());

        // Pages panel menu (`panels::pages::panel_menu`): Apply Parent uses `selection.page` when in range and falls
        // back to the viewport page, while other panel menu entries keep the viewport page.
        let mut panel_menu_app = app_with(5, false);
        panel_menu_app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 800.0)));
        crate::canvas::go_to_page(&mut panel_menu_app, 1);
        panel_menu_app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
        let b_id = panel_menu_app.session.doc().unwrap().doc.parents[1].id;
        let ctx = egui::Context::default();
        panel_menu_app.install_framework(&ctx);
        panel_menu_app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut ready = false;
        let mut menu_h = Harness::builder().with_context(ctx).with_size(vec2(320.0, 400.0)).build_ui_state(
            move |ui, app: &mut DesignApp| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                    ready = true;
                    return;
                }
                if app.ui.dialog.is_none() {
                    super::super::panel_menu(app, ui);
                }
            },
            panel_menu_app,
        );
        steps(&mut menu_h, 3);
        click(&mut menu_h, "Apply Parent to Pages…");
        let d = menu_h.state().ui.dialog.as_ref().expect("applyParent opened from Pages panel menu");
        assert_eq!((d.id.as_str(), d.s("pages").as_str()), ("applyParent", "2"));
        crate::dialogs::cancel(menu_h.state_mut());

        menu_h.state_mut().run("layout.selectPage", json!({"page": 4})).unwrap();
        steps(&mut menu_h, 2);
        click(&mut menu_h, "Insert Pages…");
        let insert_dialog = menu_h.state().ui.dialog.as_ref().expect("insertPages opened from Pages panel menu");
        assert_eq!((insert_dialog.id.as_str(), insert_dialog.fields.get("page")), ("insertPages", Some(&json!(1))));
        crate::dialogs::cancel(menu_h.state_mut());

        steps(&mut menu_h, 2);
        click(&mut menu_h, "Apply Parent to Pages…");
        let d = menu_h.state_mut().ui.dialog.as_mut().expect("applyParent opened from Pages panel menu with selected page");
        assert_eq!((d.id.as_str(), d.s("pages").as_str()), ("applyParent", "4"));
        d.fields.insert("parent".into(), json!(b_id.0.to_string()));
        d.fields.insert("pages".into(), json!("2-4"));
        crate::dialogs::confirm(menu_h.state_mut()).unwrap();
        let parents: Vec<_> = (0..5).map(|i| document(&menu_h).page(i).unwrap().parent).collect();
        assert_eq!(parents[1..4], [Some(b_id), Some(b_id), Some(b_id)]);
    }

    /// While parents are edited no page is the current one: without a page picked, the panel menu's page and spread
    /// rows and Edit page size are off, and what asks for its pages stays on.
    #[test]
    fn page_rows_are_off_while_parents_are_edited_and_no_page_is_picked() {
        let mut app = app_with(6, true);
        app.run("layout.createAlternate", json!({"name": "Second", "width": 400, "height": 300})).unwrap();
        app.run("layout.parents.edit", json!({"on": true})).unwrap();
        let mut h = open(app, vec2(300.0, 900.0));
        steps(&mut h, 3);
        fn rows(entries: &[super::super::MenuEntry], out: &mut Vec<(String, bool)>) {
            for entry in entries {
                match entry {
                    super::super::MenuEntry::Item { label, enabled, .. } => out.push((label.clone(), *enabled)),
                    super::super::MenuEntry::Sub { label, enabled, items } => {
                        out.push((label.clone(), *enabled));
                        rows(items, out);
                    }
                    super::super::MenuEntry::Choice { .. } | super::super::MenuEntry::Sep => {}
                }
            }
        }
        let on = |h: &Installed| {
            let doc = document(h);
            let mut out = Vec::new();
            rows(&super::super::panel_entries(h.state(), &doc, &doc.layouts()).unwrap(), &mut out);
            out
        };
        let find = |rows: &[(String, bool)], label: &str| rows.iter().find(|(l, _)| l == label).unwrap_or_else(|| panic!("{label}")).1;
        let page_rows = [
            "Duplicate Spread",
            "Duplicate Spread at End of Document",
            "Delete Page",
            "Override All Parent Page Items",
            "Parent Pages",
            "Remove All Local Overrides",
            "Numbering & Section Options…",
            "Allow Selected Spread to Shuffle",
            "Hide Spread",
        ];
        let asking = [
            "Insert Pages…",
            "Move Pages…",
            "Apply Parent to Pages…",
            "Page Attributes",
            "Color Label",
            "Allow Document Pages to Shuffle",
            "Show Hidden Spreads",
            "Panel Options…",
        ];
        let none = on(&h);
        for label in page_rows {
            assert!(!find(&none, label), "{label} without a page");
        }
        for label in asking {
            assert!(find(&none, label), "{label} asks, or needs no page");
        }
        assert!(h.get_by_label("Edit page size").accesskit_node().is_disabled());
        // Pages 2 and 3 of the first layout are a whole spread; the second layout has pages of the same names.
        for (label, modifiers) in [("Page 2", Modifiers::NONE), ("Page 3", Modifiers::SHIFT)] {
            let at = h.query_all_by_label(label).next().unwrap().rect().center();
            event(&mut h, Event::PointerMoved(at), modifiers);
            for pressed in [true, false] {
                press(&mut h, at, PointerButton::Primary, pressed, modifiers);
            }
            steps(&mut h, 4);
        }
        assert!(h.state().session.active().unwrap().editing_parents);
        let picked = on(&h);
        for label in page_rows.map(|l| match l {
            "Delete Page" => "Delete Pages",
            other => other,
        }) {
            assert!(find(&picked, label), "{label} with pages picked");
        }
        assert!(!h.get_by_label("Edit page size").accesskit_node().is_disabled());
    }

    /// With several pages selected, the menu of one of them opens Apply Parent to Pages… on all of them.
    #[test]
    fn apply_parent_to_pages_opens_on_the_selected_pages() {
        let mut h = open(app_with(6, false), vec2(300.0, 900.0));
        click(&mut h, "Page 2");
        click_mods(&mut h, "Page 3", Modifiers::SHIFT);
        click_mods(&mut h, "Page 5", Modifiers::COMMAND);
        right_click(&mut h, "Page 3");
        click(&mut h, "Apply Parent to Pages…");
        let d = h.state().ui.dialog.as_ref().expect("applyParent opened from a selected page's menu");
        assert_eq!(d.s("pages"), "2-3, 5");
    }

    /// A single click selects a page without moving the viewport; a double click navigates to it (also leaving Edit
    /// Parents).
    #[test]
    fn single_click_selects_page_without_navigating_and_double_click_navigates() {
        let mut h = open(app_with(5, false), vec2(300.0, 760.0));
        assert_eq!(crate::canvas::current_page(h.state()), Some(0));
        assert!(selected(&h, "Page 1"));
        assert!(!selected(&h, "Page 4"));

        click(&mut h, "Page 4");
        assert_eq!(crate::canvas::current_page(h.state()), Some(0), "single click keeps the viewport on Page 1");
        assert!(selected(&h, "Page 4"));
        assert!(!selected(&h, "Page 1"));

        double_click(&mut h, "Page 4");
        assert_eq!(crate::canvas::current_page(h.state()), Some(3), "double click navigates to Page 4");
        assert!(selected(&h, "Page 4"));

        h.state_mut().run("layout.parents.edit", json!({"on": true})).unwrap();
        steps(&mut h, 3);
        click(&mut h, "Page 2");
        assert!(h.state().session.active().unwrap().editing_parents, "single click stays in Edit Parents");
        assert!(selected(&h, "Page 2"));

        double_click(&mut h, "Page 2");
        assert!(!h.state().session.active().unwrap().editing_parents, "double click leaves Edit Parents");
        assert_eq!(crate::canvas::current_page(h.state()), Some(1));
    }

    /// Shift+click selects a range, Cmd/Ctrl+click toggles pages, and both the page context menu and footer trash act
    /// on the selected pages in one undo step.
    #[test]
    fn shift_click_and_cmd_click_select_multiple_pages_and_delete_them() {
        let mut h = open(app_with(8, false), vec2(300.0, 900.0));
        click(&mut h, "Page 2");
        click_mods(&mut h, "Page 5", Modifiers::SHIFT);
        assert_eq!(crate::canvas::current_page(h.state()), Some(0));
        for n in 1..=8 {
            assert_eq!(selected(&h, &format!("Page {n}")), (2..=5).contains(&n), "range Page {n}");
        }

        click_mods(&mut h, "Page 7", Modifiers::COMMAND);
        click_mods(&mut h, "Page 3", Modifiers::COMMAND);
        for n in 1..=8 {
            assert_eq!(selected(&h, &format!("Page {n}")), [2, 4, 5, 7].contains(&n), "toggled Page {n}");
        }

        // Right-clicking an unselected page offers single-page Delete Page; right-clicking a selected page offers
        // multi-page Delete Pages and deletes all four in one undo step.
        right_click(&mut h, "Page 6");
        assert!(h.query_by_label("Delete Page").is_some());
        assert!(h.query_by_label("Delete Pages").is_none());
        key(&mut h, Key::Escape);

        right_click(&mut h, "Page 5");
        assert!(h.query_by_label("Delete Pages").is_some());
        click(&mut h, "Delete Pages");
        assert_eq!(document(&h).page_count(), 4);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        steps(&mut h, 3);
        assert_eq!(document(&h).page_count(), 8);

        // Footer trash deletes the multi-selection, and becomes disabled and inactive when the last selected page is Cmd/Ctrl-toggled off.
        click(&mut h, "Page 2");
        click_mods(&mut h, "Page 3", Modifiers::SHIFT);
        click(&mut h, "Delete selected pages");
        assert_eq!(document(&h).page_count(), 6);

        click(&mut h, "Page 1");
        click_mods(&mut h, "Page 1", Modifiers::COMMAND);
        assert!(!selected(&h, "Page 1"));
        assert!(h.get_by_label("Delete selected pages").accesskit_node().is_disabled());
        click(&mut h, "Delete selected pages");
        assert_eq!(document(&h).page_count(), 6);
        click(&mut h, "Page 1");
        assert!(!h.get_by_label("Delete selected pages").accesskit_node().is_disabled());
    }

    /// Dragging a selected page moves the whole multi-selection together in one undo step (keeping their relative order
    /// and selection); dragging an unselected page moves only that page.
    #[test]
    fn dragging_multiple_selected_pages_moves_them_together_in_one_undo_step() {
        let mut h = open(app_with(6, false), vec2(300.0, 760.0));
        let ids = |h: &Installed| {
            let d = document(h);
            (0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>()
        };
        let orig = ids(&h);

        click(&mut h, "Page 1");
        click_mods(&mut h, "Page 3", Modifiers::COMMAND);
        assert!(selected(&h, "Page 1") && selected(&h, "Page 3"));

        let start = h.state().session.journal.len();
        let (from, to) = (pos_of(&h, "Page 3"), pos_of(&h, "Page 5"));
        drag(&mut h, from, to, Modifiers::NONE);
        assert_eq!(journal_from(&h, start), [("layout.pages.move".to_owned(), json!({"pages": [0, 2], "before": 5}))]);
        assert_eq!(ids(&h), [orig[1], orig[3], orig[4], orig[0], orig[2], orig[5]]);
        // Selection follows the moved pages by id.
        assert!(selected(&h, "Page 4") && selected(&h, "Page 5") && !selected(&h, "Page 1"));

        h.state_mut().run("edit.undo", json!({})).unwrap();
        steps(&mut h, 3);
        assert_eq!(ids(&h), orig);

        // Dragging an unselected page moves only that page.
        click(&mut h, "Page 1");
        click_mods(&mut h, "Page 3", Modifiers::COMMAND);
        let start = h.state().session.journal.len();
        let (from, to) = (pos_of(&h, "Page 6"), pos_of(&h, "Page 2") - vec2(4.0, 0.0));
        drag(&mut h, from, to, Modifiers::NONE);
        assert_eq!(journal_from(&h, start), [("layout.pages.move".to_owned(), json!({"from": 5, "to": 1}))]);
        assert_eq!(ids(&h), [orig[0], orig[5], orig[1], orig[2], orig[3], orig[4]]);
    }

    /// Shift+Enter on a focused page extends the range selection without navigating; plain Enter navigates to it.
    #[test]
    fn keyboard_shift_enter_extends_page_selection_without_navigating() {
        let mut h = open(app_with(5, false), vec2(300.0, 760.0));
        let mut tries = 0;
        while !h.get_by_label("Page 4").accesskit_node().is_focused() {
            key(&mut h, Key::Tab);
            tries += 1;
            assert!(tries < 40, "Tab reaches Page 4");
        }
        key_mods(&mut h, Key::Enter, Modifiers::SHIFT);
        assert_eq!(crate::canvas::current_page(h.state()), Some(0), "Shift+Enter does not navigate");
        for n in 1..=5 {
            assert_eq!(selected(&h, &format!("Page {n}")), (1..=4).contains(&n), "Page {n}");
        }
        key(&mut h, Key::Enter);
        assert_eq!(crate::canvas::current_page(h.state()), Some(3), "Enter navigates to Page 4");
        assert!(selected(&h, "Page 4") && !selected(&h, "Page 1"));
    }

    /// Dragging a parent from the parents list onto a selected page applies it to every selected page in one undo
    /// step (preserving the page selection during and after the drag), dragging onto an unselected page applies only to
    /// that page, and plain clicking clears page selection.
    #[test]
    fn dragging_parent_from_parents_list_applies_to_selected_pages_while_clicking_clears_selection() {
        let mut app = app_with(5, false);
        app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
        let (a_id, b_id) = {
            let doc = &app.session.active().unwrap().doc;
            (doc.parents[0].id, doc.parents[1].id)
        };
        let mut h = open(app, vec2(300.0, 760.0));
        // Confirm we are testing the default parents list view (not tiles).
        assert!(h.state().ui.pages_panel.parents_vertical);

        // Select Pages 2..=4 and drag B-Parent from the parents list onto Page 3.
        click(&mut h, "Page 2");
        click_mods(&mut h, "Page 4", Modifiers::SHIFT);
        let (from, to) = (pos_of(&h, "B-Parent"), pos_of(&h, "Page 3"));
        event(&mut h, Event::PointerMoved(from), Modifiers::NONE);
        press(&mut h, from, PointerButton::Primary, true, Modifiers::NONE);
        event(&mut h, Event::PointerMoved(from + vec2(12.0, 0.0)), Modifiers::NONE);
        steps(&mut h, 2);
        // Pressing and dragging a parent must keep the target page selection alive rather than clearing it early.
        assert!(selected(&h, "Page 2") && selected(&h, "Page 3") && selected(&h, "Page 4"));
        assert!(!selected(&h, "B-Parent"));
        for n in 1..=5 {
            event(&mut h, Event::PointerMoved(from + (to - from) * (n as f32 / 5.0)), Modifiers::NONE);
        }
        press(&mut h, to, PointerButton::Primary, false, Modifiers::NONE);
        steps(&mut h, 4);
        let parents = |h: &Installed| {
            let d = document(h);
            (0..5).map(|i| d.page(i).unwrap().parent).collect::<Vec<_>>()
        };
        assert_eq!(parents(&h), [Some(a_id), Some(b_id), Some(b_id), Some(b_id), Some(a_id)]);
        assert!(selected(&h, "Page 2") && selected(&h, "Page 3") && selected(&h, "Page 4"));
        assert!(!selected(&h, "B-Parent"));

        h.state_mut().run("edit.undo", json!({})).unwrap();
        steps(&mut h, 3);
        assert_eq!(parents(&h), [Some(a_id); 5]);

        // Dragging onto an unselected page applies only to that page.
        click(&mut h, "Page 2");
        click_mods(&mut h, "Page 4", Modifiers::SHIFT);
        let (from, to) = (pos_of(&h, "B-Parent"), pos_of(&h, "Page 5"));
        drag(&mut h, from, to, Modifiers::NONE);
        assert_eq!(parents(&h), [Some(a_id), Some(a_id), Some(a_id), Some(a_id), Some(b_id)]);

        // Plain click on B-Parent without dragging clears the page selection, selects B-Parent, and disables Trash.
        click(&mut h, "Page 2");
        click_mods(&mut h, "Page 4", Modifiers::SHIFT);
        assert!(selected(&h, "Page 2") && selected(&h, "Page 3") && selected(&h, "Page 4"));
        click(&mut h, "B-Parent");
        assert!(!selected(&h, "Page 2") && !selected(&h, "Page 3") && !selected(&h, "Page 4"));
        assert!(selected(&h, "B-Parent"));
        assert!(h.get_by_label("Delete selected pages").accesskit_node().is_disabled());
    }

    /// Dropping non-adjacent selected spreads onto Create duplicates their original pages once (10 pages, not 11) in
    /// one undo step.
    #[test]
    fn dropping_multiple_selected_pages_on_create_duplicates_original_spreads_once() {
        let mut h = open(app_with(8, true), vec2(300.0, 900.0));
        click(&mut h, "Page 1");
        click_mods(&mut h, "Page 8", Modifiers::COMMAND);
        assert!(selected(&h, "Page 1") && selected(&h, "Page 8"));

        let (from, to) = (pos_of(&h, "Page 8"), pos_of(&h, "Create new page"));
        drag(&mut h, from, to, Modifiers::NONE);
        assert_eq!(document(&h).page_count(), 10);

        h.state_mut().run("edit.undo", json!({})).unwrap();
        steps(&mut h, 3);
        assert_eq!(document(&h).page_count(), 8);
    }

    /// Selecting any parent (`A-Parent` or `[None]`) clears all page selections, including the current page (Page 1),
    /// rather than falling back to `[cur]`.
    #[test]
    fn clicking_a_parent_clears_all_page_selections_including_current_page() {
        for vertical in [true, false] {
            let mut app = app_with(4, false);
            app.ui.pages_panel.parents_vertical = vertical;
            let mut h = open(app, vec2(300.0, 760.0));
            click(&mut h, "Page 1");
            click_mods(&mut h, "Page 3", Modifiers::SHIFT);
            assert!(selected(&h, "Page 1") && selected(&h, "Page 2") && selected(&h, "Page 3"));

            click(&mut h, "A-Parent");
            assert!(!selected(&h, "Page 1") && !selected(&h, "Page 2") && !selected(&h, "Page 3"));
            assert!(selected(&h, "A-Parent"));
            assert_eq!(explicit_selection(h.state(), &document(&h)), Some(Vec::new()));
            assert_eq!(selected_pages(h.state(), &document(&h), 0, false), Vec::<usize>::new());
            assert!(h.get_by_label("Delete selected pages").accesskit_node().is_disabled());

            click(&mut h, "Page 1");
            click_mods(&mut h, "Page 3", Modifiers::SHIFT);
            assert!(!h.get_by_label("Delete selected pages").accesskit_node().is_disabled());

            click(&mut h, "[None]");
            assert!(!selected(&h, "Page 1") && !selected(&h, "Page 2") && !selected(&h, "Page 3"));
            assert_eq!(explicit_selection(h.state(), &document(&h)), Some(Vec::new()));
            assert_eq!(selected_pages(h.state(), &document(&h), 0, false), Vec::<usize>::new());
            assert!(h.get_by_label("Delete selected pages").accesskit_node().is_disabled());
        }
    }

    /// Right-clicking a page in a multi-selection duplicates all selected spreads in one undo step, while
    /// right-clicking an unselected page duplicates only that page's spread.
    #[test]
    fn context_menu_duplicate_spreads_duplicates_all_selected_spreads_in_one_undo_step() {
        // Room for the whole menu below the pointer: a menu under it opens a submenu, which Escape closes first.
        let mut h = open(app_with(8, true), vec2(300.0, 1500.0));
        // Spread 1 = [Page 2, Page 3], Spread 4 = [Page 8] -> 2 + 1 = 3 pages added.
        click(&mut h, "Page 2");
        click_mods(&mut h, "Page 8", Modifiers::COMMAND);
        assert!(selected(&h, "Page 2") && selected(&h, "Page 8"));

        // Unselected Page 6 (Spread 3 = [Page 6, Page 7]) keeps singular Duplicate Spread.
        right_click(&mut h, "Page 6");
        assert!(h.query_by_label("Duplicate Spread").is_some());
        assert!(h.query_by_label("Duplicate Spreads").is_none());
        key(&mut h, Key::Escape);

        // Selected Page 8 offers plural Duplicate Spreads and duplicates Spreads 1 and 4 in one undo step.
        right_click(&mut h, "Page 8");
        assert!(h.query_by_label("Duplicate Spreads").is_some());
        assert!(h.query_by_label("Duplicate Spreads at End of Document").is_some());
        click(&mut h, "Duplicate Spreads");
        assert_eq!(document(&h).page_count(), 11);

        h.state_mut().run("edit.undo", json!({})).unwrap();
        steps(&mut h, 3);
        assert_eq!(document(&h).page_count(), 8);
    }

    /// A five-page document (1, 2-3, 4-5) with an item on each side of its parent.
    fn app_with_parent_items() -> DesignApp {
        let mut app = app_with(5, true);
        for x in [72.0, 684.0] {
            let rect = [x, 72.0, x + 100.0, 200.0];
            app.run("frame.create", json!({"spread": {"kind": "parent", "index": 0}, "rect": rect, "content": "unassigned"})).unwrap();
        }
        app
    }

    /// The numbers of the pages that override parent items.
    fn overridden_pages(h: &Installed) -> Vec<usize> {
        document(h).pages().filter(|(_, _, p)| !p.overridden.is_empty()).map(|(abs, _, _)| abs + 1).collect()
    }

    /// Override All Parent Page Items asks for nothing: it takes the pages selected in the Pages panel, wherever the view
    /// is, else the spread in view, and with neither it changes nothing (#3189).
    #[test]
    fn override_all_takes_the_selected_pages_or_the_spread_in_view() {
        let run = |h: &mut Installed| {
            crate::menus::activate(h.state_mut(), "layout.overrideParentItems", &serde_json::Value::Null);
            steps(h, 3);
            assert!(h.state().ui.dialog.is_none());
            let pages = overridden_pages(h);
            if !pages.is_empty() {
                h.state_mut().run("edit.undo", json!({})).unwrap();
                steps(h, 3);
            }
            pages
        };
        let mut h = open(app_with_parent_items(), vec2(300.0, 900.0));
        crate::canvas::go_to_page(h.state_mut(), 2);
        steps(&mut h, 3);
        assert_eq!(run(&mut h), vec![2, 3], "nothing selected: the spread in view");

        click(&mut h, "Page 2");
        click_mods(&mut h, "Page 4", Modifiers::COMMAND);
        crate::canvas::go_to_page(h.state_mut(), 0);
        steps(&mut h, 3);
        assert_eq!(run(&mut h), vec![2, 4], "the selected pages, not their spreads or the page in view");

        clear_page_selection(h.state_mut());
        h.state_mut().run("layout.parents.edit", json!({"on": true})).unwrap();
        steps(&mut h, 3);
        assert_eq!(run(&mut h), Vec::<usize>::new(), "no document page selected or in view");
    }

    /// The context menu's Override All acts on the selection when it opens on a selected page, else on its own page.
    #[test]
    fn context_menu_override_all_takes_the_selection_only_from_a_selected_page() {
        let mut h = open(app_with_parent_items(), vec2(300.0, 900.0));
        click(&mut h, "Page 2");
        click_mods(&mut h, "Page 4", Modifiers::COMMAND);
        right_click(&mut h, "Page 5");
        click(&mut h, "Override All Parent Page Items");
        assert_eq!(overridden_pages(&h), vec![5]);
        right_click(&mut h, "Page 4");
        click(&mut h, "Override All Parent Page Items");
        assert_eq!(overridden_pages(&h), vec![2, 4, 5]);
    }

    /// Alt-dragging either a multi-page selection or a page from a 2-page spread rejects copy instead of falling back
    /// to moving pages.
    #[test]
    fn alt_dragging_non_copyable_selection_rejects_copy_instead_of_moving() {
        let mut h = open(app_with(4, true), vec2(300.0, 760.0));
        let ids = |h: &Installed| {
            let d = document(h);
            (0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>()
        };
        let orig = ids(&h);
        let p2 = pos_of(&h, "Page 2");
        let p4 = pos_of(&h, "Page 4");

        // 1. Multi-page Alt-drag ([Page 1, Page 4] onto Page 2): no drop mark and no move/copy on release.
        click(&mut h, "Page 1");
        click_mods(&mut h, "Page 4", Modifiers::COMMAND);
        let from_p1 = pos_of(&h, "Page 1");
        let start = h.state().session.journal.len();
        event(&mut h, Event::PointerMoved(from_p1), Modifiers::ALT);
        press(&mut h, from_p1, PointerButton::Primary, true, Modifiers::ALT);
        event(&mut h, Event::PointerMoved(from_p1 + vec2(12.0, 0.0)), Modifiers::ALT);
        steps(&mut h, 2);
        event(&mut h, Event::PointerMoved(p2), Modifiers::ALT);
        steps(&mut h, 2);
        assert_eq!(craft_ui_widgets::runtime::drag::mark(&h.ctx), None);
        press(&mut h, p2, PointerButton::Primary, false, Modifiers::ALT);
        steps(&mut h, 4);
        assert_eq!(ids(&h), orig);
        assert_eq!(h.state().session.journal.len(), start);

        // 2. Single Page 2 Alt-drag (source lies on 2-page spread [Page 2, Page 3] onto Page 4): no drop mark and no move/copy.
        click(&mut h, "Page 2");
        let start = h.state().session.journal.len();
        event(&mut h, Event::PointerMoved(p2), Modifiers::ALT);
        press(&mut h, p2, PointerButton::Primary, true, Modifiers::ALT);
        event(&mut h, Event::PointerMoved(p2 + vec2(12.0, 0.0)), Modifiers::ALT);
        steps(&mut h, 2);
        event(&mut h, Event::PointerMoved(p4), Modifiers::ALT);
        steps(&mut h, 2);
        assert_eq!(craft_ui_widgets::runtime::drag::mark(&h.ctx), None);
        press(&mut h, p4, PointerButton::Primary, false, Modifiers::ALT);
        steps(&mut h, 4);
        assert_eq!(ids(&h), orig);
        assert_eq!(h.state().session.journal.len(), start);
    }

    /// Explicitly clearing the page selection keeps Delete Page / Delete Spread disabled in the dock's Pages panel menu.
    #[test]
    fn panel_menu_disables_delete_after_explicit_clear_instead_of_deleting_current_page() {
        let mut app = app_with(4, true);
        app.ui.dock_tab = "pages".into();
        let mut h = crate::test_window::open(app, vec2(1400.0, 900.0));

        // Double-click Page 2 so the current page lies on 2-page spread 1, then Cmd+click Page 2 to explicitly clear.
        let at = h.get_by_label("Page 2").rect().center();
        h.input_mut().events.push(Event::PointerMoved(at));
        for pressed in [true, false, true, false] {
            h.input_mut().events.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        }
        h.run_steps(4);
        assert_eq!(crate::canvas::current_page(&h.state().app), Some(1));
        h.input_mut().events.push(Event::ModifiersChanged(Modifiers::COMMAND));
        for pressed in [true, false] {
            h.input_mut().events.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::COMMAND });
        }
        h.input_mut().events.push(Event::ModifiersChanged(Modifiers::NONE));
        h.run_steps(4);
        assert_eq!(explicit_selection(&h.state().app, &h.state().app.session.doc().unwrap().doc), Some(Vec::new()));

        let opener = h.get_by(|n| n.role() == egui::accesskit::Role::Button && n.label().as_deref() == Some("Pages Panel Menu")).rect().center();
        h.input_mut().events.push(Event::PointerMoved(opener));
        for pressed in [true, false] {
            h.input_mut().events.push(Event::PointerButton { pos: opener, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        }
        h.run_steps(4);

        let delete_page = h.get_by_label("Delete Page");
        let delete_spread = h.get_by_label("Delete Spread");
        assert!(delete_page.accesskit_node().is_disabled(), "Delete Page must be disabled after explicit clear");
        assert!(delete_spread.accesskit_node().is_disabled(), "Delete Spread must be disabled after explicit clear");
        delete_page.click();
        h.run_steps(3);
        assert_eq!(h.state().app.session.doc().unwrap().doc.page_count(), 4);
    }

    /// Move Pages… from the page menu keeps `{from, to}` for a single/unselected page and opens `{pages}` for a multi-selection.
    #[test]
    fn move_pages_from_menu_opens_group_dialog_for_multi_selection_and_moves_together() {
        let mut h = open(app_with(4, false), vec2(300.0, 760.0));
        let ids = |h: &Installed| {
            let d = document(h);
            (0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>()
        };
        let orig = ids(&h);

        click(&mut h, "Page 2");
        click_mods(&mut h, "Page 4", Modifiers::COMMAND);

        // Right-clicking an unselected page opens the single-page Move dialog.
        right_click(&mut h, "Page 3");
        click(&mut h, "Move Pages…");
        let d = h.state().ui.dialog.as_ref().expect("single Move Pages dialog");
        assert_eq!(d.id, "cmd:layout.pages.move");
        assert_eq!((d.fields.get("from"), d.fields.get("to"), d.fields.get("pages")), (Some(&json!(2)), Some(&json!(2)), None));
        h.state_mut().ui.dialog = None;
        steps(&mut h, 2);

        // Right-clicking a selected page opens the group Move dialog and confirming moves both pages in one undo step.
        right_click(&mut h, "Page 2");
        click(&mut h, "Move Pages…");
        let d = h.state_mut().ui.dialog.as_mut().expect("group Move Pages dialog");
        assert_eq!(d.id, "cmd:layout.pages.move");
        assert_eq!((d.fields.get("pages"), d.fields.get("from")), (Some(&json!([1, 3])), None));
        d.fields.insert("before".into(), json!("0"));
        crate::dialogs::confirm(h.state_mut()).unwrap();
        steps(&mut h, 3);
        assert_eq!(ids(&h), [orig[1], orig[3], orig[0], orig[2]]);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        steps(&mut h, 3);
        assert_eq!(ids(&h), orig);

        // Single-clicking Page 4 (while viewport stays on cur = 0) and opening empty-area Move Pages… targets Page 4.
        let p4 = h.get_by_label("Page 4").rect();
        let empty_below = egui::pos2(p4.center().x, p4.max.y + 40.0);
        click(&mut h, "Page 4");
        click_at(&mut h, empty_below, PointerButton::Secondary);
        click(&mut h, "Move Pages…");
        let d = h.state().ui.dialog.as_ref().expect("single selected Move Pages dialog from empty menu");
        assert_eq!((d.fields.get("from"), d.fields.get("to"), d.fields.get("pages")), (Some(&json!(3)), Some(&json!(3)), None));
        h.state_mut().ui.dialog = None;
        steps(&mut h, 2);

        // After explicitly clearing selection, empty-area Move Pages… falls back to current page (cur = 0).
        click_mods(&mut h, "Page 4", Modifiers::COMMAND);
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(Vec::new()));
        click_at(&mut h, empty_below, PointerButton::Secondary);
        click(&mut h, "Move Pages…");
        let d = h.state().ui.dialog.as_ref().expect("fallback cur Move Pages dialog from empty menu");
        assert_eq!((d.fields.get("from"), d.fields.get("to"), d.fields.get("pages")), (Some(&json!(0)), Some(&json!(0)), None));
    }

    /// Move Pages to Document… opens on the page and the other open document, and OK moves the page there.
    #[test]
    fn move_pages_to_document_from_the_page_menu_moves_the_page_into_the_other_document() {
        let mut h = open(app_with(4, false), vec2(300.0, 760.0));
        h.state_mut().run("file.new", json!({"pages": 2, "facingPages": false})).unwrap();
        h.state_mut().run("file.activate", json!({"index": 0})).unwrap();
        steps(&mut h, 2);
        let moving = document(&h).page(1).unwrap().id;
        right_click(&mut h, "Page 2");
        click(&mut h, "Move Pages to Document…");
        let d = h.state().ui.dialog.as_ref().expect("Move Pages to Document dialog");
        assert_eq!(d.id, "cmd:layout.pages.moveToDocument");
        let other = h.state().session.documents()[1].uid;
        assert_eq!((d.s("pages"), d.fields.get(crate::dialogs::DOCUMENT_UID)), ("2".to_owned(), Some(&json!(other))));
        crate::dialogs::confirm(h.state_mut()).unwrap();
        steps(&mut h, 3);
        let docs = h.state().session.documents();
        assert_eq!((docs[0].doc.page_count(), docs[1].doc.page_count()), (3, 3));
        assert!(docs[0].doc.pages().all(|(_, _, p)| p.id != moving), "the page left this document");
    }

    /// Grouped Move Pages… rejects confirmation without mutating any document or Undo/Redo history when another
    /// document becomes active or the originating document reorders pages while the dialog is open.
    #[test]
    fn move_pages_group_dialog_rejects_stale_confirm_after_doc_switch_or_reorder() {
        let doc_snaps = |h: &Installed| {
            h.state()
                .session
                .documents()
                .iter()
                .map(|st| (st.uid, st.doc.pages().map(|(_, _, p)| p.id).collect::<Vec<_>>(), st.history.undo.len(), st.history.redo.len()))
                .collect::<Vec<_>>()
        };

        // 1. Document switch while the grouped Move Pages… dialog is open.
        let mut h = open(app_with(4, false), vec2(300.0, 760.0));
        click(&mut h, "Page 2");
        click_mods(&mut h, "Page 4", Modifiers::COMMAND);
        right_click(&mut h, "Page 2");
        click(&mut h, "Move Pages…");
        let d = h.state_mut().ui.dialog.as_mut().expect("group Move Pages dialog");
        d.fields.insert("before".into(), json!("0"));

        h.state_mut().run("file.new", json!({"pages": 4, "facingPages": false})).unwrap();
        assert_eq!(h.state().session.documents().len(), 2);
        let before = doc_snaps(&h);
        let err = crate::dialogs::confirm(h.state_mut()).unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(doc_snaps(&h), before);
        assert!(h.state().ui.dialog.as_ref().is_some_and(|d| d.id == "cmd:layout.pages.move" && !d.s("status").is_empty()));

        // 2. Reordering pages in the same document while the grouped Move Pages… dialog is open.
        let mut h = open(app_with(4, false), vec2(300.0, 760.0));
        click(&mut h, "Page 2");
        click_mods(&mut h, "Page 4", Modifiers::COMMAND);
        right_click(&mut h, "Page 2");
        click(&mut h, "Move Pages…");
        let d = h.state_mut().ui.dialog.as_mut().expect("group Move Pages dialog");
        d.fields.insert("before".into(), json!("0"));

        h.state_mut().run("layout.pages.move", json!({"from": 0, "to": 3})).unwrap();
        let before = doc_snaps(&h);
        let err = crate::dialogs::confirm(h.state_mut()).unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(doc_snaps(&h), before);
        assert!(h.state().ui.dialog.as_ref().is_some_and(|d| d.id == "cmd:layout.pages.move" && !d.s("status").is_empty()));
    }

    /// Shift+clicking a page or spread badge after explicitly clearing selection selects only the clicked target rather than
    /// ranging from the current page.
    #[test]
    fn shift_click_after_explicit_clear_selects_only_clicked_page_or_spread() {
        let mut h = open(app_with(4, true), vec2(300.0, 760.0));
        assert_eq!(crate::canvas::current_page(h.state()), Some(0));

        click(&mut h, "Page 1");
        click_mods(&mut h, "Page 1", Modifiers::COMMAND);
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(Vec::new()));

        click_mods(&mut h, "Page 4", Modifiers::SHIFT);
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(vec![3]));

        click_mods(&mut h, "Page 4", Modifiers::COMMAND);
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(Vec::new()));

        click_mods(&mut h, "2\u{2013}3", Modifiers::SHIFT);
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(vec![1, 2]));
    }

    /// Undoing an inserted page invalidates removed selection entries and anchors immediately, so a page inserted after
    /// it (with a PageId of its own) does not inherit selection, while multi-page reorders keep selection by PageId.
    #[test]
    fn undo_removing_inserted_page_invalidates_selection_and_anchor() {
        let mut h = open(app_with(3, false), vec2(300.0, 760.0));

        // 1. Insert Page A, select it, undo, and insert Page B in its place.
        h.state_mut().run("layout.pages.insert", json!({"after": 2, "count": 1})).unwrap();
        steps(&mut h, 3);
        let id_a = document(&h).page(3).unwrap().id;
        click(&mut h, "Page 4");
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(vec![3]));

        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(explicit_selection(h.state(), &document(&h)), None);
        h.state_mut().run("layout.pages.insert", json!({"after": 2, "count": 1})).unwrap();
        steps(&mut h, 3);
        assert_ne!(document(&h).page(3).unwrap().id, id_a, "Page B gets a PageId of its own");
        assert_eq!(explicit_selection(h.state(), &document(&h)), None);
        assert!(!selected(&h, "Page 4"));

        click_mods(&mut h, "Page 2", Modifiers::COMMAND);
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(vec![0, 1]));
        click_mods(&mut h, "Page 3", Modifiers::SHIFT);
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(vec![1, 2]));

        // 2. Partial survival: select Page 2 + inserted Page C (anchor on Page C), undo Page C, and insert Page D.
        click(&mut h, "Page 2");
        h.state_mut().run("layout.pages.insert", json!({"after": 3, "count": 1})).unwrap();
        steps(&mut h, 3);
        let id_c = document(&h).page(4).unwrap().id;
        click_mods(&mut h, "Page 5", Modifiers::COMMAND);
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(vec![1, 4]));

        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.state_mut().run("layout.pages.insert", json!({"after": 3, "count": 1})).unwrap();
        steps(&mut h, 3);
        assert_ne!(document(&h).page(4).unwrap().id, id_c, "Page D gets a PageId of its own");
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(vec![1]));
        assert!(!selected(&h, "Page 5"));

        // Invalidated anchor on a surviving selection must not fall back to Page D or cur (Page 1).
        click_mods(&mut h, "Page 3", Modifiers::SHIFT);
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(vec![2]));

        // 3. Reorder preserves selected pages by PageId at their new indices.
        click(&mut h, "Page 1");
        click_mods(&mut h, "Page 3", Modifiers::COMMAND);
        let moved_ids = [document(&h).page(0).unwrap().id, document(&h).page(2).unwrap().id];
        h.state_mut().run("layout.pages.move", json!({"pages": [0, 2], "before": 5})).unwrap();
        steps(&mut h, 3);
        assert_eq!(document(&h).page(3).unwrap().id, moved_ids[0]);
        assert_eq!(document(&h).page(4).unwrap().id, moved_ids[1]);
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(vec![3, 4]));

        // 4. Nested `script.run` executing undo + insert inside Session::execute, before `after_engine` runs:
        // replacement Page 6 must not inherit selection.
        h.state_mut().run("layout.pages.insert", json!({"after": 4, "count": 1})).unwrap();
        steps(&mut h, 3);
        let id_e = document(&h).page(5).unwrap().id;
        click(&mut h, "Page 6");
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(vec![5]));

        h.state_mut().run("script.run", json!({"text": "edit.undo {}\nlayout.pages.insert {\"after\":4,\"count\":1}"})).unwrap();
        steps(&mut h, 3);
        assert_ne!(document(&h).page(5).unwrap().id, id_e, "the nested script's page gets a PageId of its own");
        assert_eq!(explicit_selection(h.state(), &document(&h)), None);
        assert!(!selected(&h, "Page 6"));

        // Selecting replacement Page 6 works cleanly, and a failed script rollback preserves selection.
        click(&mut h, "Page 6");
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(vec![5]));
        assert!(h.state_mut().run("script.run", json!({"text": "edit.undo {}\nnope.command"})).is_err());
        steps(&mut h, 3);
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(vec![5]));

        // 5. Nested `script.run` invalidates partial [Page 2, inserted] selection and its anchor.
        h.state_mut().run("layout.pages.insert", json!({"after": 5, "count": 1})).unwrap();
        steps(&mut h, 3);
        let id_f = document(&h).page(6).unwrap().id;
        click(&mut h, "Page 2");
        click_mods(&mut h, "Page 7", Modifiers::COMMAND);
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(vec![1, 6]));

        h.state_mut().run("script.run", json!({"text": "edit.undo {}\nlayout.pages.insert {\"after\":5,\"count\":1}"})).unwrap();
        steps(&mut h, 3);
        assert_ne!(document(&h).page(6).unwrap().id, id_f, "the nested script's page gets a PageId of its own");
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(vec![1]));
        assert!(!selected(&h, "Page 7"));

        click_mods(&mut h, "Page 3", Modifiers::SHIFT);
        assert_eq!(explicit_selection(h.state(), &document(&h)), Some(vec![2]));
    }

    /// Dragging pages shows a vertical drop-indicator line before, between, and after pages (and below the last
    /// spread), hides the line on no-op slots, and lands pages at the indicated slot.
    #[test]
    fn dragging_pages_shows_vertical_drop_line_before_between_and_after_pages() {
        use craft_ui_widgets::contract::DropMark;

        let mut h = open(app_with(4, true), vec2(300.0, 760.0));
        let ids = |h: &Installed| {
            let d = document(h);
            (0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>()
        };
        let orig = ids(&h);
        let p1 = h.get_by_label("Page 1").rect();
        let p2 = h.get_by_label("Page 2").rect();
        let p3 = h.get_by_label("Page 3").rect();
        let p4 = h.get_by_label("Page 4").rect();

        let from = p1.center();
        event(&mut h, Event::PointerMoved(from), Modifiers::NONE);
        press(&mut h, from, PointerButton::Primary, true, Modifiers::NONE);
        event(&mut h, Event::PointerMoved(from + vec2(12.0, 0.0)), Modifiers::NONE);
        steps(&mut h, 2);

        // No-op slots for Page 1 (before Page 1, after Page 1, and before Page 2) show no drop line.
        let before_p2 = egui::pos2(p2.center().x - 4.0, p2.center().y);
        for noop_pt in [egui::pos2(p1.center().x - 4.0, p1.center().y), egui::pos2(p1.center().x + 4.0, p1.center().y), before_p2] {
            event(&mut h, Event::PointerMoved(noop_pt), Modifiers::NONE);
            steps(&mut h, 2);
            assert_eq!(craft_ui_widgets::runtime::drag::mark(&h.ctx), None, "no-op at {noop_pt:?}");
        }

        // Spine between Page 2 and Page 3 -> vertical line between Page 2 and Page 3 centers.
        let spine_23 = egui::pos2((p2.max.x + p3.min.x) * 0.5, p2.center().y);
        event(&mut h, Event::PointerMoved(spine_23), Modifiers::NONE);
        steps(&mut h, 2);
        assert!(
            matches!(
                craft_ui_widgets::runtime::drag::mark(&h.ctx),
                Some(DropMark::Line { from, to, .. })
                    if (from.x - to.x).abs() < 1.0 && to.y > from.y && from.x > p2.center().x && from.x < p3.center().x
            ),
            "spine mark: {:?}",
            craft_ui_widgets::runtime::drag::mark(&h.ctx)
        );

        // After Page 3 -> vertical line right of Page 3 center.
        let after_p3 = egui::pos2(p3.center().x + 4.0, p3.center().y);
        event(&mut h, Event::PointerMoved(after_p3), Modifiers::NONE);
        steps(&mut h, 2);
        assert!(
            matches!(
                craft_ui_widgets::runtime::drag::mark(&h.ctx),
                Some(DropMark::Line { from, to, .. }) if (from.x - to.x).abs() < 1.0 && to.y > from.y && from.x > p3.center().x
            ),
            "after Page 3 mark: {:?}",
            craft_ui_widgets::runtime::drag::mark(&h.ctx)
        );

        // Release at spine between Page 2 and Page 3 -> Page 1 moves to index 1.
        event(&mut h, Event::PointerMoved(spine_23), Modifiers::NONE);
        steps(&mut h, 2);
        press(&mut h, spine_23, PointerButton::Primary, false, Modifiers::NONE);
        steps(&mut h, 4);
        assert_eq!(ids(&h), [orig[1], orig[0], orig[2], orig[3]]);

        // Dragging Page 4 to before Page 2 shows a vertical line left of Page 2 center and moves Page 4 there.
        let p4_cur = h.get_by_label("Page 4").rect().center();
        let p2_cur = h.get_by_label("Page 2").rect();
        let before_p2_cur = egui::pos2(p2_cur.center().x - 4.0, p2_cur.center().y);
        event(&mut h, Event::PointerMoved(p4_cur), Modifiers::NONE);
        press(&mut h, p4_cur, PointerButton::Primary, true, Modifiers::NONE);
        event(&mut h, Event::PointerMoved(p4_cur + vec2(12.0, 0.0)), Modifiers::NONE);
        steps(&mut h, 2);
        event(&mut h, Event::PointerMoved(before_p2_cur), Modifiers::NONE);
        steps(&mut h, 2);
        assert!(
            matches!(
                craft_ui_widgets::runtime::drag::mark(&h.ctx),
                Some(DropMark::Line { from, to, .. }) if (from.x - to.x).abs() < 1.0 && to.y > from.y && from.x < p2_cur.center().x
            ),
            "before Page 2 mark: {:?}",
            craft_ui_widgets::runtime::drag::mark(&h.ctx)
        );
        press(&mut h, before_p2_cur, PointerButton::Primary, false, Modifiers::NONE);
        steps(&mut h, 4);
        assert_eq!(ids(&h), [orig[1], orig[3], orig[0], orig[2]]);

        // Dragging Page 1 into trailing empty space below Page 4 shows a vertical line after Page 4 and moves to end.
        let p1_new = h.get_by_label("Page 1").rect().center();
        let p4_end = h.get_by_label("Page 4").rect();
        let empty_below = egui::pos2(p4.center().x, p4_end.max.y + 40.0);
        event(&mut h, Event::PointerMoved(p1_new), Modifiers::NONE);
        press(&mut h, p1_new, PointerButton::Primary, true, Modifiers::NONE);
        event(&mut h, Event::PointerMoved(p1_new + vec2(12.0, 0.0)), Modifiers::NONE);
        steps(&mut h, 2);
        event(&mut h, Event::PointerMoved(empty_below), Modifiers::NONE);
        steps(&mut h, 2);
        assert!(
            matches!(
                craft_ui_widgets::runtime::drag::mark(&h.ctx),
                Some(DropMark::Line { from, to, .. }) if (from.x - to.x).abs() < 1.0 && to.y > from.y && (from.x - p4_end.max.x).abs() < 6.0
            ),
            "trailing mark: {:?}",
            craft_ui_widgets::runtime::drag::mark(&h.ctx)
        );
        press(&mut h, empty_below, PointerButton::Primary, false, Modifiers::NONE);
        steps(&mut h, 4);
        assert_eq!(ids(&h), [orig[3], orig[0], orig[2], orig[1]]);
    }

    /// In a right-to-left bound document, page drop indicators and drop order follow right-to-left spread order.
    #[test]
    fn dragging_page_in_rtl_facing_document_maps_line_and_drop_to_rtl_order() {
        use craft_ui_widgets::contract::DropMark;

        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 4, "facingPages": true, "binding": "rightToLeft"})).unwrap();
        let mut h = open(app, vec2(300.0, 760.0));
        let ids = |h: &Installed| {
            let d = document(h);
            (0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>()
        };
        let orig = ids(&h);
        let p2 = h.get_by_label("Page 2").rect();
        let p3 = h.get_by_label("Page 3").rect();
        assert!(p3.center().x < p2.center().x, "RTL spread places Page 3 left of Page 2");

        let from = pos_of(&h, "Page 4");
        let before_p2_rtl = egui::pos2(p2.center().x + 4.0, p2.center().y);
        event(&mut h, Event::PointerMoved(from), Modifiers::NONE);
        press(&mut h, from, PointerButton::Primary, true, Modifiers::NONE);
        event(&mut h, Event::PointerMoved(from + vec2(12.0, 0.0)), Modifiers::NONE);
        steps(&mut h, 2);
        event(&mut h, Event::PointerMoved(before_p2_rtl), Modifiers::NONE);
        steps(&mut h, 2);
        assert!(
            matches!(
                craft_ui_widgets::runtime::drag::mark(&h.ctx),
                Some(DropMark::Line { from, to, .. }) if (from.x - to.x).abs() < 1.0 && to.y > from.y && from.x > p2.center().x
            ),
            "RTL mark: {:?}",
            craft_ui_widgets::runtime::drag::mark(&h.ctx)
        );
        press(&mut h, before_p2_rtl, PointerButton::Primary, false, Modifiers::NONE);
        steps(&mut h, 4);
        assert_eq!(ids(&h), [orig[0], orig[3], orig[1], orig[2]]);
    }

    /// Dragging a parent onto a page thumbnail still shows `DropMark::Into` (not a drop line) and applies the parent.
    #[test]
    fn dragging_a_parent_highlights_target_page_not_a_drop_line() {
        use craft_ui_widgets::contract::DropMark;

        let mut app = app_with(4, false);
        app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
        let b_id = app.session.active().unwrap().doc.parents[1].id;
        let mut h = open(app, vec2(300.0, 760.0));

        let from = pos_of(&h, "B-Parent");
        let to = pos_of(&h, "Page 2");
        event(&mut h, Event::PointerMoved(from), Modifiers::NONE);
        press(&mut h, from, PointerButton::Primary, true, Modifiers::NONE);
        event(&mut h, Event::PointerMoved(from + vec2(0.0, 12.0)), Modifiers::NONE);
        steps(&mut h, 2);
        event(&mut h, Event::PointerMoved(to), Modifiers::NONE);
        steps(&mut h, 2);
        assert!(
            matches!(craft_ui_widgets::runtime::drag::mark(&h.ctx), Some(DropMark::Into(_))),
            "parent mark: {:?}",
            craft_ui_widgets::runtime::drag::mark(&h.ctx)
        );
        press(&mut h, to, PointerButton::Primary, false, Modifiers::NONE);
        steps(&mut h, 4);
        assert_eq!(document(&h).page(1).unwrap().parent, Some(b_id));
    }

    /// Alt-dragging a singleton page to the trailing drop space below a locked multi-page spread appends a duplicate via
    /// `atEnd: true` instead of routing through `move_page` and panicking.
    #[test]
    fn alt_dragging_singleton_page_to_end_with_locked_spread_duplicates_without_panic() {
        use craft_ui_widgets::contract::DropMark;

        let mut app = app_with(3, true);
        app.run("layout.spreadShuffle", json!({"spread": 1, "allow": false})).unwrap();
        let mut h = open(app, vec2(300.0, 760.0));
        let ids = |h: &Installed| {
            let d = document(h);
            (0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>()
        };
        let orig = ids(&h);
        let p1 = h.get_by_label("Page 1").rect();
        let p3 = h.get_by_label("Page 3").rect();

        let from = p1.center();
        let empty_below = egui::pos2(p3.center().x, p3.max.y + 40.0);
        // A move to the end goes after the spread that doesn't shuffle, which keeps its pages.
        event(&mut h, Event::PointerMoved(from), Modifiers::NONE);
        press(&mut h, from, PointerButton::Primary, true, Modifiers::NONE);
        event(&mut h, Event::PointerMoved(from + vec2(12.0, 0.0)), Modifiers::NONE);
        steps(&mut h, 2);
        event(&mut h, Event::PointerMoved(empty_below), Modifiers::NONE);
        steps(&mut h, 2);
        assert!(matches!(craft_ui_widgets::runtime::drag::mark(&h.ctx), Some(DropMark::Line { .. })));
        press(&mut h, empty_below, PointerButton::Primary, false, Modifiers::NONE);
        steps(&mut h, 4);
        assert_eq!(ids(&h), [orig[1], orig[2], orig[0]]);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        steps(&mut h, 4);
        assert_eq!(ids(&h), orig);

        event(&mut h, Event::PointerMoved(from), Modifiers::ALT);
        press(&mut h, from, PointerButton::Primary, true, Modifiers::ALT);
        event(&mut h, Event::PointerMoved(from + vec2(12.0, 0.0)), Modifiers::ALT);
        steps(&mut h, 2);
        event(&mut h, Event::PointerMoved(empty_below), Modifiers::ALT);
        steps(&mut h, 2);
        assert!(
            matches!(
                craft_ui_widgets::runtime::drag::mark(&h.ctx),
                Some(DropMark::Line { from, to, .. }) if (from.x - to.x).abs() < 1.0 && to.y > from.y
            ),
            "expected trailing copy drop line, got {:?}",
            craft_ui_widgets::runtime::drag::mark(&h.ctx)
        );
        press(&mut h, empty_below, PointerButton::Primary, false, Modifiers::ALT);
        steps(&mut h, 4);

        let after = ids(&h);
        assert_eq!(after.len(), 4);
        assert_eq!(&after[..3], orig.as_slice());
        assert!(!orig.contains(&after[3]));
    }

    /// In a document with a locked multi-page spread, pages dragged between its pages join it and pages dragged below it
    /// go to the end; a copy never goes into it. Once unlocked, single-page drag shows its line and reorders to the
    /// exact indicated slot.
    #[test]
    fn dragged_pages_join_a_locked_multi_page_spread_or_go_past_it() {
        use craft_ui_widgets::contract::DropMark;

        let mut app = app_with(4, true);
        app.run("layout.spreadShuffle", json!({"spread": 1, "allow": false})).unwrap();
        let mut h = open(app, vec2(300.0, 760.0));
        let ids = |h: &Installed| {
            let d = document(h);
            (0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>()
        };
        let orig = ids(&h);

        click(&mut h, "Page 1");
        click_mods(&mut h, "Page 4", Modifiers::COMMAND);
        let p1 = h.get_by_label("Page 1").rect();
        let p2 = h.get_by_label("Page 2").rect();
        let p3 = h.get_by_label("Page 3").rect();
        let p4 = h.get_by_label("Page 4").rect();
        let spine_23 = egui::pos2((p2.max.x + p3.min.x) * 0.5, p2.center().y);
        let empty_below = egui::pos2(p4.center().x, p4.max.y + 40.0);

        let from = p1.center();
        event(&mut h, Event::PointerMoved(from), Modifiers::NONE);
        press(&mut h, from, PointerButton::Primary, true, Modifiers::NONE);
        event(&mut h, Event::PointerMoved(from + vec2(12.0, 0.0)), Modifiers::NONE);
        steps(&mut h, 2);
        // The same line for both: between the thumbnails of the spread that is joined, or past the last page.
        let line = |h: &Installed| match craft_ui_widgets::runtime::drag::mark(&h.ctx) {
            Some(DropMark::Line { from, .. }) => from,
            other => panic!("expected a line, got {other:?}"),
        };
        let joins = |h: &Installed| (line(h).x - spine_23.x).abs() < 1.0 && p2.y_range().expand(4.0).contains(line(h).y);
        let goes_between = |h: &Installed| line(h).y > p3.max.y;
        event(&mut h, Event::PointerMoved(spine_23), Modifiers::NONE);
        steps(&mut h, 2);
        assert!(joins(&h));
        event(&mut h, Event::PointerMoved(empty_below), Modifiers::NONE);
        steps(&mut h, 2);
        assert!(goes_between(&h));
        press(&mut h, empty_below, PointerButton::Primary, false, Modifiers::NONE);
        steps(&mut h, 4);
        assert_eq!(ids(&h), [orig[1], orig[2], orig[0], orig[3]]);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        steps(&mut h, 4);
        assert_eq!(ids(&h), orig);

        // A single page does the same, and an Alt-copy between the locked pages stays suppressed.
        click(&mut h, "Page 1");
        let p1_single = h.get_by_label("Page 1").rect().center();
        event(&mut h, Event::PointerMoved(p1_single), Modifiers::NONE);
        press(&mut h, p1_single, PointerButton::Primary, true, Modifiers::NONE);
        event(&mut h, Event::PointerMoved(p1_single + vec2(12.0, 0.0)), Modifiers::NONE);
        steps(&mut h, 2);
        event(&mut h, Event::PointerMoved(empty_below), Modifiers::NONE);
        steps(&mut h, 2);
        assert!(goes_between(&h));
        event(&mut h, Event::PointerMoved(spine_23), Modifiers::NONE);
        steps(&mut h, 2);
        assert!(joins(&h));
        press(&mut h, spine_23, PointerButton::Primary, false, Modifiers::NONE);
        steps(&mut h, 4);
        assert_eq!(ids(&h), [orig[1], orig[0], orig[2], orig[3]]);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        steps(&mut h, 4);
        assert_eq!(ids(&h), orig);

        let p1_alt = h.get_by_label("Page 1").rect().center();
        event(&mut h, Event::PointerMoved(p1_alt), Modifiers::ALT);
        press(&mut h, p1_alt, PointerButton::Primary, true, Modifiers::ALT);
        event(&mut h, Event::PointerMoved(p1_alt + vec2(12.0, 0.0)), Modifiers::ALT);
        steps(&mut h, 2);
        event(&mut h, Event::PointerMoved(spine_23), Modifiers::ALT);
        steps(&mut h, 2);
        assert_eq!(craft_ui_widgets::runtime::drag::mark(&h.ctx), None);
        press(&mut h, spine_23, PointerButton::Primary, false, Modifiers::ALT);
        steps(&mut h, 4);
        assert_eq!(ids(&h), orig);

        // Once unlocked, dragging Page 1 to the spread spine shows its insertion line and produces [2, 1, 3, 4].
        h.state_mut().run("layout.spreadShuffle", json!({"spread": 1, "allow": true})).unwrap();
        steps(&mut h, 2);
        let p1_unlocked = h.get_by_label("Page 1").rect().center();
        event(&mut h, Event::PointerMoved(p1_unlocked), Modifiers::NONE);
        press(&mut h, p1_unlocked, PointerButton::Primary, true, Modifiers::NONE);
        event(&mut h, Event::PointerMoved(p1_unlocked + vec2(12.0, 0.0)), Modifiers::NONE);
        steps(&mut h, 2);
        event(&mut h, Event::PointerMoved(spine_23), Modifiers::NONE);
        steps(&mut h, 2);
        assert!(matches!(craft_ui_widgets::runtime::drag::mark(&h.ctx), Some(DropMark::Line { .. })));
        press(&mut h, spine_23, PointerButton::Primary, false, Modifiers::NONE);
        steps(&mut h, 4);
        assert_eq!(ids(&h), vec![orig[1], orig[0], orig[2], orig[3]]);
    }

    /// Alt-dragging either a multi-page selection or a page from a 2-page spread rejects copy drops instead of
    /// silently falling back to a move.
    #[test]
    fn alt_drag_rejects_copy_when_source_is_multi_page_or_two_page_spread() {
        let mut h = open(app_with(4, true), vec2(300.0, 760.0));
        let ids = |h: &Installed| {
            let d = document(h);
            (0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>()
        };
        let orig = ids(&h);
        let p2 = h.get_by_label("Page 2").rect();
        let p3 = h.get_by_label("Page 3").rect();
        let p4 = h.get_by_label("Page 4").rect();
        let spine_23 = egui::pos2((p2.max.x + p3.min.x) * 0.5, p2.center().y);
        let before_p4 = egui::pos2(p4.center().x - 4.0, p4.center().y);
        let empty_below = egui::pos2(p4.center().x, p4.max.y + 40.0);

        // 1. Multi-page Alt-drag ([Page 1, Page 4]).
        click(&mut h, "Page 1");
        click_mods(&mut h, "Page 4", Modifiers::COMMAND);
        let from_p1 = pos_of(&h, "Page 1");
        event(&mut h, Event::PointerMoved(from_p1), Modifiers::ALT);
        press(&mut h, from_p1, PointerButton::Primary, true, Modifiers::ALT);
        event(&mut h, Event::PointerMoved(from_p1 + vec2(12.0, 0.0)), Modifiers::ALT);
        steps(&mut h, 2);
        for target in [spine_23, empty_below] {
            event(&mut h, Event::PointerMoved(target), Modifiers::ALT);
            steps(&mut h, 2);
            assert_eq!(craft_ui_widgets::runtime::drag::mark(&h.ctx), None, "multi-page Alt at {target:?}");
        }
        press(&mut h, spine_23, PointerButton::Primary, false, Modifiers::ALT);
        steps(&mut h, 4);
        assert_eq!(ids(&h), orig);

        // 2. Single Page 2 Alt-drag (source lies on 2-page spread [Page 2, Page 3]).
        click(&mut h, "Page 2");
        let from_p2 = pos_of(&h, "Page 2");
        event(&mut h, Event::PointerMoved(from_p2), Modifiers::ALT);
        press(&mut h, from_p2, PointerButton::Primary, true, Modifiers::ALT);
        event(&mut h, Event::PointerMoved(from_p2 + vec2(12.0, 0.0)), Modifiers::ALT);
        steps(&mut h, 2);
        for target in [before_p4, empty_below] {
            event(&mut h, Event::PointerMoved(target), Modifiers::ALT);
            steps(&mut h, 2);
            assert_eq!(craft_ui_widgets::runtime::drag::mark(&h.ctx), None, "two-page spread Alt at {target:?}");
        }
        press(&mut h, before_p4, PointerButton::Primary, false, Modifiers::ALT);
        steps(&mut h, 4);
        assert_eq!(ids(&h), orig);
    }

    /// A partially scrolled spread row whose visible strip overlaps only top or bottom padding rejects drops so no
    /// invisible or inverted insertion line can be produced.
    #[test]
    fn partially_scrolled_row_with_only_padding_visible_rejects_drop() {
        use craft_ui_widgets::contract::{DropMark, DropOperation, DropTarget};

        let row = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(200.0, 67.0));
        let slot = egui::Rect::from_min_max(egui::pos2(80.0, 8.0), egui::pos2(120.0, 45.0));
        let payload = super::PageDrag::Pages(vec![2]);

        let doc = Document::new(&designcraft_doc::build::NewDocument { pages: 3, ..Default::default() });
        let target = |clip| super::spread_drop::SpreadDropTarget {
            doc: &doc,
            si: 0,
            first: 0,
            slots: vec![(0, slot)],
            rtl_spread: false,
            stacked: true,
            row,
            gaps: (74.0, 126.0),
            clip,
            copyable: false,
        };

        let top_padding_only = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(200.0, 3.0));
        assert!(target(top_padding_only).accept(&payload, egui::pos2(130.0, 2.0), DropOperation::Move).is_none());

        let bottom_padding_only = egui::Rect::from_min_max(egui::pos2(0.0, 50.0), egui::pos2(200.0, 67.0));
        assert!(target(bottom_padding_only).accept(&payload, egui::pos2(130.0, 55.0), DropOperation::Move).is_none());

        let left_clipped_slot = egui::Rect::from_min_max(egui::pos2(85.0, 0.0), egui::pos2(200.0, 67.0));
        assert!(target(left_clipped_slot).accept(&payload, egui::pos2(90.0, 20.0), DropOperation::Move).is_none());

        let right_clipped_slot = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(115.0, 67.0));
        assert!(target(right_clipped_slot).accept(&payload, egui::pos2(110.0, 20.0), DropOperation::Move).is_none());

        let overlapping_thumb = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(200.0, 20.0));
        let t = target(overlapping_thumb);
        let drop = t.accept(&payload, egui::pos2(130.0, 14.0), DropOperation::Move).expect("visible line accepts drop");
        match t.mark(&drop) {
            DropMark::Line { from, to, .. } => {
                assert!(to.y > from.y, "expected non-inverted line: {from:?} -> {to:?}");
                assert!(from.y >= overlapping_thumb.min.y && to.y <= overlapping_thumb.max.y);
            }
            other => panic!("expected DropMark::Line, got {other:?}"),
        }
    }

    /// Dragging a page into the empty space below alternate layout columns shows the trailing drop line after the
    /// final document spread and moves the page to the end, unless that final column is scrolled out of view.
    #[test]
    fn dragging_page_to_trailing_space_with_alternate_layouts_moves_to_end() {
        use craft_ui_widgets::contract::DropMark;

        let ids = |h: &Installed| {
            let d = document(h);
            (0..d.page_count()).map(|i| d.page(i).unwrap().id).collect::<Vec<_>>()
        };
        let sorted_rects = |h: &Installed, label: &str| {
            let mut rects: Vec<egui::Rect> = h.get_all_by_label(label).map(|n| n.rect()).collect();
            rects.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
            rects
        };

        // 1. Wide panel: both Layout 1 and Tablet H are visible; trailing drop targets the final spread in Tablet H.
        let mut app = app_with(2, false);
        app.run("layout.createAlternate", json!({"name": "Tablet H", "width": 1024, "height": 768})).unwrap();
        let mut h = open(app, vec2(600.0, 520.0));
        let orig = ids(&h);
        let p1_rects = sorted_rects(&h, "Page 1");
        let p2_rects = sorted_rects(&h, "Page 2");
        assert_eq!((p1_rects.len(), p2_rects.len()), (2, 2));
        assert!(p2_rects[1].min.x > p1_rects[0].max.x, "column mode places Tablet H right of Layout 1");

        let from = p1_rects[0].center();
        let empty_below = egui::pos2(from.x, p2_rects[0].max.y.max(p2_rects[1].max.y) + 40.0);
        event(&mut h, Event::PointerMoved(from), Modifiers::NONE);
        press(&mut h, from, PointerButton::Primary, true, Modifiers::NONE);
        event(&mut h, Event::PointerMoved(from + vec2(12.0, 0.0)), Modifiers::NONE);
        steps(&mut h, 2);
        event(&mut h, Event::PointerMoved(empty_below), Modifiers::NONE);
        steps(&mut h, 2);
        assert!(
            matches!(
                craft_ui_widgets::runtime::drag::mark(&h.ctx),
                Some(DropMark::Line { from, to, .. })
                    if (from.x - to.x).abs() < 1.0 && to.y > from.y && (from.x - p2_rects[1].max.x).abs() < 6.0
            ),
            "trailing mark in alternate layout column mode: {:?}",
            craft_ui_widgets::runtime::drag::mark(&h.ctx)
        );
        press(&mut h, empty_below, PointerButton::Primary, false, Modifiers::NONE);
        steps(&mut h, 4);
        assert_eq!(ids(&h), vec![orig[1], orig[2], orig[3], orig[0]]);

        // 2. Narrow panel: final Tablet H column is clipped at the panel's edge so earlier columns must not supply a
        // trailing edge. Accessibility bounds are clipped to their clip rect, so the clipped column reports a zero-width
        // rect at that edge rather than one beyond it.
        let mut narrow_app = app_with(2, false);
        narrow_app.run("layout.createAlternate", json!({"name": "Tablet H", "width": 1024, "height": 768})).unwrap();
        let mut h = open(narrow_app, vec2(120.0, 520.0));
        let orig_narrow = ids(&h);
        let p1_rects = sorted_rects(&h, "Page 1");
        let p2_rects = sorted_rects(&h, "Page 2");
        assert_eq!(p2_rects.len(), 2, "both pages of Tablet H are laid out: {p2_rects:?}");
        let clipped = p2_rects[1];
        assert!(clipped.max.x <= 120.0, "the final Tablet H column is clipped at the panel edge: {p2_rects:?}");
        assert!(clipped.width() < 1.0, "and it is clipped away to nothing, not fully visible: {p2_rects:?}");
        assert!(p2_rects[0].width() > 1.0 && p2_rects[0].max.x <= 120.0, "the column before it is still shown: {p2_rects:?}");

        let from = p1_rects[0].center();
        let empty_below = egui::pos2(from.x, p2_rects[0].max.y + 40.0);
        event(&mut h, Event::PointerMoved(from), Modifiers::NONE);
        press(&mut h, from, PointerButton::Primary, true, Modifiers::NONE);
        event(&mut h, Event::PointerMoved(from + vec2(12.0, 0.0)), Modifiers::NONE);
        steps(&mut h, 2);
        event(&mut h, Event::PointerMoved(empty_below), Modifiers::NONE);
        steps(&mut h, 2);
        assert_eq!(craft_ui_widgets::runtime::drag::mark(&h.ctx), None);
        press(&mut h, empty_below, PointerButton::Primary, false, Modifiers::NONE);
        steps(&mut h, 4);
        assert_eq!(ids(&h), orig_narrow);
    }

    /// Show Vertically gives each spread a row of its own, in one column; without it spreads lie side by side and wrap
    /// inside the panel.
    #[test]
    fn show_vertically_puts_the_spreads_in_one_column() {
        let mut h = open(app_with(9, true), vec2(300.0, 900.0));
        let labels = ["2–3", "4–5", "6–7", "8–9"];
        let places = |h: &Installed| labels.map(|label| h.get_by_label(label).rect());
        h.state_mut().ui.pages_panel.pages_vertical = true;
        steps(&mut h, 4);
        let column = places(&h);
        assert!(column.windows(2).all(|w| w[1].min.y > w[0].max.y && (w[1].center().x - w[0].center().x).abs() < 1.0), "{column:?}");

        h.state_mut().ui.pages_panel.pages_vertical = false;
        steps(&mut h, 4);
        let wrapped = places(&h);
        assert!(wrapped[0].min.y == wrapped[1].min.y && wrapped[1].min.x > wrapped[0].max.x, "side by side: {wrapped:?}");
        assert!(wrapped[3].min.y > wrapped[0].max.y, "and wrapped: {wrapped:?}");
        for page in 1..=9 {
            let at = h.get_by_label(&format!("Page {page}")).rect();
            assert!(at.min.x >= 0.0 && at.max.x <= 300.0, "page {page} lies inside the panel: {at:?}");
        }
    }

    /// With spreads side by side, a page dropped beside another goes next to that one, not to the end of its row.
    #[test]
    fn a_page_dropped_between_spreads_side_by_side_lands_there() {
        let mut app = app_with(6, false);
        app.ui.pages_panel.pages_vertical = false;
        let mut h = open(app, vec2(300.0, 760.0));
        let ids = |h: &Installed| document(h).pages().map(|(_, _, page)| page.id).collect::<Vec<_>>();
        let orig = ids(&h);
        let (first, third) = (h.get_by_label("Page 1").rect(), h.get_by_label("Page 3").rect());
        assert_eq!(first.min.y, third.min.y, "one row");
        drag(&mut h, first.center(), third.right_center() + vec2(2.0, 0.0), Modifiers::NONE);
        assert_eq!(ids(&h), [orig[1], orig[2], orig[0], orig[3], orig[4], orig[5]]);
    }

    /// Turning state icons off takes them out of a page's state and moves no thumbnail and no label.
    #[test]
    fn state_icons_come_and_go_without_moving_the_thumbnails() {
        let mut app = app_with(3, true);
        app.run("frame.create", json!({"spread": 1, "rect": [700, 100, 800, 200]})).unwrap();
        let doc = Arc::make_mut(&mut app.session.doc_mut().unwrap().doc);
        let pair = Arc::make_mut(&mut doc.spreads[1]);
        pair.pages[0].view_rotation = 1;
        for item in pair.items.iter_mut() {
            Arc::make_mut(item).opacity = 0.5;
        }
        let mut h = open(app, vec2(300.0, 700.0));
        let places = |h: &Installed| ["Page 1", "Page 2", "Page 3", "2–3"].map(|label| h.get_by_label(label).rect());
        let told = |h: &Installed, label: &str| h.get_by_label(label).accesskit_node().description().unwrap_or_default();
        let before = places(&h);
        assert!(told(&h, "Page 3").contains("uses transparency") && !told(&h, "Page 2").contains("uses transparency"));
        assert!(["Page 2", "Page 3"].iter().all(|page| told(&h, page).contains("rotated spread")), "both pages of the rotated spread");

        let opts = &mut h.state_mut().ui.pages_panel;
        (opts.icon_transparency, opts.icon_rotated) = (false, false);
        steps(&mut h, 4);
        assert!(["Page 2", "Page 3"].iter().all(|page| !told(&h, page).contains("transparency") && !told(&h, page).contains("rotated")));
        assert_eq!(places(&h), before);
    }

    fn page_ids(h: &Installed) -> Vec<PageId> {
        document(h).pages().map(|(_, _, page)| page.id).collect()
    }

    /// A spread that doesn't shuffle has its label in brackets, a page kept on its own too, and says so to a screen
    /// reader; one that shuffles has none.
    #[test]
    fn a_spread_that_does_not_shuffle_has_its_label_in_brackets() {
        let mut app = app_with(6, true);
        app.run("layout.spreadShuffle", json!({"spreads": [0, 1], "allow": false})).unwrap();
        let doc = app.session.doc().unwrap().doc.clone();
        let labels: Vec<String> = (0..doc.spreads.len()).map(|si| super::island::shown_label(&app, &doc, si).text).collect();
        assert_eq!(labels, ["[1]", "[2\u{2013}3]", "4\u{2013}5", "6"]);
        let h = open(app, vec2(300.0, 760.0));
        for label in ["Island spread, page 1", "Island spread, pages 2\u{2013}3", "4\u{2013}5"] {
            assert!(h.query_by_label(label).is_some(), "{label}");
        }
    }

    /// A page dropped on an island joins it at the bar, in the order its thumbnails run on screen; one undo step takes
    /// it back.
    #[test]
    fn a_page_dropped_on_an_island_joins_it_at_the_bar() {
        // Where page 5 is dropped, by the thumbnails of pages 2 and 3, and where the island then has it.
        type Place = fn(egui::Rect, egui::Rect) -> egui::Pos2;
        let cases: [(&str, Place, usize); 4] = [
            ("leftToRight", |two, three| two.right_center().lerp(three.left_center(), 0.5), 1),
            ("leftToRight", |two, _| two.left_center(), 0),
            ("rightToLeft", |_, three| three.left_center(), 2),
            ("rightToLeft", |two, _| two.right_center(), 0),
        ];
        for (binding, place, at) in cases {
            let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"pages": 6, "facingPages": true, "binding": binding})).unwrap();
            app.run("layout.spreadShuffle", json!({"spreads": [0, 1], "allow": false})).unwrap();
            let mut h = open(app, vec2(300.0, 760.0));
            let orig = page_ids(&h);
            let (two, three) = (h.get_by_label("Page 2").rect(), h.get_by_label("Page 3").rect());
            assert_eq!(two.min.x < three.min.x, binding == "leftToRight");
            let from = pos_of(&h, "Page 5");
            drag(&mut h, from, place(two, three), Modifiers::NONE);

            let mut island = vec![orig[1], orig[2]];
            island.insert(at, orig[4]);
            let doc = document(&h);
            assert_eq!(doc.spreads[1].pages.iter().map(|p| p.id).collect::<Vec<_>>(), island, "{binding}, place {at}");
            assert!(!doc.spreads[1].allow_shuffle);
            assert_eq!(explicit_selection(h.state(), &doc), Some(vec![1 + at]), "the dropped page is selected");
            assert_eq!(crate::canvas::current_page(h.state()), Some(1 + at), "and the target");
            assert!(h.state().ui.status.contains("[2\u{2013}4]"), "{}", h.state().ui.status);
            h.state_mut().run("edit.undo", json!({})).unwrap();
            steps(&mut h, 3);
            assert_eq!(page_ids(&h), orig);
        }
    }

    /// Dragged to the gap after its island, a page leaves it and doesn't shuffle, the last page too, whose place in the
    /// document stays; with the spreads in one column and side by side.
    #[test]
    fn a_page_dragged_out_of_an_island_is_on_its_own() {
        for vertical in [true, false] {
            let mut app = app_with(6, true);
            app.run("layout.pages.toSpread", json!({"page": 4, "spread": 1})).unwrap();
            app.ui.pages_panel.pages_vertical = vertical;
            let mut h = open(app, vec2(300.0, 760.0));
            let orig = page_ids(&h);
            let drag_after = |h: &mut Installed, page: &str, last: &str| {
                let last = h.get_by_label(last).rect();
                let gap = if vertical { last.center_bottom() + vec2(0.0, 6.0) } else { last.right_center() + vec2(5.0, 0.0) };
                let from = pos_of(h, page);
                drag(h, from, gap, Modifiers::NONE);
            };
            let shape = |h: &Installed| document(h).spreads.iter().take(4).map(|sp| (sp.pages.len(), sp.allow_shuffle)).collect::<Vec<_>>();

            drag_after(&mut h, "Page 3", "Page 4");
            assert_eq!(page_ids(&h), [orig[0], orig[1], orig[3], orig[2], orig[4], orig[5]], "vertical: {vertical}");
            assert_eq!(shape(&h)[1..3], [(2, false), (1, false)]);
            assert!(h.state().ui.status.contains("Page 4"), "{}", h.state().ui.status);

            let order = page_ids(&h);
            drag_after(&mut h, "Page 3", "Page 3");
            assert_eq!(page_ids(&h), order);
            assert_eq!(shape(&h)[1..4], [(1, false); 3]);
            h.state_mut().run("edit.undo", json!({})).unwrap();
            steps(&mut h, 3);
            assert_eq!(shape(&h)[1..3], [(2, false), (1, false)], "one step");
        }
    }

    /// A spread's label carries all its pages; dropped on their own spread, they stay.
    #[test]
    fn a_dragged_spread_label_moves_the_whole_spread() {
        let mut app = app_with(6, true);
        app.run("layout.documentShuffle", json!({"allow": false})).unwrap();
        let mut h = open(app, vec2(300.0, 760.0));
        let orig = page_ids(&h);
        let label = "Island spread, pages 4\u{2013}5";
        let start = h.state().session.journal.len();
        let (from, own) = (pos_of(&h, label), pos_of(&h, "Page 4"));
        drag(&mut h, from, own, Modifiers::NONE);
        assert_eq!(h.state().session.journal.len(), start, "dropped on its own spread");

        let six = h.get_by_label("Page 6").rect();
        drag(&mut h, from, six.right_center() - vec2(1.0, 0.0), Modifiers::NONE);
        assert_eq!(page_ids(&h), [orig[0], orig[1], orig[2], orig[5], orig[3], orig[4]]);
        let doc = document(&h);
        assert_eq!(doc.spreads.iter().map(|sp| sp.pages.len()).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(explicit_selection(h.state(), &doc), Some(vec![4, 5]));
    }

    /// A click on the number of a hidden spread picks its pages and asks: Cancel gives back what was picked.
    #[test]
    fn cancelling_a_jump_gives_back_the_pages_picked_before() {
        let mut app = app_with(6, true);
        app.run("layout.spreadVisibility", json!({"pages": [4], "hidden": true})).unwrap();
        let mut h = open(app, vec2(300.0, 900.0));
        steps(&mut h, 3);
        click(&mut h, "Page 2");
        let picked = h.state().ui.pages_selection.as_ref().map(|sel| sel.pages.clone());
        click(&mut h, "4–5");
        assert!(h.state().hidden_spreads.alert_open());
        assert_ne!(h.state().ui.pages_selection.as_ref().map(|sel| sel.pages.clone()), picked);
        crate::canvas::hidden::cancel_alert(h.state_mut());
        assert_eq!(h.state().ui.pages_selection.as_ref().map(|sel| sel.pages.clone()), picked);
    }

    /// Hide Spread needs a visible spread that isn't the last one, Unhide Spread a hidden one; a disabled row says why.
    #[test]
    fn the_hide_rows_are_enabled_when_they_can_run() {
        let mut h = open(app_with(3, true), vec2(320.0, 1100.0));
        let enabled = |h: &Installed, label: &str| {
            let node = h.get_by_label(label);
            let node = node.accesskit_node();
            assert!(!node.is_disabled() || node.description().is_some_and(|why| !why.is_empty()), "{label} says why it is disabled");
            !node.is_disabled()
        };
        right_click(&mut h, "Page 1");
        assert!(enabled(&h, "Hide Spread") && !enabled(&h, "Unhide Spread"));
        click(&mut h, "Hide Spread");
        assert!(document(&h).spreads[0].hidden);
        assert!(h.get_by_label("Page 1").accesskit_node().description().is_some_and(|told| told.contains("Hidden")));

        right_click(&mut h, "Page 2");
        assert!(!enabled(&h, "Hide Spread") && !enabled(&h, "Unhide Spread"), "the last visible spread");
        key(&mut h, Key::Escape);
        right_click(&mut h, "Page 1");
        assert!(!enabled(&h, "Hide Spread") && enabled(&h, "Unhide Spread"));
        click(&mut h, "Unhide Spread");
        assert!(!document(&h).spreads[0].hidden);
    }

    /// Allow Selected Spread to Shuffle needs whole spreads selected. It is mixed for spreads that differ, and then turns
    /// shuffling on for all of them.
    #[test]
    fn the_shuffle_row_is_mixed_for_spreads_that_differ() {
        let mut app = app_with(6, true);
        app.run("layout.spreadShuffle", json!({"spread": 1, "allow": false})).unwrap();
        let mut h = open(app, vec2(320.0, 1100.0));
        let row = "Allow Selected Spread to Shuffle";
        // One page of each: no whole spread.
        click(&mut h, "Page 2");
        click_mods(&mut h, "Page 4", Modifiers::COMMAND);
        right_click(&mut h, "Page 4");
        let node = h.get_by_label(row);
        let node = node.accesskit_node();
        assert!(node.is_disabled() && node.description().is_some_and(|why| why.contains("whole spread")));
        key(&mut h, Key::Escape);

        click(&mut h, "Island spread, pages 2\u{2013}3");
        click_mods(&mut h, "4\u{2013}5", Modifiers::COMMAND);
        right_click(&mut h, "Page 4");
        assert_eq!(h.get_by_label(row).accesskit_node().toggled(), Some(egui::accesskit::Toggled::Mixed));
        click(&mut h, row);
        assert!(document(&h).spreads.iter().all(|sp| sp.allow_shuffle));
    }

    /// The New Page button puts its page after an island, not into it.
    #[test]
    fn create_new_page_does_not_join_an_island() {
        let mut app = app_with(6, true);
        app.run("layout.spreadShuffle", json!({"spread": 1, "allow": false})).unwrap();
        let mut h = open(app, vec2(300.0, 760.0));
        let orig = page_ids(&h);
        click(&mut h, "Page 2");
        click(&mut h, "Create new page");
        let ids = page_ids(&h);
        assert_eq!((ids.len(), &ids[..3]), (7, &orig[..3]));
        assert_eq!(document(&h).spreads[1].pages.len(), 2);
    }
}
