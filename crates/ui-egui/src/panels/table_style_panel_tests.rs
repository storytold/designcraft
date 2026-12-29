//! The Table Styles and Cell Styles panels, driven by pointer and keyboard as a user does: applying, creating,
//! duplicating and editing styles for the table at the selection.

use designcraft_doc::{Document, Selection, StoryId, Table};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::{Value, json};
use std::sync::Arc;

use crate::DesignApp;

const TABLE_STYLE: &str = "Editorial table — complete second style";
const CELL_STYLE: &str = "Editorial cell — complete second style";

fn add_table(app: &mut DesignApp) -> Value {
    let frame = app.run("frame.create", json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
    app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 0})).unwrap();
    app.run("table.insert", json!({"rows": 3, "cols": 3})).unwrap()
}

fn select(app: &mut DesignApp, made: &Value, rows: [usize; 2], cols: [usize; 2]) {
    app.run("table.select", json!({"story": made["story"], "table": made["table"], "rows": rows, "cols": cols})).unwrap();
}

/// Two 3×3 tables, the first with a formatted cell at (1, 1) and its cells (1..2, 1..2) selected; two table styles and two
/// cell styles besides the built-in ones.
fn fixture() -> (DesignApp, Value, Value) {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let made = add_table(&mut app);
    app.run("table.setCell", json!({"row": 1, "col": 1, "insets": [2, 3, 4, 5], "vj": "bottom", "text": "real source cell"})).unwrap();
    let other = add_table(&mut app);
    app.run("style.table.create", json!({"name": "Editorial table", "spaceBefore": 3})).unwrap();
    app.run("style.table.create", json!({"name": TABLE_STYLE, "spaceBefore": 17})).unwrap();
    app.run("style.cell.create", json!({"name": "Editorial cell", "insets": [3, 3, 3, 3]})).unwrap();
    app.run("style.cell.create", json!({"name": CELL_STYLE, "insets": [7, 8, 9, 10], "vj": "center"})).unwrap();
    select(&mut app, &made, [1, 2], [1, 2]);
    (app, made, other)
}

fn table_in(doc: &Document, made: &Value) -> Table {
    (**doc.story(StoryId(made["story"].as_u64().unwrap())).unwrap().tables.get(&made["table"].as_u64().unwrap()).unwrap()).clone()
}

fn table(app: &DesignApp, made: &Value) -> Table {
    table_in(&app.session.active().unwrap().doc, made)
}

fn table_before(before: &Quiet, made: &Value) -> Table {
    table_in(&before.document, made)
}

type History = Vec<(String, Arc<Document>, Selection)>;

/// Everything an action that edits nothing must leave as it was.
struct Quiet {
    document: Arc<Document>,
    saved: Arc<Document>,
    undo: History,
    redo: History,
    revision: u64,
    saved_revision: u64,
    epoch: u64,
    uid: u64,
    dirty: bool,
    selection: Selection,
    limit: usize,
}

fn quiet(app: &DesignApp) -> Quiet {
    let st = app.session.active().unwrap();
    let history = |entries: &[designcraft_engine::HistoryEntry]| -> History {
        entries.iter().map(|entry| (entry.label.clone(), entry.doc.clone(), entry.selection.clone())).collect()
    };
    Quiet {
        document: st.doc.clone(),
        saved: st.saved_doc.clone(),
        undo: history(&st.history.undo),
        redo: history(&st.history.redo),
        revision: st.revision,
        saved_revision: st.saved_revision,
        epoch: st.identity_epoch,
        uid: st.uid,
        dirty: st.is_dirty(),
        selection: st.selection.clone(),
        limit: st.history.limit,
    }
}

fn assert_quiet(app: &DesignApp, before: &Quiet) {
    let now = quiet(app);
    assert!(Arc::ptr_eq(&now.document, &before.document));
    assert_eq!(now.document.as_ref(), before.document.as_ref());
    assert!(Arc::ptr_eq(&now.saved, &before.saved));
    assert_eq!(now.undo, before.undo);
    assert_eq!(now.redo, before.redo);
    assert_eq!(
        (now.revision, now.saved_revision, now.epoch, now.uid, now.dirty, now.limit),
        (before.revision, before.saved_revision, before.epoch, before.uid, before.dirty, before.limit)
    );
    assert_eq!(now.selection, before.selection);
}

fn assert_one_edit(app: &DesignApp, before: &Quiet) {
    let st = app.session.active().unwrap();
    assert_eq!(st.history.undo.len(), before.undo.len() + 1);
    assert!(st.history.redo.is_empty());
    assert!(Arc::ptr_eq(&st.saved_doc, &before.saved));
    assert_eq!((st.uid, st.identity_epoch, st.saved_revision, st.history.limit), (before.uid, before.epoch, before.saved_revision, before.limit));
    assert_eq!(st.selection, before.selection);
    assert!(st.is_dirty());
}

/// The Cell Styles panel (`cell`) or the Table Styles panel, with the framework installed.
fn harness(mut app: DesignApp, cell: bool) -> Harness<'static, DesignApp> {
    let ctx = egui::Context::default();
    app.install_framework(&ctx);
    let mut ready = false;
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(420.0, 900.0)).build_ui_state(
        move |ui, app: &mut DesignApp| {
            if !ready {
                crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                ready = true;
                return;
            }
            if cell {
                super::table_styles::cell(app, ui);
            } else {
                super::table_styles::table(app, ui);
            }
        },
        app,
    );
    h.input_mut().max_texture_side = Some(8192);
    idle(&mut h, 3);
    h
}

fn frame(h: &mut Harness<'_, DesignApp>, event: Option<Event>) {
    let mut raw = std::mem::take(h.input_mut());
    if let Some(event) = event {
        raw.events.push(event);
    }
    let ctx = h.ctx.clone();
    h.state_mut().raw_input_hook(&ctx, &mut raw);
    *h.input_mut() = raw;
    h.step();
}

fn idle(h: &mut Harness<'_, DesignApp>, count: usize) {
    for _ in 0..count {
        frame(h, None);
    }
}

fn key(h: &mut Harness<'_, DesignApp>, key: Key) {
    for pressed in [true, false] {
        frame(h, Some(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }));
    }
    idle(h, 2);
}

fn pointer(h: &mut Harness<'_, DesignApp>, pos: egui::Pos2, pressed: bool) {
    frame(h, Some(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }));
}

fn click_at(h: &mut Harness<'_, DesignApp>, pos: egui::Pos2) {
    frame(h, Some(Event::PointerMoved(pos)));
    pointer(h, pos, true);
    pointer(h, pos, false);
    idle(h, 2);
}

fn click(h: &mut Harness<'_, DesignApp>, role: Role, label: &str) {
    let pos = h.get_by_role_and_label(role, label).rect().center();
    click_at(h, pos);
}

/// Natural Tab to the one button named `label`, within one rendered focus cycle.
fn tab_to(h: &mut Harness<'_, DesignApp>, label: &str) {
    let stops = h.query_all_by(|n| matches!(n.role(), Role::Button | Role::TextInput | Role::CheckBox)).count();
    for _ in 0..=stops {
        if h.get_by_role_and_label(Role::Button, label).is_focused() {
            let focus = h.query_all_by(|node| node.is_focused()).count();
            assert_eq!(focus, 1, "exactly one focus stop before activation");
            return;
        }
        key(h, Key::Tab);
    }
    panic!("natural Tab did not reach {label} within the rendered focus cycle");
}

/// Whether a node of `role` is a row of the style list.
fn is_row(role: Role) -> bool {
    matches!(role, Role::TreeItem | Role::ListItem)
}

/// A list row's visible label: its accessible name up to the description, which follows after ", ".
fn visible(name: &str) -> &str {
    name.split_once(", ").map_or(name, |(label, _)| label)
}

/// The visible label of `name`'s row: the name, with `+` while the target differs from that style.
fn row<S>(h: &Harness<'_, S>, name: &str) -> String {
    let marked = format!("{name}+");
    let found: Vec<String> = h
        .query_all_by(|node| is_row(node.role()))
        .filter_map(|node| node.accesskit_node().label())
        .map(|label| visible(&label).to_owned())
        .filter(|label| *label == name || *label == marked)
        .collect();
    assert_eq!(found.len(), 1, "one row for {name}");
    found[0].clone()
}

/// The centre of the row whose visible label is `label`.
fn row_at<S>(h: &Harness<'_, S>, label: &str) -> egui::Pos2 {
    h.get_by(|node| is_row(node.role()) && node.label().is_some_and(|name| visible(&name) == label)).rect().center()
}

fn click_row(h: &mut Harness<'_, DesignApp>, label: &str) {
    let pos = row_at(h, label);
    click_at(h, pos);
}

/// The style names of the rows, top to bottom, without the `+` mark.
fn rows(h: &Harness<'_, DesignApp>) -> Vec<String> {
    h.query_all_by(|node| is_row(node.role()))
        .filter_map(|node| node.accesskit_node().label())
        .map(|name| visible(&name).to_owned())
        .map(|label| label.strip_suffix('+').map_or(label.clone(), str::to_owned))
        .collect()
}

/// The visible label of the list row that has the focus.
fn focused_row(h: &Harness<'_, DesignApp>) -> Option<String> {
    h.query_all_by(|node| is_row(node.role()) && node.is_focused())
        .find_map(|node| node.accesskit_node().label())
        .map(|name| visible(&name).to_owned())
}

/// Natural Tab to the style list, within one rendered focus cycle, then Home and Down to the row labelled `label`: the
/// list is one focus stop and its arrow keys move between rows.
fn focus_row(h: &mut Harness<'_, DesignApp>, label: &str) {
    let in_list = |h: &Harness<'_, DesignApp>| {
        h.query_all_by(|node| node.is_focused() && (is_row(node.role()) || matches!(node.role(), Role::Tree | Role::List | Role::ListBox))).count()
            > 0
    };
    let stops = h.query_all_by(|n| matches!(n.role(), Role::Button | Role::TextInput | Role::CheckBox)).count() + 1;
    for _ in 0..=stops {
        if in_list(h) {
            break;
        }
        key(h, Key::Tab);
    }
    assert!(in_list(h), "natural Tab did not reach the style list within the rendered focus cycle");
    if focused_row(h).as_deref() != Some(label) {
        key(h, Key::Home);
        for _ in 0..rows(h).len() {
            if focused_row(h).as_deref() == Some(label) {
                break;
            }
            key(h, Key::ArrowDown);
        }
    }
    assert_eq!(focused_row(h).as_deref(), Some(label), "the arrow keys reach the row {label}");
    let focus = h.query_all_by(|node| node.is_focused()).count();
    assert_eq!(focus, 1, "exactly one focus stop before activation");
}

fn calls(app: &DesignApp, from: usize, command: &str) -> Vec<Value> {
    app.session.journal[from..].iter().filter(|(id, _)| id == command).map(|(_, params)| params.clone()).collect()
}

fn undo(h: &mut Harness<'_, DesignApp>, before: &Quiet) {
    h.state_mut().run("edit.undo", json!({})).unwrap();
    idle(h, 2);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.as_ref(), before.document.as_ref(), "one Undo restores the whole document, catalog and table");
    assert!(Arc::ptr_eq(&st.saved_doc, &before.saved));
    assert_eq!(st.history.undo.len(), before.undo.len());
}

/// The table as a plain apply of cell style `name` to cells (1..2, 1..2) leaves it: each cell keeps its own values, those
/// that differ from a new cell's.
fn with_cell_style(before: &Quiet, made: &Value, name: &str) -> Table {
    let mut expected = table_before(before, made);
    let resolved = designcraft_doc::resolve_cell_style(&before.document.styles.cell, name);
    for row in 1..=2 {
        for col in 1..=2 {
            let cell = expected.cell_mut(row, col).unwrap();
            let (own, blank) = (cell.clone(), designcraft_doc::Cell::default());
            resolved.apply_to(cell);
            for i in 0..4 {
                if own.insets[i] != blank.insets[i] {
                    cell.insets[i] = own.insets[i];
                }
            }
            if own.vj != blank.vj {
                cell.vj = own.vj;
            }
        }
    }
    expected
}

/// Focus on a row applies nothing, nor does Escape; Enter on it applies that cell style to every selected cell, as one
/// undo step that idle frames don't repeat.
#[test]
fn cell_styles_keyboard_apply_targets_the_selected_range_and_undoes() {
    let (app, made, other) = fixture();
    let untouched = table(&app, &other);
    let mut h = harness(app, true);
    let before = quiet(h.state());
    let journal = h.state().session.journal.clone();
    let label = row(&h, CELL_STYLE);
    focus_row(&mut h, &label);
    assert_quiet(h.state(), &before);
    key(&mut h, Key::Escape);
    assert_quiet(h.state(), &before);
    assert_eq!(h.state().session.journal, journal, "focus and Escape cannot edit or apply a style");
    focus_row(&mut h, &label);
    key(&mut h, Key::Enter);
    assert_eq!(calls(h.state(), journal.len(), "style.cell.apply"), [json!({"name": CELL_STYLE})]);
    assert_eq!(table(h.state(), &made), with_cell_style(&before, &made, CELL_STYLE));
    assert_eq!(table(h.state(), &other), untouched);
    assert_one_edit(h.state(), &before);
    let after = h.state().session.journal.clone();
    idle(&mut h, 3);
    assert_eq!(h.state().session.journal, after);
    undo(&mut h, &before);
}

/// A click on a Table Styles row applies the style of that complete name to the table at the selection only.
#[test]
fn table_styles_pointer_applies_the_complete_catalog_name_to_the_target_table() {
    let (app, made, other) = fixture();
    let untouched = table(&app, &other);
    let mut h = harness(app, false);
    let before = quiet(h.state());
    let journal = h.state().session.journal.len();
    let label = row(&h, TABLE_STYLE);
    click_row(&mut h, &label);
    assert_eq!(calls(h.state(), journal, "style.table.apply"), [json!({"name": TABLE_STYLE})]);
    let mut expected = table_before(&before, &made);
    before.document.styles.resolve_table_style(TABLE_STYLE).apply_to(&mut expected, &before.document.styles.cell);
    assert_eq!(table(h.state(), &made), expected);
    assert_eq!(table(h.state(), &other), untouched);
    assert_one_edit(h.state(), &before);
    undo(&mut h, &before);
}

/// Create New Style, by pointer in Table Styles and by keyboard in Cell Styles, makes a style with the default name from
/// the selection (a cell style takes the first selected cell's look), applies it to nothing, and is one undo step.
#[test]
fn create_new_style_keeps_default_names_selection_capture_and_undo() {
    for cell in [false, true] {
        let (app, made, other) = fixture();
        let untouched = table(&app, &other);
        let mut h = harness(app, cell);
        let (command, name) = if cell { ("style.cell.create", "Cell Style 1") } else { ("style.table.create", "Table Style 1") };
        let before = quiet(h.state());
        let journal = h.state().session.journal.len();
        if cell {
            tab_to(&mut h, "Create New Style");
            key(&mut h, Key::Space);
        } else {
            click(&mut h, Role::Button, "Create New Style");
        }
        assert_eq!(calls(h.state(), journal, command), [json!({"name": name, "fromSelection": true})]);
        let styles = &h.state().session.active().unwrap().doc.styles;
        if cell {
            assert_eq!(styles.cell.len(), before.document.styles.cell.len() + 1);
            assert_eq!(styles.table, before.document.styles.table);
            let made_style = styles.cell.iter().find(|s| s.name == name).unwrap();
            let source = table_before(&before, &made).cell(1, 1).unwrap().clone();
            assert_eq!(made_style.insets, Some(source.insets));
            assert_eq!(made_style.vj, Some(source.vj));
            assert_eq!(made_style.fill.as_ref(), Some(&source.fill));
        } else {
            assert_eq!(styles.table.len(), before.document.styles.table.len() + 1);
            assert_eq!(styles.cell, before.document.styles.cell);
            assert!(styles.table.iter().any(|s| s.name == name));
        }
        assert_eq!(table(h.state(), &made), table_before(&before, &made), "creation does not silently apply");
        assert_eq!(table(h.state(), &other), untouched);
        assert_one_edit(h.state(), &before);
        let after = h.state().session.journal.clone();
        idle(&mut h, 3);
        assert_eq!(h.state().session.journal, after);
        undo(&mut h, &before);
    }
}

/// The panel menu duplicates the current style and opens its options and delete dialogs.
#[test]
fn styles_panel_menu_duplicates_the_current_style_and_opens_its_options_and_delete_dialogs() {
    for cell in [true, false] {
        let (mut app, _, _) = fixture();
        let (kind, name, menu) = if cell { ("cell", CELL_STYLE, "Cell Styles Menu") } else { ("table", TABLE_STYLE, "Table Styles Menu") };
        app.run(&format!("style.{kind}.apply"), json!({"name": name})).unwrap();
        let mut h = harness(app, cell);
        let journal = h.state().session.journal.len();
        click(&mut h, Role::Button, menu);
        click(&mut h, Role::MenuItem, "Duplicate Style");
        assert_eq!(calls(h.state(), journal, "style.duplicate"), [json!({"kind": kind, "names": [name]})]);

        let (options, edit_id, delete_id) = if cell {
            ("Cell Style Options…", "cellStyleOptions", "deleteCellStyle")
        } else {
            ("Table Style Options…", "tableStyleOptions", "deleteTableStyle")
        };
        for (item, expected) in [(options, edit_id), ("Delete Style…", delete_id)] {
            click(&mut h, Role::Button, menu);
            click(&mut h, Role::MenuItem, item);
            let dialog = h.state_mut().ui.dialog.take().expect("a dialog opened");
            assert_eq!(dialog.id, expected);
            assert_eq!(dialog.fields.get("name").and_then(Value::as_str), Some(name), "{item} acts on the current style");
        }
    }
}

/// With a range inside a merged cell selected, the Cell Styles menu's Duplicate Style copies the merged cell's style.
#[test]
fn cell_styles_menu_of_a_range_inside_a_merged_cell_names_the_merged_cells_style() {
    let (mut app, made, _) = fixture();
    select(&mut app, &made, [0, 1], [0, 1]);
    app.run("table.merge", json!({})).unwrap();
    select(&mut app, &made, [0, 0], [0, 0]);
    app.run("style.cell.apply", json!({"name": CELL_STYLE})).unwrap();
    select(&mut app, &made, [0, 0], [1, 1]);
    let mut h = harness(app, true);
    let journal = h.state().session.journal.len();
    click(&mut h, Role::Button, "Cell Styles Menu");
    click(&mut h, Role::MenuItem, "Duplicate Style");
    assert_eq!(calls(h.state(), journal, "style.duplicate"), [json!({"kind": "cell", "names": [CELL_STYLE]})]);
}

/// Create New Style asks for the default name even when it is taken; the engine makes the name unique. Without a table at
/// the selection, it opens the New dialog and creates nothing, and the engine refuses to capture a cell style.
#[test]
fn create_new_style_name_is_uniqued_by_engine_and_absent_target_opens_the_dialog() {
    for (cell, command, taken) in [(true, "style.cell.create", "Cell Style 1"), (false, "style.table.create", "Table Style 1")] {
        let (mut app, _, _) = fixture();
        app.run(command, json!({"name": taken, "fromSelection": true})).unwrap();
        let mut h = harness(app, cell);
        let before = quiet(h.state());
        let journal = h.state().session.journal.len();
        tab_to(&mut h, "Create New Style");
        key(&mut h, Key::Enter);
        let styles = &h.state().session.active().unwrap().doc.styles;
        let new_names: Vec<String> = if cell {
            styles.cell.iter().filter(|s| !before.document.styles.cell.iter().any(|old| old.name == s.name)).map(|s| s.name.clone()).collect()
        } else {
            styles.table.iter().filter(|s| !before.document.styles.table.iter().any(|old| old.name == s.name)).map(|s| s.name.clone()).collect()
        };
        assert_eq!(new_names.len(), 1);
        assert_ne!(new_names[0], taken);
        assert_eq!(calls(h.state(), journal, command).len(), 1);
        assert_one_edit(h.state(), &before);
        undo(&mut h, &before);

        h.state_mut().run("selection.set", json!({"ids": []})).unwrap();
        idle(&mut h, 2);
        let before = quiet(h.state());
        let journal = h.state().session.journal.len();
        click(&mut h, Role::Button, "Create New Style");
        assert!(calls(h.state(), journal, command).is_empty(), "no target, no capture");
        assert_quiet(h.state(), &before);
        let expected = if cell { "cellStyleOptions" } else { "tableStyleOptions" };
        assert_eq!(h.state_mut().ui.dialog.take().map(|d| d.id), Some(expected.to_owned()), "the New dialog opens instead");
        if cell {
            assert!(
                h.state_mut().session.execute(command, &json!({"name": taken, "fromSelection": true})).is_err(),
                "the engine refuses capture without a cell target"
            );
            assert_quiet(h.state(), &before);
        }
    }
}

/// Focus held on a row across a change of range, table, catalog or document applies nothing; a fresh activation applies
/// the current catalog's style to the current range.
#[test]
fn cell_styles_focus_held_across_changed_range_table_catalog_or_recreated_document_applies_nothing_and_recovers() {
    for change in ["range", "table", "reorder", "remove", "replace"] {
        let (app, made, other) = fixture();
        let mut h = harness(app, true);
        let label = row(&h, CELL_STYLE);
        focus_row(&mut h, &label);
        match change {
            "range" => select(h.state_mut(), &made, [0, 0], [0, 1]),
            "table" => select(h.state_mut(), &other, [0, 1], [1, 2]),
            "reorder" | "remove" => {
                h.state_mut()
                    .session
                    .edit(|doc, _| {
                        if change == "remove" {
                            doc.styles_mut().cell.retain(|style| style.name != CELL_STYLE);
                        } else {
                            let styles = &mut doc.styles_mut().cell;
                            let last = styles.len() - 1;
                            styles.swap(last, last - 1);
                        }
                        Ok(())
                    })
                    .unwrap();
            }
            "replace" => {
                let old = h.state().session.active().unwrap();
                let uid = old.uid;
                let epoch = old.identity_epoch;
                let mut replacement = designcraft_engine::DocState::new(old.doc.as_ref().clone(), None);
                replacement.uid = uid;
                assert_ne!(replacement.identity_epoch, epoch);
                *h.state_mut().session.active_mut().unwrap() = replacement;
                select(h.state_mut(), &made, [1, 2], [1, 2]);
            }
            _ => panic!("unknown case {change:?}"),
        }
        // The external change is deliberate. From here on, frames and focus alone must not edit.
        let before = quiet(h.state());
        let journal = h.state().session.journal.len();
        idle(&mut h, 2);
        assert_quiet(h.state(), &before);
        assert!(h.state().session.journal[journal..].is_empty(), "held focus cannot dispatch a command after {change}");
        if change == "remove" {
            assert!(!rows(&h).iter().any(|n| n == CELL_STYLE), "the removed style's row is gone");
        }
        let expected_name = before.document.styles.cell.last().unwrap().name.clone();
        let label = row(&h, &expected_name);
        focus_row(&mut h, &label);
        assert_quiet(h.state(), &before);
        key(&mut h, Key::Enter);
        assert_eq!(calls(h.state(), journal, "style.cell.apply"), [json!({"name": expected_name})], "{change}");
        let info = h.state_mut().session.execute("table.get", &json!({"cells": false})).unwrap();
        let target = json!({"story": info["story"], "table": info["table"]});
        let t = table(h.state(), &target);
        let at = |k: &str| info["range"][k].as_u64().unwrap() as usize;
        let range = designcraft_doc::CellRange { r0: at("r0"), c0: at("c0"), r1: at("r1"), c1: at("c1") };
        for (r, c) in t.selected_owners(range) {
            assert_eq!(t.cell(r, c).unwrap().style, expected_name, "the current range gets the style after {change}");
        }
        assert_one_edit(h.state(), &before);
    }
}

/// A press on Create New Style held while the range, the document or the table changes does not create a style from
/// the new state on release; a fresh click does, in the current document.
#[test]
fn held_create_new_style_does_not_follow_range_document_or_absence_and_fresh_click_recovers() {
    for change in ["range", "switch", "close", "delete"] {
        let (app, made, _) = fixture();
        let mut h = harness(app, true);
        let pos = h.get_by_role_and_label(Role::Button, "Create New Style").rect().center();
        frame(&mut h, Some(Event::PointerMoved(pos)));
        pointer(&mut h, pos, true);
        if change == "range" {
            select(h.state_mut(), &made, [0, 0], [0, 0]);
        } else if change == "switch" {
            let doc = h.state().session.active().unwrap().doc.as_ref().clone();
            h.state_mut().run("file.new", json!({})).unwrap();
            let st = h.state_mut().session.active_mut().unwrap();
            st.doc = Arc::new(doc);
            st.bump_revision();
            select(h.state_mut(), &made, [1, 2], [1, 2]);
        } else if change == "close" {
            h.state_mut().session.execute("file.close", &json!({"force": true})).unwrap();
        } else {
            h.state_mut().run("table.delete", json!({})).unwrap();
        }
        idle(&mut h, 2);
        let journal = h.state().session.journal.len();
        if change == "close" {
            assert!(h.state().session.active().is_none());
            pointer(&mut h, pos, false);
            idle(&mut h, 2);
            assert!(h.state().session.active().is_none());
            assert!(calls(h.state(), journal, "style.cell.create").is_empty());
            continue;
        }
        let before = quiet(h.state());
        pointer(&mut h, pos, false);
        idle(&mut h, 2);
        assert_quiet(h.state(), &before);
        assert!(calls(h.state(), journal, "style.cell.create").is_empty(), "held press cannot follow {change}");
        if change == "delete" {
            continue;
        }
        click(&mut h, Role::Button, "Create New Style");
        assert_eq!(calls(h.state(), journal, "style.cell.create"), [json!({"name": "Cell Style 1", "fromSelection": true})]);
        assert_one_edit(h.state(), &before);
        if change == "switch" {
            let docs = h.state().session.documents();
            assert_eq!(docs.len(), 2);
            assert!(!docs[0].doc.styles.cell.iter().any(|style| style.name == "Cell Style 1"), "the old document's catalog is untouched");
        }
    }
}

/// A cell style removed from the catalog while cells still name it gets no row: the rows are the catalog's styles.
#[test]
fn removed_applied_cell_style_is_not_an_enabled_orphan() {
    let (mut app, _, _) = fixture();
    app.run("style.cell.apply", json!({"name": CELL_STYLE})).unwrap();
    app.session
        .edit(|doc, _| {
            doc.styles_mut().cell.retain(|style| style.name != CELL_STYLE);
            Ok(())
        })
        .unwrap();
    let mut h = harness(app, true);
    let before = quiet(h.state());
    let journal = h.state().session.journal.len();
    assert!(!rows(&h).iter().any(|n| n == CELL_STYLE));
    assert_eq!(rows(&h), before.document.styles.cell.iter().map(|style| style.name.clone()).collect::<Vec<_>>());
    idle(&mut h, 3);
    assert_quiet(h.state(), &before);
    assert!(calls(h.state(), journal, "style.cell.apply").is_empty());
}

/// In the whole window, Window › Styles › Table Styles applies a style to the table at the selection.
#[test]
fn whole_window_table_styles_panel_applies_to_the_target_table() {
    let (app, made, other) = fixture();
    let untouched = table(&app, &other);
    let mut h = crate::test_window::open(app, egui::vec2(1400.0, 1000.0));
    let ctx = h.ctx.clone();
    h.state_mut().app.install_framework(&ctx);
    h.state_mut().app.run("window.panel", json!({"panel": "tableStyles"})).unwrap();
    fn step(h: &mut Harness<'_, crate::test_window::Window>, event: Option<Event>) {
        let mut raw = std::mem::take(h.input_mut());
        if let Some(event) = event {
            raw.events.push(event);
        }
        let ctx = h.ctx.clone();
        h.state_mut().app.raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    for _ in 0..3 {
        step(&mut h, None);
    }
    let label = row(&h, TABLE_STYLE);
    let before = quiet(&h.state().app);
    let journal = h.state().app.session.journal.len();
    let pos = row_at(&h, &label);
    step(&mut h, Some(Event::PointerMoved(pos)));
    for pressed in [true, false] {
        step(&mut h, Some(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }));
    }
    for _ in 0..2 {
        step(&mut h, None);
    }
    assert_eq!(calls(&h.state().app, journal, "style.table.apply"), [json!({"name": TABLE_STYLE})]);
    assert_eq!(table(&h.state().app, &made).style, TABLE_STYLE);
    assert_eq!(table(&h.state().app, &other), untouched);
    assert_one_edit(&h.state().app, &before);
}

/// Over a range of mixed cell styles, choosing the first cell's style gives every selected cell that style, keeps the
/// cells' own insets, and is one undo step, by pointer and by keyboard.
#[test]
fn cell_style_reselection_unifies_mixed_range_and_keeps_overrides_once_with_real_undo() {
    const DISPLAYED: &str = "Editorial cell";
    for keyboard in [false, true] {
        let (mut app, made, other) = fixture();
        select(&mut app, &made, [1, 1], [1, 1]);
        app.run("style.cell.apply", json!({"name": DISPLAYED})).unwrap();
        select(&mut app, &made, [1, 2], [2, 2]);
        app.run("style.cell.apply", json!({"name": CELL_STYLE})).unwrap();
        app.run("table.setCell", json!({"row": 1, "col": 1, "insets": [42, 43, 44, 45]})).unwrap();
        select(&mut app, &made, [1, 2], [1, 2]);
        let mixed = table(&app, &made);
        assert_eq!(mixed.cell(1, 1).unwrap().style, DISPLAYED);
        assert_eq!(mixed.cell(1, 2).unwrap().style, CELL_STYLE, "another selected cell really has a different style");
        assert_eq!(mixed.cell(1, 1).unwrap().insets, [42.0, 43.0, 44.0, 45.0]);
        let untouched = table(&app, &other);
        let mut h = harness(app, true);
        let before = quiet(h.state());
        let journal = h.state().session.journal.len();
        let label = row(&h, DISPLAYED);
        if keyboard {
            focus_row(&mut h, &label);
            assert_quiet(h.state(), &before);
            key(&mut h, Key::Escape);
            assert_quiet(h.state(), &before);
            assert!(calls(h.state(), journal, "style.cell.apply").is_empty(), "focus cannot reapply the style");
            focus_row(&mut h, &label);
            key(&mut h, Key::Enter);
        } else {
            click_row(&mut h, &label);
        }
        assert_eq!(calls(h.state(), journal, "style.cell.apply"), [json!({"name": DISPLAYED})]);
        let actual = table(h.state(), &made);
        for row in 1..=2 {
            for col in 1..=2 {
                assert_eq!(actual.cell(row, col).unwrap().style, DISPLAYED, "every selected cell gets the style");
            }
        }
        assert_ne!(actual, mixed, "a real unification, not a no-op fixture");
        assert_eq!(actual.cell(1, 1).unwrap().insets, [42.0, 43.0, 44.0, 45.0], "a plain apply keeps the cell's own insets");
        assert_eq!(table(h.state(), &other), untouched);
        assert_eq!(h.state().session.active().unwrap().doc.styles, before.document.styles);
        assert_one_edit(h.state(), &before);
        let after = h.state().session.journal.clone();
        idle(&mut h, 3);
        assert_eq!(h.state().session.journal, after, "idle cannot replay the apply");
        undo(&mut h, &before);
    }
}

/// Choosing the table's own table style again keeps the table's own spacing and, changing nothing,
/// makes no undo step, by pointer and by keyboard.
#[test]
fn table_style_reselection_keeps_the_tables_own_formatting_for_pointer_and_keyboard() {
    for keyboard in [false, true] {
        let (mut app, made, other) = fixture();
        app.run("style.table.apply", json!({"name": TABLE_STYLE})).unwrap();
        app.run("table.options", json!({"spaceBefore": 41})).unwrap();
        let overridden = table(&app, &made);
        assert_eq!(overridden.style, TABLE_STYLE);
        let own = overridden.options.space_before;
        let mut styled = overridden.clone();
        app.session
            .active()
            .unwrap()
            .doc
            .styles
            .resolve_table_style(TABLE_STYLE)
            .apply_to(&mut styled, &app.session.active().unwrap().doc.styles.cell);
        assert_ne!(styled.options.space_before, own, "the table's spacing really differs from its style's");
        let untouched = table(&app, &other);
        let mut h = harness(app, false);
        let before = quiet(h.state());
        let journal = h.state().session.journal.len();
        let label = row(&h, TABLE_STYLE);
        if keyboard {
            focus_row(&mut h, &label);
            assert_quiet(h.state(), &before);
            key(&mut h, Key::Escape);
            assert_quiet(h.state(), &before);
            assert!(calls(h.state(), journal, "style.table.apply").is_empty(), "focus is no edit");
            focus_row(&mut h, &label);
            key(&mut h, Key::Enter);
        } else {
            click_row(&mut h, &label);
        }
        assert_eq!(calls(h.state(), journal, "style.table.apply"), [json!({"name": TABLE_STYLE})]);
        let actual = table(h.state(), &made);
        assert_eq!(actual.style, TABLE_STYLE);
        assert_eq!(actual.options.space_before, own, "a plain apply of the table's style keeps its own spacing");
        assert_eq!(table(h.state(), &other), untouched);
        assert_eq!(h.state().session.active().unwrap().doc.styles, before.document.styles);
        // The apply changes nothing, so it makes no undo step.
        let now = quiet(h.state());
        assert_eq!(now.document.as_ref(), before.document.as_ref(), "{keyboard}: nothing else changes");
        assert!(now.undo == before.undo && now.redo == before.redo, "{keyboard}: no undo step");
        let after = h.state().session.journal.clone();
        idle(&mut h, 3);
        assert_eq!(h.state().session.journal, after);
    }
}
