//! The Book panel and the Table of Contents dialog's book scope, driven through the accessibility tree of the installed
//! framework: the document list opens and reorders chapters, Refresh Table of Contents and Export PDF… run the engine's book operations,
//! and the reminder shows while numbering or the TOC is stale.

use crate::DesignApp;
use crate::dialogs::table_layout_kit as kit;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT as _, Queryable as _},
};
use serde_json::json;
use std::path::Path;

const REMINDER: &str = "Book numbering or TOC needs updating: save the TOC, Update Numbering or Refresh Table of Contents.";

fn panel(app: &mut DesignApp, ui: &mut egui::Ui) {
    super::library::book(app, ui);
}

fn panel_and_dialogs(app: &mut DesignApp, ui: &mut egui::Ui) {
    super::library::book(app, ui);
    crate::dialogs::show(app, ui.ctx());
}

fn new_app() -> DesignApp {
    let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
    app.ui.language = "en".into();
    app
}

fn harness(app: DesignApp, show: fn(&mut DesignApp, &mut egui::Ui)) -> Harness<'static, DesignApp> {
    kit::panel_harness(app, vec2(1200.0, 900.0), show)
}

/// Saves an empty document as `dir/name` and closes it.
fn save_empty(app: &mut DesignApp, dir: &Path, name: &str) {
    app.run("file.new", json!({})).unwrap();
    app.run("file.saveAs", json!({"path": dir.join(name)})).unwrap();
    app.run("file.close", json!({})).unwrap();
}

/// The document list's row for the chapter file `file`: its name is "<file>: <path> (<n>), pages <range>[, <status>]".
fn row_node<'h>(h: &'h Harness<'_, DesignApp>, file: &str) -> egui_kittest::Node<'h> {
    let (prefix, path) = (format!("{file}: "), format!("{file}.designcraft ("));
    let found: Vec<_> = h
        .query_all_by_role(Role::ListItem)
        .filter(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(&prefix) && l.contains(&path)))
        .collect();
    assert_eq!(found.len(), 1, "one row for {file}");
    found.into_iter().next().unwrap()
}

fn row_selected(h: &Harness<'_, DesignApp>, file: &str) -> bool {
    row_node(h, file).accesskit_node().is_selected() == Some(true)
}

/// A click on the row of `file`, which selects it.
fn click_row(h: &mut Harness<'_, DesignApp>, file: &str) {
    let at = row_node(h, file).rect().center();
    kit::click_at(h, at);
}

/// A double-click on the row of `file`, which opens its chapter.
fn double_click_row(h: &mut Harness<'_, DesignApp>, file: &str) {
    let at = row_node(h, file).rect().center();
    kit::event(h, Event::PointerMoved(at));
    for pressed in [true, false, true, false] {
        kit::event(h, Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    kit::steps(h, 3);
}

/// A press at `from`, a drag in steps to `to` and the release there.
fn drag_row(h: &mut Harness<'_, DesignApp>, from: egui::Pos2, to: egui::Pos2) {
    kit::event(h, Event::PointerMoved(from));
    kit::steps(h, 2);
    kit::event(h, Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    kit::steps(h, 1);
    for k in 1..=8 {
        kit::event(h, Event::PointerMoved(from.lerp(to, k as f32 / 8.0)));
    }
    kit::steps(h, 2);
    kit::event(h, Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    kit::steps(h, 3);
}

/// Cmd+`key` (Ctrl+`key` off macOS), the list's reorder keys: `[` moves the selected chapter one place down, `]` one up.
fn reorder_key(h: &mut Harness<'_, DesignApp>, key: Key) {
    let modifiers = Modifiers { command: true, ctrl: !cfg!(target_os = "macos"), mac_cmd: cfg!(target_os = "macos"), ..Modifiers::NONE };
    for pressed in [true, false] {
        h.input_mut().events.push(Event::ModifiersChanged(modifiers));
        kit::event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
    }
    h.input_mut().events.push(Event::ModifiersChanged(Modifiers::NONE));
    kit::steps(h, 3);
}

fn chapter_order(h: &Harness<'_, DesignApp>) -> Vec<String> {
    let book = h.state().session.book.as_ref().unwrap();
    book.documents.iter().map(|p| Path::new(p).file_stem().unwrap().to_string_lossy().into_owned()).collect()
}

fn active_file_name(h: &Harness<'_, DesignApp>) -> Option<String> {
    let doc = h.state().session.doc().ok()?;
    Some(Path::new(doc.path.as_deref()?).file_name()?.to_string_lossy().into_owned())
}

/// A Book whose manifest lists a missing cover and a relative `./` chapter, as a hand-written .dcbook does.
fn relative_book(dir: &Path) -> DesignApp {
    let mut app = new_app();
    save_empty(&mut app, dir, "02- Colofon.designcraft");
    let manifest = dir.join("real-path.dcbook");
    std::fs::write(&manifest, serde_json::to_vec(&json!({"documents": ["missing-cover.designcraft", "./02- Colofon.designcraft"]})).unwrap())
        .unwrap();
    app.run("book.open", json!({"path": manifest})).unwrap();
    app
}

/// Opens the Table of Contents dialog on the active chapter and picks the Entire Book scope.
fn pick_entire_book(h: &mut Harness<'_, DesignApp>) {
    crate::dialogs::open_toc(h.state_mut());
    kit::steps(h, 3);
    assert!(kit::draft(h).b("bookAvailable"));
    kit::pick(h, "Scope:", "Entire Book");
    let d = kit::draft(h);
    assert_eq!(d.s("scope"), "entireBook");
    assert!(d.s("status").contains("missing-cover.designcraft"), "the missing input is reported without misclassifying membership");
}

#[test]
fn toc_dialog_after_real_book_panel_click_accepts_relative_member_with_missing_cover() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(relative_book(dir.path()), panel_and_dialogs);
    double_click_row(&mut h, "02- Colofon");
    let active = h.state().session.doc().expect("double-clicking the row opens the Book-relative chapter");
    let path = Path::new(active.path.as_deref().unwrap());
    assert!(path.is_absolute());
    assert_eq!(std::fs::canonicalize(path).unwrap(), std::fs::canonicalize(dir.path().join("02- Colofon.designcraft")).unwrap());
    pick_entire_book(&mut h);
}

#[test]
fn book_panel_drag_reorders_without_opening_and_double_click_opens() {
    let names = ["A", "B", "C", "D", "E"];
    let book = |dir: &Path| {
        let mut app = new_app();
        for name in names {
            save_empty(&mut app, dir, &format!("{name}.designcraft"));
        }
        let manifest = dir.join("drag.dcbook");
        let documents: Vec<String> = names.iter().map(|n| dir.join(format!("{n}.designcraft")).to_string_lossy().into_owned()).collect();
        std::fs::write(&manifest, serde_json::to_vec(&json!({"documents": documents, "styleSource": 1})).unwrap()).unwrap();
        app.run("book.open", json!({"path": manifest})).unwrap();
        harness(app, panel)
    };
    // (row dragged, gap dropped in, resulting order)
    for (from, gap, expected) in [
        (4, 1, ["A", "E", "B", "C", "D"]),
        (0, 5, ["B", "C", "D", "E", "A"]),
        (3, 1, ["A", "D", "B", "C", "E"]),
        (1, 4, ["A", "C", "D", "B", "E"]),
        (2, 2, ["A", "B", "C", "D", "E"]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut h = book(dir.path());
        let rows = names.map(|n| row_node(&h, n).rect());
        let origin = rows[from].center();
        // A drop on a row's upper half lands before it; on the last row's lower half, after it.
        let target = if gap == 5 {
            egui::pos2(origin.x, rows[4].bottom() - rows[4].height() / 4.0)
        } else {
            egui::pos2(origin.x, rows[gap].top() + rows[gap].height() / 4.0)
        };
        let start = h.state().session.journal.len();
        drag_row(&mut h, origin, target);
        assert!(h.state().session.active().is_none(), "a drag must not open the chapter");
        assert_eq!(chapter_order(&h), expected, "from {from}, gap {gap}");
        if expected != names {
            let moved: Vec<_> = h.state().session.journal[start..].iter().filter(|(id, _)| id == "book.move").collect();
            assert_eq!(moved.len(), 1, "one book.move for the drop, from {from}, gap {gap}");
        }
        let book = h.state().session.book.as_ref().unwrap();
        assert_eq!(Path::new(&book.documents[book.style_source]).file_name().unwrap(), "B.designcraft", "the style source follows its chapter");
        double_click_row(&mut h, "B");
        assert_eq!(active_file_name(&h).as_deref(), Some("B.designcraft"));
    }

    // The reorder keys move the selected chapter from the keyboard and open nothing.
    let dir = tempfile::tempdir().unwrap();
    let mut h = book(dir.path());
    click_row(&mut h, "A");
    reorder_key(&mut h, Key::OpenBracket);
    assert_eq!(chapter_order(&h), ["B", "A", "C", "D", "E"]);
    // The selection follows the chapter to its new row, so the next press moves it again.
    assert!(row_selected(&h, "A") && !row_selected(&h, "B"));
    reorder_key(&mut h, Key::OpenBracket);
    assert_eq!(chapter_order(&h), ["B", "C", "A", "D", "E"]);
    click_row(&mut h, "E");
    reorder_key(&mut h, Key::CloseBracket);
    assert_eq!(chapter_order(&h), ["B", "C", "A", "E", "D"]);
    assert!(h.state().session.active().is_none());
}

#[test]
fn book_panel_refresh_requires_closed_participants_and_runs_the_engine_operation() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = book_with_toc(dir.path());
    app.run("book.openDocument", json!({"index": 0})).unwrap();
    app.run("toc.generate", json!({"scope": "entireBook", "styles": ["Head"]})).unwrap();
    app.run("file.save", json!({})).unwrap();
    let info = designcraft_engine::find_command("book.refreshToc").unwrap().info(&app.session);
    assert!(!info.enabled);
    assert!(info.disabled_reason.unwrap().contains("close"));
    let mut h = harness(app, panel);
    let label = "Refresh Table of Contents";
    assert!(kit::disabled(&h, &[Role::Button], label, 0), "refresh waits while a chapter is open");
    h.state_mut().run("file.close", json!({})).unwrap();
    kit::steps(&mut h, 3);
    assert!(!kit::disabled(&h, &[Role::Button], label, 0));
    kit::click(&mut h, &[Role::Button], label, 0);
    assert_eq!(h.state_mut().run("book.tocFreshness", json!({})).unwrap()["fresh"], true);
    assert!(h.state().session.book.as_ref().unwrap().toc_state.is_some());
    assert!(h.state().session.active().is_none());
}

/// A refresh without the book file names the buttons that help, and works after Save Book.
#[test]
fn a_refresh_without_the_book_file_asks_for_save_book() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = book_with_fresh_toc(dir.path());
    std::fs::remove_file(&app.session.book.as_ref().unwrap().path).unwrap();
    crate::panels::library::update_book(&mut app, "book.refreshToc");
    let status = app.ui.status.clone();
    assert!(status.contains("The book file is missing") && status.contains("Save Book As…") && !status.contains("book."), "{status}");
    app.run("book.save", json!({})).unwrap();
    crate::panels::library::update_book(&mut app, "book.refreshToc");
    assert_eq!(app.run("book.tocFreshness", json!({})).unwrap()["fresh"], true);
}

/// A book of a TOC document and a chapter whose "Head" paragraph is a TOC entry; `toc` also generates and saves the TOC.
fn book_with_toc(dir: &Path) -> DesignApp {
    let mut app = new_app();
    app.run("file.new", json!({})).unwrap();
    app.run("style.paragraph.create", json!({"name": "Head"})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [36, 36, 400, 400], "content": "text", "text": "Chapter"})).unwrap();
    app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 7})).unwrap();
    app.run("style.paragraph.apply", json!({"name": "Head"})).unwrap();
    app.run("file.saveAs", json!({"path": dir.join("chapter.designcraft")})).unwrap();
    app.run("file.close", json!({})).unwrap();
    save_empty(&mut app, dir, "toc.designcraft");
    app.run("book.new", json!({"path": dir.join("test.dcbook")})).unwrap();
    for name in ["toc.designcraft", "chapter.designcraft"] {
        app.run("book.add", json!({"path": dir.join(name)})).unwrap();
    }
    app.run("book.paginate", json!({})).unwrap();
    app
}

/// `book_with_toc` with the TOC generated and saved, and every chapter closed.
fn book_with_fresh_toc(dir: &Path) -> DesignApp {
    let mut app = book_with_toc(dir);
    app.run("book.openDocument", json!({"index": 0})).unwrap();
    app.run("toc.generate", json!({"scope": "entireBook", "styles": ["Head"]})).unwrap();
    app.run("file.save", json!({})).unwrap();
    app.run("file.close", json!({})).unwrap();
    app
}

/// A book of one chapter, without a TOC document.
fn book_without_toc(dir: &Path) -> DesignApp {
    let mut app = new_app();
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [36, 36, 400, 400], "content": "text", "text": "Chapter"})).unwrap();
    app.run("file.saveAs", json!({"path": dir.join("chapter.designcraft")})).unwrap();
    app.run("file.close", json!({})).unwrap();
    app.run("book.new", json!({"path": dir.join("test.dcbook")})).unwrap();
    app.run("book.add", json!({"path": dir.join("chapter.designcraft")})).unwrap();
    app.run("book.paginate", json!({})).unwrap();
    app
}

#[test]
fn book_panel_refresh_is_offered_only_for_a_book_with_an_entire_book_table() {
    let label = "Refresh Table of Contents";
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(book_without_toc(dir.path()), panel);
    kit::steps(&mut h, 3);
    assert!(kit::disabled(&h, &[Role::Button], label, 0), "a book with no Entire Book table has nothing to refresh");
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(book_with_fresh_toc(dir.path()), panel);
    kit::steps(&mut h, 3);
    assert!(!kit::disabled(&h, &[Role::Button], label, 0));
}

/// Clicks Export PDF… and confirms the dialog, with the save dialog answered by `destination` (None cancels it).
fn click_book_export(h: &mut Harness<'_, DesignApp>, destination: Option<String>) {
    export_book_pages(h, "all", destination);
}

/// [`click_book_export`] with `pages` in the dialog's page range.
fn export_book_pages(h: &mut Harness<'_, DesignApp>, pages: &str, destination: Option<String>) {
    h.state_mut().answer_dialogs(crate::app::file_dialogs::testing::answer_with(destination));
    kit::click(h, &[Role::Button], "Export PDF…", 0);
    let d = h.state_mut().ui.dialog.as_mut().expect("the Export PDF dialog opens");
    assert_eq!(d.id, "pdfExport");
    d.fields.insert("pages".into(), json!(pages));
    crate::dialogs::confirm(h.state_mut()).unwrap();
    h.state_mut().settle_dialogs();
    kit::steps(h, 3);
}

#[test]
fn book_export_accepted_save_creates_pdf_or_surfaces_member_and_final_write_errors() {
    for mode in ["valid", "missing", "rename", "cancel"] {
        let dir = tempfile::tempdir().unwrap();
        let mut h = harness(book_without_toc(dir.path()), panel);
        let path = dir.path().join("Böök – proef.pdf");
        if mode == "missing" {
            std::fs::remove_file(dir.path().join("chapter.designcraft")).unwrap();
        }
        if mode == "rename" {
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join("keep"), b"untouched").unwrap();
        }
        click_book_export(&mut h, if mode == "cancel" { None } else { Some(path.to_string_lossy().to_string()) });
        let app = h.state();
        assert!(app.session.active().is_none(), "{mode}");
        match mode {
            "valid" => {
                assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF-"));
                assert!(app.ui.dialog.is_none());
            }
            "cancel" => {
                assert!(!path.exists());
                assert!(app.ui.dialog.is_none());
                assert!(app.ui.status.is_empty());
            }
            _ => {
                // The failure is in the status line, as the Book panel's other actions report theirs.
                assert!(!app.ui.status.is_empty(), "{mode}");
                if mode == "missing" {
                    assert!(app.ui.status.contains("chapter.designcraft"), "{}", app.ui.status);
                    assert!(!path.exists());
                } else {
                    assert_eq!(std::fs::read(path.join("keep")).unwrap(), b"untouched");
                }
            }
        }
    }
}

#[test]
fn book_export_fresh_toc_succeeds_and_stale_toc_alert_preserves_error_result() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(book_with_fresh_toc(dir.path()), panel);
    assert_eq!(h.state_mut().run("book.tocFreshness", json!({})).unwrap()["fresh"], true);
    let fresh = dir.path().join("fresh.pdf");
    click_book_export(&mut h, Some(fresh.to_string_lossy().to_string()));
    assert!(std::fs::metadata(fresh).unwrap().len() > 100);

    let app = h.state_mut();
    app.run("book.openDocument", json!({"index": 0})).unwrap();
    app.session
        .edit(|d, _| {
            d.tocs[0].title = "Changed definition".into();
            Ok(())
        })
        .unwrap();
    app.run("file.save", json!({})).unwrap();
    app.run("file.close", json!({})).unwrap();
    assert_eq!(app.run("book.tocFreshness", json!({})).unwrap()["fresh"], false);
    let before = std::fs::read(dir.path().join("toc.designcraft")).unwrap();
    let stale = dir.path().join("stale.pdf");
    click_book_export(&mut h, Some(stale.to_string_lossy().to_string()));
    assert!(h.state().ui.status.contains("out of date"), "a stale TOC is reported: {}", h.state().ui.status);
    assert!(!stale.exists());
    assert!(h.state_mut().run("app.exportBookPdf", json!({"path": stale})).is_err(), "a failed accepted destination is not Ok(null)");
    assert_eq!(std::fs::read(dir.path().join("toc.designcraft")).unwrap(), before);
}

/// A book whose TOC document has a pending update, with the TOC open for editing.
fn book_with_pending_toc(dir: &Path, language: &str) -> DesignApp {
    let mut app = book_with_fresh_toc(dir);
    let original_order = app.session.book.as_ref().unwrap().documents.clone();
    app.run("book.openDocument", json!({"index": 0})).unwrap();
    app.run("toc.update", json!({})).unwrap();
    assert_eq!(app.session.book.as_ref().unwrap().documents, original_order);
    assert!(app.session.book.as_ref().unwrap().numbering_needs_update);
    app.ui.language = language.into();
    app
}

#[test]
fn book_panel_generic_reminder_covers_pending_toc_and_reorder() {
    // Each language gets its own window: the faces of its script are installed when the window opens.
    for &(lang, _) in crate::i18n::LANGUAGES {
        let dir = tempfile::tempdir().unwrap();
        let h = kit::panel_harness(book_with_pending_toc(dir.path(), lang), vec2(1400.0, 900.0), panel);
        let message = crate::i18n::tr(lang, REMINDER).to_string();
        assert!(h.query_by_label(&message).is_some(), "{lang}: the reminder shows for a pending TOC update");
        assert!(h.query_by_label_contains("Order changed").is_none());
    }
    let dir = tempfile::tempdir().unwrap();
    let mut h = kit::panel_harness(book_with_pending_toc(dir.path(), "en"), vec2(1400.0, 900.0), panel);
    h.state_mut().run("file.save", json!({})).unwrap();
    kit::steps(&mut h, 3);
    assert!(h.query_by_label(REMINDER).is_none(), "saving the TOC clears the reminder");
    h.state_mut().run("file.close", json!({})).unwrap();
    h.state_mut().run("book.move", json!({"from": 1, "to": 0})).unwrap();
    kit::steps(&mut h, 3);
    assert!(h.query_by_label(REMINDER).is_some(), "a reorder brings the reminder back");
}

/// The whole window, as the desktop shell runs each pass (`logic` then `ui`), with the Book panel showing.
fn window_harness(mut app: DesignApp) -> Harness<'static, DesignApp> {
    let ctx = egui::Context::default();
    app.install_framework(&ctx);
    crate::panel_docking::command(&mut app, "window.panel", &json!({"panel": "book"})).unwrap().unwrap();
    let mut h = Harness::builder().with_context(ctx).with_size(vec2(1440.0, 900.0)).build_ui_state(
        |ui, app: &mut DesignApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.input_mut().max_texture_side = Some(8192);
    kit::steps(&mut h, 6);
    h
}

#[test]
fn close_book_leaves_focus_on_open() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = book_without_toc(dir.path());
    app.run("book.save", json!({})).unwrap();
    let mut h = window_harness(app);
    kit::click(&mut h, &[Role::Button], "Close Book", 0);
    kit::steps(&mut h, 3);
    assert!(h.state().session.book.is_none(), "the book closed");
    assert!(h.get_by_role_and_label(Role::Button, "Open…").is_focused(), "Open… holds the focus");
}

/// A book of two documents of one page: `clean`, and `faulty` with one error.
fn book_with_an_error(dir: &Path) -> DesignApp {
    let mut app = new_app();
    save_empty(&mut app, dir, "clean.designcraft");
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 200, 100], "content": "text", "text": "more words than fit ".repeat(20)})).unwrap();
    app.run("file.saveAs", json!({"path": dir.join("faulty.designcraft")})).unwrap();
    app.run("file.close", json!({})).unwrap();
    app.run("book.new", json!({"path": dir.join("book.dcbook")})).unwrap();
    app.run("book.add", json!({"paths": [dir.join("clean.designcraft"), dir.join("faulty.designcraft")]})).unwrap();
    app
}

/// The errors the alert before output tells of, while it is open.
fn asked_about(h: &Harness<'_, DesignApp>) -> Option<u64> {
    h.state().ui.dialog.as_ref().filter(|d| d.id == crate::preflight_output::ALERT)?.fields["errors"].as_u64()
}

/// Export PDF… tells of the errors the book's preflight found in the files it exports, before it asks for a file, and only
/// while they are what was checked. Show Preflight, the default, writes nothing and shows the Book panel.
#[test]
fn book_export_asks_about_the_errors_found_in_what_it_exports() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(book_with_an_error(dir.path()), panel);
    let export = |h: &mut Harness<'_, DesignApp>, pages: &str, name: &str| {
        let pdf = dir.path().join(name);
        export_book_pages(h, pages, Some(pdf.to_string_lossy().into_owned()));
        let asked = asked_about(h);
        assert_eq!(pdf.exists(), asked.is_none(), "{name}: {}", h.state().ui.status);
        asked
    };
    assert_eq!(export(&mut h, "all", "never checked.pdf"), None);

    h.state_mut().run("book.preflight", json!({})).unwrap();
    assert_eq!(export(&mut h, "all", "not asked for.pdf"), None, "it asks only when turned on");
    h.state_mut().run("preflight.options", json!({"checkBeforeOutput": true})).unwrap();
    assert_eq!(export(&mut h, "1", "clean page.pdf"), None);
    let _ = h.state_mut().run("window.panel.close", json!({"panel": "book"}));
    assert_eq!(export(&mut h, "all", "held.pdf"), Some(1));
    crate::dialogs::confirm(h.state_mut()).unwrap();
    h.state_mut().settle_dialogs();
    assert!(h.state().ui.dialog.is_none() && !dir.path().join("held.pdf").exists());
    assert!(h.state().ui.docking.as_ref().is_some_and(|l| l.contains(&"book".into())));

    // An edit that isn't saved is not in the file the export reads; a saved one is.
    h.state_mut().run("book.openDocument", json!({"index": 1})).unwrap();
    h.state_mut().run("frame.create", json!({"rect": [72, 300, 200, 400], "content": "text", "text": "Fits"})).unwrap();
    assert_eq!(export(&mut h, "all", "unsaved.pdf"), Some(1));
    h.state_mut().ui.dialog = None;
    h.state_mut().link_open.held_output = None;
    h.state_mut().run("file.save", json!({})).unwrap();
    assert_eq!(export(&mut h, "all", "changed since.pdf"), None);
}

/// Continue in the alert goes on to the file and the export; the next export asks again.
#[test]
fn continue_exports_a_book_with_errors() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(book_with_an_error(dir.path()), panel);
    h.state_mut().run("preflight.options", json!({"checkBeforeOutput": true})).unwrap();
    h.state_mut().run("book.preflight", json!({})).unwrap();
    let pdf = dir.path().join("book.pdf");
    let path = pdf.to_string_lossy().into_owned();
    click_book_export(&mut h, Some(path.clone()));
    assert_eq!(asked_about(&h), Some(1));
    h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("action".into(), json!("continue"));
    crate::dialogs::confirm(h.state_mut()).unwrap();
    h.state_mut().settle_dialogs();
    assert!(h.state().ui.dialog.is_none() && pdf.exists(), "{}", h.state().ui.status);
    click_book_export(&mut h, Some(path));
    assert_eq!(asked_about(&h), Some(1));
}

/// Continue exports nothing when another book is open by then: the alert was not about it.
#[test]
fn continue_does_not_export_another_book() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(book_with_an_error(dir.path()), panel);
    h.state_mut().run("preflight.options", json!({"checkBeforeOutput": true})).unwrap();
    h.state_mut().run("book.preflight", json!({})).unwrap();
    let pdf = dir.path().join("book.pdf");
    click_book_export(&mut h, Some(pdf.to_string_lossy().into_owned()));
    assert_eq!(asked_about(&h), Some(1));
    h.state_mut().run("book.new", json!({"path": dir.path().join("other.dcbook"), "discard": true})).unwrap();
    h.state_mut().run("book.add", json!({"path": dir.path().join("clean.designcraft")})).unwrap();
    h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("action".into(), json!("continue"));
    assert!(crate::dialogs::confirm(h.state_mut()).is_err());
    h.state_mut().settle_dialogs();
    assert!(h.state().ui.dialog.is_none() && !pdf.exists());
}

/// Preflight Book… checks the documents and the rows say what was found, to a screen reader too. Opening a document with
/// errors shows the Preflight panel; opening one without doesn't.
#[test]
fn preflight_book_marks_the_rows_and_leads_to_the_errors() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = book_with_an_error(dir.path());
    let _ = app.run("window.panel.close", json!({"panel": "preflight"}));
    let mut h = harness(app, panel);
    let spoken = |h: &Harness<'_, DesignApp>, file: &str| row_node(h, file).accesskit_node().label().unwrap();
    let shows_panel = |h: &Harness<'_, DesignApp>| h.state().ui.docking.as_ref().is_some_and(|l| l.contains(&"preflight".into()));

    // Cancelling the question where the report goes starts nothing.
    h.state_mut().answer_dialogs(crate::app::file_dialogs::testing::answer_with(None));
    kit::click(&mut h, &[Role::Button], "Preflight Book…", 0);
    let d = h.state_mut().ui.dialog.as_mut().expect("the options open");
    assert_eq!((d.id.as_str(), d.s("scope")), (crate::book_preflight::ID, "book".to_owned()));
    d.fields.insert("report".into(), json!(true));
    crate::dialogs::confirm(h.state_mut()).unwrap();
    h.state_mut().settle_dialogs();
    kit::steps(&mut h, 3);
    assert!(!spoken(&h, "clean").contains("checked") && !spoken(&h, "faulty").contains("error"));

    kit::click(&mut h, &[Role::Button], "Preflight Book…", 0);
    crate::dialogs::confirm(h.state_mut()).unwrap();
    kit::steps(&mut h, 3);
    assert!(spoken(&h, "clean").contains("No errors"), "{}", spoken(&h, "clean"));
    assert!(spoken(&h, "faulty").contains("1 error"), "{}", spoken(&h, "faulty"));
    assert!(h.state().session.documents().is_empty());

    double_click_row(&mut h, "clean");
    assert_eq!(active_file_name(&h).as_deref(), Some("clean.designcraft"));
    assert!(!shows_panel(&h));
    double_click_row(&mut h, "faulty");
    assert_eq!(active_file_name(&h).as_deref(), Some("faulty.designcraft"));
    assert!(shows_panel(&h));
}

/// In a narrow panel the end of a row's text is cut, inside the row, and the preflight result before it stays whole. A
/// screen reader gets all of it.
#[test]
fn a_narrow_book_row_keeps_the_preflight_result_whole() {
    fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
            egui::Shape::Text(t) => {
                let painted = t.galley.rows.iter().flat_map(|row| row.glyphs.iter().map(|glyph| glyph.chr)).collect();
                out.push((painted, t.visual_bounding_rect()));
            }
            _ => {}
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let mut app = book_with_an_error(dir.path());
    app.run("book.preflight", json!({})).unwrap();
    let mut h = kit::panel_harness(app, vec2(290.0, 900.0), panel);
    kit::steps(&mut h, 3);
    let row = row_node(&h, "faulty").rect();
    let mut painted = Vec::new();
    h.output().shapes.iter().for_each(|s| texts(&s.shape, &mut painted));
    let captions: Vec<_> = painted.iter().filter(|(text, at)| row.contains(at.center()) && text.contains('×')).collect();
    let [(caption, at)] = captions.as_slice() else { panic!("one caption in the row: {painted:?}") };
    assert!(caption.starts_with("1 · × 1 error"), "{caption}");
    assert!(!caption.contains("Needs numbering update"), "the panel is too narrow for all of it: {caption}");
    assert!(at.right() <= row.right() && at.left() >= row.left(), "{at:?} in {row:?}");
    let name = row_node(&h, "faulty").accesskit_node().label().unwrap();
    assert!(name.ends_with("1 error, Needs numbering update"), "{name}");
}
