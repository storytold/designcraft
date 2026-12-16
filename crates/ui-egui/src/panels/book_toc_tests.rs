//! The Book panel and the Table of Contents dialog's book scope, driven through the accessibility tree of the installed
//! framework: rows open and reorder chapters, Refresh Table of Contents and Export PDF… run the engine's book operations,
//! and the reminder shows while numbering or the TOC is stale.

use crate::DesignApp;
use crate::dialogs::table_layout_kit as kit;
use egui::accesskit::Role;
use egui::vec2;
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

/// The row control `action` of the chapter file `file`: its name is "<action>: <path> (<n>)".
fn row_node<'h>(h: &'h Harness<'_, DesignApp>, action: &str, file: &str) -> egui_kittest::Node<'h> {
    let prefix = format!("{action}: ");
    let found: Vec<_> = h
        .query_all_by_role(Role::Button)
        .filter(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(&prefix) && l.contains(&format!("{file}.designcraft ("))))
        .collect();
    assert_eq!(found.len(), 1, "one {action} control for {file}");
    found.into_iter().next().unwrap()
}

fn click_row(h: &mut Harness<'_, DesignApp>, action: &str, file: &str) {
    let at = row_node(h, action, file).rect().center();
    kit::click_at(h, at);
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
    click_row(&mut h, "Open", "02- Colofon");
    let active = h.state().session.doc().expect("clicking the panel opens the Book-relative chapter");
    let path = Path::new(active.path.as_deref().unwrap());
    assert!(path.is_absolute());
    assert_eq!(std::fs::canonicalize(path).unwrap(), std::fs::canonicalize(dir.path().join("02- Colofon.designcraft")).unwrap());
    pick_entire_book(&mut h);
}

#[test]
fn book_panel_drag_reorders_without_opening_and_click_still_opens() {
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
        // Each handle is named for its row, its translated label first.
        let handles: Vec<_> = h.query_all_by(|n| n.label().is_some_and(|l| l.starts_with("Drag to reorder: "))).map(|n| n.rect()).collect();
        assert_eq!(handles.len(), 5);
        let rows = names.map(|n| row_node(&h, "Open", n).rect());
        let origin = handles[from].center();
        let target = egui::pos2(origin.x, if gap == 5 { rows[4].bottom() + 4.0 } else { rows[gap].top() - 4.0 });
        kit::drag(&mut h, origin, target);
        assert!(h.state().session.active().is_none(), "a drag must not open the chapter");
        assert_eq!(chapter_order(&h), expected, "from {from}, gap {gap}");
        let book = h.state().session.book.as_ref().unwrap();
        assert_eq!(Path::new(&book.documents[book.style_source]).file_name().unwrap(), "B.designcraft", "the style source follows its chapter");
        click_row(&mut h, "Open", "B");
        assert_eq!(active_file_name(&h).as_deref(), Some("B.designcraft"));
    }

    // Move Up and Move Down reorder from the keyboard-reachable buttons and do not open anything.
    let dir = tempfile::tempdir().unwrap();
    let mut h = book(dir.path());
    click_row(&mut h, "Move Down", "A");
    assert_eq!(chapter_order(&h), ["B", "A", "C", "D", "E"]);
    // The focus follows the chapter to its new row, so the next press moves it again.
    let book = h.state().session.book.as_ref().unwrap();
    let moved = super::library::book_move_id(&book.path, &book.documents[1], 1, "down");
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(moved));
    click_row(&mut h, "Move Up", "E");
    assert_eq!(chapter_order(&h), ["B", "A", "C", "E", "D"]);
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

/// Clicks Export PDF… with the save dialog answered by `destination` (None cancels it).
fn click_book_export(h: &mut Harness<'_, DesignApp>, destination: Option<String>) {
    h.state_mut().answer_dialogs(crate::app::file_dialogs::testing::answer_with(destination));
    kit::click(h, &[Role::Button], "Export PDF…", 0);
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
                let alert = app.ui.dialog.as_ref().expect("the failure is shown");
                assert_eq!(alert.id, "alert", "{mode}");
                assert_eq!(alert.s("file"), path.to_string_lossy());
                assert!(!alert.s("message").is_empty());
                if mode == "missing" {
                    assert!(alert.s("message").contains("chapter.designcraft"));
                    assert!(!path.exists());
                } else {
                    assert_eq!(std::fs::read(path.join("keep")).unwrap(), b"untouched");
                }
                assert!(!app.ui.status.is_empty());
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
    let alert = h.state().ui.dialog.as_ref().expect("a stale TOC is reported");
    assert_eq!(alert.id, "alert");
    assert!(alert.s("message").contains("out of date"));
    assert!(!stale.exists());
    h.state_mut().ui.dialog = None;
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
        if matches!(lang, "de" | "fr" | "es" | "ja" | "zh") {
            assert_ne!(message, REMINDER, "{lang}: translation must be available");
        }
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
