use super::state::waits_for_ime;
use super::ui_commands::ui_label;
use super::{DesignApp, Value, json};

/// Close document `index` (the active one when `None`) the way the user asks for it: with the
/// tab's ×, File ▸ Close or its shortcut. A document with unsaved changes asks first, because
/// closing also discards its recovery data. Scripts and agents use `file.close`, which never asks.
pub fn close_document(app: &mut DesignApp, index: Option<usize>) {
    let Some(i) = index.or(app.session.active_index()) else { return };
    match app.session.documents().get(i) {
        Some(d) if d.is_dirty() => {
            app.ui.dialog = Some(crate::dialogs::Dialog::new("closeDocument", json!({"uid": d.uid, "title": d.title(), "discard": false})));
        }
        _ => {
            let _ = app.run("file.close", json!({"index": i}));
        }
    }
}

/// A menu item was chosen. An engine command whose label ends in "…" and that takes parameters
/// opens a dialog built from its parameter documentation (see [`crate::dialogs::command_fields`]).
pub fn activate(app: &mut DesignApp, id: &str, params: &Value) {
    if waits_for_ime(app, id) {
        return;
    }
    let was_find = app.ui.dialog.as_ref().is_some_and(|d| d.id == "findChange");
    let table_before = crate::canvas::table_selection(app);
    activate_inner(app, id, params);
    // Select Cell and other menu commands change the selection away from the canvas's keys.
    crate::canvas::announce_table_change_later(app, table_before);
    if was_find && app.ui.dialog.as_ref().is_none_or(|d| d.id != "findChange") {
        app.session.reset_find_scope();
    }
}

fn activate_inner(app: &mut DesignApp, id: &str, params: &Value) {
    // Object › Effects › Drop Shadow… (and its shortcut): the Effects dialog on that page.
    if params.is_null()
        && let Some(page) = crate::effects_dialog::page_of_command(id)
    {
        // A refusal is on the status line, except with no document open.
        let _ = crate::effects_dialog::open(app, page);
        return;
    }
    if params.is_null() && id == "swatch.addColorTheme" {
        crate::dialogs::open_color_theme(app, json!({}));
        return;
    }
    if params.is_null() && id == "file.close" {
        close_document(app, None);
        return;
    }
    if params.is_null() && id == "layout.documentSetup" {
        crate::dialogs::open_document_setup(app);
        return;
    }
    if params.is_null() && id == "layout.adjust" {
        crate::dialogs::open_adjust_layout(app);
        return;
    }
    if params.is_null() && id == "file.info" {
        crate::dialogs::open_file_info(app);
        return;
    }
    if params.is_null() && id == crate::dialogs::INDEX_REFERENCE {
        crate::dialogs::open_index_reference(app);
        return;
    }
    if params.is_null() && id == "toc.generate" {
        crate::dialogs::open_toc(app);
        return;
    }
    if params.is_null() && id == "file.print" {
        crate::dialogs::open_print(app);
        return;
    }
    if params.is_null() && id == "layout.section" {
        crate::section_options::open(app);
        return;
    }
    if params.is_null() && id == "layout.pages.insert" {
        let cur = crate::canvas::current_page(app).unwrap_or(0);
        crate::dialogs::open_insert_pages(app, cur);
        return;
    }
    if params.is_null() && id == "layout.pages.applyParent" {
        let cur = crate::dialogs::apply_parent_target_page(app);
        crate::dialogs::open_apply_parent(app, &[cur]);
        return;
    }
    // Override All Parent Page Items: on the pages selected in the Pages panel, else the current spread.
    if params.is_null() && id == "layout.overrideParentItems" {
        let pages = pages_to_override(app);
        if pages.is_empty() {
            app.status_announced(crate::i18n::tr(&app.ui.language, "Select a document page first").to_owned());
        } else {
            let _ = app.run(id, json!({"pages": pages}));
        }
        return;
    }
    if params.is_null() && id == "layout.parents.new" {
        crate::panels::pages::open_new_parent(app);
        return;
    }
    if params.is_null() && id == "layout.createGuides" {
        crate::dialogs::open_create_guides(app);
        return;
    }
    if params.is_null() && id == "layout.marginsAndColumns" {
        crate::dialogs::open_margins_and_columns(app);
        return;
    }
    if params.is_null() && id == "object.textFrameOptions" {
        crate::dialogs::replace_dialog(app, crate::dialogs::Dialog::new("textFrameOptions", json!({})));
        return;
    }
    if params.is_null() && id == "table.goToRow" {
        crate::dialogs::open_go_to_row(app);
        return;
    }
    if params.is_null() && id == "table.sortRows" {
        crate::dialogs::table_sort_form::open(app);
        return;
    }
    if params.is_null() && matches!(id, "table.insertRow" | "table.insertColumn") {
        crate::dialogs::open_insert_tracks(app, id == "table.insertRow");
        return;
    }
    // New Paragraph/Character Style…: the style options for the new style.
    if params.is_null() && matches!(id, "style.paragraph.create" | "style.character.create") {
        crate::dialogs::open_new_style(app, id == "style.paragraph.create");
        return;
    }
    // Paragraph/Character Style Options…: those of the selected text's style.
    if params.is_null() && matches!(id, "style.paragraph.edit" | "style.character.edit") {
        let para = id == "style.paragraph.edit";
        let cur = crate::panels::text_attrs(app).and_then(|a| a[if para { "paragraphStyle" } else { "characterStyle" }].as_str().map(str::to_string));
        if let Some(name) = cur {
            crate::dialogs::open_style_options(app, para, &name);
            return;
        }
    }
    // Insert Math Expression… with one equation selected edits it: the dialog starts with its
    // LaTeX and size, and OK replaces it in place.
    if params.is_null()
        && id == "math.insert"
        && let Some(st) = app.session.active()
        && st.selection.text.is_none()
        && let [one] = st.selection.items[..]
        && let Some((latex, size)) = designcraft_engine::math::equation(&st.doc, one)
    {
        app.ui.dialog = Some(crate::dialogs::Dialog::new("cmd:math.insert", json!({"id": one.0, "latex": latex, "size": size.to_string()})));
        return;
    }
    // Move Pages to Document…: the page in view, to the first other open document. With a parent
    // spread in view there is no page in view: the form opens with the pages left to type.
    if params.is_null() && id == crate::dialogs::MOVE_PAGES_TO_DOCUMENT {
        let pages: Vec<usize> = crate::canvas::current_page(app).into_iter().collect();
        crate::dialogs::open_move_pages_to_document(app, pages);
        return;
    }
    if params.is_null()
        && ui_label(id).is_none()
        && let Some(c) = designcraft_engine::find_command(id)
        && !crate::dialogs::command_fields(c.params).is_empty()
        && (c.label.ends_with('…') || crate::dialogs::command_fields(c.params).iter().any(|f| !f.optional))
    {
        app.ui.dialog = Some(crate::dialogs::Dialog::new(&format!("cmd:{id}"), json!({})));
        return;
    }
    // Select All Guides: on the spread in view, while guides are shown and not locked.
    if params.is_null() && id == "guide.selectAll" {
        if app.ui.guides
            && !app.ui.guides_locked
            && let Some(spread) = guide_spread(app)
        {
            let _ = app.run(id, json!({"spread": spread}));
        }
        return;
    }
    // Split Spread into Single Pages: the spread in view, when run without a selector (Quick Apply).
    if params.is_null() && id == "layout.pages.splitSpread" {
        if let Some(page) = crate::canvas::current_page(app) {
            let _ = app.run(id, json!({"page": page + 1}));
        } else {
            app.status("select a document page");
        }
        return;
    }
    let p = if params.is_null() { json!({}) } else { params.clone() };
    // Update Link asks before replacing edits made to linked text in the layout.
    if id == "links.update" {
        crate::panels::properties::update_links(app, p);
        return;
    }
    let _ = app.run(id, p);
}

/// The 0-based pages Override All Parent Page Items acts on: those selected in the Pages panel, else those of the
/// current page's spread; none while parents are edited and no page is selected.
fn pages_to_override(app: &DesignApp) -> Vec<usize> {
    let Some(st) = app.session.active() else { return Vec::new() };
    if let Some(pages) = crate::panels::pages::explicit_selection(app, &st.doc).filter(|pages| !pages.is_empty()) {
        return pages;
    }
    let spread = crate::canvas::current_page(app).and_then(|page| st.doc.page_loc(page)).map(|(si, _)| si);
    st.doc.pages().filter(|(_, si, _)| Some(*si) == spread).map(|(abs, _, _)| abs).collect()
}

/// The spread the guide commands of the menus act on: the one in view (a parent spread while
/// parents are edited).
pub(super) fn guide_spread(app: &DesignApp) -> Option<Value> {
    let st = app.session.active()?;
    let page = crate::canvas::current_page(app).unwrap_or(0);
    Some(if st.editing_parents {
        let layout = st.canvas_layout_for(true);
        let shown = crate::canvas::current_slot(app, &layout).and_then(|i| layout.slots.get(i)).map(|s| s.spread);
        json!(shown.unwrap_or(designcraft_doc::SpreadRef::Parent(0)))
    } else {
        json!(st.doc.page_loc(page).map_or(0, |l| l.0))
    })
}

/// A native menu bar item was chosen (macOS): like [`activate`], except that the menu bar takes
/// ⌘A, ⌘C, ⌘X, ⌘V, ⌘Z and ⇧⌘Z before the window sees them, so while a text field has keyboard
/// focus, Select All, Copy, Cut, Paste, Undo and Redo act on that field, as in any Mac app.
pub fn activate_native(app: &mut DesignApp, ctx: &egui::Context, id: &str, params: &Value) {
    // A text field in a dialog's own window, when that window has the keyboard.
    let field_window = super::window_fields::field_window(ctx);
    if params.is_null()
        && let Some(window) = field_window
        && forward_to_window(ctx, window, id)
    {
        return;
    }
    if params.is_null() && ctx.text_edit_focused() && forward_to_text_edit(app, ctx, id) {
        return;
    }
    // A key equivalent of an item greyed for Presentation, or a pick that raced the greying.
    if !super::state::presentation_allows(app, id) {
        return;
    }
    // The menu bar takes ⇧⌘M before the window: with a field focused (Story Editor, Find/Change,
    // a field in a dialog's own window), a dialog or Quick Apply open, an input method composing
    // or a context menu open, the character would land at the canvas caret behind it. The
    // window's shortcuts stop for the same cases.
    if params.is_null() && (ctx.text_edit_focused() || field_window.is_some() || super::keys::keys_taken(app, ctx)) && TEXT_INSERTS.contains(&id) {
        return;
    }
    // The canvas text editor is not an egui TextEdit, so its clipboard events must pass through
    // egui for the desktop integration to read/write the macOS clipboard.
    if params.is_null() && app.session.wants_text() && matches!(id, "edit.copy" | "edit.cut" | "edit.paste") && forward_to_text_edit(app, ctx, id) {
        return;
    }
    // Zoom In/Out by key equivalent: the pointer is still in the window. A click in the menu bar
    // takes it out, so that zooms around the centre.
    if params.is_null()
        && let Some(p) = pointer_zoom_params(ctx, id)
    {
        activate(app, id, &p);
        return;
    }
    activate(app, id, params);
}

/// Menu items that type a character at the canvas insertion point.
const TEXT_INSERTS: [&str; 4] = ["app.insertCurrentPageNumber", "app.insertEmSpace", "app.insertEnSpace", "app.insertIndentToHere"];

/// Zoom In/Out from a key: the pointer's position (`at`), so the zoom keeps the point under it
/// when it is over the canvas. `None` for other commands or with no pointer in the window.
pub(super) fn pointer_zoom_params(ctx: &egui::Context, id: &str) -> Option<Value> {
    let at = ctx.pointer_hover_pos()?;
    matches!(id, "view.zoomIn" | "view.zoomOut").then(|| json!({"at": [at.x, at.y]}))
}

/// The editing commands a focused text field takes from the native menu bar.
pub(super) const TEXT_FIELD_COMMANDS: [&str; 6] = ["edit.selectAll", "edit.copy", "edit.cut", "edit.paste", "edit.undo", "edit.redo"];

/// The input a standard editing command stands for in a text field.
enum FieldEdit {
    Events(Vec<egui::Event>),
    /// Only the integration reads the system clipboard: it answers a paste request with an `Event::Paste`.
    Paste,
}

fn field_edit(id: &str) -> Option<FieldEdit> {
    let key = |key: egui::Key, modifiers: egui::Modifiers| {
        FieldEdit::Events([true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }).into())
    };
    Some(match id {
        "edit.selectAll" => key(egui::Key::A, egui::Modifiers::COMMAND),
        "edit.undo" => key(egui::Key::Z, egui::Modifiers::COMMAND),
        "edit.redo" => key(egui::Key::Z, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT),
        "edit.copy" => FieldEdit::Events(vec![egui::Event::Copy]),
        "edit.cut" => FieldEdit::Events(vec![egui::Event::Cut]),
        "edit.paste" => FieldEdit::Paste,
        _ => return None,
    })
}

/// Hand a standard editing command to the focused text field as next frame's input; false when
/// `id` isn't one of them.
fn forward_to_text_edit(app: &mut DesignApp, ctx: &egui::Context, id: &str) -> bool {
    match field_edit(id) {
        Some(FieldEdit::Events(events)) => app.synthetic.extend(events),
        Some(FieldEdit::Paste) => ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste),
        None => return false,
    }
    ctx.request_repaint();
    true
}

/// [`forward_to_text_edit`] for the focused text field of `window`, a dialog's own window: its next pass gets the
/// input. The main window runs that pass, as it runs the dialog.
fn forward_to_window(ctx: &egui::Context, window: egui::ViewportId, id: &str) -> bool {
    match field_edit(id) {
        Some(FieldEdit::Events(events)) => super::window_fields::send(ctx, window, events),
        Some(FieldEdit::Paste) => {
            super::window_fields::paste_to(ctx, window);
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::RequestPaste);
        }
        None => return false,
    }
    ctx.request_repaint_of(egui::ViewportId::ROOT);
    true
}
