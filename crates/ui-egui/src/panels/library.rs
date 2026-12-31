//! Object Library panel: the open library's items; add the selection, place or delete an item;
//! New / Open library.

use serde_json::json;

use crate::DesignApp;
use crate::app::file_dialogs::Bound;

/// What the Object Library panel's buttons ask for.
enum LibraryAction {
    ClearConveyor,
    New,
    Open,
    Add,
    Place(serde_json::Value),
    Remove(serde_json::Value),
}

/// A framework button of a panel, a Tab stop identified by `salt`.
fn framework_action(ui: &mut egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug, label: &str, enabled: bool, small: bool) -> bool {
    use craft_ui_widgets::contract::{Props as _, Show as _};
    craft_ui_widgets::buttons::Button::new(label.to_owned())
        .id_salt(salt)
        .enabled(enabled)
        .size(if small { craft_theme::ControlSize::Sm } else { craft_theme::ControlSize::Md })
        .show(ui)
        .clicked()
}

/// The Object Library panel: the conveyor, New and Open, Add Selection and a row for each item.
pub fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    library_body(app, ui);
    super::interactive::bottom_inset(ui);
}

fn library_body(app: &mut DesignApp, ui: &mut egui::Ui) {
    use craft_ui_widgets::contract::{Props as _, Show as _, ShowContainer as _, Sizing};
    use craft_ui_widgets::display::{Divider, Shade, Text};
    use craft_ui_widgets::layout_components::{Row, Stack};
    use craft_ui_widgets::style::TypeRole;

    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let conveyor = app.session.conveyor.iter().map(|c| c.0.clone()).collect::<Vec<_>>();
    let items = app.session.execute("library.list", &json!({})).ok().map(|items| items.as_array().cloned().unwrap_or_default());
    let has_sel = app.session.active().is_some_and(|d| !d.selection.items.is_empty());
    let mut acts: Vec<LibraryAction> = Vec::new();
    Stack::new().id_salt("object_library").fill_width().show(ui, |ui, _| {
        // Content Collector conveyor.
        Text::new(format!("{} ({})", tr("Conveyor"), conveyor.len())).role(TypeRole::BodyStrong).sizing(Sizing::FillWidth).show(ui);
        if conveyor.is_empty() {
            Text::new(tr("Collect objects with the Content Collector (B); place them with the Content Placer."))
                .role(TypeRole::Caption)
                .shade(Shade::Muted)
                .sizing(Sizing::FillWidth)
                .show(ui);
        } else {
            Text::new(conveyor.join(", ")).role(TypeRole::Caption).sizing(Sizing::FillWidth).show(ui);
            if framework_action(ui, "library_conveyor_clear", &tr("Clear"), true, true) {
                acts.push(LibraryAction::ClearConveyor);
            }
        }
        Divider::horizontal().show(ui);
        Row::new().id_salt("object_library_files").show(ui, |ui, _| {
            if framework_action(ui, "object_library_new", &tr("New Library…"), true, false) {
                acts.push(LibraryAction::New);
            }
            if framework_action(ui, "object_library_open", &tr("Open…"), true, false) {
                acts.push(LibraryAction::Open);
            }
        });
        let Some(items) = &items else {
            Text::new(tr("No library open.")).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
            return;
        };
        if framework_action(ui, "object_library_add", &tr("Add Selection"), has_sel, false) {
            acts.push(LibraryAction::Add);
        }
        Divider::horizontal().show(ui);
        if items.is_empty() {
            Text::new(tr("The library is empty. Select objects and Add Selection."))
                .role(TypeRole::Caption)
                .shade(Shade::Muted)
                .sizing(Sizing::FillWidth)
                .show(ui);
        }
        for it in items {
            let i = it["index"].clone();
            // The list's actual command identity, not the display name or an invented item key.
            let key = i.to_string();
            Row::new().id_salt(("object_library_item", key.clone())).fill_width().show(ui, |ui, _| {
                Text::new(it["name"].as_str().unwrap_or("").to_owned()).sizing(Sizing::FillWidth).show(ui);
                if framework_action(ui, ("object_library_item_place", key.clone()), &tr("Place"), true, true) {
                    acts.push(LibraryAction::Place(i.clone()));
                }
                if framework_action(ui, ("object_library_item_delete", key.clone()), &tr("Delete"), true, true) {
                    acts.push(LibraryAction::Remove(i.clone()));
                }
            });
        }
    });
    // Room under the last row, so the panel does not end at the window's edge.
    ui.add_space(8.0);
    for act in acts {
        match act {
            LibraryAction::ClearConveyor => {
                let _ = app.run("conveyor.clear", json!({}));
            }
            LibraryAction::New => {
                let asked = app.ask_save("Library.dclib", Bound::App, |app, path| app.run("library.new", json!({"path": path})));
                report(app, "Library", asked);
            }
            LibraryAction::Open => {
                let asked = app.ask_open("library", Bound::App, |app, path| {
                    app.run("library.open", json!({"path": path})).or_else(|e| report_err(app, "Library", e))
                });
                report(app, "Library", asked);
            }
            LibraryAction::Add => {
                if let Err(e) = app.run("library.add", json!({})) {
                    app.status_error("Library", e);
                }
            }
            LibraryAction::Place(i) => {
                if let Err(e) = app.run("library.place", json!({"index": i})) {
                    app.status_error("Library", e);
                }
            }
            LibraryAction::Remove(i) => {
                let _ = app.run("library.remove", json!({"index": i}));
            }
        }
    }
}

/// A dialog that couldn't be asked for, in the status line as `feature`'s error.
fn report(app: &mut DesignApp, feature: &str, asked: Result<serde_json::Value, String>) {
    if let Err(e) = asked {
        app.status_error(feature, e);
    }
}

/// A command run with a dialog's answer failed: the status line names `feature`.
fn report_err(app: &mut DesignApp, feature: &str, e: String) -> Result<serde_json::Value, String> {
    app.status_error(feature, e);
    Ok(serde_json::Value::Null)
}

/// Scripts › Load…: the chosen script becomes a new, selected one. Read through the host's
/// reader, like every other file the UI opens: this crate has no file system of its own.
fn load_script(app: &mut DesignApp, path: &str, sel_id: egui::Id) {
    let read = app.services.read.as_mut().map_or_else(|| Err("no file access".to_string()), |r| r(path));
    match read.and_then(|bytes| String::from_utf8(bytes).map_err(|e| e.to_string())) {
        Ok(text) => {
            let name = std::path::Path::new(path).file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Script".into());
            app.ui.scripts.push((name, text));
            let sel = app.ui.scripts.len().saturating_sub(1);
            if let Some(ctx) = &app.egui_ctx {
                ctx.data_mut(|d| d.insert_temp(sel_id, sel));
            }
        }
        Err(e) => app.status_error("Scripts", e),
    }
}

fn book_button(app: &DesignApp, ui: &mut egui::Ui, salt: &'static str, label: &str) -> bool {
    book_action(app, ui, salt, label, true)
}

/// A book-level button's id, by the book and its documents, so a press can't carry over to another book.
fn book_button_id(app: &DesignApp, ui: &egui::Ui, salt: &'static str) -> egui::Id {
    let target = app.session.book.as_ref().map(|book| (&book.path, &book.documents));
    ui.scope_id().with(("book_action", salt, target))
}

fn book_action(app: &DesignApp, ui: &mut egui::Ui, salt: &'static str, label: &str, enabled: bool) -> bool {
    book_action_focus(app, ui, salt, label, enabled, false)
}

/// `book_action`; with `focus`, the button takes the focus in this pass through the framework's one-shot request. A bare
/// egui focus request loses to the framework's own focus record, which still names the control that just went away.
fn book_action_focus(app: &DesignApp, ui: &mut egui::Ui, salt: &'static str, label: &str, enabled: bool, focus: bool) -> bool {
    use craft_ui_widgets::contract::{Props as _, Show as _};
    let id = book_button_id(app, ui, salt);
    let button = craft_ui_widgets::buttons::Button::new(label.to_owned()).painted(label.to_owned()).id(id).tooltip(label.to_owned()).enabled(enabled);
    let button = if focus { button.request_focus(craft_ui_widgets::runtime::focus::FocusRequest::Take) } else { button };
    button.show(ui).clicked()
}

/// Set by Close Book: the next frame focuses Open….
const BOOK_FOCUS_OPEN: &str = "book_focus_open";
/// Set by Replace Document… and by a move while the list has focus: the next frame focuses the document list with that
/// row as its lead. The list's id follows the document sequence, so the focus would otherwise stay with the old list.
const BOOK_FOCUS_ROW: &str = "book_focus_row";
/// The document list's lead and anchor, which the engine's selection does not hold, with the book they belong to.
const BOOK_SELECTION_MARKS: &str = "book_selection_marks";
/// A row's style-source toggle.
const SOURCE_PART: craft_ui_widgets::list::TrailingPart = craft_ui_widgets::list::TrailingPart::new(0);
/// A row's Remove button.
const REMOVE_PART: craft_ui_widgets::list::TrailingPart = craft_ui_widgets::list::TrailingPart::new(1);

fn book_stem(path: &str) -> String {
    std::path::Path::new(path).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn book_row_name(language: &str, action: &str, path: &str, index: usize) -> String {
    format!("{}: {path} ({})", crate::i18n::tr(language, action), index + 1)
}

/// Update Numbering, Synchronize and Refresh Table of Contents rewrite the book's chapters, so a
/// chapter outside the book's folder -- a book from elsewhere can name a file of the user's own --
/// is asked about first, and the update runs with consent only once the user says so (#1597). A
/// failure is shown, not dropped as it was.
pub(crate) fn update_book(app: &mut DesignApp, command: &str) {
    let outside = app
        .run("book.outsideFolder", json!({"command": command}))
        .ok()
        .and_then(|r| r.get("chapters").and_then(serde_json::Value::as_array).cloned())
        .unwrap_or_default();
    if !outside.is_empty() {
        let book = app.session.book.as_ref().map(|b| b.path.clone());
        app.ui.dialog = Some(crate::dialogs::Dialog::new("bookOutsideFolder", json!({"command": command, "chapters": outside, "book": book})));
        return;
    }
    // Without consent: should a chapter be outside after all, the engine refuses and says so.
    let _ = run_update(app, command, json!({}));
}

/// Runs the book update `command`, its outcome in the status line and its warnings in their own window.
pub(crate) fn run_update(app: &mut DesignApp, command: &str, params: serde_json::Value) -> Result<serde_json::Value, String> {
    let done = app.run(command, params);
    match &done {
        Ok(_) if command == "book.refreshToc" => {
            app.status(crate::i18n::tr(&app.ui.language, "Book Table of Contents refreshed.").to_string());
        }
        Ok(result) if command == "book.syncStyles" => {
            let file = app.session.book.as_ref().map(|b| b.path.clone()).unwrap_or_default();
            let name = std::path::Path::new(&file).file_name().map_or_else(|| file.clone(), |n| n.to_string_lossy().into_owned());
            app.show_warnings("Synchronize Book", &name, result);
        }
        Ok(_) => {}
        Err(e) => {
            let why = window_error(&app.ui.language, e);
            app.status_error("Book", why);
        }
    }
    done
}

/// The engine error `e` as the window shows it. The refusals over a book file that another session changed, that is
/// missing or that can't be checked name commands and parameters for automation; here they name the panel's own buttons.
pub(crate) fn window_error(language: &str, e: &str) -> String {
    use designcraft_engine::cmd::book::{BOOK_MISSING, CANNOT_CHECK, NOT_UPDATED, changed_on_disk};
    if e.contains(BOOK_MISSING) {
        return crate::i18n::tr(
            language,
            "The book file is missing, so no document was updated. In the Book panel, choose Save Book, or Save Book As… if that fails. Then update again.",
        )
        .to_string();
    }
    if !changed_on_disk(e) {
        let reason = e.split_once(CANNOT_CHECK.0).and_then(|(_, rest)| rest.strip_suffix(CANNOT_CHECK.1));
        return reason.map_or_else(
            || e.to_string(),
            |reason| {
                crate::i18n::tr(
                    language,
                    "No document was updated, because the book file can't be checked for changes {reason}. In the Book panel, choose Save Book As… and save the book in another file. Then update again.",
                )
                .replace("{reason}", reason.trim())
            },
        );
    }
    if e.contains(NOT_UPDATED) {
        return crate::i18n::tr(
            language,
            "The book file changed on disk since it was opened, so no document was updated. In the Book panel, choose Save Book and then Replace, or open the book again. Then update again.",
        )
        .to_string();
    }
    crate::i18n::tr(
        language,
        "The book file changed on disk since it was opened. In the Book panel, choose Save Book and then Replace, or open the book again.",
    )
    .to_string()
}

/// Whether `book.refreshToc` is enabled, and why not. Its check resolves every chapter on disk,
/// too slow for every frame, so the answer is kept until the book or the open documents change;
/// the command checks again when it runs.
fn refresh_state(ctx: &egui::Context, session: &mut designcraft_engine::Session, language: &str) -> (bool, Option<String>) {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    session.book.as_ref().map(|b| (&b.path, &b.documents)).hash(&mut hasher);
    for st in session.documents() {
        (st.uid, &st.path).hash(&mut hasher);
    }
    let key = hasher.finish();
    let id = egui::Id::unique("book_refresh_toc_state");
    if let Some((cached, enabled, reason)) = ctx.data(|d| d.get_temp::<(u64, bool, Option<String>)>(id))
        && cached == key
    {
        return (enabled, reason);
    }
    let info = designcraft_engine::find_command("book.refreshToc").map(|c| c.info(session));
    let (mut enabled, mut reason) = (info.as_ref().is_some_and(|c| c.enabled), info.and_then(|c| c.disabled_reason));
    // Refresh needs the book's Entire Book table of contents; without one it could only fail.
    if enabled {
        // Only whether there is a table matters here; the command checks that it is fresh when it runs.
        let state = session.execute("book.tocFreshness", &json!({"check": false})).ok();
        if state.as_ref().is_none_or(|r| r["configured"] != json!(true)) {
            enabled = false;
            reason = Some(match state.as_ref().and_then(|r| r["reason"].as_str()) {
                Some(why) => why.to_string(),
                None => crate::i18n::tr(
                    language,
                    "Refresh Table of Contents needs an Entire Book table of contents: generate one in a Book document first.",
                )
                .to_string(),
            });
        }
    }
    ctx.data_mut(|d| d.insert_temp(id, (key, enabled, reason.clone())));
    (enabled, reason)
}

/// Book panel: the open book's documents with their page ranges; numbering, synchronising and
/// exporting the whole book.
pub fn book(app: &mut DesignApp, ui: &mut egui::Ui) {
    use craft_ui_widgets::runtime::env::{Direction, with_env};
    let direction = if crate::i18n::is_rtl(&app.ui.language) { Direction::Rtl } else { Direction::Ltr };
    with_env(ui, |scope| scope.direction = Some(direction), |ui| book_framework(app, ui));
    super::interactive::bottom_inset(ui);
}

/// What the Book panel's buttons and document list ask for.
enum BookAction {
    New,
    Open,
    Save,
    SaveAs,
    Close,
    Add,
    Paginate,
    Sync,
    Export,
    Preflight,
    CancelPreflight,
    RefreshToc,
    StyleSource(usize),
    /// The list changed the selection to these documents; `by_key` announces it.
    Select {
        documents: Vec<usize>,
        by_key: bool,
    },
    OpenDocuments(Vec<usize>),
    Move {
        from: usize,
        to: usize,
    },
    Remove(usize),
    RemoveDocuments(Vec<usize>),
    Replace(usize),
}

/// The book's documents in book order, by name for type-ahead.
struct BookRows(Vec<String>);

impl craft_behavior::DisplayOrder<usize> for BookRows {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn key(&self, at: usize) -> usize {
        at
    }
    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }
    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        self.0.get(at).map(|text| std::borrow::Cow::Borrowed(text.as_str()))
    }
}
impl craft_behavior::ItemSource<usize> for BookRows {}

/// A row's range, preflight result (`mark`) and status: `5–12 · × 2 errors · Open, unsaved`, and the same for a screen
/// reader: `pages 5–12, 2 errors, Open, unsaved`. A narrow panel cuts the caption at its end, so the result comes early.
fn book_row_caption(lang: &str, d: &serde_json::Value, mark: Option<&crate::book_preflight::Mark>) -> (String, String) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let status = d["status"].as_str().unwrap_or("available");
    let available = status == "available";
    let range = if available {
        let first = d["firstName"].as_str().unwrap_or("?");
        match d["lastName"].as_str() {
            Some(last) if d["pages"].as_u64() != Some(1) => format!("{first}–{last}"),
            _ => first.to_owned(),
        }
    } else {
        "?".to_owned()
    };
    let mut words = Vec::new();
    match status {
        "missing" => words.push(tr("Missing")),
        "unreadable" => words.push(tr("Can't read")),
        "refused" => words.push(tr("Not allowed")),
        _ if d["open"].as_bool() == Some(true) => words.push(tr(if d["modified"].as_bool() == Some(true) { "Open, unsaved" } else { "Open" })),
        _ => {}
    }
    if available && d["numberingCurrent"].as_bool() == Some(false) {
        words.push(tr("Needs numbering update"));
    }
    let (mut shown, mut spoken) = (words.clone(), words);
    if let Some(mark) = mark {
        // Of a document that can't be read, the status is the reason why nothing is known.
        let at = if available { 0 } else { shown.len() };
        shown.insert(at, mark.shown());
        spoken.insert(at, mark.spoken().to_owned());
    }
    shown.insert(0, range.clone());
    spoken.insert(0, tr("pages {range}").replace("{range}", &range));
    (shown.join(" · "), spoken.join(", "))
}

/// The Book panel: New, Open, Save, Save As and Close, the document list, and the book-wide actions.
fn book_framework(app: &mut DesignApp, ui: &mut egui::Ui) {
    use craft_behavior::{EditEvent, Selection};
    use craft_ui_widgets::contract::{
        Bind, CollectionEvent, DragScope, LeadSource, Props as _, ReorderRule, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
    };
    use craft_ui_widgets::display::{Divider, Elide, Shade, Text};
    use craft_ui_widgets::layout_components::{Row, Stack};
    use craft_ui_widgets::list::{List, ListRow, RowEvent, TrailingFace};
    use craft_ui_widgets::primitives::IconSpec;
    use craft_ui_widgets::style::TypeRole;

    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let info = app.session.execute("book.list", &json!({})).ok();
    // A changed book or chapter sequence must not retarget an in-flight row press.
    let target = app.session.book.as_ref().map(|book| (&book.path, &book.documents));
    let list_id = ui.scope_id().with(("book_chapters", target));
    let mut acts: Vec<BookAction> = Vec::new();
    let ctx = ui.ctx().clone();
    let refresh = if info.is_some() { refresh_state(&ctx, &mut app.session, &lang) } else { (false, None) };
    let take = |name: &str| {
        let id = egui::Id::unique(name);
        ctx.data_mut(|d| {
            let pending = d.get_temp::<usize>(id);
            d.remove::<usize>(id);
            pending
        })
    };
    let (focus_open, focus_row) = (take(BOOK_FOCUS_OPEN).is_some(), take(BOOK_FOCUS_ROW));
    let mut engine_selection: Vec<usize> = info
        .as_ref()
        .and_then(|i| i["selection"].as_array())
        .map(|s| s.iter().filter_map(serde_json::Value::as_u64).map(|i| i as usize).collect())
        .unwrap_or_default();
    engine_selection.sort_unstable();
    engine_selection.dedup();
    let modified = info.as_ref().is_some_and(|i| i["modified"].as_bool() == Some(true));
    let preflight = crate::book_preflight::progress(app);
    let app_ref: &DesignApp = app;
    Stack::new().id_salt("book").fill_width().show(ui, |ui, _| {
        Row::new().id_salt("book_open_buttons").wrap(true).show(ui, |ui, _| {
            if book_button(app_ref, ui, "book_new", &tr("New Book…")) {
                acts.push(BookAction::New);
            }
            if book_action_focus(app_ref, ui, "book_open", &tr("Open…"), true, focus_open) {
                acts.push(BookAction::Open);
            }
            if info.is_some() {
                if book_button(app_ref, ui, "book_save", &tr("Save Book")) {
                    acts.push(BookAction::Save);
                }
                if book_button(app_ref, ui, "book_save_as", &tr("Save Book As…")) {
                    acts.push(BookAction::SaveAs);
                }
                if book_button(app_ref, ui, "book_close", &tr("Close Book")) {
                    acts.push(BookAction::Close);
                }
            }
        });
        let Some(info) = &info else {
            Text::new(tr("No book open.")).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
            return;
        };
        let source = info["styleSource"].as_u64().unwrap_or(0) as usize;
        let book_path = info["path"].as_str().unwrap_or_default();
        let title = if modified { format!("{} · {}", book_stem(book_path), tr("Unsaved changes")) } else { book_stem(book_path) };
        Text::new(title).role(TypeRole::BodyStrong).sizing(Sizing::FillWidth).show(ui);
        Divider::horizontal().show(ui);
        if info["numberingNeedsUpdate"].as_bool() == Some(true) {
            Text::new(tr("Book numbering or TOC needs updating: save the TOC, Update Numbering or Refresh Table of Contents."))
                .role(TypeRole::Caption)
                .sizing(Sizing::FillWidth)
                .show(ui);
        }
        let documents = info["documents"].as_array().cloned().unwrap_or_default();
        if let Some(blocked) = info["blockedBy"].as_u64().and_then(|i| documents.get(i as usize)) {
            let name = book_stem(blocked["path"].as_str().unwrap_or_default());
            Text::new(tr("{name} is missing or can't be read: replace or remove it before updating numbering.").replace("{name}", &name))
                .role(TypeRole::Caption)
                .sizing(Sizing::FillWidth)
                .show(ui);
        }
        if !documents.is_empty() {
            Text::new(tr("Click to select; double-click to open; drag to reorder"))
                .role(TypeRole::Caption)
                .shade(Shade::Muted)
                .sizing(Sizing::FillWidth)
                .show(ui);
        }
        let paths: Vec<String> = documents.iter().map(|d| d["path"].as_str().unwrap_or_default().to_string()).collect();
        // A book that was never preflighted has no marks.
        let marked = preflight.running || documents.iter().any(|d| !d["preflight"].is_null());
        let rows = BookRows(paths.iter().map(|p| book_stem(p)).collect());
        // The engine owns the selection; the list's lead and anchor are kept here between frames.
        let marks_id = egui::Id::unique(BOOK_SELECTION_MARKS);
        let marks = ctx
            .data(|d| d.get_temp::<(String, Option<usize>, Option<usize>)>(marks_id))
            .filter(|(book, ..)| book == book_path)
            .map_or((None, None), |(_, lead, anchor)| (lead, anchor));
        let in_range = |k: Option<usize>| k.filter(|k| *k < documents.len());
        let lead = focus_row.or(marks.0);
        let mut selection = Selection::new(engine_selection.clone(), in_range(lead), in_range(marks.1));
        if focus_row.is_some() {
            ui.memory_mut(|m| m.request_focus(list_id));
        }
        let out = List::<usize>::new(tr("Book documents"))
            .id(list_id)
            .select(SelectMode::Multi)
            .natural_height(true)
            // One empty row below the last: a click there clears the selection.
            .min_rows(u16::try_from(documents.len() + 1).unwrap_or(u16::MAX))
            .allow_empty(true)
            .deletable(true)
            .sizing(Sizing::FillWidth)
            .reorder(ReorderRule::new())
            // `book.move` moves one document: a drag carries the grabbed row only.
            .drag_scope(DragScope::Grabbed)
            .accepts_move(|mv: &craft_ui_widgets::contract::ReorderMove<usize>| mv.keys.len() == 1)
            .selection(Bind::bound(&mut selection))
            .show_items(ui, &rows, &mut |key, icx| {
                let i = *key;
                let Some(d) = documents.get(i) else { return ListRow::spacer() };
                let path = &paths[i];
                // Open takes the file resolved against the book's folder: a `./` name is the book's, not the working folder's.
                let file = d["file"].as_str().unwrap_or(path);
                let mark = marked.then(|| crate::book_preflight::mark(&lang, d));
                let (caption, spoken) = book_row_caption(&lang, d, mark.as_ref());
                let mut tip = format!("{file}\n{caption}");
                tip.extend(mark.and_then(|mark| mark.why).map(|why| format!("\n{why}")));
                // Cut with an ellipsis where the row lacks room, unlike a plain trailing text. It covers the row there, so it
                // has the row's tooltip.
                let caption = Text::new(caption).role(TypeRole::Caption).shade(Shade::Muted).elide(Elide::End).tooltip(tip.clone());
                let name = rows.0[i].clone();
                ListRow::new(name.clone())
                    .accessible_name(format!("{name}: {path} ({}), {spoken}", i + 1))
                    .tooltip(tip)
                    .trailing_field(caption, |_| {})
                    .trailing_part(SOURCE_PART, TrailingFace::toggle(IconSpec::disc(), i == source), book_row_name(&lang, "Style source", path, i))
                    .trailing_part(REMOVE_PART, TrailingFace::Icon(IconSpec::svg(crate::icons::id("trash"))), book_row_name(&lang, "Remove", path, i))
                    .state(icx.row.clone())
            });
        ctx.data_mut(|d| d.insert_temp(marks_id, (book_path.to_string(), selection.lead, selection.anchor)));
        let mut by_key = false;
        for event in out.events {
            match event {
                CollectionEvent::Selection { by, .. } => by_key |= matches!(by, LeadSource::Keys),
                // A double click opens the row clicked; Enter opens the selection when its lead is in it.
                CollectionEvent::Activate(key) => {
                    let documents = if out.activation_clicks >= 2 || !selection.items.contains(&key) {
                        vec![key]
                    } else {
                        let mut picked = selection.items.clone();
                        picked.sort_unstable();
                        picked
                    };
                    acts.push(BookAction::OpenDocuments(documents));
                }
                CollectionEvent::Delete(keys) => acts.push(BookAction::RemoveDocuments(keys)),
                CollectionEvent::Reorder(EditEvent::Set { after, .. } | EditEvent::Commit { after, .. }) => {
                    if let [from] = after.keys.as_slice() {
                        acts.push(BookAction::Move { from: *from, to: after.to });
                    }
                }
                CollectionEvent::Item(key, RowEvent::Trailing { part, .. }) if part == SOURCE_PART => acts.push(BookAction::StyleSource(key)),
                CollectionEvent::Item(key, RowEvent::Trailing { part, .. }) if part == REMOVE_PART => acts.push(BookAction::Remove(key)),
                _ => {}
            }
        }
        let mut picked = selection.items.clone();
        picked.sort_unstable();
        picked.dedup();
        if picked != engine_selection {
            acts.insert(0, BookAction::Select { documents: picked.clone(), by_key });
        }
        // The engine takes the list's selection at the end of the frame; the buttons act on it already, as the rows show it.
        let selected = picked;
        Divider::horizontal().show(ui);
        Row::new().id_salt("book_actions").wrap(true).show(ui, |ui, _| {
            if book_button(app_ref, ui, "book_add", &tr("Add Document…")) {
                acts.push(BookAction::Add);
            }
            if book_action(app_ref, ui, "book_replace", &tr("Replace Document…"), selected.len() == 1)
                && let [index] = selected.as_slice()
            {
                acts.push(BookAction::Replace(*index));
            }
            if book_action(app_ref, ui, "book_open_selected", &tr("Open"), !selected.is_empty()) {
                acts.push(BookAction::OpenDocuments(selected.clone()));
            }
            if book_action(app_ref, ui, "book_remove_selected", &tr("Remove"), !selected.is_empty()) {
                acts.push(BookAction::RemoveDocuments(selected.clone()));
            }
            if book_button(app_ref, ui, "book_paginate", &tr("Update Numbering")) {
                acts.push(BookAction::Paginate);
            }
            let (enabled, reason) = refresh.clone();
            let label = tr("Refresh Table of Contents");
            let target = app_ref.session.book.as_ref().map(|book| (&book.path, &book.documents));
            let shown = craft_ui_widgets::buttons::Button::new(label.clone())
                .id(ui.scope_id().with(("book_action", "book_refresh_toc", target)))
                .enabled(enabled)
                .tooltip(reason.unwrap_or(label))
                .show(ui);
            if shown.clicked() {
                acts.push(BookAction::RefreshToc);
            }
            if book_button(app_ref, ui, "book_sync", &tr("Synchronize")) {
                acts.push(BookAction::Sync);
            }
            // One button, so the focus stays on it when the check starts and ends.
            let label = tr(if preflight.running { "Cancel Preflight" } else { "Preflight Book…" });
            if book_action(app_ref, ui, "book_preflight", &label, !preflight.stopping && (preflight.running || !documents.is_empty())) {
                acts.push(if preflight.running { BookAction::CancelPreflight } else { BookAction::Preflight });
            }
            if book_button(app_ref, ui, "book_export", &tr("Export PDF…")) {
                acts.push(BookAction::Export);
            }
        });
        if let Some(line) = &preflight.line {
            Text::new(line.clone()).role(TypeRole::Caption).sizing(Sizing::FillWidth).show(ui);
        }
    });
    for act in acts {
        match act {
            BookAction::New => {
                let asked = with_saved_book(app, "Save the changes to {name} first?", |app, discard| {
                    let held = book_mark(app);
                    app.ask_save("Book.dcbook", Bound::App, move |app, path| {
                        // Don't Save agreed to drop the changes the question was about, not ones made since.
                        if discard && book_mark(app) != held {
                            return book_changed(app, "New Book…");
                        }
                        app.run("book.new", with_discard(json!({"path": path}), discard)).or_else(|e| report_err(app, "Book", e))
                    })
                });
                report(app, "Book", asked);
            }
            BookAction::Open => {
                let asked = with_saved_book(app, "Save the changes to {name} first?", |app, discard| {
                    let held = book_mark(app);
                    app.ask_open("book", Bound::App, move |app, path| {
                        if discard && book_mark(app) != held {
                            return book_changed(app, "Open…");
                        }
                        app.run("book.open", with_discard(json!({"path": path}), discard)).or_else(|e| report_err(app, "Book", e))
                    })
                });
                report(app, "Book", asked);
            }
            BookAction::Save => {
                let _ = save_book(app, None, None);
            }
            BookAction::SaveAs => {
                let book = app.session.book.as_ref().map(|b| b.path.clone());
                let stem = book.as_deref().map(book_stem).unwrap_or_default();
                // The save dialog has already asked before replacing an existing file.
                let asked = app.ask_save(&format!("{stem}.dcbook"), Bound::App, move |app, path| {
                    if app.session.book.as_ref().map(|b| b.path.clone()) != book {
                        return book_changed(app, "Save Book As…");
                    }
                    match app.run("book.saveAs", json!({"path": path, "overwrite": true})) {
                        Ok(result) => {
                            book_saved(app, &result);
                            Ok(result)
                        }
                        // The book's own file, changed by another session: Save Book asks before replacing it.
                        Err(e) if e.contains(designcraft_engine::cmd::book::CHANGED_ON_DISK) => save_book(app, None, None),
                        Err(e) => report_err(app, "Book", e),
                    }
                });
                report(app, "Book", asked);
            }
            BookAction::Close => {
                let asked = with_saved_book(app, "Save the changes to {name} before closing?", close_book);
                report(app, "Book", asked);
            }
            BookAction::Add => {
                let book = app.session.book.as_ref().map(|b| b.path.clone());
                let asked = app.ask_open_many("document", Bound::App, None, move |app, paths| {
                    if app.session.book.as_ref().map(|b| b.path.clone()) != book {
                        return book_changed(app, "Add Document…");
                    }
                    add_documents(app, paths)
                });
                report(app, "Book", asked);
            }
            BookAction::Paginate => {
                update_book(app, "book.paginate");
            }
            BookAction::Sync => {
                update_book(app, "book.syncStyles");
            }
            BookAction::Export => {
                crate::dialogs::open_book_pdf_export(app);
            }
            BookAction::Preflight => {
                if let Err(e) = app.run("app.preflightBook", json!({})) {
                    app.status_error("Book", e);
                }
            }
            BookAction::CancelPreflight => crate::book_preflight::cancel(app),
            BookAction::RefreshToc => update_book(app, "book.refreshToc"),
            BookAction::Move { from, to } => {
                if from == to {
                    continue;
                }
                match app.run("book.move", json!({"from": from, "to": to})) {
                    Ok(result) if result["moved"] == json!(false) => continue,
                    Ok(_) => {}
                    Err(e) => {
                        app.status_error("Book", e);
                        continue;
                    }
                }
                if ctx.memory(|m| m.has_focus(list_id)) {
                    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(BOOK_FOCUS_ROW), to));
                }
                follow_marks(&ctx, |k| Some(moved_index(k, from, to)));
                let (path, total) =
                    app.session.book.as_ref().map(|b| (b.documents.get(to).cloned().unwrap_or_default(), b.documents.len())).unwrap_or_default();
                let message = crate::i18n::tr(&app.ui.language, "{name} moved to position {n} of {total}")
                    .replace("{name}", &book_stem(&path))
                    .replace("{n}", &(to + 1).to_string())
                    .replace("{total}", &total.to_string());
                craft_ui::runtime::access::announce(&ctx, message, craft_ui::runtime::access::Politeness::Polite);
            }
            BookAction::StyleSource(i) => {
                let _ = app.run("book.styleSource", json!({"index": i}));
            }
            BookAction::Select { documents, by_key } => match app.run("book.select", json!({"documents": documents, "mode": "replace"})) {
                Ok(result) if by_key => {
                    let n = result["selection"].as_array().map_or(0, Vec::len);
                    let total = app.session.book.as_ref().map_or(0, |b| b.documents.len());
                    let message = tr("{n} of {total} documents selected").replace("{n}", &n.to_string()).replace("{total}", &total.to_string());
                    craft_ui::runtime::access::announce(&ctx, message, craft_ui::runtime::access::Politeness::Polite);
                }
                Ok(_) => {}
                Err(e) => app.status_error("Book", e),
            },
            BookAction::OpenDocuments(documents) => crate::book_preflight::open_documents(app, &documents),
            BookAction::Remove(i) => {
                if app.run("book.remove", json!({"index": i})).is_ok() {
                    follow_marks(&ctx, |k| removed_index(k, &[i]));
                }
            }
            BookAction::RemoveDocuments(mut documents) => match app.run("book.remove", json!({"documents": documents})) {
                Ok(_) => {
                    documents.sort_unstable();
                    documents.dedup();
                    follow_marks(&ctx, |k| removed_index(k, &documents));
                }
                Err(e) => app.status_error("Book", e),
            },
            BookAction::Replace(index) => {
                // The answer replaces this document only while the book still lists it there.
                let held = replace_target(app, index);
                let asked = app.ask_open("document", Bound::App, move |app, path| {
                    if replace_target(app, index) != held {
                        let why =
                            crate::i18n::tr(&app.ui.language, "The book changed while the file dialog was open. Choose Replace Document… again.")
                                .to_string();
                        return report_err(app, "Book", why);
                    }
                    replace_document(app, index, path, held)
                });
                report(app, "Book", asked);
            }
        }
    }
}

/// IDML and InDesign files are added as converted copies (`convertTo`). Told apart by name: the
/// bytes of every chosen file are not read on the UI thread.
fn is_interchange(path: &str) -> bool {
    matches!(craft_file_formats::detect(path, &[]), Some(craft_file_formats::Format::Idml | craft_file_formats::Format::Indd))
}

/// What runs once Save Book has written the book.
type AfterSave = Box<dyn FnOnce(&mut DesignApp) -> Result<serde_json::Value, String>>;

/// Book › Save Book, then `after`. A manifest another session changed on disk is replaced only after the user agrees;
/// `agreed` is the digest of the version they agreed to replace, and another one is asked about again.
fn save_book(app: &mut DesignApp, agreed: Option<String>, after: Option<AfterSave>) -> Result<serde_json::Value, String> {
    let params = agreed.map_or_else(|| json!({}), |digest| json!({"overwrite": true, "replaces": digest}));
    match app.run("book.save", params) {
        Ok(result) => {
            book_saved(app, &result);
            match after {
                Some(after) => after(app),
                None => Ok(result),
            }
        }
        Err(e) if designcraft_engine::cmd::book::changed_on_disk(&e) => {
            // Taken before the question shows, so the answer never covers a version saved while it is open.
            let asked_about = match app.session.book.as_ref().map(designcraft_engine::cmd::book::manifest_digest) {
                Some(Ok(Some(digest))) => digest,
                // Deleted since the refusal: nothing is left to ask about, and a plain save writes it again.
                Some(Ok(None)) => return save_book(app, None, after),
                Some(Err(e)) => return report_err(app, "Book", e),
                None => return Ok(serde_json::Value::Null),
            };
            let lang = app.ui.language.clone();
            let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
            let book = app.session.book.as_ref().map(|b| b.path.clone());
            let asked = app.ask_confirm(
                Bound::App,
                &tr("Replace the Book File?"),
                &tr("The book file changed on disk since it was opened. Replace it with this session's book?"),
                &tr("Replace"),
                None,
                move |app, _| {
                    // The answer is about the book that was asked about, not one opened meanwhile.
                    if app.session.book.as_ref().map(|b| b.path.clone()) != book {
                        return Ok(serde_json::Value::Null);
                    }
                    save_book(app, Some(asked_about), after)
                },
            );
            report(app, "Book", asked);
            Ok(serde_json::Value::Null)
        }
        Err(e) => report_err(app, "Book", e),
    }
}

/// Runs `then` once the open book's unsaved changes are dealt with. With none it runs now, with `discard` false.
/// Otherwise it asks Save / Don't Save / Cancel (`question` names the book as `{name}`): Save saves first, Don't Save
/// runs `then` with `discard` true, Cancel runs nothing.
pub(crate) fn with_saved_book(
    app: &mut DesignApp,
    question: &str,
    then: impl FnOnce(&mut DesignApp, bool) -> Result<serde_json::Value, String> + 'static,
) -> Result<serde_json::Value, String> {
    let modified = app.session.execute("book.list", &json!({})).is_ok_and(|info| info["modified"].as_bool() == Some(true));
    if !modified {
        return then(app, false);
    }
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let held = book_mark(app);
    let book = held.as_ref().map(|(path, _)| path.clone());
    let name = book.as_deref().map(book_stem).unwrap_or_default();
    let asked = question.to_string();
    app.ask_confirm(
        Bound::App,
        &tr("Save Changes to the Book?"),
        &tr(question).replace("{name}", &name),
        &tr("Save"),
        Some(tr("Don't Save").as_str()),
        move |app, save| {
            // The answer is about the book that was asked about, not one opened meanwhile.
            if app.session.book.as_ref().map(|b| b.path.clone()) != book {
                return Ok(serde_json::Value::Null);
            }
            // Don't Save drops the changes the question was about, not ones made since: ask again.
            if !save && book_mark(app) != held {
                return with_saved_book(app, &asked, then);
            }
            if save { save_book(app, None, Some(Box::new(move |app: &mut DesignApp| then(app, false)))) } else { then(app, true) }
        },
    )
}

/// The open book's file and its manifest as Save Book would write it: an answer given about the book holds only while
/// this is unchanged.
pub(crate) fn book_mark(app: &DesignApp) -> Option<(String, Vec<u8>)> {
    app.session.book.as_ref().map(|b| (b.path.clone(), serde_json::to_vec(b).unwrap_or_default()))
}

/// The book changed while a file dialog was open, so its answer is not used; `action` is the button to choose again.
fn book_changed(app: &mut DesignApp, action: &str) -> Result<serde_json::Value, String> {
    book_changed_skipping(app, action, &[])
}

/// `book_changed`, also naming the files the stopped Add Document… did not add: `skipped`, each left out earlier with
/// why, then the ones it never reached.
fn book_changed_skipping(app: &mut DesignApp, action: &str, skipped: &[String]) -> Result<serde_json::Value, String> {
    let lang = app.ui.language.clone();
    let mut why = crate::i18n::tr(&lang, "The book changed while the file dialog was open. Choose {action} again.")
        .replace("{action}", crate::i18n::tr(&lang, action));
    if !skipped.is_empty() {
        why = format!("{why} {}", crate::i18n::tr(&lang, "Not added: {files}").replace("{files}", &skipped.join(", ")));
    }
    report_err(app, "Book", why)
}

/// The list's lead and anchor follow their documents, as the engine's selection does: `to` gives a document's new
/// index, or `None` when it is gone.
fn follow_marks(ctx: &egui::Context, to: impl Fn(usize) -> Option<usize>) {
    let marks_id = egui::Id::unique(BOOK_SELECTION_MARKS);
    if let Some((book, lead, anchor)) = ctx.data(|d| d.get_temp::<(String, Option<usize>, Option<usize>)>(marks_id)) {
        ctx.data_mut(|d| d.insert_temp(marks_id, (book, lead.and_then(&to), anchor.and_then(&to))));
    }
}

/// Where the document at index `k` sits after the documents at the sorted indices `removed` were removed.
fn removed_index(k: usize, removed: &[usize]) -> Option<usize> {
    removed.binary_search(&k).is_err().then(|| k - removed.partition_point(|&r| r < k))
}

/// Where the document at index `k` sits after the document at `from` moved to final index `to`.
fn moved_index(k: usize, from: usize, to: usize) -> usize {
    if k == from {
        to
    } else if from < to && (from + 1..=to).contains(&k) {
        k - 1
    } else if to < from && (to..from).contains(&k) {
        k + 1
    } else {
        k
    }
}

/// `params` with `"discard": true` when `discard`.
pub(crate) fn with_discard(mut params: serde_json::Value, discard: bool) -> serde_json::Value {
    if discard {
        params["discard"] = json!(true);
    }
    params
}

/// Close Book; `discard` drops unsaved changes. The next frame focuses Open….
fn close_book(app: &mut DesignApp, discard: bool) -> Result<serde_json::Value, String> {
    match app.run("book.close", with_discard(json!({}), discard)) {
        Ok(result) => {
            if let Some(ctx) = &app.egui_ctx {
                ctx.data_mut(|d| d.insert_temp(egui::Id::unique(BOOK_FOCUS_OPEN), 0usize));
            }
            let message = crate::i18n::tr(&app.ui.language, "Book closed.").to_string();
            app.status(message);
            Ok(result)
        }
        Err(e) => report_err(app, "Book", e),
    }
}

/// What the status line says after Save Book or Save Book As wrote `result`'s file.
fn book_saved(app: &mut DesignApp, result: &serde_json::Value) {
    let path = result["path"].as_str().unwrap_or_default();
    let message = crate::i18n::tr(&app.ui.language, "Book saved: {path}").replace("{path}", path);
    app.status(message);
}

/// Add Document…: the native files in one `book.add`, then each interchange file as a converted
/// copy, asked for one at a time, in the order chosen.
fn add_documents(app: &mut DesignApp, paths: Vec<String>) -> Result<serde_json::Value, String> {
    let base = app.session.book.as_ref().map_or(0, |b| b.documents.len());
    let mut natives = Vec::new();
    // Each interchange file with the number of native files chosen before it: its place among the added files.
    let mut converts = std::collections::VecDeque::new();
    for path in paths {
        if is_interchange(&path) {
            converts.push_back((path, natives.len()));
        } else {
            natives.push(path);
        }
    }
    let mut skipped = Vec::new();
    if !natives.is_empty()
        && let Err(e) = app.run("book.add", json!({"paths": natives}))
    {
        // None of the native files was added; the interchange files are still offered, and the summary names all.
        let names: Vec<String> = natives.iter().map(|p| file_name(p)).collect();
        skipped.push(format!("{} ({e})", names.join(", ")));
        for (_, natives_before) in &mut converts {
            *natives_before = 0;
        }
    }
    convert_next(app, held_book(app), base, converts, 0, skipped)
}

/// The open book's file and document sequence: what a converted copy's insertion place was worked out against.
fn held_book(app: &DesignApp) -> Option<(String, Vec<String>)> {
    app.session.book.as_ref().map(|b| (b.path.clone(), b.documents.clone()))
}

/// The file name of `path`, as the status line names a file.
fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
}

/// Asks for the name of the next interchange file's converted copy and adds it at its place;
/// Cancel skips the file. `added` converted copies are in the book so far. `book` is the book the files were chosen
/// for, with its documents after this chain's last add: once another book is open or the documents changed otherwise,
/// the insertion place no longer holds and the rest of the queue is dropped.
fn convert_next(
    app: &mut DesignApp,
    book: Option<(String, Vec<String>)>,
    base: usize,
    mut queue: std::collections::VecDeque<(String, usize)>,
    added: usize,
    skipped: Vec<String>,
) -> Result<serde_json::Value, String> {
    let Some((path, natives_before)) = queue.pop_front() else {
        if !skipped.is_empty() {
            let message = crate::i18n::tr(&app.ui.language, "Not added: {files}").replace("{files}", &skipped.join(", "));
            app.status(message);
        }
        return Ok(serde_json::Value::Null);
    };
    if held_book(app) != book {
        return convert_stopped(app, skipped, &path, &queue);
    }
    let folder = std::path::Path::new(&path).parent().filter(|f| !f.as_os_str().is_empty()).map(std::path::Path::to_path_buf);
    let name = format!("{}.designcraft", book_stem(&path));
    let (rest, mut passed, cancelled_name, cancelled_book) = (queue.clone(), skipped.clone(), file_name(&path), book.clone());
    app.ask_save_in(
        &name,
        folder,
        Bound::App,
        move |app, to| {
            if held_book(app) != book {
                return convert_stopped(app, skipped, &path, &queue);
            }
            // The save dialog has already asked before replacing an existing file.
            let at = base + natives_before + added;
            match app.run("book.add", json!({"path": path, "convertTo": to, "at": at, "overwrite": true})) {
                Ok(_) => {
                    let book = held_book(app);
                    convert_next(app, book, base, queue, added + 1, skipped)
                }
                // The rest are still offered; the summary names this file with why it wasn't added.
                Err(e) => {
                    let mut skipped = skipped;
                    skipped.push(format!("{} ({e})", file_name(&path)));
                    convert_next(app, book, base, queue, added, skipped)
                }
            }
        },
        move |app| {
            passed.push(cancelled_name);
            let _ = convert_next(app, cancelled_book, base, rest, added, passed);
        },
    )
}

/// The book changed under the conversion chain: it stops before adding `path`, and its message names the files left
/// out earlier, `path` and the files still `queue`d.
fn convert_stopped(
    app: &mut DesignApp,
    mut skipped: Vec<String>,
    path: &str,
    queue: &std::collections::VecDeque<(String, usize)>,
) -> Result<serde_json::Value, String> {
    skipped.push(file_name(path));
    skipped.extend(queue.iter().map(|(p, _)| file_name(p)));
    book_changed_skipping(app, "Add Document…", &skipped)
}

/// Replace Document…: `path` takes the place of the document at `index`; an interchange file
/// first asks for its converted copy's name.
/// `held` is the book's file and the stored path at `index` when Replace Document… was chosen.
fn replace_document(app: &mut DesignApp, index: usize, path: String, held: Option<(String, Option<String>)>) -> Result<serde_json::Value, String> {
    if !is_interchange(&path) {
        return finish_replace(app, json!({"index": index, "path": path}));
    }
    let source = std::path::Path::new(&path);
    let folder = source.parent().filter(|f| !f.as_os_str().is_empty()).map(std::path::Path::to_path_buf);
    let name = format!("{}.designcraft", book_stem(&path));
    app.ask_save_in(
        &name,
        folder,
        Bound::App,
        move |app, to| {
            if replace_target(app, index) != held {
                let why =
                    crate::i18n::tr(&app.ui.language, "The book changed while the file dialog was open. Choose Replace Document… again.").to_string();
                return report_err(app, "Book", why);
            }
            // The save dialog has already asked before replacing an existing file.
            finish_replace(app, json!({"index": index, "path": path, "convertTo": to, "overwrite": true}))
        },
        |_| {},
    )
}

/// The book's file and the stored path at `index`: Replace Document… acts only while they are unchanged.
fn replace_target(app: &DesignApp, index: usize) -> Option<(String, Option<String>)> {
    app.session.book.as_ref().map(|b| (b.path.clone(), b.documents.get(index).cloned()))
}

/// Runs `book.replace`, says what it did and returns the focus to the replaced row.
fn finish_replace(app: &mut DesignApp, params: serde_json::Value) -> Result<serde_json::Value, String> {
    let index = params["index"].as_u64().unwrap_or(0) as usize;
    let result = match app.run("book.replace", params) {
        Ok(result) => result,
        Err(e) => return report_err(app, "Book", e),
    };
    if result["replaced"] != json!(false) {
        let name = app.session.book.as_ref().and_then(|b| b.documents.get(index)).map(|p| book_stem(p.as_str())).unwrap_or_default();
        let message =
            crate::i18n::tr(&app.ui.language, "Replaced document {n} with {name}").replace("{n}", &(index + 1).to_string()).replace("{name}", &name);
        app.status(message);
    }
    if let Some(ctx) = &app.egui_ctx {
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(BOOK_FOCUS_ROW), index));
    }
    Ok(result)
}

/// Script actions retain the actual current script and document/selection identity, not an ordinal alone.
fn scripts_action(ui: &mut egui::Ui, id: egui::Id, label: &str, enabled: bool) -> bool {
    use craft_ui_widgets::contract::{Props as _, Show as _};
    craft_ui_widgets::buttons::Button::new(label.to_owned()).id(id).enabled(enabled).size(craft_theme::ControlSize::Sm).show(ui).clicked()
}

/// Plain, unbounded write-through editors: the persisted UI strings remain the only model.
fn scripts_sdk_editors(ui: &mut egui::Ui, id: egui::Id, name: &mut String, text: &mut String, labels: (&str, &str)) {
    use craft_ui_widgets::contract::{Bind, Props as _, Show as _, Sizing};
    craft_ui_widgets::text::TextField::new(labels.0.to_owned(), Bind::bound(name))
        .id(id.with("name"))
        .limit(None)
        .keeps_on_escape()
        .sizing(Sizing::FillWidth)
        .show(ui);
    craft_ui_widgets::text::TextField::new(labels.1.to_owned(), Bind::bound(text))
        .id(id.with("text"))
        .limit(None)
        .lines(8)
        .mono()
        .tab_inserts(true)
        .keeps_on_escape()
        .sizing(Sizing::FillWidth)
        .show(ui);
}

/// Scripts panel: saved command scripts — run (one undo step), edit, add, delete, load. A row for each script
/// (a click selects it, a double click runs it), the Run, New, Load and Delete actions, and the selected
/// script's name and text.
pub fn scripts(app: &mut DesignApp, ui: &mut egui::Ui) {
    scripts_body(app, ui);
    super::interactive::bottom_inset(ui);
}

fn scripts_body(app: &mut DesignApp, ui: &mut egui::Ui) {
    use craft_ui_widgets::buttons::Button;
    use craft_ui_widgets::contract::{Props as _, Show as _, ShowContainer as _, Sizing};
    use craft_ui_widgets::display::{Divider, Shade, Text};
    use craft_ui_widgets::layout_components::{Row, Stack};
    use craft_ui_widgets::primitives::HAlign;
    use craft_ui_widgets::style::{TypeRole, Variant};

    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let sel_id = egui::Id::unique("scripts_sel");
    let mut sel: usize = ui.data(|d| d.get_temp(sel_id)).unwrap_or(0);
    let mut run: Option<usize> = None;
    let (mut new, mut load, mut delete) = (false, false, false);
    let target = app
        .session
        .active()
        .map(|st| format!("{:?}", (st.uid, st.identity_epoch, st.revision, &st.selection.items, &st.selection.text, &st.selection.cells)));
    // Hash only the selected full script, not every hidden script or document content/history.
    let actions = ui.scope_id().with(("scripts_actions", target, sel, app.ui.scripts.len(), app.ui.scripts.get(sel)));
    let app_ref: &DesignApp = app;
    let (empty, run_enabled) = (app_ref.ui.scripts.is_empty(), !app_ref.ui.scripts.is_empty());
    Stack::new().id_salt("scripts").fill_width().show(ui, |ui, _| {
        if empty {
            Text::new(tr("No scripts. Add one below.")).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
        }
        for (i, (name, _)) in app_ref.ui.scripts.iter().enumerate() {
            let out = Button::new(name.clone())
                .id_salt(("script_row", i))
                // The chosen script is a solid accent row, as a chosen row of a list is.
                .variant(if i == sel { Variant::PRIMARY } else { Variant::GHOST })
                .align(HAlign::Start)
                .sizing(Sizing::FillWidth)
                .show(ui);
            if out.clicks >= 2 {
                run = Some(i);
            } else if out.clicked() {
                sel = i;
            }
        }
        Divider::horizontal().show(ui);
        Row::new().id_salt("scripts_actions").show(ui, |ui, _| {
            if scripts_action(ui, actions.with("run"), &tr("Run"), run_enabled) {
                run = Some(sel);
            }
            new |= scripts_action(ui, actions.with("new"), &tr("New"), true);
            load |= scripts_action(ui, actions.with("load"), &tr("Load…"), true);
            delete |= scripts_action(ui, actions.with("delete"), &tr("Delete"), run_enabled);
        });
    });
    if new {
        app.ui.scripts.push((format!("Script {}", app.ui.scripts.len() + 1), "# command.id {json} per line\n".into()));
        sel = app.ui.scripts.len() - 1;
    }
    if load {
        let asked = app.ask_open("script", Bound::App, move |app, path| {
            load_script(app, &path, sel_id);
            Ok(serde_json::Value::Null)
        });
        report(app, "Scripts", asked);
    }
    if delete && sel < app.ui.scripts.len() {
        app.ui.scripts.remove(sel);
        sel = sel.saturating_sub(1);
    }
    // The shelf and its editors are app-owned, not document-owned. Preserve the original selected-slot policy.
    let editor = ui.scope_id().with(("scripts_editor", sel, app.ui.scripts.len()));
    let labels = (tr("Name"), tr("Scripts"));
    if let Some((name, text)) = app.ui.scripts.get_mut(sel) {
        Stack::new().id_salt("scripts_editor").fill_width().show(ui, |ui, _| {
            scripts_sdk_editors(ui, editor, name, text, (&labels.0, &labels.1));
        });
    }
    // Room under the editor, so its box ends inside the panel instead of at the window's edge.
    ui.add_space(8.0);
    if let Some(i) = run
        && let Some((name, text)) = app.ui.scripts.get(i).cloned()
    {
        match app.run("script.run", json!({"text": text})) {
            Ok(r) => app.status(
                crate::i18n::tr(&app.ui.language, "{name}: {count} step(s) done")
                    .replace("{name}", &name)
                    .replace("{count}", &r["steps"].to_string()),
            ),
            Err(e) => app.status(format!("{name}: {e}")),
        }
    }
    ui.data_mut(|d| d.insert_temp(sel_id, sel));
}
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod framework_action_tests {
    use super::*;
    use craft_ui_widgets::runtime::inspect::{Element, Recorded, record};
    use designcraft_doc::ItemId;
    use egui::{Event, Key, Modifiers, PointerButton, UiBuilder, vec2};
    use egui_kittest::Harness;
    use std::collections::HashSet;
    use std::sync::Arc;

    struct Window {
        app: DesignApp,
        controls: Option<Arc<Recorded>>,
        enabled: bool,
        sizing: bool,
    }

    fn step(h: &mut Harness<'_, Window>) {
        let mut raw = std::mem::take(h.input_mut());
        let ctx = h.ctx.clone();
        h.state_mut().app.raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }

    fn idle(h: &mut Harness<'_, Window>, frames: usize) {
        for _ in 0..frames {
            step(h);
        }
    }

    fn event(h: &mut Harness<'_, Window>, event: Event) {
        h.input_mut().events.push(event);
        step(h);
    }

    fn key(h: &mut Harness<'_, Window>, key: Key) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        }
    }

    fn click(h: &mut Harness<'_, Window>, element: &Element) {
        let pos = element.rect.center();
        event(h, Event::PointerMoved(pos));
        for pressed in [true, false] {
            event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        }
        idle(h, 2);
    }

    fn buttons(h: &Harness<'_, Window>, name: &str) -> Vec<Element> {
        let name = crate::i18n::tr(&h.state().app.ui.language, name);
        let mut found: Vec<_> = h
            .state()
            .controls
            .as_ref()
            .unwrap()
            .elements
            .iter()
            .filter(|element| element.facts.as_ref().is_some_and(|facts| facts.role == "Button" && facts.name.as_deref() == Some(name)))
            .cloned()
            .collect();
        found.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
        found
    }

    fn only(h: &Harness<'_, Window>, name: &str) -> Element {
        let found = buttons(h, name);
        assert_eq!(found.len(), 1, "one genuinely unique Button named {name}");
        found[0].clone()
    }

    fn tab_to(h: &mut Harness<'_, Window>, target: &Element) {
        let mut visited = HashSet::new();
        loop {
            let focused = h.ctx.memory(|memory| memory.focused());
            if focused == Some(target.id) {
                return;
            }
            assert!(visited.insert(focused), "a real Tab cycle did not reach the observed Library button {:?}", target.facts);
            key(h, Key::Tab);
        }
    }

    fn harness(mut app: DesignApp) -> Harness<'static, Window> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(420.0, 520.0)).build_ui_state(
            move |ui, state: &mut Window| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &state.app.ui.language);
                    ready = true;
                    return;
                }
                let builder = if state.sizing { UiBuilder::new().sizing_pass() } else { UiBuilder::new() };
                ui.scope_builder(builder, |ui| {
                    ui.add_enabled_ui(state.enabled, |ui| {
                        state.controls = record(ui, egui::Id::unique("object-library-actions-test"), |ui| show(&mut state.app, ui)).1;
                    });
                });
            },
            Window { app, controls: None, enabled: true, sizing: false },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 4);
        h
    }

    fn fixture() -> (Harness<'static, Window>, ItemId) {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("library.new", json!({})).unwrap();
        let mut first = None;
        for (rect, description) in [([0, 0, 10, 10], "first"), ([20, 0, 50, 10], "second")] {
            let id = ItemId(app.run("frame.create", json!({"rect": rect})).unwrap()["id"].as_u64().unwrap());
            first.get_or_insert(id);
            app.run("library.add", json!({"name": "Duplicate", "description": description})).unwrap();
        }
        let first = first.unwrap();
        app.run("conveyor.collect", json!({"ids": [first.0]})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        assert!(app.session.library.as_ref().unwrap().path.is_none(), "this fixture can never write a library file");
        (harness(app), first)
    }

    #[test]
    fn installed_duplicate_library_rows_dispatch_exact_indices_once() {
        let (mut h, _) = fixture();
        // library.list returns actual indices 0 then 1; duplicate names never become control identities.
        let places = buttons(&h, "Place");
        let deletes = buttons(&h, "Delete");
        assert_eq!((places.len(), deletes.len()), (2, 2));
        assert_ne!(places[0].id, places[1].id);
        assert_ne!(deletes[0].id, deletes[1].id);
        let before = h.state().app.session.active().unwrap().doc.clone();
        let undo = h.state().app.session.active().unwrap().history.undo.len();
        let journal = h.state().app.session.journal.len();
        click(&mut h, &places[1]);
        assert_eq!(&h.state().app.session.journal[journal..], &[("library.place".to_string(), json!({"index": 1}))]);
        let active = h.state().app.session.active().unwrap();
        assert_eq!(active.history.undo.len(), undo + 1);
        assert_eq!(active.doc.spreads[0].items.len(), before.spreads[0].items.len() + 1);
        let placed = active.doc.item(active.selection.items[0]).unwrap().bounds();
        assert_eq!(placed.x1 - placed.x0, 30.0, "the second same-named item's real snippet was placed");
        idle(&mut h, 5);
        assert_eq!(h.state().app.session.journal.len(), journal + 1, "idle frames never place a second copy");
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), before.as_ref());
        idle(&mut h, 2);
        let journal = h.state().app.session.journal.len();
        click(&mut h, &deletes[1]);
        assert_eq!(&h.state().app.session.journal[journal..], &[("library.remove".to_string(), json!({"index": 1}))]);
        let items = &h.state().app.session.library.as_ref().unwrap().items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].description, "first", "the other same-named row remains");
        assert_eq!(h.state().app.session.active().unwrap().history.undo.len(), undo, "library removal keeps its existing non-document undo policy");
        idle(&mut h, 5);
        assert_eq!(h.state().app.session.journal.len(), journal + 1, "idle frames never delete the remaining row");
        assert_eq!(h.state().app.session.library.as_ref().unwrap().items.len(), 1);
        assert!(h.state().app.session.library.as_ref().unwrap().path.is_none());
    }

    #[test]
    fn installed_add_selection_disabled_rules_and_natural_keyboard_actions_are_preserved() {
        for document in [false, true] {
            let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
            app.run("library.new", json!({})).unwrap();
            if document {
                app.run("file.new", json!({})).unwrap();
            }
            let mut h = harness(app);
            let add = only(&h, "Add Selection");
            assert!(add.facts.as_ref().unwrap().disabled, "no active document OR no selection disables Add Selection");
            let journal = h.state().app.session.journal.len();
            click(&mut h, &add);
            idle(&mut h, 3);
            assert_eq!(h.state().app.session.journal.len(), journal);
            assert!(h.state().app.session.library.as_ref().unwrap().items.is_empty());
        }
        let (mut h, first) = fixture();
        let clear = only(&h, "Clear");
        let journal = h.state().app.session.journal.len();
        tab_to(&mut h, &clear);
        assert_eq!(h.state().app.session.journal.len(), journal, "natural Tab only navigates");
        key(&mut h, Key::Space);
        assert_eq!(&h.state().app.session.journal[journal..], &[("conveyor.clear".to_string(), json!({}))]);
        assert!(h.state().app.session.conveyor.is_empty());
        idle(&mut h, 4);
        assert_eq!(h.state().app.session.journal.len(), journal + 1);
        h.state_mut().app.run("selection.set", json!({"ids": [first.0]})).unwrap();
        idle(&mut h, 2);
        let add = only(&h, "Add Selection");
        assert!(!add.facts.as_ref().unwrap().disabled);
        let before = h.state().app.session.library.as_ref().unwrap().items.len();
        let journal = h.state().app.session.journal.len();
        tab_to(&mut h, &add);
        key(&mut h, Key::Enter);
        assert_eq!(&h.state().app.session.journal[journal..], &[("library.add".to_string(), json!({}))]);
        assert_eq!(h.state().app.session.library.as_ref().unwrap().items.len(), before + 1);
        idle(&mut h, 5);
        assert_eq!(h.state().app.session.journal.len(), journal + 1);
        assert_eq!(h.state().app.session.library.as_ref().unwrap().items.len(), before + 1);
    }

    #[test]
    fn installed_library_choosers_cancel_or_report_error_without_speculative_or_disabled_effects() {
        use crate::app::file_dialogs::testing::answer_with;
        let (mut h, _) = fixture();
        h.state_mut().app.answer_dialogs(answer_with(None));
        let original_library = h.state_mut().app.session.execute("library.json", &json!({})).unwrap();
        let before = h.state().app.session.active().unwrap().doc.clone();
        let journal = h.state().app.session.journal.len();
        let open = only(&h, "Open…");
        h.state_mut().enabled = false;
        idle(&mut h, 2);
        assert!(only(&h, "Open…").facts.as_ref().unwrap().disabled, "the SDK inherits disabled scope state");
        click(&mut h, &open);
        assert!(!h.state().app.file_dialogs_pending(), "disabled native buttons never queue a chooser");
        assert_eq!(h.state().app.file_dialogs.queued(), 0, "disabled probe leaves no queued chooser");
        h.state_mut().enabled = true;
        idle(&mut h, 2);
        let new = only(&h, "New Library…");
        tab_to(&mut h, &new);
        h.state_mut().sizing = true;
        key(&mut h, Key::Enter);
        assert!(!h.state().app.file_dialogs_pending(), "a sizing pass never queues an IO continuation");
        assert_eq!(h.state().app.file_dialogs.queued(), 0, "sizing probe leaves no queued chooser");
        h.state_mut().sizing = false;
        idle(&mut h, 2);
        for name in ["New Library…", "Open…"] {
            let button = only(&h, name);
            click(&mut h, &button);
            assert_eq!(h.state().app.file_dialogs.queued(), 1, "one activation asks once");
            h.state_mut().app.settle_dialogs();
            assert!(!h.state().app.file_dialogs_pending());
            idle(&mut h, 2);
        }
        assert_eq!(h.state().app.session.journal.len(), journal, "canceled choosers never execute their library command");
        assert_eq!(h.state_mut().app.session.execute("library.json", &json!({})).unwrap(), original_library);
        assert_eq!(h.state().app.session.active().unwrap().doc.as_ref(), before.as_ref());
        h.state_mut().app.answer_dialogs(|_| craft_dialogs::Answer::Unavailable("fixture unavailable".to_owned()));
        let open = only(&h, "Open…");
        click(&mut h, &open);
        h.state_mut().app.settle_dialogs();
        assert!(h.state().app.ui.status.contains("fixture unavailable"));
        assert!(!h.state().app.file_dialogs_pending());
        assert_eq!(h.state().app.session.journal.len(), journal);
        assert_eq!(h.state_mut().app.session.execute("library.json", &json!({})).unwrap(), original_library);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod book_workflow_tests {
    use super::*;
    use crate::app::file_dialogs::testing::answer_with;
    use craft_ui_widgets::runtime::inspect::{Element, Recorded, record};
    use egui::{Event, Key, Modifiers, PointerButton, UiBuilder, vec2};
    use egui_kittest::{
        Harness,
        kittest::{NodeT as _, Queryable},
    };
    use std::{collections::HashSet, sync::Arc};

    struct Rig {
        app: DesignApp,
        controls: Option<Arc<Recorded>>,
        enabled: bool,
        sizing: bool,
    }
    struct Fixture {
        _dir: tempfile::TempDir,
        chapters: Vec<String>,
        book: String,
    }
    fn step(h: &mut Harness<'_, Rig>) {
        let mut raw = std::mem::take(h.input_mut());
        let ctx = h.ctx.clone();
        h.state_mut().app.raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    fn idle(h: &mut Harness<'_, Rig>, frames: usize) {
        for _ in 0..frames {
            step(h);
        }
    }
    fn event(h: &mut Harness<'_, Rig>, event: Event) {
        h.input_mut().events.push(event);
        step(h);
    }
    fn key(h: &mut Harness<'_, Rig>, key: Key) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        }
    }
    fn element(h: &Harness<'_, Rig>, name: &str) -> Element {
        let found: Vec<_> = h
            .state()
            .controls
            .as_ref()
            .unwrap()
            .elements
            .iter()
            .filter(|e| e.component == "Button" && e.part.is_none() && e.facts.as_ref().is_some_and(|f| f.name.as_deref() == Some(name)))
            .cloned()
            .collect();
        assert_eq!(found.len(), 1, "one complete named Book Button: {name}");
        let field = found.into_iter().next().unwrap();
        let facts = field.facts.as_ref().unwrap();
        assert_eq!(facts.role, format!("{:?}", egui::accesskit::Role::Button));
        let node = h.get_by(|n| n.role() == egui::accesskit::Role::Button && n.label().as_deref() == Some(name));
        let rect = node.rect();
        assert!(rect.width() > 0.0 && rect.height() > 0.0 && field.rect.contains(rect.center()), "actual public AX hit target");
        field
    }
    fn pointer(h: &mut Harness<'_, Rig>, pos: egui::Pos2, pressed: bool) {
        event(h, Event::PointerMoved(pos));
        event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    fn click(h: &mut Harness<'_, Rig>, name: &str) {
        element(h, name);
        let pos = h.get_by(|n| n.role() == egui::accesskit::Role::Button && n.label().as_deref() == Some(name)).rect().center();
        pointer(h, pos, true);
        pointer(h, pos, false);
    }
    fn tab_to(h: &mut Harness<'_, Rig>, name: &str) {
        let target = element(h, name);
        let mut visited = HashSet::new();
        loop {
            let node = h.get_by(|n| n.role() == egui::accesskit::Role::Button && n.label().as_deref() == Some(name));
            if node.is_focused() {
                assert_eq!(h.ctx.memory(|m| m.focused()), Some(target.id));
                return;
            }
            assert!(visited.insert(h.ctx.memory(|m| m.focused())), "a genuine Tab cycle must reach {name}");
            key(h, Key::Tab);
        }
    }
    fn harness(app: DesignApp) -> Harness<'static, Rig> {
        harness_with_step_dt(app, None)
    }
    fn harness_with_step_dt(mut app: DesignApp, step_dt: Option<f32>) -> Harness<'static, Rig> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut ready = false;
        let builder = Harness::builder().with_context(ctx).with_size(vec2(680.0, 540.0));
        let builder = if let Some(dt) = step_dt { builder.with_step_dt(dt) } else { builder };
        let mut h = builder.build_ui_state(
            move |ui, state: &mut Rig| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &state.app.ui.language);
                    ready = true;
                    return;
                }
                let builder = if state.sizing { UiBuilder::new().sizing_pass() } else { UiBuilder::new() };
                ui.scope_builder(builder, |ui| {
                    ui.add_enabled_ui(state.enabled, |ui| {
                        state.controls = record(ui, egui::Id::unique("book-workflow"), |ui| book(&mut state.app, ui)).1;
                    });
                });
            },
            Rig { app, controls: None, enabled: true, sizing: false },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 4);
        h
    }
    fn fixture(duplicate_path: bool) -> (Fixture, DesignApp) {
        let dir = tempfile::tempdir().unwrap();
        let mut session = designcraft_engine::Session::new();
        let mut chapters = Vec::new();
        for (folder, pages, style) in [("one & α", 1, "Book source"), ("two", 2, "Other source")] {
            let parent = dir.path().join(folder);
            std::fs::create_dir(&parent).unwrap();
            let path = parent.join("Chapter.designcraft").to_string_lossy().into_owned();
            session.execute("file.new", &json!({"pages":pages})).unwrap();
            session.execute("style.paragraph.create", &json!({"name":style,"chars":{"size":20}})).unwrap();
            session.execute("file.saveAs", &json!({"path":path})).unwrap();
            session.execute("file.close", &json!({})).unwrap();
            chapters.push(path);
        }
        let path = dir.path().join("Book.dcbook").to_string_lossy().into_owned();
        session.execute("book.new", &json!({"path":path})).unwrap();
        for chapter in &chapters {
            session.execute("book.add", &json!({"path":chapter})).unwrap();
        }
        if duplicate_path {
            session.execute("book.add", &json!({"path":chapters[0]})).unwrap();
            chapters.push(chapters[0].clone());
        }
        session.execute("book.save", &json!({})).unwrap();
        session.execute("file.new", &json!({})).unwrap();
        for rect in [[0, 0, 10, 10], [20, 0, 30, 10]] {
            session.execute("frame.create", &json!({"rect":rect})).unwrap();
        }
        session.execute("edit.undo", &json!({})).unwrap();
        session.execute("file.saveAs", &json!({"path":dir.path().join("Unrelated.designcraft")})).unwrap();
        let active = session.active().unwrap();
        assert_eq!((active.history.undo.len(), active.history.redo.len()), (1, 1));
        let mut app = DesignApp::new_for_panel_tests(session, crate::Services::default());
        app.answer_dialogs(answer_with(None));
        (Fixture { _dir: dir, chapters, book: path }, app)
    }
    fn row(h: &Harness<'_, Rig>, action: &str, path: &str, index: usize) -> String {
        book_row_name(&h.state().app.ui.language, action, path, index)
    }
    /// The accessible name of document `index`'s row in the document list: its name, path, place, range and status.
    fn list_row(h: &Harness<'_, Rig>, path: &str, index: usize) -> String {
        let prefix = format!("{}: {path} ({}), ", book_stem(path), index + 1);
        h.query_all_by_role(egui::accesskit::Role::ListItem)
            .filter_map(|n| n.accesskit_node().label().map(|l| l.to_string()))
            .find(|l| l.starts_with(&prefix))
            .expect("the document's row")
    }
    fn list_row_rect(h: &Harness<'_, Rig>, name: &str) -> egui::Rect {
        h.get_by(|n| n.role() == egui::accesskit::Role::ListItem && n.label().as_deref() == Some(name)).rect()
    }
    fn row_selected(h: &Harness<'_, Rig>, name: &str) -> bool {
        h.get_by(|n| n.role() == egui::accesskit::Role::ListItem && n.label().as_deref() == Some(name)).accesskit_node().is_selected() == Some(true)
    }
    /// A primary click at `pos` with `modifiers` held.
    fn click_at(h: &mut Harness<'_, Rig>, pos: egui::Pos2, modifiers: Modifiers) {
        for e in [
            Event::PointerMoved(pos),
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers },
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers },
        ] {
            h.input_mut().events.push(Event::ModifiersChanged(modifiers));
            event(h, e);
        }
    }
    /// The modifiers of a Ctrl-click, a Cmd-click on macOS.
    fn toggle_modifiers() -> Modifiers {
        Modifiers { command: true, ctrl: !cfg!(target_os = "macos"), mac_cmd: cfg!(target_os = "macos"), ..Modifiers::NONE }
    }
    fn selection(h: &mut Harness<'_, Rig>) -> serde_json::Value {
        book_list(h)["selection"].clone()
    }
    fn book_list(h: &mut Harness<'_, Rig>) -> serde_json::Value {
        h.state_mut().app.session.execute("book.list", &json!({})).unwrap()
    }
    /// The row part named `name`, a row's Style source switch or Remove button: its access node's id, written out, and its
    /// hit target.
    fn part(h: &Harness<'_, Rig>, name: &str) -> (String, egui::Rect) {
        use egui::accesskit::Role;
        let found: Vec<_> = h
            .query_all_by(|n| matches!(n.role(), Role::Button | Role::Switch) && n.label().as_deref() == Some(name))
            .map(|n| (format!("{:?}", n.accesskit_node().id()), n.rect()))
            .collect();
        assert_eq!(found.len(), 1, "one row part named {name}");
        let (id, rect) = found.into_iter().next().unwrap();
        assert!(rect.width() > 0.0 && rect.height() > 0.0, "a real hit target: {name}");
        (id, rect)
    }
    fn part_disabled(h: &Harness<'_, Rig>, name: &str) -> bool {
        use egui::accesskit::Role;
        h.get_by(|n| matches!(n.role(), Role::Button | Role::Switch) && n.label().as_deref() == Some(name)).accesskit_node().is_disabled()
    }
    fn click_part(h: &mut Harness<'_, Rig>, name: &str) {
        let pos = part(h, name).1.center();
        pointer(h, pos, true);
        pointer(h, pos, false);
    }
    fn mark(h: &Harness<'_, Rig>) -> (Arc<designcraft_doc::Document>, String, (usize, usize)) {
        let st = h.state().app.session.active().unwrap();
        (
            st.doc.clone(),
            format!("{:?}", (st.uid, st.identity_epoch, &st.selection.items, &st.selection.text, &st.selection.cells)),
            (st.history.undo.len(), st.history.redo.len()),
        )
    }
    fn unchanged(h: &Harness<'_, Rig>, before: &(Arc<designcraft_doc::Document>, String, (usize, usize))) {
        let now = mark(h);
        assert!(Arc::ptr_eq(&now.0, &before.0));
        assert_eq!((now.1, now.2), (before.1.clone(), before.2));
    }
    fn disk_book(path: &str) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }
    fn chapter(path: &str) -> Arc<designcraft_doc::Document> {
        let mut session = designcraft_engine::Session::new();
        session.execute("file.open", &json!({"path":path})).unwrap();
        session.active().unwrap().doc.clone()
    }

    #[test]
    fn installed_book_style_source_and_remove_preserve_duplicate_identity_and_document_undo() {
        let (f, app) = fixture(true);
        let mut h = harness(app);
        let before = mark(&h);
        let saved = std::fs::read(&f.book).unwrap();
        let source = row(&h, "Style source", &f.chapters[2], 2);
        let other = row(&h, "Style source", &f.chapters[0], 0);
        assert_ne!(part(&h, &source).0, part(&h, &other).0);
        let start = h.state().app.session.journal.len();
        click_part(&mut h, &source);
        assert_eq!(&h.state().app.session.journal[start..], &[("book.styleSource".to_owned(), json!({"index":2}))]);
        assert_eq!(h.state().app.session.book.as_ref().unwrap().style_source, 2);
        unchanged(&h, &before);
        let remove = row(&h, "Remove", &f.chapters[1], 1);
        click_part(&mut h, &remove);
        assert_eq!(
            &h.state().app.session.journal[start..],
            &[("book.styleSource".to_owned(), json!({"index":2})), ("book.remove".to_owned(), json!({"index":1}))]
        );
        assert_eq!(h.state().app.session.book.as_ref().unwrap().documents, [f.chapters[0].clone(), f.chapters[2].clone()]);
        assert_eq!(h.state().app.session.book.as_ref().unwrap().style_source, 1);
        unchanged(&h, &before);
        // The changes stay in the session's book until Save Book writes them.
        assert_eq!(book_list(&mut h)["modified"], true);
        assert_eq!(std::fs::read(&f.book).unwrap(), saved);
        click(&mut h, "Save Book");
        assert_eq!(disk_book(&f.book)["documents"], json!([f.chapters[0], f.chapters[2]]));
        assert_eq!(disk_book(&f.book)["styleSource"], 1);
        assert_eq!(book_list(&mut h)["modified"], false);
        unchanged(&h, &before);
        idle(&mut h, 3);
        assert_eq!(h.state().app.session.journal.len(), start + 3);
        assert_eq!(h.state().app.session.journal[start + 2], ("book.save".to_owned(), json!({})));
    }

    #[test]
    fn installed_book_open_row_uses_full_path_not_duplicate_basename() {
        let (f, app) = fixture(false);
        let mut h = harness(app);
        // Both chapters are named Chapter.designcraft; only their folders differ.
        let name = list_row(&h, &f.chapters[1], 1);
        let pos = list_row_rect(&h, &name).center();
        click_at(&mut h, pos, Modifiers::NONE);
        assert_eq!(selection(&mut h), json!([1]));
        assert_ne!(h.state().app.session.active().unwrap().path.as_deref(), Some(f.chapters[1].as_str()), "a click only selects");
        let start = h.state().app.session.journal.len();
        key(&mut h, Key::Enter);
        let opened: Vec<_> = h.state().app.session.journal[start..].iter().filter(|(id, _)| id == "book.openDocument").cloned().collect();
        assert_eq!(opened, [("book.openDocument".to_owned(), json!({"index":1}))]);
        assert_eq!(h.state().app.session.active().unwrap().path.as_deref(), Some(f.chapters[1].as_str()));
        assert_eq!(h.state().app.session.book.as_ref().unwrap().documents, f.chapters);
    }

    #[test]
    fn installed_book_rows_select_toggle_clear_and_open_by_double_click() {
        let (f, app) = fixture(false);
        // Steps a sixtieth of a second apart, so two clicks can make a double-click; idle steps keep apart the clicks that must not.
        let mut h = harness_with_step_dt(app, Some(1.0 / 60.0));
        let (first, second) = (list_row(&h, &f.chapters[0], 0), list_row(&h, &f.chapters[1], 1));
        let pos = list_row_rect(&h, &first).center();
        click_at(&mut h, pos, Modifiers::NONE);
        assert_eq!(selection(&mut h), json!([0]));
        assert!(row_selected(&h, &first) && !row_selected(&h, &second));
        idle(&mut h, 40);
        let pos = list_row_rect(&h, &second).center();
        click_at(&mut h, pos, toggle_modifiers());
        assert_eq!(selection(&mut h), json!([0, 1]));
        idle(&mut h, 40);
        let pos = list_row_rect(&h, &first).center();
        click_at(&mut h, pos, toggle_modifiers());
        assert_eq!(selection(&mut h), json!([1]), "Ctrl-click deselects only that document");
        assert!(!row_selected(&h, &first) && row_selected(&h, &second));
        idle(&mut h, 40);
        let last = list_row_rect(&h, &second);
        click_at(&mut h, egui::pos2(last.center().x, last.bottom() + last.height() / 2.0), Modifiers::NONE);
        assert_eq!(selection(&mut h), json!([]), "a click below the last row clears the selection");
        assert!(!row_selected(&h, &second));
        idle(&mut h, 40);
        let start = h.state().app.session.journal.len();
        let at = list_row_rect(&h, &second).center();
        click_at(&mut h, at, Modifiers::NONE);
        click_at(&mut h, at, Modifiers::NONE);
        let opened: Vec<_> = h.state().app.session.journal[start..].iter().filter(|(id, _)| id == "book.openDocument").cloned().collect();
        assert_eq!(opened, [("book.openDocument".to_owned(), json!({"index":1}))]);
        assert_eq!(h.state().app.session.active().unwrap().path.as_deref(), Some(f.chapters[1].as_str()));
    }

    #[test]
    fn installed_book_missing_row_reads_unknown_range_and_replace_needs_one_selected_row() {
        let (f, app) = fixture(false);
        std::fs::remove_file(&f.chapters[1]).unwrap();
        let mut h = harness(app);
        let (present, missing) = (list_row(&h, &f.chapters[0], 0), list_row(&h, &f.chapters[1], 1));
        let tail = |name: &str| name.rsplit_once("), ").map(|(_, tail)| tail.to_owned()).unwrap_or_default();
        assert!(tail(&missing).contains('?') && tail(&missing).contains("Missing"), "{missing}");
        assert!(!tail(&present).contains('?') && !tail(&present).contains("Missing"), "{present}");
        let replace_disabled = |h: &Harness<'_, Rig>| element(h, "Replace Document…").facts.as_ref().unwrap().disabled;
        assert!(replace_disabled(&h), "nothing selected");
        let pos = list_row_rect(&h, &missing).center();
        click_at(&mut h, pos, Modifiers::NONE);
        assert!(!replace_disabled(&h), "one selected");
        let pos = list_row_rect(&h, &present).center();
        click_at(&mut h, pos, toggle_modifiers());
        assert!(replace_disabled(&h), "two selected");
        let pos = list_row_rect(&h, &missing).center();
        click_at(&mut h, pos, toggle_modifiers());
        assert!(!replace_disabled(&h), "one selected again");
    }

    #[test]
    fn installed_book_held_remove_cannot_follow_a_changed_chapter_sequence() {
        let (f, app) = fixture(true);
        let mut h = harness(app);
        let held = row(&h, "Remove", &f.chapters[1], 1);
        let (old, rect) = part(&h, &held);
        let pos = rect.center();
        pointer(&mut h, pos, true);
        let start = h.state().app.session.journal.len();
        // Another ordinary command entry point removes the first chapter while this press is held.
        h.state_mut().app.run("book.remove", json!({"index":0})).unwrap();
        idle(&mut h, 2);
        assert_eq!(&h.state().app.session.journal[start..], &[("book.remove".to_owned(), json!({"index":0}))]);
        let fresh = row(&h, "Remove", &f.chapters[1], 0);
        assert_ne!(part(&h, &fresh).0, old);
        pointer(&mut h, pos, false);
        idle(&mut h, 2);
        assert_eq!(h.state().app.session.journal.len(), start + 1, "release cannot remove the row now under the pointer");
        assert_eq!(h.state().app.session.book.as_ref().unwrap().documents, [f.chapters[1].clone(), f.chapters[2].clone()]);
        click_part(&mut h, &fresh);
        assert_eq!(
            &h.state().app.session.journal[start..],
            &[("book.remove".to_owned(), json!({"index":0})), ("book.remove".to_owned(), json!({"index":0}))]
        );
        assert_eq!(h.state().app.session.book.as_ref().unwrap().documents, [f.chapters[2].clone()]);
    }

    /// Export PDF… opens the options dialog; its OK asks where to save.
    fn export_pdf(h: &mut Harness<'_, Rig>) {
        click(h, "Export PDF…");
        assert_eq!(h.state().app.ui.dialog.as_ref().unwrap().id, "pdfExport");
        crate::dialogs::confirm(&mut h.state_mut().app).unwrap();
    }

    #[test]
    fn installed_book_choosers_cancel_and_unavailable_keep_files_model_and_history() {
        let (f, app) = fixture(false);
        let mut h = harness(app);
        let before = mark(&h);
        let old_book = std::fs::read(&f.book).unwrap();
        let old_chapters: Vec<_> = f.chapters.iter().map(|p| std::fs::read(p).unwrap()).collect();
        let start = h.state().app.session.journal.len();
        for caption in ["New Book…", "Open…", "Add Document…", "Export PDF…"] {
            if caption == "Export PDF…" {
                export_pdf(&mut h);
            } else {
                click(&mut h, caption);
            }
            assert_eq!(h.state().app.file_dialogs.queued(), 1);
            h.state_mut().app.settle_dialogs();
            assert!(!h.state().app.file_dialogs_pending());
            idle(&mut h, 2);
        }
        assert_eq!(h.state().app.session.journal.len(), start);
        h.state_mut().app.answer_dialogs(|_| craft_dialogs::Answer::Unavailable("Book fixture unavailable".to_owned()));
        export_pdf(&mut h);
        h.state_mut().app.settle_dialogs();
        assert!(h.state().app.ui.status.contains("Book fixture unavailable"));
        assert_eq!(h.state().app.session.journal.len(), start);
        unchanged(&h, &before);
        assert_eq!(std::fs::read(&f.book).unwrap(), old_book);
        for (path, bytes) in f.chapters.iter().zip(old_chapters) {
            assert_eq!(std::fs::read(path).unwrap(), bytes);
        }
    }

    #[test]
    fn installed_book_new_open_add_use_real_answered_callbacks_once() {
        let (f, app) = fixture(false);
        let mut h = harness(app);
        let before = mark(&h);
        let created = f._dir.path().join("New Book.dcbook").to_string_lossy().into_owned();
        let start = h.state().app.session.journal.len();
        h.state_mut().app.answer_dialogs(answer_with(Some(created.clone())));
        click(&mut h, "New Book…");
        h.state_mut().app.settle_dialogs();
        idle(&mut h, 2);
        assert_eq!(h.state().app.session.book.as_ref().unwrap().path, created);
        assert!(h.state().app.session.book.as_ref().unwrap().documents.is_empty());
        h.state_mut().app.answer_dialogs(answer_with(Some(f.book.clone())));
        click(&mut h, "Open…");
        h.state_mut().app.settle_dialogs();
        idle(&mut h, 2);
        assert_eq!(h.state().app.session.book.as_ref().unwrap().documents, f.chapters);
        let saved = std::fs::read(&f.book).unwrap();
        h.state_mut().app.answer_dialogs(answer_with(Some(f.chapters[0].clone())));
        click(&mut h, "Add Document…");
        h.state_mut().app.settle_dialogs();
        idle(&mut h, 2);
        assert_eq!(
            &h.state().app.session.journal[start..],
            &[
                ("book.new".to_owned(), json!({"path":created})),
                ("book.open".to_owned(), json!({"path":f.book})),
                ("book.add".to_owned(), json!({"paths":[f.chapters[0]]}))
            ]
        );
        assert_eq!(h.state().app.session.book.as_ref().unwrap().documents, [f.chapters[0].clone(), f.chapters[1].clone(), f.chapters[0].clone()]);
        // The added document waits in the session's book for Save Book.
        assert_eq!(book_list(&mut h)["modified"], true);
        assert_eq!(std::fs::read(&f.book).unwrap(), saved);
        unchanged(&h, &before);
        idle(&mut h, 3);
        assert_eq!(h.state().app.session.journal.len(), start + 3);
    }

    /// A converted copy's place is worked out against the book's documents, so Add Document… stops converting when they
    /// change while a copy's save dialog is open, whether that dialog is then answered or cancelled. Its message names
    /// every file it did not add.
    #[test]
    fn add_document_stops_converting_when_the_documents_change_under_its_save_dialog() {
        for answer in [true, false] {
            let (f, mut app) = fixture(false);
            let dir = f._dir.path();
            let mut source = designcraft_engine::Session::new();
            source.execute("file.new", &json!({})).unwrap();
            let idml = designcraft_idml::export_idml(&source.active().unwrap().doc);
            let sources: Vec<String> = ["First.idml", "Second.idml"].iter().map(|n| dir.join(n).to_string_lossy().into_owned()).collect();
            for path in &sources {
                std::fs::write(path, &idml).unwrap();
            }
            let copy = dir.join("First.designcraft");
            let asked = std::rc::Rc::new(std::cell::Cell::new(0));
            let (counter, mut inner) = (asked.clone(), answer_with(answer.then(|| copy.to_string_lossy().into_owned())));
            app.answer_dialogs(move |request| {
                counter.set(counter.get() + 1);
                inner(request)
            });
            add_documents(&mut app, sources).unwrap();
            app.run("book.add", json!({"path": f.chapters[0]})).unwrap();
            let documents = app.session.book.as_ref().unwrap().documents.clone();
            app.settle_dialogs();
            assert_eq!(asked.get(), 1, "no dialog for Second.idml (answered: {answer})");
            assert_eq!(app.session.book.as_ref().unwrap().documents, documents, "nothing added (answered: {answer})");
            assert!(!copy.exists());
            for name in ["First.idml", "Second.idml"] {
                assert!(app.ui.status.contains(name), "{} names {name}", app.ui.status);
            }
        }
    }

    #[test]
    fn installed_book_paginate_sync_and_export_touch_closed_chapters_not_active_document() {
        let (f, app) = fixture(false);
        let mut h = harness(app);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        tab_to(&mut h, "Update Numbering");
        key(&mut h, Key::Enter);
        assert_eq!(chapter(&f.chapters[0]).page_name(0), "1");
        assert_eq!(chapter(&f.chapters[1]).page_name(0), "2");
        click(&mut h, "Synchronize");
        assert!(chapter(&f.chapters[1]).styles.para("Book source").is_some());
        let pdf = f._dir.path().join("Book.pdf").to_string_lossy().into_owned();
        h.state_mut().app.answer_dialogs(answer_with(Some(pdf.clone())));
        export_pdf(&mut h);
        h.state_mut().app.settle_dialogs();
        let bytes = std::fs::read(&pdf).unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
        assert_eq!(designcraft_render::pdf_page_count(&bytes), Some(3));
        let ran = &h.state().app.session.journal[start..];
        assert_eq!(ran.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["book.paginate", "book.syncStyles", "book.exportPdf"]);
        assert_eq!([&ran[0].1, &ran[1].1], [&json!({}), &json!({})]);
        // The dialog's untouched options, then the file it was saved to.
        assert_eq!(
            ran[2].1,
            json!({"standard": "none", "spreads": false, "bleed": true, "tagged": false,
                "compression": {
                    "color": {"downsample": "bicubic", "ppi": 300.0, "abovePpi": 450.0, "compression": "auto", "quality": "maximum"},
                    "gray": {"downsample": "bicubic", "ppi": 300.0, "abovePpi": 450.0, "compression": "auto", "quality": "maximum"},
                    "mono": {"downsample": "bicubic", "ppi": 1200.0, "abovePpi": 1800.0, "compression": "zip"},
                },
                "marks": {"crop": false, "bleed": false, "pageInfo": false, "weight": 0.25, "offset": 6.0}, "flatten": false, "path": pdf})
        );
        unchanged(&h, &before);
    }

    #[test]
    fn installed_book_export_shows_its_warnings_in_the_status_line() {
        let (f, mut app) = fixture(false);
        let mut chapter = designcraft_engine::Session::new();
        chapter.execute("file.open", &json!({"path":f.chapters[1]})).unwrap();
        chapter.execute("page.transition", &json!({"pages":[1],"kind":"wipe"})).unwrap();
        chapter.execute("file.save", &json!({})).unwrap();
        let pdf = f._dir.path().join("Book.pdf").to_string_lossy().into_owned();
        app.answer_dialogs(answer_with(Some(pdf)));
        let mut h = harness(app);
        export_pdf(&mut h);
        h.state_mut().app.settle_dialogs();
        let status = &h.state().app.ui.status;
        assert!(status.contains(&f.chapters[1]) && status.contains("transitions"), "{status}");
    }

    /// A chapter that can't be read fails the export in the status line with the Book prefix, not as the bare engine text.
    #[test]
    fn installed_book_export_failure_keeps_its_book_prefix() {
        let (f, mut app) = fixture(false);
        std::fs::write(&f.chapters[1], b"not a document").unwrap();
        let pdf = f._dir.path().join("Book.pdf").to_string_lossy().into_owned();
        app.answer_dialogs(answer_with(Some(pdf.clone())));
        let mut h = harness(app);
        export_pdf(&mut h);
        h.state_mut().app.settle_dialogs();
        assert!(!std::path::Path::new(&pdf).exists());
        let status = &h.state().app.ui.status;
        assert!(status.starts_with("Book: ") && status.contains(&f.chapters[1]), "{status}");
    }

    #[test]
    fn installed_book_export_after_a_pdf_x_export_starts_without_a_standard() {
        let (f, mut app) = fixture(false);
        app.ui.pdf_export.standard = "x4".to_owned();
        let mut h = harness(app);
        let pdf = f._dir.path().join("Book.pdf").to_string_lossy().into_owned();
        h.state_mut().app.answer_dialogs(answer_with(Some(pdf.clone())));
        export_pdf(&mut h);
        h.state_mut().app.settle_dialogs();
        assert_eq!(designcraft_render::pdf_page_count(&std::fs::read(&pdf).unwrap()), Some(3));
        // The document export keeps the standard it last used.
        assert_eq!(h.state().app.ui.pdf_export.standard, "x4");
    }

    #[test]
    fn installed_book_write_refusal_preserves_rows_source_files_and_document_then_recovers() {
        let (f, app) = fixture(false);
        let mut h = harness(app);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        let source = row(&h, "Style source", &f.chapters[1], 1);
        click_part(&mut h, &source);
        assert_eq!(&h.state().app.session.journal[start..], &[("book.styleSource".to_owned(), json!({"index":1}))]);
        let backup = f._dir.path().join("Saved.dcbook");
        std::fs::rename(&f.book, &backup).unwrap();
        std::fs::create_dir(&f.book).unwrap();
        let original = std::fs::read(&backup).unwrap();
        let status = h.state().app.ui.status.clone();
        click(&mut h, "Save Book");
        // A Replace question, if the failed check asks one, is answered Replace: that write fails too.
        h.state_mut().app.settle_dialogs();
        idle(&mut h, 2);
        assert_ne!(h.state().app.ui.status, status, "a real failed book save is surfaced");
        assert_eq!(h.state().app.session.book.as_ref().unwrap().style_source, 1, "the session keeps the unsaved change");
        assert_eq!(h.state().app.session.book.as_ref().unwrap().documents, f.chapters);
        assert_eq!(book_list(&mut h)["modified"], true);
        assert_eq!(std::fs::read(&backup).unwrap(), original);
        assert!(std::fs::read_dir(&f.book).unwrap().next().is_none(), "nothing is written in the file's place");
        assert_eq!(h.state().app.session.journal.len(), start + 1);
        unchanged(&h, &before);
        std::fs::remove_dir(&f.book).unwrap();
        std::fs::rename(&backup, &f.book).unwrap();
        click(&mut h, "Save Book");
        h.state_mut().app.settle_dialogs();
        assert_eq!(disk_book(&f.book)["styleSource"], 1);
        assert_eq!(book_list(&mut h)["modified"], false);
        assert_eq!(
            &h.state().app.session.journal[start..],
            &[("book.styleSource".to_owned(), json!({"index":1})), ("book.save".to_owned(), json!({}))]
        );
        unchanged(&h, &before);
    }

    #[test]
    fn installed_book_disabled_and_sizing_passes_cannot_dispatch_or_queue_dialogs() {
        let (f, app) = fixture(false);
        let mut h = harness(app);
        let before = mark(&h);
        let old = std::fs::read(&f.book).unwrap();
        let start = h.state().app.session.journal.len();
        h.state_mut().enabled = false;
        idle(&mut h, 2);
        assert!(element(&h, "New Book…").facts.as_ref().unwrap().disabled);
        click(&mut h, "New Book…");
        let remove = row(&h, "Remove", &f.chapters[1], 1);
        assert!(part_disabled(&h, &remove));
        click_part(&mut h, &remove);
        let first = list_row(&h, &f.chapters[0], 0);
        let pos = list_row_rect(&h, &first).center();
        click_at(&mut h, pos, Modifiers::NONE);
        assert_eq!(h.state().app.file_dialogs.queued(), 0);
        assert_eq!(h.state().app.session.journal.len(), start);
        assert_eq!(selection(&mut h), json!([]));
        assert_eq!(h.state().app.session.book.as_ref().unwrap().documents, f.chapters);
        h.state_mut().enabled = true;
        idle(&mut h, 2);
        tab_to(&mut h, "New Book…");
        h.state_mut().sizing = true;
        key(&mut h, Key::Enter);
        assert_eq!(h.state().app.file_dialogs.queued(), 0);
        assert_eq!(h.state().app.session.journal.len(), start);
        assert_eq!(std::fs::read(&f.book).unwrap(), old);
        unchanged(&h, &before);
    }

    #[test]
    fn installed_book_no_book_has_only_open_actions_and_full_translated_row_names() {
        let (_f, mut app) = fixture(false);
        app.run("book.close", json!({})).unwrap();
        let h = harness(app);
        element(&h, "New Book…");
        element(&h, "Open…");
        assert_eq!(h.state().controls.as_ref().unwrap().elements.iter().filter(|e| e.component == "Button" && e.part.is_none()).count(), 2);
        let (f, mut app) = fixture(true);
        app.ui.language = "de".to_owned();
        let h = harness(app);
        let pages = crate::i18n::tr("de", "pages {range}").to_string();
        let pages = pages.split("{range}").next().unwrap_or_default().to_owned();
        for (i, path) in f.chapters.iter().enumerate() {
            assert!(list_row(&h, path, i).contains(&pages), "the row's range is read in the panel's language");
            for action in ["Style source", "Remove"] {
                part(&h, &row(&h, action, path, i));
            }
        }
    }

    #[test]
    fn installed_book_held_remove_cannot_cross_books_with_identical_chapter_paths() {
        let (f, app) = fixture(false);
        let alternate = f._dir.path().join("Other.dcbook").to_string_lossy().into_owned();
        let mut other = designcraft_engine::Session::new();
        other.execute("book.new", &json!({"path":alternate})).unwrap();
        for path in &f.chapters {
            other.execute("book.add", &json!({"path":path})).unwrap();
        }
        other.execute("book.save", &json!({})).unwrap();
        let mut h = harness(app);
        let before = mark(&h);
        let bytes = std::fs::read(&f.book).unwrap();
        let other_bytes = std::fs::read(&alternate).unwrap();
        let name = row(&h, "Remove", &f.chapters[1], 1);
        let (old, rect) = part(&h, &name);
        let pos = rect.center();
        pointer(&mut h, pos, true);
        let start = h.state().app.session.journal.len();
        // Another ordinary command entry point opens a different real Book while this press is held.
        h.state_mut().app.run("book.open", json!({"path":alternate})).unwrap();
        idle(&mut h, 2);
        assert_ne!(part(&h, &name).0, old);
        pointer(&mut h, pos, false);
        idle(&mut h, 2);
        assert_eq!(&h.state().app.session.journal[start..], &[("book.open".to_owned(), json!({"path":alternate}))]);
        assert_eq!(h.state().app.session.book.as_ref().unwrap().documents, f.chapters);
        assert_eq!(book_list(&mut h)["modified"], false);
        assert_eq!(std::fs::read(&f.book).unwrap(), bytes);
        assert_eq!(std::fs::read(&alternate).unwrap(), other_bytes);
        unchanged(&h, &before);
    }

    #[test]
    fn installed_book_numbering_refuses_an_open_chapter_without_partial_disk_or_document_changes() {
        let (f, app) = fixture(false);
        // Steps a sixtieth of a second apart, so two clicks can make a double-click.
        let mut h = harness_with_step_dt(app, Some(1.0 / 60.0));
        let at = list_row_rect(&h, &list_row(&h, &f.chapters[0], 0)).center();
        click_at(&mut h, at, Modifiers::NONE);
        click_at(&mut h, at, Modifiers::NONE);
        assert_eq!(h.state().app.session.active().unwrap().path.as_deref(), Some(f.chapters[0].as_str()));
        // Idle steps keep the next click from joining the double-click.
        idle(&mut h, 40);
        let before = mark(&h);
        let bytes: Vec<_> = f.chapters.iter().map(|p| std::fs::read(p).unwrap()).collect();
        let book_bytes = std::fs::read(&f.book).unwrap();
        let start = h.state().app.session.journal.len();
        let status = h.state().app.ui.status.clone();
        click(&mut h, "Update Numbering");
        assert_ne!(h.state().app.ui.status, status, "the real command's refusal is surfaced");
        assert_eq!(h.state().app.session.journal.len(), start, "a refused command is not a successful journal entry");
        for (path, bytes) in f.chapters.iter().zip(bytes) {
            assert_eq!(std::fs::read(path).unwrap(), bytes);
        }
        assert_eq!(std::fs::read(&f.book).unwrap(), book_bytes);
        unchanged(&h, &before);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod scripts_shelf_workflow_tests {
    use super::*;
    use craft_ui_widgets::runtime::inspect::{Element, Recorded, record};
    use egui::{Event, Key, Modifiers, PointerButton, UiBuilder, vec2};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use std::{collections::HashSet, sync::Arc};

    struct Window {
        app: DesignApp,
        controls: Option<Arc<Recorded>>,
        enabled: bool,
        sizing: bool,
        real_parent: bool,
        scroll_viewport: Option<egui::Rect>,
    }

    fn step(h: &mut Harness<'_, Window>) {
        let mut raw = std::mem::take(h.input_mut());
        let ctx = h.ctx.clone();
        h.state_mut().app.raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    fn idle(h: &mut Harness<'_, Window>, frames: usize) {
        for _ in 0..frames {
            step(h);
        }
    }
    fn event(h: &mut Harness<'_, Window>, event: Event) {
        h.input_mut().events.push(event);
        step(h);
    }
    fn key_mod(h: &mut Harness<'_, Window>, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
        }
    }
    fn key(h: &mut Harness<'_, Window>, key: Key) {
        key_mod(h, key, Modifiers::NONE);
    }
    fn pointer(h: &mut Harness<'_, Window>, pos: egui::Pos2, pressed: bool) {
        event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    fn click_at(h: &mut Harness<'_, Window>, pos: egui::Pos2) {
        event(h, Event::PointerMoved(pos));
        pointer(h, pos, true);
        pointer(h, pos, false);
        idle(h, 2);
    }
    fn label(h: &Harness<'_, Window>, caption: &str) -> String {
        crate::i18n::tr(&h.state().app.ui.language, caption).to_owned()
    }
    fn element(h: &Harness<'_, Window>, caption: &str, component: &str) -> Element {
        let full = label(h, caption);
        let found: Vec<_> = h
            .state()
            .controls
            .as_ref()
            .unwrap()
            .elements
            .iter()
            .filter(|e| e.component == component && e.part.is_none() && e.facts.as_ref().is_some_and(|f| f.name.as_deref() == Some(full.as_str())))
            .cloned()
            .collect();
        assert_eq!(found.len(), 1, "one current SDK {component} with complete name {full}");
        found[0].clone()
    }
    fn click(h: &mut Harness<'_, Window>, caption: &str) {
        let e = element(h, caption, "Button");
        let full = label(h, caption);
        let actual = h.get_by(|n| n.role() == egui::accesskit::Role::Button && n.label().as_deref() == Some(full.as_str()));
        assert!(!actual.accesskit_node().is_disabled());
        assert!(actual.rect().contains(e.rect.center()));
        let pos = actual.rect().center();
        click_at(h, pos);
    }
    fn tab_to(h: &mut Harness<'_, Window>, caption: &str) {
        let full = label(h, caption);
        let mut seen = HashSet::new();
        loop {
            let _current = element(h, caption, "Button");
            {
                let node = h.get_by(|n| n.role() == egui::accesskit::Role::Button && n.label().as_deref() == Some(full.as_str()));
                assert!(!node.accesskit_node().is_disabled());
                if node.accesskit_node().is_focused() {
                    return;
                }
            }
            let focused: Vec<_> = {
                let root = h.root();
                std::iter::once(root)
                    .chain(root.children_recursive())
                    .filter_map(|n| {
                        let access = n.accesskit_node();
                        access.is_focused().then(|| format!("{:?}", access.id()))
                    })
                    .collect()
            };
            assert!(seen.insert(focused), "one actual AX focus cycle did not reach {full}");
            key(h, Key::Tab);
        }
    }
    fn observe_edit_focus(h: &Harness<'_, Window>, phase: &str, caption: &str, full: &str, role: egui::accesskit::Role, pos: egui::Pos2) {
        let semantic: Vec<_> = h
            .state()
            .controls
            .as_ref()
            .into_iter()
            .flat_map(|c| &c.elements)
            .filter(|e| e.component == "TextField" && e.part.is_none() && e.facts.as_ref().is_some_and(|f| f.name.as_deref() == Some(full)))
            .map(|e| (e.id, e.rect, e.content))
            .collect();
        let root = h.root();
        let mut nodes = Vec::new();
        for node in std::iter::once(root).chain(root.children_recursive()) {
            let access = node.accesskit_node();
            let matches_field = access.role() == role && access.label().as_deref() == Some(full);
            let bounds = access.bounding_box();
            nodes.push(format!(
                "id={:?} role={:?} focused={} matches_exact_field={matches_field} bounds_physical_tree_container_px={bounds:?}",
                access.id(),
                access.role(),
                access.is_focused()
            ));
        }
        let input = h.ctx.input(|i| (i.viewport_rect(), i.content_rect(), i.pointer.latest_pos()));
        let native_focus = h.ctx.memory(|m| m.focused());
        let pixels_per_point = h.ctx.pixels_per_point();
        eprintln!(
            "Scripts edit focus: {phase} caption={caption:?} full={full:?} expected_role={role:?} actual_click_ui_points={pos:?} semantic_id_rect_content_region_layer_points={semantic:?} all_actual_AX_nodes={nodes:?} native_focus={native_focus:?} viewport_content_pointer_ui_points={input:?} pixels_per_point={pixels_per_point}"
        );
    }
    fn reveal_original_script_field(h: &mut Harness<'_, Window>, caption: &str) {
        let Some(viewport) = h.state().scroll_viewport else { return };
        let full = label(h, caption);
        let role = if caption == "Scripts" { egui::accesskit::Role::MultilineTextInput } else { egui::accesskit::Role::TextInput };
        let semantic_id = element(h, caption, "TextField").id;
        let (field_id, pos) = {
            let node = h.get_by(|n| n.role() == role && n.label().as_deref() == Some(full.as_str()));
            (node.accesskit_node().id(), node.rect().center())
        };
        if viewport.contains(pos) {
            return;
        }
        observe_edit_focus(h, "before native wheel visibility input", caption, &full, role, pos);
        event(h, Event::PointerMoved(viewport.center()));
        event(
            h,
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, viewport.center().y - pos.y),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            },
        );
        // ScrollArea consumes the wheel in end(); the next normal pass publishes the moved content.
        step(h);
        assert_eq!(element(h, caption, "TextField").id, semantic_id, "scrolling must preserve the same semantic field");
        let new_pos = {
            let node = h.get_by(|n| n.role() == role && n.label().as_deref() == Some(full.as_str()));
            assert_eq!(node.accesskit_node().id(), field_id, "scrolling must preserve the same full native field identity");
            node.rect().center()
        };
        observe_edit_focus(h, "after native wheel and required next-layout pass", caption, &full, role, new_pos);
        assert!(h.state().scroll_viewport.unwrap().contains(new_pos), "the original physical field must be visible before the unchanged click");
    }
    fn edit(h: &mut Harness<'_, Window>, caption: &str, text: &str) {
        reveal_original_script_field(h, caption);
        let full = label(h, caption);
        let semantic = element(h, caption, "TextField");
        let role = if caption == "Scripts" { egui::accesskit::Role::MultilineTextInput } else { egui::accesskit::Role::TextInput };
        let pos = {
            let node = h.get_by(|n| n.role() == role && n.label().as_deref() == Some(full.as_str()));
            assert!(!node.accesskit_node().is_disabled());
            assert!(node.rect().contains(semantic.rect.center()));
            node.rect().center()
        };
        observe_edit_focus(h, "before physical click", caption, &full, role, pos);
        click_at(h, pos);
        observe_edit_focus(h, "after original click and idle2", caption, &full, role, pos);
        assert!(h.get_by(|n| n.role() == role && n.label().as_deref() == Some(full.as_str())).accesskit_node().is_focused());
        key_mod(h, Key::A, Modifiers::COMMAND);
        event(h, Event::Paste(text.to_owned()));
    }
    enum OriginalScriptGlyphs {
        UnboundedName,
        LoadedUtf8(String),
        LocalizedNames,
    }

    fn original_script_glyph_texts(case: OriginalScriptGlyphs, language: &str) -> Vec<String> {
        let mut texts: Vec<String> =
            ["Run", "New", "Load…", "Delete", "Name", "Scripts"].into_iter().map(|caption| crate::i18n::tr(language, caption).to_owned()).collect();
        match case {
            OriginalScriptGlyphs::UnboundedName => {
                texts.push(format!("नाम & وصف {}", "長".repeat(1100)));
                texts.push(format!("# {}\n{}\n", "語".repeat(1100), two()));
            }
            OriginalScriptGlyphs::LoadedUtf8(path) => {
                let stem = std::path::Path::new(&path).file_stem().unwrap().to_str().unwrap().to_owned();
                assert_eq!(stem, "مخطط & Script", "the real original UTF8 picker path must remain complete");
                texts.push(path);
                texts.push(stem);
                texts.push(format!("# {}\n{}", "字".repeat(1100), two()));
            }
            OriginalScriptGlyphs::LocalizedNames => {
                texts.push("नाम & وصف".into());
                texts.push("Script & نص.designcraft".into());
            }
        }
        texts
    }

    /// The genuine existing platform face is a case-scoped precondition, never an OS install or default font fix.
    fn install_original_script_arabic(ctx: &egui::Context, language: &str, texts: &[String]) {
        #[cfg(target_os = "macos")]
        let family = "Geeza Pro";
        #[cfg(target_os = "windows")]
        let family = "Segoe UI";
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let family = "DejaVu Sans";
        // The regular face's style name: DejaVu Sans calls it Book.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let regular = "Regular";
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let regular = "Book";
        let db = designcraft_fonts::FontDb::global();
        assert!(db.has_family(family), "the genuine existing {family} is required; no skipped Unicode or tofu");
        let face = db.face(family, regular);
        assert!(face.family.eq_ignore_ascii_case(family), "the actual fixture must resolve exactly to {family}, not {}", face.family);
        assert!(!face.is_placeholder() && face.style.eq_ignore_ascii_case(regular));
        #[cfg(target_os = "macos")]
        assert_eq!(face.index(), 0, "the observed actual Geeza Pro Regular is TTC face0");
        for c in ['\u{0627}', '\u{0625}', '\u{0637}', '\u{0639}'] {
            assert!(face.covers(c), "{family} requires the real U+{:04X} witness", u32::from(c));
        }
        for text in texts {
            for c in text.chars().filter(|c| designcraft_fonts::is_rtl(*c)) {
                assert!(face.covers(c), "{family} lacks U+{:04X} in the complete original {text}", u32::from(c));
            }
        }
        let mut definitions = ctx.fonts(|fonts| fonts.definitions().clone());
        let fallback = crate::theme::SystemFont::new("Arab", face.family.clone(), face.data().to_vec(), face.index());
        crate::theme::add_system_fallbacks(&mut definitions, &[fallback], language);
        ctx.set_fonts(definitions);
        eprintln!(
            "Scripts genuine original-data Arabic fixture: {} {}, face {}, {} existing bytes; full original RTL glyphs checked",
            face.family,
            face.style,
            face.index(),
            face.data().len()
        );
    }

    /// Whether this build has the interface's Devanagari, Arabic and CJK faces. They come from craft-fonts,
    /// an optional build input: without it the glyph check is skipped and missing glyphs draw as boxes, so
    /// the rest of the shelf test still runs. `CRAFT_FONTS_REQUIRED=1` (set where CI provides the fonts)
    /// turns the skip into a failure.
    fn script_glyph_fonts_embedded() -> bool {
        if !designcraft_fonts::CRAFT_FONTS.is_empty() {
            return true;
        }
        match std::env::var("CRAFT_FONTS_REQUIRED").as_deref() {
            Err(_) | Ok("") => {
                eprintln!("skipped (craft-fonts): the script glyph check needs the Devanagari, Arabic and CJK interface faces");
                false
            }
            Ok("1") => panic!("CRAFT_FONTS_REQUIRED=1, but this build embeds no craft-fonts (set CRAFT_FONTS_DIR)"),
            Ok(other) => panic!("CRAFT_FONTS_REQUIRED is {other:?}; the accepted value is 1"),
        }
    }

    /// Assert all original Hindi/Arabic/CJK/name/filename/caption glyphs through the actual active app families.
    fn assert_original_script_glyphs(ctx: &egui::Context, texts: &[String]) {
        let families: Vec<_> = ctx.fonts(|fonts| fonts.definitions().families.keys().cloned().collect());
        assert!(families.contains(&egui::FontFamily::Proportional) && families.contains(&egui::FontFamily::Monospace));
        ctx.fonts_mut(|fonts| {
            for family in families {
                let font = egui::FontId::new(13.0, family);
                for text in texts {
                    for c in text.chars().filter(|c| !c.is_control()) {
                        assert!(fonts.has_glyph(&font, c), "actual {font:?} lacks U+{:04X} from the full unchanged original {text}", u32::from(c));
                    }
                }
            }
        });
    }

    fn harness_with_original_glyphs(mut app: DesignApp, parent: bool, width: f32, case: OriginalScriptGlyphs) -> Harness<'static, Window> {
        let texts = original_script_glyph_texts(case, &app.ui.language);
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.egui_ctx = Some(ctx.clone());
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut fonts = false;
        let mut original_face_ready = false;
        // Without the script faces there is nothing to check: the glyph check counts as done.
        let mut original_glyphs_ready = !script_glyph_fonts_embedded();
        let mut builder = Harness::builder().with_context(ctx).with_size(vec2(width, 640.0));
        if original_glyphs_ready {
            builder = builder.allow_missing_glyphs();
        }
        let mut h = builder.build_ui_state(
            move |ui, w: &mut Window| {
                if !fonts {
                    crate::theme::install_fonts(ui.ctx(), &w.app.ui.language);
                    fonts = true;
                    return;
                }
                if !original_face_ready {
                    install_original_script_arabic(ui.ctx(), &w.app.ui.language, &texts);
                    original_face_ready = true;
                    return;
                }
                if !original_glyphs_ready {
                    assert_original_script_glyphs(ui.ctx(), &texts);
                    original_glyphs_ready = true;
                }
                let builder = if w.sizing { UiBuilder::new().sizing_pass() } else { UiBuilder::new() };
                ui.scope_builder(builder, |ui| {
                    ui.add_enabled_ui(w.enabled, |ui| {
                        w.controls = record(ui, egui::Id::unique("scripts-shelf-workflow"), |ui| {
                            // The real Dock host scrolls this body; preserve that premise for the original unbounded corpus.
                            let scrolled =
                                egui::ScrollArea::vertical().id_salt(("shared-panel-body", "scripts")).auto_shrink([false, true]).show(ui, |ui| {
                                    if w.real_parent {
                                        crate::dock::panel_body(&mut w.app, ui, "scripts");
                                    } else {
                                        scripts(&mut w.app, ui);
                                    }
                                });
                            w.scroll_viewport = Some(scrolled.inner_rect);
                        })
                        .1;
                    });
                });
            },
            Window { app, controls: None, enabled: true, sizing: false, real_parent: parent, scroll_viewport: None },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 4);
        h
    }

    fn harness(app: DesignApp, parent: bool, width: f32) -> Harness<'static, Window> {
        harness_with_step_dt(app, parent, width, None)
    }
    fn harness_with_step_dt(mut app: DesignApp, parent: bool, width: f32, step_dt: Option<f32>) -> Harness<'static, Window> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.egui_ctx = Some(ctx.clone());
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut fonts = false;
        let builder = Harness::builder().with_context(ctx).with_size(vec2(width, 640.0));
        let builder = if let Some(dt) = step_dt { builder.with_step_dt(dt) } else { builder };
        let mut h = builder.build_ui_state(
            move |ui, w: &mut Window| {
                if !fonts {
                    crate::theme::install_fonts(ui.ctx(), &w.app.ui.language);
                    fonts = true;
                    return;
                }
                let builder = if w.sizing { UiBuilder::new().sizing_pass() } else { UiBuilder::new() };
                ui.scope_builder(builder, |ui| {
                    ui.add_enabled_ui(w.enabled, |ui| {
                        w.controls = record(ui, egui::Id::unique("scripts-shelf-workflow"), |ui| {
                            if w.real_parent {
                                crate::dock::panel_body(&mut w.app, ui, "scripts");
                            } else {
                                scripts(&mut w.app, ui);
                            }
                        })
                        .1;
                    });
                });
            },
            Window { app, controls: None, enabled: true, sizing: false, real_parent: parent, scroll_viewport: None },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 4);
        h
    }
    fn app() -> DesignApp {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.ui.scripts = vec![("Duplicate".into(), one()), ("Duplicate".into(), two())];
        app
    }
    fn one() -> String {
        format!("# {}\nframe.create {{\"rect\":[10,10,40,40]}}", "shared complete source prefix ".repeat(4))
    }
    fn two() -> String {
        format!("{}\nframe.create {{\"rect\":[60,10,90,40]}}", one())
    }
    type Mark = (Arc<designcraft_doc::Document>, String, (usize, usize));
    fn mark(h: &Harness<'_, Window>) -> Mark {
        let st = h.state().app.session.active().unwrap();
        (
            st.doc.clone(),
            format!("{:?}", (st.uid, st.identity_epoch, &st.selection.items, &st.selection.text, &st.selection.cells)),
            (st.history.undo.len(), st.history.redo.len()),
        )
    }
    fn unchanged(h: &Harness<'_, Window>, before: &Mark) {
        let now = mark(h);
        assert_eq!(now.0.as_ref(), before.0.as_ref());
        assert_eq!(now.1, before.1);
        assert_eq!(now.2, before.2);
    }
    fn count(h: &Harness<'_, Window>) -> usize {
        h.state().app.session.active().unwrap().doc.spreads.iter().map(|s| s.items.len()).sum()
    }
    fn runs(h: &Harness<'_, Window>, start: usize) -> Vec<serde_json::Value> {
        h.state().app.session.journal[start..].iter().filter(|(id, _)| id == "script.run").map(|(_, p)| p.clone()).collect()
    }
    fn second_row(h: &Harness<'_, Window>) -> egui::Pos2 {
        let rows: Vec<_> = h.get_all_by_label("Duplicate").collect();
        assert_eq!(rows.len(), 2, "the unchanged native shelf has two genuinely duplicate names");
        rows[1].rect().center()
    }

    #[test]
    fn scripts_new_edit_unbounded_plain_strings_escape_and_ui_persistence_keep_document_history() {
        let mut h = harness_with_original_glyphs(app(), true, 340.0, OriginalScriptGlyphs::UnboundedName);
        let before = mark(&h);
        let original = h.state().app.ui.scripts.clone();
        let start = h.state().app.session.journal.len();
        click(&mut h, "New");
        assert_eq!(h.state().app.ui.scripts.len(), 3);
        assert_eq!(&h.state().app.ui.scripts[..2], original.as_slice());
        assert_eq!(h.state().app.ui.scripts[2], ("Script 3".into(), "# command.id {json} per line\n".into()));
        let full_name = format!("नाम & وصف {}", "長".repeat(1100));
        edit(&mut h, "Name", &full_name);
        assert_eq!(h.state().app.ui.scripts[2].0, full_name, "plain edits write through before blur");
        key(&mut h, Key::Escape);
        assert_eq!(h.state().app.ui.scripts[2].0, full_name);
        let text = format!("# {}\n{}\n", "語".repeat(1100), two());
        edit(&mut h, "Scripts", &text);
        assert_eq!(h.state().app.ui.scripts[2].1, text);
        key(&mut h, Key::Escape);
        assert_eq!(h.state().app.ui.scripts[2].1, text);
        let saved = serde_json::to_vec(&h.state().app.ui).unwrap();
        let restored: crate::UiState = serde_json::from_slice(&saved).unwrap();
        assert_eq!(restored.scripts, h.state().app.ui.scripts);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
    }

    #[test]
    fn scripts_real_parent_pointer_runs_exact_full_body_once_with_one_undo_and_redo() {
        let mut a = app();
        a.ui.scripts[0].1 = two();
        let mut h = harness(a, true, 340.0);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        click(&mut h, "Run");
        assert_eq!(runs(&h, start), vec![json!({"text":two()})]);
        assert_eq!(count(&h), 2);
        assert_eq!(mark(&h).2, (before.2.0 + 1, 0));
        assert!(h.state().app.ui.status.contains("Duplicate") && h.state().app.ui.status.contains('2'));
        let after = mark(&h).0;
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 2);
        assert_eq!(mark(&h).0.as_ref(), before.0.as_ref());
        h.state_mut().app.run("edit.redo", json!({})).unwrap();
        idle(&mut h, 2);
        assert_eq!(mark(&h).0.as_ref(), after.as_ref());
        let journal = h.state().app.session.journal.len();
        idle(&mut h, 4);
        assert_eq!(h.state().app.session.journal.len(), journal);
        assert_eq!(count(&h), 2);
    }

    #[test]
    fn scripts_natural_keyboard_space_and_enter_each_run_only_one_exact_script() {
        for activation in [Key::Space, Key::Enter] {
            let mut h = harness(app(), false, 420.0);
            let before = mark(&h);
            let start = h.state().app.session.journal.len();
            tab_to(&mut h, "Run");
            key(&mut h, activation);
            idle(&mut h, 2);
            assert_eq!(runs(&h, start), vec![json!({"text":one()})]);
            assert_eq!(count(&h), 1);
            assert_eq!(mark(&h).2, (before.2.0 + 1, 0));
            let n = h.state().app.session.journal.len();
            idle(&mut h, 3);
            assert_eq!(h.state().app.session.journal.len(), n);
        }
    }

    #[test]
    fn scripts_duplicate_native_row_selection_and_original_double_click_run_the_exact_slot() {
        let mut h = harness(app(), false, 420.0);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        let pos = second_row(&h);
        click_at(&mut h, pos);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        click(&mut h, "Run");
        assert_eq!(runs(&h, start), vec![json!({"text":two()})]);
        assert_eq!(count(&h), 2);
        let mut double = harness_with_step_dt(app(), false, 420.0, Some(1.0 / 60.0));
        let start = double.state().app.session.journal.len();
        let pos = second_row(&double);
        click_at(&mut double, pos);
        click_at(&mut double, pos);
        assert_eq!(runs(&double, start), vec![json!({"text":two()})]);
        assert_eq!(count(&double), 2);
    }

    #[test]
    fn scripts_delete_only_selected_slot_and_empty_shelf_disabled_actions_preserve_domain() {
        let mut h = harness(app(), true, 340.0);
        let before = mark(&h);
        let original = h.state().app.ui.scripts.clone();
        let start = h.state().app.session.journal.len();
        let pos = second_row(&h);
        click_at(&mut h, pos);
        click(&mut h, "Delete");
        assert_eq!(h.state().app.ui.scripts, vec![original[0].clone()]);
        click(&mut h, "Delete");
        assert!(h.state().app.ui.scripts.is_empty());
        for caption in ["Run", "Delete"] {
            assert!(element(&h, caption, "Button").facts.as_ref().unwrap().disabled);
        }
        assert_eq!(h.query_all_by_role(egui::accesskit::Role::TextInput).count(), 0);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        let e = element(&h, "Run", "Button");
        click_at(&mut h, e.rect.center());
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        click(&mut h, "New");
        assert_eq!(h.state().app.ui.scripts[0].0, "Script 1");
        unchanged(&h, &before);
    }

    #[test]
    fn scripts_load_uses_real_answered_app_bound_picker_and_host_reader_selecting_complete_utf8_source() {
        use crate::app::file_dialogs::testing::answer_with;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("مخطط & Script.txt");
        let body = format!("# {}\n{}", "字".repeat(1100), two());
        std::fs::write(&path, body.as_bytes()).unwrap();
        let mut a = app();
        a.services.read = Some(Box::new(|p| std::fs::read(p).map_err(|e| e.to_string())));
        a.answer_dialogs(answer_with(Some(path.to_string_lossy().into_owned())));
        let mut h = harness_with_original_glyphs(a, true, 340.0, OriginalScriptGlyphs::LoadedUtf8(path.to_string_lossy().into_owned()));
        let before = mark(&h);
        let old = h.state().app.ui.scripts.clone();
        let start = h.state().app.session.journal.len();
        click(&mut h, "Load…");
        assert_eq!(h.state().app.file_dialogs.queued(), 1);
        assert_eq!(h.state().app.ui.scripts, old);
        h.state_mut().app.settle_dialogs();
        idle(&mut h, 2);
        assert!(!h.state().app.file_dialogs_pending());
        assert_eq!(&h.state().app.ui.scripts[..2], old.as_slice());
        assert_eq!(h.state().app.ui.scripts[2], ("مخطط & Script".into(), body.clone()));
        assert_eq!(h.get_by_role_and_label(egui::accesskit::Role::TextInput, &label(&h, "Name")).value().as_deref(), Some("مخطط & Script"));
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        click(&mut h, "Run");
        assert_eq!(runs(&h, start), vec![json!({"text":body})]);
        assert_eq!(count(&h), 2);
    }

    #[test]
    fn scripts_canceled_unavailable_missing_and_non_utf8_loads_leave_model_and_history_exact() {
        use crate::app::file_dialogs::testing::answer_with;
        for mode in 0..4 {
            let mut a = app();
            a.services.read = Some(Box::new(move |_| if mode == 3 { Ok(vec![0xff]) } else { Err("reader unavailable".into()) }));
            if mode == 1 {
                a.answer_dialogs(|_| craft_dialogs::Answer::Unavailable("picker unavailable".into()));
            } else {
                a.answer_dialogs(answer_with((mode != 0).then(|| "Unavailable.script".to_owned())));
            }
            let mut h = harness(a, false, 420.0);
            let before = mark(&h);
            let old = h.state().app.ui.scripts.clone();
            let start = h.state().app.session.journal.len();
            click(&mut h, "Load…");
            h.state_mut().app.settle_dialogs();
            idle(&mut h, 2);
            assert!(!h.state().app.file_dialogs_pending());
            assert_eq!(h.state().app.ui.scripts, old);
            unchanged(&h, &before);
            assert_eq!(h.state().app.session.journal.len(), start);
            if mode > 0 {
                assert!(!h.state().app.ui.status.is_empty());
            }
        }
    }

    #[test]
    fn scripts_real_failed_prefix_rolls_back_document_selection_and_history_without_rewriting_the_script() {
        let mut a = app();
        let text = format!("{}\nnope.command", one());
        a.ui.scripts[0].1 = text.clone();
        let mut h = harness(a, true, 340.0);
        let before = mark(&h);
        let shelf = h.state().app.ui.scripts.clone();
        click(&mut h, "Run");
        unchanged(&h, &before);
        assert_eq!(h.state().app.ui.scripts, shelf);
        assert!(h.state().app.ui.status.contains("step 1") && h.state().app.ui.status.contains("nope.command"));
        let journal = h.state().app.session.journal.len();
        idle(&mut h, 4);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), journal);
    }

    #[test]
    fn scripts_disabled_parent_and_sdk_sizing_retire_input_and_accept_a_fresh_run() {
        let mut h = harness(app(), true, 340.0);
        let e = element(&h, "Run", "Button");
        event(&mut h, Event::PointerMoved(e.rect.center()));
        pointer(&mut h, e.rect.center(), true);
        h.state_mut().enabled = false;
        idle(&mut h, 2);
        let before = mark(&h);
        let shelf = h.state().app.ui.scripts.clone();
        let start = h.state().app.session.journal.len();
        assert!(element(&h, "Run", "Button").facts.as_ref().unwrap().disabled);
        pointer(&mut h, e.rect.center(), false);
        key(&mut h, Key::Space);
        key(&mut h, Key::Enter);
        unchanged(&h, &before);
        assert_eq!(h.state().app.ui.scripts, shelf);
        assert_eq!(h.state().app.session.journal.len(), start);
        h.state_mut().enabled = true;
        idle(&mut h, 2);
        h.state_mut().sizing = true;
        key(&mut h, Key::Enter);
        idle(&mut h, 2);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        h.state_mut().sizing = false;
        idle(&mut h, 2);
        click(&mut h, "Run");
        assert_eq!(count(&h), 1);
        assert_eq!(runs(&h, start), vec![json!({"text":one()})]);
    }

    #[test]
    fn scripts_held_run_cannot_follow_selected_body_full_content_or_document_selection_changes() {
        for change in 0..3 {
            let mut h = harness(app(), false, 420.0);
            let e = element(&h, "Run", "Button");
            event(&mut h, Event::PointerMoved(e.rect.center()));
            pointer(&mut h, e.rect.center(), true);
            match change {
                0 => h.state_mut().app.ui.scripts[0].1 = two(),
                1 => {
                    let ctx = h.ctx.clone();
                    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("scripts_sel"), 1usize));
                }
                _ => {
                    h.state_mut().app.run("frame.create", json!({"rect":[120,10,150,40]})).unwrap();
                }
            }
            idle(&mut h, 2);
            let before = mark(&h);
            let start = h.state().app.session.journal.len();
            assert_ne!(element(&h, "Run", "Button").id, e.id);
            pointer(&mut h, e.rect.center(), false);
            idle(&mut h, 2);
            unchanged(&h, &before);
            assert_eq!(h.state().app.session.journal.len(), start);
            click(&mut h, "Run");
            assert_eq!(runs(&h, start).len(), 1);
        }
    }

    #[test]
    fn scripts_held_run_rejects_recreated_document_with_same_uid_and_constructor_owned_new_epoch() {
        let mut h = harness(app(), false, 420.0);
        let e = element(&h, "Run", "Button");
        let uid = h.state().app.session.active().unwrap().uid;
        let epoch = h.state().app.session.active().unwrap().identity_epoch;
        let doc = h.state().app.session.active().unwrap().doc.as_ref().clone();
        event(&mut h, Event::PointerMoved(e.rect.center()));
        pointer(&mut h, e.rect.center(), true);
        let mut replacement = designcraft_engine::DocState::new(doc, None);
        assert_ne!(replacement.identity_epoch, epoch);
        replacement.uid = uid;
        *h.state_mut().app.session.active_mut().unwrap() = replacement;
        idle(&mut h, 2);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        assert_ne!(element(&h, "Run", "Button").id, e.id);
        pointer(&mut h, e.rect.center(), false);
        idle(&mut h, 2);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        click(&mut h, "Run");
        assert_eq!(runs(&h, start), vec![json!({"text":one()})]);
        assert_eq!(count(&h), 1);
    }

    #[test]
    fn scripts_german_arabic_parent_names_and_document_save_reopen_preserve_the_persisted_shelf() {
        for language in ["de", "ar"] {
            let mut a = app();
            a.ui.language = language.into();
            let mut h = harness_with_original_glyphs(a, true, 340.0, OriginalScriptGlyphs::LocalizedNames);
            for caption in ["Run", "New", "Load…", "Delete"] {
                element(&h, caption, "Button");
            }
            tab_to(&mut h, "Run");
            key(&mut h, Key::Space);
            idle(&mut h, 2);
            assert_eq!(count(&h), 1);
            edit(&mut h, "Name", "नाम & وصف");
            key(&mut h, Key::Escape);
            let shelf = h.state().app.ui.scripts.clone();
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("Script & نص.designcraft");
            let expected = mark(&h).0;
            h.state_mut().app.run("file.saveAs", json!({"path":path})).unwrap();
            h.state_mut().app.run("file.open", json!({"path":path})).unwrap();
            idle(&mut h, 2);
            assert!(path.is_file());
            assert_eq!(h.state().app.session.active().unwrap().doc.spreads, expected.spreads);
            assert_eq!(h.state().app.ui.scripts, shelf);
            let restored: crate::UiState = serde_json::from_slice(&serde_json::to_vec(&h.state().app.ui).unwrap()).unwrap();
            assert_eq!(restored.scripts, shelf);
        }
    }

    #[test]
    fn scripts_sdk_and_native_code_editors_keep_tab_shift_tab_and_multiline_text_without_running() {
        let mut h = harness(app(), false, 420.0);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        edit(&mut h, "Scripts", "\t# line");
        assert_eq!(h.state().app.ui.scripts[0].1, "\t# line");
        key_mod(&mut h, Key::Tab, Modifiers { shift: true, ..Modifiers::NONE });
        assert_eq!(h.state().app.ui.scripts[0].1, "# line");
        key(&mut h, Key::Home);
        key(&mut h, Key::Tab);
        assert_eq!(h.state().app.ui.scripts[0].1, "\t# line");
        key(&mut h, Key::End);
        key(&mut h, Key::Enter);
        event(&mut h, Event::Text("# two".into()));
        assert_eq!(h.state().app.ui.scripts[0].1, "\t# line\n# two");
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
    }
}

#[cfg(test)]
mod book_update_tests {
    use super::*;

    /// A book in `book/` with one chapter beside it and one in `elsewhere/`, and the two files.
    fn book_with_a_chapter_elsewhere(root: &std::path::Path) -> (DesignApp, std::path::PathBuf, std::path::PathBuf) {
        let (inside, elsewhere) = (root.join("book"), root.join("elsewhere"));
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("book.new", json!({"path": inside.join("Guide.dcbook").to_string_lossy()})).unwrap();
        let (beside, mine) = (inside.join("ch1.designcraft"), elsewhere.join("mine.designcraft"));
        for path in [&beside, &mine] {
            app.run("file.new", json!({})).unwrap();
            app.run("file.saveAs", json!({"path": path.to_string_lossy()})).unwrap();
            app.run("book.add", json!({"path": path.to_string_lossy()})).unwrap();
            app.run("file.close", json!({})).unwrap();
        }
        app.run("book.save", json!({})).unwrap();
        (app, beside, mine)
    }

    /// The panel's Update Numbering and Synchronize ask before they rewrite a chapter outside the
    /// book's folder, and write only once the user says so (#1597; noted in review: a report that
    /// nothing reads protects nobody).
    #[test]
    fn a_book_update_asks_before_it_rewrites_a_chapter_elsewhere() {
        let root = tempfile::tempdir().unwrap();
        let (mut app, beside, mine) = book_with_a_chapter_elsewhere(root.path());
        let files = |a: &std::path::Path, b: &std::path::Path| (std::fs::read(a).unwrap(), std::fs::read(b).unwrap());
        let before = files(&beside, &mine);

        for command in ["book.paginate", "book.syncStyles"] {
            update_book(&mut app, command);
            let d = app.ui.dialog.clone().expect("the update asks first");
            assert!(crate::dialogs::framework::form(&d.id).is_some(), "the framework can show the warning");
            assert_eq!((d.id.as_str(), d.s("command")), ("bookOutsideFolder", command.to_string()));
            let named: Vec<String> = d.fields["chapters"].as_array().unwrap().iter().filter_map(|c| c.as_str().map(str::to_owned)).collect();
            assert_eq!(named.len(), 1, "{named:?}");
            assert!(named[0].ends_with("mine.designcraft"), "{named:?}");
            assert!(files(&beside, &mine) == before, "{command}: nothing is written while it asks");

            // Cancel: still nothing written.
            crate::dialogs::cancel(&mut app);
            assert!(app.ui.dialog.is_none());
            assert!(files(&beside, &mine) == before, "{command}: Cancel writes nothing");
        }

        // A changed target list must be presented again before anything is written.
        update_book(&mut app, "book.paginate");
        app.ui.dialog.as_mut().unwrap().fields.insert("chapters".into(), json!([]));
        assert!(crate::dialogs::confirm(&mut app).is_err());
        assert!(files(&beside, &mine) == before, "the old consent cannot authorize changed targets");
        assert!(app.ui.status.contains("changed"), "the refusal is shown, not dropped: {}", app.ui.status);

        // Consent was given for this book: another one opened meanwhile does not inherit it.
        update_book(&mut app, "book.paginate");
        let other = root.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        app.run("book.new", json!({"path": other.join("Other.dcbook").to_string_lossy()})).unwrap();
        assert!(crate::dialogs::confirm(&mut app).is_err());
        assert!(files(&beside, &mine) == before, "the dialog's consent belongs to the book it was shown for");
        app.run("book.open", json!({"path": root.path().join("book").join("Guide.dcbook").to_string_lossy()})).unwrap();

        // OK: the update runs, the chapter elsewhere included.
        update_book(&mut app, "book.paginate");
        crate::dialogs::confirm(&mut app).unwrap();
        assert_ne!(std::fs::read(&mine).unwrap(), before.1, "Update Anyway rewrote the chapter");

        // The dialog runs only the two updates, whatever its fields are made to say.
        update_book(&mut app, "book.syncStyles");
        if let Some(d) = app.ui.dialog.as_mut() {
            d.fields.insert("command".into(), json!("file.close"));
        }
        let e = crate::dialogs::confirm(&mut app).unwrap_err();
        assert!(e.contains("not a book update"), "{e}");
    }

    /// The book file as another session saves it, a different version for each `n`.
    fn saved_elsewhere(n: usize) -> Vec<u8> {
        serde_json::to_vec(&json!({"documents": [], "savedBy": n})).unwrap()
    }

    /// Replace covers the version of the book file it was asked about. A version saved while the question is open is
    /// asked about in turn, and what waits for the save runs once, after the last answer, or not at all.
    #[test]
    fn replace_the_book_file_covers_only_the_version_asked_about() {
        use craft_dialogs::{Answer, MessageResult};
        use std::{cell::RefCell, rc::Rc};
        #[derive(Clone, Copy, Debug)]
        enum Meanwhile {
            Nothing,
            Saved,
            Deleted,
            /// The version this session read is back.
            Restored,
        }
        use Meanwhile::{Deleted, Nothing, Restored, Saved};
        // What happens while each question is open, and whether the last one is answered Replace.
        for (questions, replace) in [
            (vec![Nothing], true),
            (vec![Nothing], false),
            (vec![Saved, Nothing], true),
            (vec![Saved, Nothing], false),
            (vec![Saved, Saved, Nothing], true),
            (vec![Deleted], true),
            (vec![Saved, Deleted], true),
            (vec![Restored], true),
        ] {
            let case = format!("{questions:?}, replace: {replace}");
            let root = tempfile::tempdir().unwrap();
            let (mut app, _, _) = book_with_a_chapter_elsewhere(root.path());
            let book = root.path().join("book").join("Guide.dcbook");
            let known = std::fs::read(&book).unwrap();
            app.run("book.syncOptions", json!({"swatches": false})).unwrap();
            std::fs::write(&book, saved_elsewhere(0)).unwrap();

            let asked_about = Rc::new(RefCell::new(Vec::new()));
            let (seen, file, all) = (asked_about.clone(), book.clone(), questions.clone());
            app.answer_dialogs(move |_| {
                let n = seen.borrow().len();
                seen.borrow_mut().push(std::fs::read(&file).unwrap());
                match all.get(n) {
                    Some(Saved) => std::fs::write(&file, saved_elsewhere(n + 1)).unwrap(),
                    Some(Deleted) => std::fs::remove_file(&file).unwrap(),
                    Some(Restored) => std::fs::write(&file, &known).unwrap(),
                    Some(Nothing) | None => {}
                }
                let last = n + 1 >= all.len();
                Answer::Message(if last && !replace { MessageResult::Cancel } else { MessageResult::Yes })
            });
            let ran = Rc::new(RefCell::new(0));
            let runs = ran.clone();
            let after: AfterSave = Box::new(move |app| {
                *runs.borrow_mut() += 1;
                close_book(app, false)
            });
            save_book(&mut app, None, Some(after)).unwrap();
            app.settle_dialogs();

            let expected: Vec<_> = (0..questions.len()).map(saved_elsewhere).collect();
            assert!(*asked_about.borrow() == expected, "{case}: each version was asked about once");
            assert_eq!(*ran.borrow(), usize::from(replace), "{case}: what waits for the save");
            assert_eq!(app.session.book.is_none(), replace, "{case}: Close Book ran after the save only");
            let on_disk = std::fs::read(&book).unwrap();
            if replace {
                let saved: serde_json::Value = serde_json::from_slice(&on_disk).unwrap();
                assert_eq!(saved["syncOptions"]["swatches"], false, "{case}: this session's book was saved");
            } else {
                assert!(on_disk == *expected.last().unwrap(), "{case}: Cancel keeps the file");
                assert!(app.session.book.as_ref().unwrap().modified, "{case}: the change is still unsaved");
            }
        }
    }

    /// The panel's updates refuse on a book file another session saved, in words for a person, and work again after
    /// Save Book and Replace. Update Anyway in the dialog about chapters elsewhere shows the refusal too.
    #[test]
    fn a_refused_book_update_names_the_buttons_that_help() {
        let root = tempfile::tempdir().unwrap();
        let (mut app, beside, mine) = book_with_a_chapter_elsewhere(root.path());
        let book = root.path().join("book").join("Guide.dcbook");
        let chapters = || (std::fs::read(&beside).unwrap(), std::fs::read(&mine).unwrap());
        let before = chapters();
        let explains = |app: &DesignApp, case: &str| {
            let status = &app.ui.status;
            assert!(status.contains("no document was updated") && status.contains("Save Book") && status.contains("Replace"), "{case}: {status}");
            assert!(!status.contains("book.") && !status.contains("overwrite"), "{case}: {status}");
        };
        std::fs::write(&book, saved_elsewhere(0)).unwrap();
        for command in ["book.paginate", "book.syncStyles"] {
            update_book(&mut app, command);
            crate::dialogs::confirm(&mut app).unwrap_err();
            explains(&app, command);
            assert!(chapters() == before, "{command}: nothing is written");
        }
        // With no chapter elsewhere the update runs without the dialog.
        app.run("book.remove", json!({"index": 1})).unwrap();
        for command in ["book.paginate", "book.syncStyles"] {
            app.ui.status.clear();
            update_book(&mut app, command);
            assert!(app.ui.dialog.is_none(), "{command}");
            explains(&app, command);
        }

        // A book file that can't be compared: another button helps, and the reason is kept.
        std::fs::remove_file(&book).unwrap();
        std::fs::create_dir(&book).unwrap();
        update_book(&mut app, "book.paginate");
        let status = &app.ui.status;
        assert!(status.contains("Save Book As…") && status.contains("not a regular file") && !status.contains("book."), "{status}");
        std::fs::remove_dir(&book).unwrap();
        std::fs::write(&book, saved_elsewhere(0)).unwrap();

        app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(None));
        save_book(&mut app, None, None).unwrap();
        app.settle_dialogs();
        app.ui.status.clear();
        update_book(&mut app, "book.paginate");
        assert_eq!(app.ui.status, "", "the update runs once this session's book is saved");
    }

    /// A book whose chapters are all beside it updates at once, without a question.
    #[test]
    fn a_tidy_book_updates_without_asking() {
        let root = tempfile::tempdir().unwrap();
        let inside = root.path().join("book");
        std::fs::create_dir_all(&inside).unwrap();
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("book.new", json!({"path": inside.join("Tidy.dcbook").to_string_lossy()})).unwrap();
        // A chapter before it, so this one has to move from page 1 to page 3: an update that changes nothing writes nothing.
        let first = inside.join("first.designcraft");
        app.run("file.new", json!({"pages": 2})).unwrap();
        app.run("file.saveAs", json!({"path": first.to_string_lossy()})).unwrap();
        app.run("book.add", json!({"path": first.to_string_lossy()})).unwrap();
        app.run("file.close", json!({})).unwrap();
        let only = inside.join("only.designcraft");
        app.run("file.new", json!({})).unwrap();
        app.run("file.saveAs", json!({"path": only.to_string_lossy()})).unwrap();
        app.run("book.add", json!({"path": only.to_string_lossy()})).unwrap();
        app.run("file.close", json!({})).unwrap();
        let before = std::fs::read(&only).unwrap();
        update_book(&mut app, "book.paginate");
        assert!(app.ui.dialog.is_none(), "nothing to ask about");
        assert_ne!(std::fs::read(&only).unwrap(), before, "and the update ran");
    }
}
