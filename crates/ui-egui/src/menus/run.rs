use super::export::{
    download_document, export_book_pdf, export_bytes, export_epub, export_idml, export_images, export_pdf, export_pdf_named, export_png,
    separations_view,
};
use super::invoke::guide_spread;
use super::state::{is_window_control, menu_enabled, window_control_available};
use super::tables::workspace_groups;
use super::tree::recent_label;
use super::{DesignApp, ScreenMode, Value, json};
use crate::app::file_dialogs::{Bound, with_path};
use crate::dialogs::preferences::Source;
use serde_json::Map;

/// A path the save dialog returned, with `ext` (the Save documents as format) added unless the name
/// already ends in `.idml` or `.designcraft`: "Brochure" and "Issue 3.1" save as "Brochure.idml"
/// and "Issue 3.1.idml". A name with one of those is kept as typed; its extension decides the
/// format (see `file.save`).
pub(crate) fn with_save_extension(path: &str, ext: &str) -> String {
    // Only the two save extensions count as typed: "Issue 3.1" is a name with a dot in it.
    let typed = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("idml") || e.eq_ignore_ascii_case(designcraft_engine::SaveFormat::Designcraft.extension()));
    if typed { path.to_string() } else { format!("{path}.{ext}") }
}

/// Type › Tabs: float the Tabs panel (placed above the selected text frame) or close it. It is a floating window of
/// the docking layout that never docks.
/// `app.printBooklet`: `file.printBooklet`'s options, with a `path` straight to that file, with
/// `print` straight to the printer, otherwise through the Print Booklet dialog (which the file's
/// options fill). The two ways out can't be combined, and an option the route doesn't carry is
/// refused, not dropped.
fn print_booklet_route(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    const DIALOG: [&str; 5] = ["path", "type", "spaceBetween", "paper", "orientation"];
    const PRINT: [&str; 9] = ["print", "printer", "copies", "collate", "duplex", "scaling", "grayscale", "driverOptions", "dryRun"];
    let keys: Vec<&str> = p.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
    if let Some(k) = keys.iter().find(|k| !DIALOG.contains(k) && !PRINT.contains(k)) {
        return Err(format!("app.printBooklet: unknown option `{k}`"));
    }
    let has_path = match p.get("path") {
        None | Some(Value::Null) => false,
        Some(Value::String(_)) => true,
        Some(v) => return Err(format!("app.printBooklet: `path` must be a string, not {v}")),
    };
    let print = match p.get("print") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(v) => return Err(format!("app.printBooklet: `print` must be a boolean, not {v}")),
    };
    if print && has_path {
        return Err("app.printBooklet: `path` and `print` can't be combined".into());
    }
    if print {
        return app.run("file.printBooklet", p.clone());
    }
    if let Some(k) = keys.iter().find(|k| PRINT.contains(k) && **k != "print") {
        return Err(format!("app.printBooklet: `{k}` is for printing: add `print: true`"));
    }
    if has_path { export_bytes(app, p, "pdf", "file.printBooklet") } else { crate::dialogs::open_print_booklet(app, p).map(|()| Value::Null) }
}

fn toggle_tabs_panel(app: &mut DesignApp) {
    if crate::panel_docking::floating_panels(app).iter().any(|p| p == "tabs") {
        if app.ui.hidden_panels != 0 {
            app.ui.hidden_panels = 0;
            app.ui.tabs_panel.snap_request = 2;
        } else {
            // Dock Panel closes a float-only panel: it has no dock place to go back to.
            let _ = crate::panel_docking::command(app, "window.panel.dock", &json!({"panel": "tabs"}));
        }
    } else {
        let at = app.canvas_rect.map_or(egui::pos2(300.0, 140.0), |r| r.min + egui::vec2(80.0, 60.0));
        let _ = crate::panel_docking::command(app, "window.panel.float", &json!({"panel": "tabs", "x": at.x, "y": at.y}));
        app.ui.tabs_panel.snap_request = 2;
    }
}

/// Is the file at `path` a workbook: by its name (`.xlsx`, `.xls`, `.ods`), or, for a name that says nothing about its
/// format, by its content, as the importer tells?
fn is_spreadsheet_path(app: &DesignApp, path: &str) -> bool {
    if designcraft_textimport::is_spreadsheet(path, &[]) {
        return true;
    }
    if craft_file_formats::detect(path, &[]).is_some() {
        return false;
    }
    app.services.read.as_ref().and_then(|read| read(path).ok()).is_some_and(|bytes| designcraft_textimport::is_spreadsheet(path, &bytes))
}

/// Opens Spreadsheet Import Options on the workbook at `path`, with the reference application's choices: the first
/// visible worksheet and its used range, a formatted table, 3 decimal places and the typographer's quotes preference.
/// A workbook `place.sheets` can't read gets the alert a failed File › Place gets.
fn spreadsheet_import_options(app: &mut DesignApp, path: &str) -> Result<Value, String> {
    let info = match app.run("place.sheets", json!({"path": path})) {
        Ok(v) => v,
        Err(e) => {
            let file = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().to_string());
            app.ui.dialog = Some(crate::dialogs::Dialog::new("alert", json!({"title": "Can't Place the File", "file": file, "message": e})));
            return Err(e);
        }
    };
    let sheets = info["sheets"].as_array().cloned().unwrap_or_default();
    let first = sheets.iter().find(|s| s["hidden"] != true).or(sheets.first());
    let sheet = first.and_then(|s| s["name"].as_str()).unwrap_or_default();
    let range = first.and_then(|s| s["usedRange"].as_str()).unwrap_or_default();
    let can_hidden = info["hiddenCells"] == true;
    let can_pictures = info["pictures"] == true;
    app.ui.dialog = Some(crate::dialogs::Dialog::new(
        "spreadsheetImportOptions",
        json!({
            "path": path,
            "format": info["format"],
            "sheets": sheets,
            "names": info["names"],
            "canFormat": info["formatting"] == true,
            "canPictures": can_pictures,
            "canHidden": can_hidden,
            "sheet": sheet,
            "range": range,
            // A format that can't tell hidden rows places them all, and the disabled box says so.
            "hidden": !can_hidden,
            "table": designcraft_doc::SheetTable::Formatted.name(),
            "tableStyle": designcraft_doc::BASIC_TABLE,
            "align": designcraft_doc::SheetAlign::Current.name(),
            "pictures": can_pictures,
            "decimals": 3,
            "quotes": app.session.prefs.typographers_quotes,
        }),
    ));
    // The workbook places into the document active now; OK in another one is refused.
    if let Some(d) = app.ui.dialog.as_mut() {
        d.document = app.session.active().map(|st| (st.uid, st.identity_epoch));
    }
    Ok(Value::Null)
}

/// Asks for a file to open for `purpose`, then runs the UI command `id` again with `p` and the
/// chosen file under `key`.
#[track_caller]
fn rerun_with_path(app: &mut DesignApp, purpose: &str, id: &str, p: &Value, key: &'static str) -> Result<Value, String> {
    let (id, p) = (id.to_string(), p.clone());
    app.ask_open(purpose, Bound::Document, move |app, path| run_ui(app, &id, &with_path(&p, key, path)).unwrap_or(Ok(Value::Null)))
}

/// What runs once a save has happened (or was cancelled: it checks the document's state).
pub(crate) type After = Box<dyn FnOnce(&mut DesignApp) -> Result<Value, String>>;

/// The answer to "IDML can't keep all of this document".
pub(crate) enum LossyAnswer {
    /// Save as IDML all the same (also the answer when there is nothing to lose).
    SaveAnyway,
    /// Save in DesignCraft's own format instead, which keeps everything.
    SaveAsDesigncraft,
    Cancel,
}

/// The continuation of a save waiting for the IDML loss question.
pub(crate) type LossySave = Box<dyn FnOnce(&mut DesignApp, LossyAnswer) -> Result<Value, String>>;

/// A save as IDML (`idml`) that would lose part of the active document (editorial notes,
/// endnotes, hyphenation exceptions, broken cell style links, stored output settings, removed words,
/// Compose Using: `file.idmlLosses`) asks first, and `then` runs with the answer once it is given.
/// Otherwise `then` runs now, as Save Anyway: there is nothing to lose, or the losses were
/// accepted for this document with Don't ask again (this session only). The engine refuses such
/// a save without `allowLoss`, so nothing is lost without this question (CodeRabbit on #1105).
pub(super) fn guard_idml_loss(
    app: &mut DesignApp,
    idml: bool,
    then: impl FnOnce(&mut DesignApp, LossyAnswer) -> Result<Value, String> + 'static,
) -> Result<Value, String> {
    let uid = app.session.active().map(|d| d.uid);
    if idml && !uid.is_some_and(|uid| app.idml_loss_accepted.contains(&uid)) {
        let mut lost = app.run("file.idmlLosses", json!({}))?;
        let count = |k: &str| lost.get(k).and_then(Value::as_u64).unwrap_or(0);
        let flag = |k: &str| lost.get(k).and_then(Value::as_bool).unwrap_or(false);
        if ["editorialNotes", "endnotes", "hyphenationExceptions", "brokenCellLinks", "outputSettings", "inkSettings", "removedWords"]
            .into_iter()
            .any(|k| count(k) > 0)
            || flag("colorProfiles")
            || flag("composeUsing")
        {
            lost["uid"] = json!(uid);
            lost["dontAskAgain"] = json!(false);
            app.ui.dialog = Some(crate::dialogs::Dialog::new("idmlLoss", lost));
            app.lossy_save = Some(Box::new(move |app, answer| {
                if !matches!(&answer, LossyAnswer::Cancel) {
                    let index =
                        app.session.documents().iter().position(|document| Some(document.uid) == uid).ok_or("The document to save is closed")?;
                    app.run("file.activate", json!({"index": index}))?;
                }
                then(app, answer)
            }));
            return Ok(Value::Null);
        }
    }
    then(app, LossyAnswer::SaveAnyway)
}

/// The one character the text selection holds, unless it is a private-use story marker (an anchored object, a variable,
/// a footnote reference): Load Selected Glyph In Find loads it.
pub(crate) fn selected_glyph_char(app: &DesignApp) -> Option<char> {
    let st = app.session.active()?;
    let t = st.selection.text?;
    let story = st.doc.text_story(t.story, t.cell)?;
    let text = story.slice(t.range());
    let mut chars = text.chars();
    let c = chars.next()?;
    let private_use = matches!(u32::from(c), 0xE000..=0xF8FF | 0xF0000..=0xFFFFD | 0x100000..=0x10FFFD);
    (chars.next().is_none() && !private_use).then_some(c)
}

/// The Find Glyph `app.loadGlyphInFind` fills: the `char`, `family` and `style` it is given (the Glyphs panel's cell),
/// or else the selected character in the font family and style it is set in.
fn load_glyph(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    if let Some(c) = p.get("char").and_then(Value::as_str) {
        let text = |k: &str| p.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
        let (Some(family), Some(style)) = (text("family"), text("style")) else {
            return Err("give the glyph's font `family` and `style` with its `char`".into());
        };
        if c.chars().count() != 1 {
            return Err("`char` is one character".into());
        }
        return Ok(json!({"family": family, "style": style, "char": c}));
    }
    let Some(c) = selected_glyph_char(app) else {
        return Err("select one character to load it in Find".into());
    };
    let attrs = crate::panels::text_attrs(app).unwrap_or(Value::Null);
    let font = |k: &str| attrs["chars"][k].as_str().unwrap_or("").to_owned();
    Ok(json!({"family": font("fontFamily"), "style": font("fontStyle"), "char": c.to_string()}))
}

/// Whether a save to `path` writes IDML.
fn is_idml_path(path: &str) -> bool {
    designcraft_engine::SaveFormat::of_path(path) == designcraft_engine::SaveFormat::Idml
}

/// A native save failure needs to stay visible even if another action changes the status line.
fn run_native_save(app: &mut DesignApp, command: &str, params: Value) -> Result<Value, String> {
    let result = app.run(command, params);
    // Quit owns its confirmation and retry flow. Its error stays in the status line.
    if let Err(error) = &result
        && app.quitting.is_none()
    {
        if app.ui.dialog.as_ref().is_some_and(|dialog| dialog.id == "findChange") {
            app.session.reset_find_scope();
        }
        let document = app.session.active().map(|active| active.doc.title.as_str()).unwrap_or_default();
        app.ui.dialog = Some(crate::dialogs::Dialog::new("alert", json!({"title": "Can't Save the File", "file": document, "message": error})));
    }
    result
}

/// File › Save As: asks where (suggesting the `ext` format), saves there, then runs `after`.
#[track_caller]
fn save_as_dialog(app: &mut DesignApp, ext: &str, after: After) -> Result<Value, String> {
    let name = app.session.active().map(|d| format!("{}.{ext}", d.doc.title)).unwrap_or_default();
    app.ask_save(&name, Bound::Document, move |app, path| save_as_checked(app, path, after))
}

/// Save As to `path`, asking first when that is an IDML save that would lose content.
fn save_as_checked(app: &mut DesignApp, path: String, after: After) -> Result<Value, String> {
    guard_idml_loss(app, is_idml_path(&path), move |app, answer| match answer {
        LossyAnswer::SaveAnyway => save_when_checked(app, move |app| {
            run_native_save(app, "file.saveAs", json!({"path": path, "allowLoss": true}))?;
            after(app)
        }),
        LossyAnswer::SaveAsDesigncraft => save_as_dialog(app, designcraft_engine::SaveFormat::Designcraft.extension(), after),
        LossyAnswer::Cancel => after(app),
    })
}

/// Save the active document to its own file, asking first when that is an IDML file and the save
/// would lose content.
fn save_to_own_file(app: &mut DesignApp, after: After) -> Result<Value, String> {
    let idml = app.session.active().and_then(|d| d.path.as_deref()).is_some_and(is_idml_path);
    guard_idml_loss(app, idml, move |app, answer| match answer {
        LossyAnswer::SaveAnyway => save_when_checked(app, move |app| {
            run_native_save(app, "file.save", json!({"allowLoss": true}))?;
            after(app)
        }),
        LossyAnswer::SaveAsDesigncraft => save_as_dialog(app, designcraft_engine::SaveFormat::Designcraft.extension(), after),
        LossyAnswer::Cancel => after(app),
    })
}

/// Save a Copy to `path`, asking first when that is an IDML save that would lose content.
fn save_copy_checked(app: &mut DesignApp, path: String) -> Result<Value, String> {
    guard_idml_loss(app, is_idml_path(&path), move |app, answer| match answer {
        LossyAnswer::SaveAnyway => {
            save_when_checked(app, move |app| run_native_save(app, "file.saveACopy", json!({"path": path, "allowLoss": true})))
        }
        LossyAnswer::SaveAsDesigncraft => {
            let ext = designcraft_engine::SaveFormat::Designcraft.extension();
            let name = app.session.active().map(|d| format!("{} copy.{ext}", d.doc.title)).unwrap_or_default();
            app.ask_save(&name, Bound::Document, save_copy_checked)
        }
        LossyAnswer::Cancel => Ok(Value::Null),
    })
}

/// The IDML loss question was answered: run the save that was waiting for it.
pub(crate) fn answer_idml_loss(app: &mut DesignApp, answer: LossyAnswer) -> Result<Value, String> {
    match app.lossy_save.take() {
        Some(then) => then(app, answer),
        None => Ok(Value::Null),
    }
}

/// Run `save` (a save of the active document) now, or, while the open-time checks of its linked
/// files run, once they are done ([`DesignApp::run_waiting_save`]): a document saved before
/// linked storage then writes the links the checks confirm in its first save, not a copy of every
/// image. The status line counts the files left; Esc saves at once. A later save replaces one
/// still waiting.
pub(crate) fn save_when_checked(app: &mut DesignApp, save: impl FnOnce(&mut DesignApp) -> Result<Value, String> + 'static) -> Result<Value, String> {
    let Some(st) = app.session.active().filter(|st| st.links.checking()) else { return save(app) };
    let (uid, remaining) = (st.uid, st.links.remaining());
    // An agent's save (its request, or a shortcut it queued) stays inside its folders when it runs later.
    let roots = designcraft_engine::file_access::current();
    app.waiting_save = Some(crate::WaitingSave { uid, roots, save: Box::new(save) });
    app.show_save_wait(remaining);
    Ok(json!({"waiting": true}))
}

/// Save the active document (a download in a browser; Save As for one never saved), then run
/// `after` once it is written. A save dialog answers on a later frame; Cancel runs nothing.
#[track_caller]
pub(crate) fn save_then(app: &mut DesignApp, after: impl FnOnce(&mut DesignApp) -> Result<Value, String> + 'static) -> Result<Value, String> {
    if app.services.download.is_some() {
        return download_document(app, Box::new(after));
    }
    if app.session.active().is_some_and(|d| d.path.is_some()) {
        return save_to_own_file(app, Box::new(after));
    }
    let ext = app.session.prefs.save_format.extension();
    save_as_dialog(app, ext, Box::new(after))
}

/// `app.agentSettings`: the agent settings of Preferences › AI Agents.
#[cfg(not(target_arch = "wasm32"))]
fn agent_settings(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    // Agent folders in force: an agent's request, or input it queued (clicks through Preferences).
    // The agent settings choose those folders, so only the person changes them.
    if p.as_object().is_some_and(|p| !p.is_empty()) && designcraft_engine::file_access::current().is_some() {
        return Err("the agent settings choose the folders agents may use; only the person can change them, in Preferences › AI Agents".into());
    }
    match app.agents_mut() {
        Some(agents) => agents.command(p),
        None => Err("this window doesn't take agents: the ArtCraft Launcher lets agents into a Stable DesignCraft window".into()),
    }
}

#[cfg(target_arch = "wasm32")]
fn agent_settings(_: &mut DesignApp, _: &Value) -> Result<Value, String> {
    Err("agents work in the desktop app, not in the browser".into())
}

/// Run a UI command; `None` if `id` isn't one.
pub fn run_ui(app: &mut DesignApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    let was_find = app.ui.dialog.as_ref().is_some_and(|d| d.id == "findChange");
    let result = run_ui_inner(app, id, p);
    if was_find && app.ui.dialog.as_ref().is_none_or(|d| d.id != "findChange") {
        app.session.reset_find_scope();
    }
    result
}

fn run_ui_inner(app: &mut DesignApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    // A detached document belongs to the second window: activating it leaves the main window's
    // active document alone.
    if id == "file.activate"
        && let Some(index) = p.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok())
        && let Some(uid) = app.session.documents().get(index).map(|d| d.uid)
        && app.detached == Some(uid)
    {
        return Some(Ok(json!({"active": app.session.active_index(), "detached": true})));
    }
    if id == "app.agentSettings" {
        return Some(agent_settings(app, p));
    }
    if is_window_control(id) && !window_control_available(app, id) {
        return Some(Err("custom window controls are not available in this host".into()));
    }
    if let Some(result) = crate::panel_docking::command(app, id, p) {
        return Some(result);
    }
    if let Some(result) = crate::presets_dialog::command(app, id, p) {
        return Some(result);
    }
    run_ui_part1(app, id, p)
        .or_else(|| run_ui_part2(app, id, p))
        .or_else(|| run_ui_part3(app, id, p))
        .or_else(|| run_ui_part4(app, id, p))
        .or_else(|| run_ui_part5(app, id, p))
}

/// Toggle `b`, answering its new value.
fn flag(b: &mut bool) -> Result<Value, String> {
    *b = !*b;
    Ok(json!(*b))
}

/// Return the document detached in the second window to the main window's tab strip. When no
/// document was active in the main window, the returned document becomes active so its tab and
/// canvas are shown again.
fn reattach_detached(app: &mut DesignApp) {
    let Some(uid) = app.detached.take() else { return };
    app.end_second_ime_viewport();
    if app.session.active().is_none()
        && let Some(i) = app.session.documents().iter().position(|d| d.uid == uid)
    {
        app.session.set_active(i);
    }
}

/// `window.detachDocument`: host the document named by `uid` or `index` (default: the active
/// one) in the second window. The document stays open; when it was the main window's active
/// document, the next tab (else the previous) takes the active place, and none if none remain.
fn detach_document(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let index = {
        let docs = app.session.documents();
        match (p.get("uid").and_then(Value::as_u64), p.get("index").and_then(Value::as_u64)) {
            (Some(uid), _) => docs.iter().position(|d| d.uid == uid),
            (None, Some(i)) => usize::try_from(i).ok().filter(|&i| i < docs.len()),
            (None, None) => app.session.active_index(),
        }
    };
    let Some(index) = index else {
        let given = p.get("uid").is_some_and(|v| !v.is_null()) || p.get("index").is_some_and(|v| !v.is_null());
        return Err(if given {
            "window.detachDocument: no open document matches".into()
        } else {
            "window.detachDocument: no document is active".into()
        });
    };
    let Some(uid) = app.session.documents().get(index).map(|d| d.uid) else {
        return Err("window.detachDocument: no open document matches".into());
    };
    if app.second_window {
        app.end_second_ime_viewport();
        app.second_window = false;
        app.switch_pane(0);
        app.focus_pane = 0;
    }
    if app.split {
        app.split = false;
        app.switch_pane(0);
        app.focus_pane = 0;
    }
    if app.home_over == Some(uid) {
        app.home_over = None;
    }
    app.detached = Some(uid);
    if app.session.active_index() == Some(index) {
        let count = app.session.documents().len();
        if count <= 1 {
            app.session.clear_active();
        } else {
            let next = if index + 1 < count { index + 1 } else { index - 1 };
            app.session.set_active(next);
        }
    }
    Ok(json!(true))
}

/// `window.attachDocument`: return the detached document to the main window's tabs and make it
/// active; false when none was detached or it no longer exists.
fn attach_document(app: &mut DesignApp) -> Result<Value, String> {
    let Some(uid) = app.detached.take() else { return Ok(json!(false)) };
    app.end_second_ime_viewport();
    let Some(index) = app.session.documents().iter().position(|d| d.uid == uid) else {
        return Ok(json!(false));
    };
    app.session.set_active(index);
    Ok(json!(true))
}

/// One slice of the UI commands: `None` if `id` isn't one of them.
fn run_ui_part1(app: &mut DesignApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    Some(match id {
        "window.minimize" => {
            app.pending_window_commands.push(egui::ViewportCommand::Minimized(true));
            Ok(Value::Null)
        }
        "window.maximize" => {
            let on = p.get("on").and_then(Value::as_bool).unwrap_or(!app.window_maximized);
            app.pending_window_commands.push(egui::ViewportCommand::Maximized(on));
            Ok(json!(on))
        }
        "window.close" => {
            app.pending_window_commands.push(egui::ViewportCommand::Close);
            Ok(Value::Null)
        }
        "window.drag" => {
            app.pending_window_commands.push(egui::ViewportCommand::StartDrag);
            Ok(Value::Null)
        }
        "window.resize" => {
            let edge = match p.get("edge").and_then(Value::as_str) {
                Some("north") => egui::ResizeDirection::North,
                Some("south") => egui::ResizeDirection::South,
                Some("east") => egui::ResizeDirection::East,
                Some("west") => egui::ResizeDirection::West,
                Some("northEast") => egui::ResizeDirection::NorthEast,
                Some("southEast") => egui::ResizeDirection::SouthEast,
                Some("northWest") => egui::ResizeDirection::NorthWest,
                Some("southWest") => egui::ResizeDirection::SouthWest,
                _ => return Some(Err("invalid window resize edge".into())),
            };
            app.pending_window_commands.push(egui::ViewportCommand::BeginResize(edge));
            Ok(Value::Null)
        }
        "app.newDocumentDialog" => {
            app.ui.dialog = Some(crate::new_document::opening_dialog(app));
            Ok(Value::Null)
        }
        "app.openDialog" => match p.get("path").and_then(Value::as_str) {
            Some(path) => app.open_picked("open", path.to_string()),
            None => app.pick_and_open("open"),
        },
        // The desktop app looks beside the file it opens: Open… does it all there.
        "app.openPackageFolder" if app.services.pick_folder.is_none() => return run_ui(app, "app.openDialog", &json!({})),
        "app.openPackageFolder" => app.pick_folder("package"),
        "app.openRecent" => {
            let index = p.get("index").cloned().unwrap_or(Value::Null);
            let path = index.as_u64().and_then(|i| usize::try_from(i).ok()).and_then(|i| app.session.prefs.recent_files.get(i)).cloned();
            // Read in the background, a file still there opens as File › Open opens it;
            // `file.openRecent` explains a missing one.
            #[cfg(not(target_arch = "wasm32"))]
            if app.opens_in_background()
                && let Some(path) = path.as_ref().filter(|p| designcraft_engine::io::is_file(p))
            {
                return Some(app.open_document(path.clone()));
            }
            let name = path.as_deref().map(recent_label).unwrap_or_default();
            app.open_named_file("file.openRecent", json!({"index": index}), name)
        }
        "app.placeDialog" => match (p.get("path").and_then(Value::as_str), p.get("paths").and_then(Value::as_array)) {
            (Some(path), _) => app.open_picked("place", path.to_string()),
            // Several files, as chosen together in the dialog: in their order. One is placed as the
            // dialog places one (filling the selected frame). Every entry must be a path.
            (None, Some(paths)) => match paths.iter().map(|v| v.as_str().map(str::to_string)).collect::<Option<Vec<_>>>() {
                None => Err("app.placeDialog: every entry of paths must be a string".into()),
                Some(paths) => match <[String; 1]>::try_from(paths) {
                    Ok([path]) => app.open_picked("place", path),
                    Err(paths) => app.place_paths(paths).map(|()| Value::Null),
                },
            },
            (None, None) => app.pick_and_open("place"),
        },
        "app.contactSheetDialog" => {
            crate::dialogs::open_contact_sheet(app);
            Ok(Value::Null)
        }
        "app.placeWithOptions" => {
            // Word/RTF Import Options: style mapping and conflicts before the text lands; Spreadsheet
            // Import Options: the worksheet, cells and look of a workbook. Any other file is placed as
            // File › Place does, so a multi-page PDF asks which page.
            let Some(path) = p.get("path").and_then(Value::as_str) else { return Some(rerun_with_path(app, "place", id, p, "path")) };
            if is_spreadsheet_path(app, path) {
                return Some(spreadsheet_import_options(app, path));
            }
            if !matches!(craft_file_formats::detect(path, &[]), Some(craft_file_formats::Format::Docx | craft_file_formats::Format::Rtf)) {
                return Some(app.place_path(path, false));
            }
            let info = match app.run("place.styles", json!({"path": path})) {
                Ok(v) => v,
                Err(e) => return Some(Err(e)),
            };
            app.ui.dialog = Some(crate::dialogs::Dialog::new(
                "importOptions",
                json!({"path": path, "styles": info["paragraph"], "charStyles": info["character"], "conflicts": info["conflicts"], "styleConflicts": "useExisting", "removeStyles": false, "map": {}}),
            ));
            Ok(Value::Null)
        }
        "app.save" | "app.saveDialog" if app.services.download.is_some() => download_document(app, Box::new(|_| Ok(Value::Null))),
        "app.save" => {
            if app.session.active().is_some_and(|d| d.path.is_some()) {
                return Some(save_to_own_file(app, Box::new(|_| Ok(Value::Null))));
            }
            return run_ui(app, "app.saveDialog", p);
        }
        "app.saveDialog" => match p.get("path").and_then(Value::as_str) {
            Some(path) => save_as_checked(app, path.to_string(), Box::new(|_| Ok(Value::Null))),
            None => {
                let ext = app.session.prefs.save_format.extension();
                save_as_dialog(app, ext, Box::new(|_| Ok(Value::Null)))
            }
        },
        "app.quit" => {
            app.request_quit();
            Ok(Value::Null)
        }
        "app.saveCopyDialog" => match p.get("path").and_then(Value::as_str) {
            Some(path) => save_copy_checked(app, path.to_string()),
            None => {
                let ext = app.session.prefs.save_format.extension();
                let name = app.session.active().map(|d| format!("{} copy.{ext}", d.doc.title)).unwrap_or_default();
                app.ask_save(&name, Bound::Document, save_copy_checked)
            }
        },
        "app.exportBookPdf" => export_book_pdf(app, p),
        "app.exportPng" => export_png(app, p),
        // From the menu, the Export Images dialog first; with a path, straight to the files.
        "app.exportImages" if p.get("path").is_some() => export_images(app, p),
        "app.exportImages" => {
            crate::dialogs::open_image_export(app);
            Ok(Value::Null)
        }
        "app.exportIdml" => export_idml(app, p),
        // From the menu, EPUB Export Options first; with a path, straight to the file.
        "app.exportEpub" if p.get("path").is_some() => export_epub(app, p),
        "app.exportEpub" => {
            crate::dialogs::open_epub_export(app);
            Ok(Value::Null)
        }
        "app.exportInteractivePdf" => {
            let mut q = if p.is_object() { p.clone() } else { json!({}) };
            // Interactive PDF keeps transparency live unless a caller explicitly requests flattening.
            if let Some(o) = q.as_object_mut() {
                for (k, v) in [
                    ("pageLayout", json!("single")),
                    ("view", json!("fitPage")),
                    ("bookmarksPanel", json!(true)),
                    ("media", json!(true)),
                    ("flatten", json!(false)),
                ] {
                    o.entry(k).or_insert(v);
                }
            }
            // The interactive export keeps its own naming: it neither reads nor writes the name
            // a regular PDF export remembered (#2712).
            export_pdf_named(app, &q, false)
        }
        "app.exportFixedEpub" => export_bytes(app, p, "epub", "file.exportFixedEpub"),
        "app.exportHtml" => export_bytes(app, p, "html", "file.exportHtml"),
        "app.exportPptx" => export_bytes(app, p, "pptx", "file.exportPptx"),
        "app.exportXml" => export_bytes(app, p, "xml", "file.exportXml"),
        // From the menu, the Print Booklet options first; with a path, straight to the file; with
        // `print`, straight to the printer.
        "app.printBooklet" => print_booklet_route(app, p),
        "app.menus" => {
            app.ui.dialog = Some(crate::dialogs::Dialog::new("menus", json!({"query": ""})));
            Ok(Value::Null)
        }
        "app.cellOptionsTextDialog" => crate::dialogs::open_cell_options_at(app, p.get("tab").and_then(Value::as_str).unwrap_or("text")),
        "app.cellOptionsGraphicsDialog" => crate::dialogs::open_cell_options_at(app, p.get("tab").and_then(Value::as_str).unwrap_or("graphics")),
        "app.cellOptionsDialog" => crate::dialogs::open_cell_options_at(app, p.get("tab").and_then(Value::as_str).unwrap_or("strokesFills")),
        "app.cellOptionsRowsDialog" => crate::dialogs::open_cell_options_at(app, p.get("tab").and_then(Value::as_str).unwrap_or("rowsColumns")),
        "app.diagonalLinesDialog" => crate::dialogs::open_cell_options_at(app, p.get("tab").and_then(Value::as_str).unwrap_or("diagonalLines")),
        "app.alternatingFillsDialog" => crate::dialogs::open_alternating_fills(app),
        "app.alternatingRowStrokesDialog" => crate::dialogs::open_alternating_strokes(app, "rows"),
        "app.alternatingColumnStrokesDialog" => crate::dialogs::open_alternating_strokes(app, "columns"),
        "app.tableOptionsDialog" => crate::dialogs::open_table_options(app, p),
        "window.hideMenuItem" => {
            let Some(item) = p.get("item").and_then(Value::as_str) else { return Some(Err("missing item".into())) };
            let hide = p.get("hidden").and_then(Value::as_bool).unwrap_or(true);
            app.ui.hidden_menu_items.retain(|x| x != item);
            if hide {
                app.ui.hidden_menu_items.push(item.to_string());
            }
            app.ui.show_full_menus = false;
            Ok(Value::Null)
        }
        "app.placeAndLink" => {
            let target = app.session.active().and_then(|d| {
                let id = *d.selection.items.first()?;
                let it = d.doc.item(id)?;
                let loc = d.doc.find(id)?;
                Some((it.text_frame()?.story, it.bounds(), loc.spread))
            });
            let Some((sid, b, sr)) = target else { return Some(Err("select a text frame".into())) };
            Ok(app
                .run("story.placeAndLink", json!({"story": sid.0, "rect": [b.x0 + 24.0, b.y0 + 24.0, b.x1 + 24.0, b.y1 + 24.0], "spread": sr}))
                .unwrap_or(Value::Null))
        }
        "app.fittingOptions" => {
            let g = app.session.active().and_then(|d| d.selection.items.first().and_then(|id| d.doc.item(*id)).and_then(|it| it.graphic().cloned()));
            let Some(g) = g else { return Some(Err("select a frame with a placed graphic".into())) };
            let unit = app.session.active().map(|d| d.doc.settings.horizontal_units).unwrap_or(designcraft_geom::Unit::Picas);
            let fitting = serde_json::to_value(g.auto_fit).unwrap_or(json!("none"));
            let c = |v: f64| json!(designcraft_geom::format_measure(v, unit));
            let mut dialog = crate::dialogs::Dialog::new(
                "fittingOptions",
                json!({"autoFit": g.auto_fit != designcraft_doc::Fitting::None, "fitting": fitting, "align": g.fit_align,
                    "cropTop": c(g.crop[0]), "cropLeft": c(g.crop[1]), "cropBottom": c(g.crop[2]), "cropRight": c(g.crop[3])}),
            );
            dialog.unit = unit;
            dialog.vertical_unit = Some(unit);
            app.ui.dialog = Some(dialog);
            Ok(Value::Null)
        }
        "app.userDictionary" => {
            app.ui.dialog = Some(crate::dialogs::Dialog::new("userDictionary", json!({"word": ""})));
            Ok(Value::Null)
        }
        "app.qrCode" => {
            app.ui.dialog = Some(crate::dialogs::Dialog::new("qrCode", json!({})));
            Ok(Value::Null)
        }
        "app.exportText" => export_bytes(app, p, "rtf", "file.exportText"),
        "app.packageDialog" => {
            // Without a folder, the Package dialog: what the package carries, then the folder.
            let Some(dir) = p.get("dir").and_then(Value::as_str) else {
                return Some(crate::package_dialog::open(app).map(|()| Value::Null));
            };
            let r = app.run("file.package", json!({"dir": dir}));
            if let Ok(v) = &r {
                app.status(
                    crate::i18n::tr(&app.ui.language, "Packaged {count} files into {dir}")
                        .replace("{count}", &v["files"].as_array().map_or(0, |f| f.len()).to_string())
                        .replace("{dir}", v["dir"].as_str().unwrap_or("")),
                );
            }
            r
        }
        "app.language" => {
            let Some(v) = p.get("lang").and_then(Value::as_str) else { return Some(app.run("app.preferences", json!({}))) };
            if let Err(err) = crate::i18n::validate_language(v) {
                return Some(Err(err));
            }
            app.ui.language = v.to_string();
            Ok(json!(v))
        }
        "app.flattener" => {
            let v = p.get("preset").and_then(Value::as_str).unwrap_or("");
            if !["", "high", "medium", "low"].contains(&v) {
                return Some(Err(format!("unknown preset `{v}`")));
            }
            if app.ui.pdf_export.resolved_flatten(&app.ui.flattener) != v {
                app.ui.pdf_export.preset = "Custom".into();
            }
            app.ui.flattener = v.to_string();
            app.ui.pdf_export.flatten.clear();
            app.ui.pdf_export.flatten_chosen = false;
            Ok(json!(v))
        }
        "app.graphicCell" => match p.get("path").and_then(Value::as_str) {
            Some(path) => app.run("table.placeGraphic", json!({"path": path})),
            None => rerun_with_path(app, "place", id, p, "path"),
        },
        "effects.dialog" => crate::effects_dialog::open(app, p.get("page").and_then(Value::as_str).unwrap_or("transparency")).map(|()| Value::Null),
        "objectStyle.dialog" => match p.get("name").and_then(Value::as_str) {
            Some(n) => crate::object_style_dialog::open_edit(app, n).map(|()| Value::Null),
            None => {
                crate::object_style_dialog::open_new(app);
                Ok(Value::Null)
            }
        },
        "app.loadSwatches" => {
            if let Some(path) = p.get("path").and_then(Value::as_str) {
                return Some(app.run("swatch.load", json!({"path": path})));
            }
            let request = app.import_request("swatches");
            if let Some(open) = app.services.open_async.as_mut() {
                open(request);
                return Some(Ok(Value::Null));
            }
            app.ask_open("swatches", Bound::Document, |app, path| app.run("swatch.load", json!({"path": path})))
        }
        _ => return None,
    })
}

/// File › Export Layouts and Versions…: the dialog, on `layouts` when given.
fn open_export_batch(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    if app.session.active().is_none() {
        return Err("no document open".into());
    }
    let layouts = p.get("layouts").and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok());
    crate::export_batch_dialog::open(app, layouts, None);
    Ok(Value::Null)
}

/// Layout › Parent Options… (the parent selected in the Pages panel or shown, else the first) and
/// Layout › Alternate Layout Options… (the layout of the page in view).
fn open_layout_options(app: &mut DesignApp, id: &str) -> Result<Value, String> {
    let Some(st) = app.session.active() else { return Err("no document open".into()) };
    let doc = st.doc.clone();
    if id == "app.parentOptions" {
        let target = crate::panels::pages::target_parent(app, &doc).or_else(|| doc.parents.first().map(|p| p.id));
        let Some(target) = target else { return Err("the document has no parents".into()) };
        crate::panels::pages::open_parent_options(app, &doc, target);
    } else {
        let layouts = doc.layouts();
        let k = crate::panels::pages::layout_index(&layouts, crate::canvas::current_page(app).unwrap_or(0));
        crate::panels::pages::open_layout_options(app, &doc, &layouts, k);
    }
    Ok(Value::Null)
}

/// One slice of the UI commands: `None` if `id` isn't one of them.
fn run_ui_part2(app: &mut DesignApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    if let Some(r) = crate::dialogs::framework::style_forms::ui_command(app, id, p) {
        return Some(r);
    }
    Some(match id {
        "app.loadObjectStyles" => app.pick_styles("object"),
        "app.saveStyles" => app.save_styles(p),
        "app.loadParagraphStyles" => app.pick_styles("paragraph"),
        "app.loadCharacterStyles" => app.pick_styles("character"),
        "app.loadTextStyles" => app.pick_styles(""),
        "app.loadCellStyles" => app.pick_styles("cell"),
        "app.loadTableStyles" => app.pick_styles("table"),
        "app.loadTableAndCellStyles" => app.pick_styles("tableAndCell"),
        "app.saveSwatches" => {
            let Some(path) = p.get("path").and_then(Value::as_str).map(str::to_string) else {
                let p = p.clone();
                return Some(app.ask_save("Swatches.ase", Bound::Document, move |app, path| {
                    run_ui(app, "app.saveSwatches", &with_path(&p, "path", path)).unwrap_or(Ok(Value::Null))
                }));
            };
            let r = match app.run("swatch.save", json!({})) {
                Ok(r) => r,
                Err(e) => return Some(Err(e)),
            };
            let bytes = designcraft_engine::cmd::base64_decode(r["base64"].as_str().unwrap_or_default());
            match app.services.write.as_mut() {
                Some(w) => w(&path, &bytes).map(|_| json!({"path": path, "bytes": bytes.len()})),
                None => Err("no writer".into()),
            }
        }
        "app.storyEditor" => {
            let target = app.session.active().and_then(|st| {
                let story = p.get("story").and_then(Value::as_u64).map(designcraft_doc::StoryId).or_else(|| {
                    st.selection
                        .text
                        .map(|t| t.story)
                        .or_else(|| st.selection.items.iter().find_map(|i| st.doc.item(*i)?.text_frame().map(|t| t.story)))
                })?;
                Some(crate::story_editor::Target { doc: st.uid, story })
            });
            match target {
                Some(t) => {
                    app.story_editor = if app.story_editor == Some(t) { None } else { Some(t) };
                    crate::story_editor::follow_target(app);
                    let in_cell = app.session.active().and_then(|st| st.selection.text).filter(|s| s.story == t.story);
                    if app.story_editor == Some(t)
                        && let Some((cell, caret)) = in_cell.and_then(|s| Some((s.cell?, s.focus)))
                    {
                        crate::story_editor::reveal_cell(app, cell, caret);
                    }
                    Ok(Value::Null)
                }
                None => Err("select a text frame or place the cursor in text".into()),
            }
        }
        "app.storyEditorTable" => crate::story_editor::table_command(app, p),
        "app.findChange" => {
            app.session.reset_find_scope();
            app.ui.dialog = Some(crate::dialogs::Dialog::new("findChange", json!({})));
            Ok(Value::Null)
        }
        "app.loadGlyphInFind" => match load_glyph(app, p) {
            Ok(glyph) => {
                // An open Find/Change keeps what it holds and turns to its Glyph page; else it opens there.
                match app.ui.dialog.as_mut().filter(|d| d.id == "findChange") {
                    Some(d) => {
                        d.fields.insert("glyph".into(), glyph);
                        if d.set_field("mode", json!("glyph")) {
                            app.session.reset_find_scope();
                        }
                    }
                    None => {
                        app.session.reset_find_scope();
                        app.ui.dialog = Some(crate::dialogs::Dialog::new("findChange", json!({"mode": "glyph", "glyph": glyph})));
                    }
                }
                Ok(Value::Null)
            }
            Err(e) => Err(e),
        },
        "app.convertTextToTableDialog" => {
            if !menu_enabled(app, id) {
                return Some(Err("select the text to convert to a table".into()));
            }
            crate::dialogs::open_with_default_style(app, "convertTextToTable", p);
            Ok(Value::Null)
        }
        "app.convertTableToTextDialog" => {
            if !menu_enabled(app, id) {
                return Some(Err("place the insertion point in a table to convert it to text".into()));
            }
            app.ui.dialog = Some(crate::dialogs::Dialog::new("convertTableToText", p.clone()));
            Ok(Value::Null)
        }
        "app.insertTableDialog" => crate::dialogs::table_forms::open_insert_table(app, p),
        "app.createTableDialog" => crate::dialogs::table_forms::open_create_table(app, p),
        "app.rubyDialog" => {
            let Some(st) = app.session.active() else { return Some(Err("no document open".into())) };
            let cur = st.selection.text.and_then(|t| {
                let story = st.doc.text_story(t.story, t.cell)?;
                let at = if t.range().is_empty() { t.range().start } else { t.range().start + 1 };
                story.char_format_at(at).over.ruby.clone()
            });
            let cur = cur.unwrap_or_default();
            // The ruby settings the panes show: the selection's resolved character attributes.
            let base = crate::panels::text_attrs(app).and_then(|a| a.get("chars").cloned()).unwrap_or(Value::Null);
            app.ui.dialog = Some(crate::dialogs::Dialog::new("ruby", json!({"text": cur, "base": base})));
            Ok(Value::Null)
        }
        "app.paragraphRulesDialog" => {
            let Some(a) = crate::panels::text_attrs(app) else { return Some(Err("select text or a text frame".into())) };
            let rule = if p.get("rule").and_then(Value::as_str) == Some("ruleBelow") { "ruleBelow" } else { "ruleAbove" };
            let current = json!({"ruleAbove": a["para"]["ruleAbove"], "ruleBelow": a["para"]["ruleBelow"]});
            app.ui.dialog = Some(crate::dialogs::Dialog::new("paragraphRules", json!({"rule": rule, "current": current})));
            Ok(Value::Null)
        }
        "app.paragraphBordersDialog"
        | "app.spanColumnsDialog"
        | "app.bulletsNumberingDialog"
        | "app.keepOptionsDialog"
        | "app.nestedStylesDialog"
        | "app.grepStylesDialog" => {
            let Some(a) = crate::panels::text_attrs(app) else { return Some(Err("select text or a text frame".into())) };
            let section = match id {
                "app.spanColumnsDialog" => "span",
                "app.bulletsNumberingDialog" => "bullets",
                "app.keepOptionsDialog" => "keep",
                "app.nestedStylesDialog" => "nested",
                "app.grepStylesDialog" => "grep",
                _ if p.get("tab").and_then(Value::as_str) == Some("shading") => "shading",
                _ => "border",
            };
            let fields = json!({
                "section": section,
                "current": a["para"],
                "family": a["chars"]["fontFamily"],
                "style": a["chars"]["fontStyle"],
            });
            app.ui.dialog = Some(crate::dialogs::Dialog::new("paragraphLocal", fields));
            Ok(Value::Null)
        }
        "app.hyphenationDialog" => {
            let Some(a) = app.session.execute("type.selectionAttrs", &json!({"mixed": true})).ok().filter(|a| !a.is_null()) else {
                return Some(Err("select text or a text frame".into()));
            };
            let mixed: Vec<&str> = a["paraMixed"].as_array().map(|m| m.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            let current: serde_json::Map<String, Value> = crate::dialogs::HYPH_ATTRS
                .iter()
                .map(|k| (k.to_string(), if mixed.contains(k) { Value::Null } else { a["para"][*k].clone() }))
                .collect();
            app.ui.dialog = Some(crate::dialogs::Dialog::new("hyphenation", json!({"current": current})));
            Ok(Value::Null)
        }
        "app.justificationDialog" => {
            let Some(a) = app.session.execute("type.selectionAttrs", &json!({"mixed": true})).ok().filter(|a| !a.is_null()) else {
                return Some(Err("select text or a text frame".into()));
            };
            let mixed: Vec<&str> = a["paraMixed"].as_array().map(|m| m.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            let current: serde_json::Map<String, Value> = crate::dialogs::JUSTIFY_ATTRS
                .iter()
                .map(|k| (k.to_string(), if mixed.contains(k) { Value::Null } else { a["para"][*k].clone() }))
                .collect();
            app.ui.dialog = Some(crate::dialogs::Dialog::new("justification", json!({"current": current})));
            Ok(Value::Null)
        }
        "app.footnoteOptionsDialog" => {
            let Some(st) = app.session.active() else { return Some(Err("no document open".into())) };
            let o = serde_json::to_value(&st.doc.footnote_options).unwrap_or_default();
            app.ui.dialog = Some(crate::dialogs::Dialog::new("footnoteOptions", o));
            Ok(Value::Null)
        }
        "app.findFontDialog" => {
            if app.session.active().is_none() {
                return Some(Err("no document open".into()));
            }
            app.ui.dialog = Some(crate::dialogs::Dialog::new("findFont", json!({})));
            Ok(Value::Null)
        }
        "app.insertXrefDialog" => {
            if app.session.active().is_none_or(|d| d.selection.text.is_none()) {
                return Some(Err("place the insertion point in text to insert a cross-reference".into()));
            }
            app.ui.dialog = Some(crate::dialogs::Dialog::new("insertXref", json!({})));
            Ok(Value::Null)
        }
        "app.deleteAllGuides" => {
            let Some(spread) = guide_spread(app) else { return Some(Err("no document open".into())) };
            return Some(app.run("guide.deleteAll", json!({"spread": spread})));
        }
        "app.deletePage" | "app.duplicateSpread" => {
            let Some(st) = app.session.active() else { return Some(Err("no document open".into())) };
            let page = match crate::canvas::current_page(app) {
                Some(page) => page,
                None if !st.editing_parents => 0,
                None => return Some(Err("select a document page".into())),
            };
            let r = if id == "app.deletePage" {
                crate::dialogs::delete_pages(app, vec![page])
            } else {
                let spread = st.doc.page_loc(page).map_or(0, |l| l.0);
                app.run("layout.pages.duplicateSpread", json!({"spread": spread}))
            };
            return Some(r);
        }
        "app.exportBatch" => return Some(open_export_batch(app, p)),
        "app.parentOptions" | "app.alternateLayoutOptions" => return Some(open_layout_options(app, id)),
        "app.tabsPanel" => {
            toggle_tabs_panel(app);
            Ok(Value::Null)
        }
        "app.exportPdf" => {
            if p.is_null() || p.as_object().is_none_or(|m| m.is_empty()) {
                crate::dialogs::open_pdf_export(app);
                Ok(Value::Null)
            } else {
                export_pdf(app, p)
            }
        }
        "app.palette" => {
            app.ui.palette = Some(String::new());
            Ok(Value::Null)
        }
        "window.quickApplyTypes" => super::quick_apply::set_types(&mut app.ui, p),
        "app.preferences" => {
            let mut f = preferences_draft(app, Source::Current);
            // A page the list doesn't show opens General (the form's rule).
            let section = p.get("section").and_then(Value::as_str).unwrap_or("general");
            f.insert("section".into(), json!(section));
            // A Preferences dialog this replaces is neither cancelled nor accepted: its unsaved theme pick goes.
            app.appearance.drop_draft();
            app.ui.dialog = Some(crate::dialogs::preferences_dialog(app, Value::Object(f)));
            Ok(Value::Null)
        }
        _ => return None,
    })
}

/// The Preferences draft: the application preferences, the open document's settings (with none open, the ones new
/// documents start with, and `defaults`), the interface's, then each shown page's own `load`. `Source::Defaults`
/// builds it from the factory values (Reset Section) without reading the open document or the window's state, except
/// what follows the window rather than a preference: whether a document is open, the language Preferences opened with
/// and the CJK and right-to-left features' starting state.
pub(crate) fn preferences_draft(app: &mut DesignApp, source: Source) -> Map<String, Value> {
    let factory = source == Source::Defaults;
    let factory_prefs = factory.then(designcraft_engine::Prefs::default);
    let factory_ui = factory.then(crate::UiState::default);
    let mut f = match &factory_prefs {
        Some(prefs) => serde_json::to_value(prefs).unwrap_or_default(),
        None => app.session.execute("prefs.set", &json!({})).unwrap_or_default(),
    };
    let has_doc = app.session.active().is_some();
    let doc = if factory {
        factory_document_preferences()
    } else if has_doc {
        app.session.execute("document.preferences", &json!({})).unwrap_or_default()
    } else {
        app.session.execute("prefs.documentDefaults", &json!({})).unwrap_or_default()
    };
    document_preference_fields(&mut f, &doc);
    if has_doc {
        // Compose Using: the open document's word lists; its factory value is both.
        let using = doc.get("composeUsing").filter(|v| v.is_string()).cloned().unwrap_or_else(|| json!("both"));
        f["composeUsing"] = using.clone();
        if !factory {
            f["composeUsing.initial"] = using;
        }
    }
    if !has_doc {
        f["defaults"] = json!(true);
        // OK saves only the fields that differ from the ones these values show.
        if !factory {
            f["defaults.opened"] = doc;
        }
    } else if !factory {
        let words = app.session.execute("spelling.words", &json!({})).unwrap_or_default();
        f["userWords"] = json!(words.as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")).unwrap_or_default());
    }
    let ui = factory_ui.as_ref().unwrap_or(&app.ui);
    f["snap.alignEdges"] = json!(ui.align_edges);
    f["snap.alignCenters"] = json!(ui.align_centers);
    f["snap.dimensions"] = json!(ui.smart_dimensions);
    f["snap.spacing"] = json!(ui.smart_spacing);
    f["snap.zone"] = json!(ui.snap_zone);
    f["displayQuality"] = json!(match ui.display_quality {
        designcraft_render::DisplayQuality::Fast => "fast",
        designcraft_render::DisplayQuality::Typical => "typical",
        designcraft_render::DisplayQuality::High => "high",
    });
    f["uiScale"] = json!((ui.ui_scale * 100.0).round());
    let listed = super::shown_types(ui);
    for kind in super::QuickType::ALL {
        f[format!("quickApply.{}", kind.key())] = json!(listed.contains(&kind));
    }
    f["autoCollapseIconicPanels"] = json!(ui.dock_auto_collapse);
    f["toolsColumns"] = json!(if ui.tools_double_column { "double" } else { "single" });
    f["controlBarDock"] = json!(ui.control_bar_dock);
    f["richBlack"] = json!(ui.rich_black);
    f["dynamicSpelling"] = json!(ui.dynamic_spelling);
    f["storyEditorSize"] = json!(ui.story_editor_size);
    let prefs = factory_prefs.as_ref().unwrap_or(&app.session.prefs);
    let list = prefs.autocorrect_list.iter().map(|(a, b)| format!("{a} → {b}")).collect::<Vec<_>>().join("\n");
    f["autocorrectText"] = json!(list);
    // The effective setting; it becomes an explicit preference only when the user changes it,
    // so an untouched one keeps following the interface language.
    let (cjk, rtl) = (crate::cjk_features(app), crate::rtl_features(app));
    f["cjkFeatures"] = json!(prefs.cjk_features.unwrap_or_else(|| crate::i18n::is_cjk(&app.ui.language)));
    f["cjkFeatures.initial"] = json!(cjk);
    f["rtlFeatures"] = json!(prefs.rtl_features.unwrap_or_else(|| crate::i18n::is_rtl(&app.ui.language)));
    f["rtlFeatures.initial"] = json!(rtl);
    // The language previews as it changes; Cancel goes back to this one.
    f["openedLanguage"] = json!(app.ui.language);
    // Whether a page is shown depends on the draft, so each page is asked about the draft built so far.
    let mut draft = crate::dialogs::Dialog::new("preferences", f);
    for section in crate::dialogs::preferences::SECTIONS {
        if let Some(load) = section.load
            && (section.shown)(app, &draft)
        {
            load(app, source, &mut draft.fields);
        }
    }
    draft.fields
}

/// The factory document settings, in `document.preferences` form, as Reset Section shows them: a new document's
/// without a preset, in the factory units.
pub(crate) fn factory_document_preferences() -> Value {
    let du = designcraft_engine::Prefs::default().default_units;
    let mut settings = designcraft_doc::DocSettings { horizontal_units: du.horizontal_units, ..designcraft_doc::DocSettings::default() };
    du.apply(&mut settings, false);
    serde_json::to_value(settings).unwrap_or_default()
}

/// The Preferences fields of the document settings `doc` (in `document.preferences` form), its measures in its own
/// horizontal unit.
pub(crate) fn document_preference_fields(f: &mut Value, doc: &Value) {
    let units: designcraft_geom::Unit = serde_json::from_value(doc["horizontalUnits"].clone()).unwrap_or_default();
    f["horizontalUnits"] = doc["horizontalUnits"].clone();
    f["rulerOrigin"] = doc["rulerOrigin"].clone();
    f["overprintBlack"] = doc["overprintBlack"].clone();
    f["glyphFallback"] = doc["glyphFallback"].clone();
    for k in ["superscriptSize", "superscriptPosition", "subscriptSize", "subscriptPosition"] {
        f[format!("adv.{k}")] = json!(format!("{}", doc["advancedType"][k].as_f64().unwrap_or(0.0)));
    }
    f["verticalUnits"] = doc["verticalUnits"].clone();
    let inc = doc["keyboardIncrement"].as_f64().unwrap_or(1.0);
    f["keyboardIncrement"] = json!(designcraft_geom::format_measure(inc, designcraft_geom::Unit::Points));
    f["kerningIncrement"] = json!(format!("{}", doc["kerningIncrement"].as_f64().unwrap_or(20.0)));
    let m = |v: &Value| json!(designcraft_geom::format_measure(v.as_f64().unwrap_or(0.0), units));
    let (bg, g) = (&doc["baselineGrid"], &doc["grid"]);
    f["bg.start"] = m(&bg["start"]);
    f["bg.increment"] = m(&bg["increment"]);
    f["bg.relativeTo"] = bg["relativeTo"].clone();
    f["bg.viewThreshold"] = json!((bg["viewThreshold"].as_f64().unwrap_or(0.75) * 100.0).round());
    f["bg.color"] = bg["color"].clone();
    f["grid.horizontal"] = m(&g["horizontal"]);
    f["grid.vertical"] = m(&g["vertical"]);
    f["grid.subdivisions"] = g["subdivisions"].clone();
    f["grid.inBack"] = g["inBack"].clone();
    f["grid.color"] = g["color"].clone();
    for k in ["marginColor", "columnColor", "bleedColor", "slugColor"] {
        f[k] = doc[k].clone();
    }
    f["pasteboard.h"] = m(&doc["pasteboard"][0]);
    f["pasteboard.v"] = m(&doc["pasteboard"][1]);
}

/// One slice of the UI commands: `None` if `id` isn't one of them.
fn run_ui_part3(app: &mut DesignApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    let rect = app.canvas_rect;
    Some(match id {
        "view.zoomIn" | "view.zoomOut" => {
            if let Some(r) = rect {
                // A keyboard zoom names the pointer ("at"); it counts only over the canvas.
                let at = p
                    .get("at")
                    .and_then(Value::as_array)
                    .filter(|a| a.len() == 2)
                    .and_then(|a| Some(egui::pos2(a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32)));
                let at = at.filter(|at| r.contains(*at)).unwrap_or_else(|| r.center());
                crate::canvas::zoom_at(app, at, if id == "view.zoomIn" { 1.5 } else { 1.0 / 1.5 });
            }
            Ok(Value::Null)
        }
        "view.fitSelection" => {
            if let Some(r) = rect {
                crate::canvas::fit(app, r, "selection");
            }
            Ok(Value::Null)
        }
        "view.fitPage" | "view.fitSpread" | "view.entirePasteboard" => {
            if let Some(r) = rect {
                crate::canvas::fit(
                    app,
                    r,
                    if id == "view.fitPage" {
                        "page"
                    } else if id == "view.fitSpread" {
                        "spread"
                    } else {
                        "all"
                    },
                );
            }
            Ok(Value::Null)
        }
        "view.actualSize" => {
            crate::canvas::set_zoom(app, 1.0);
            Ok(Value::Null)
        }
        "view.zoom" => {
            crate::canvas::set_zoom(app, p.get("zoom").and_then(Value::as_f64).unwrap_or(1.0));
            Ok(Value::Null)
        }
        "view.screenMode" => {
            let mode = match p.get("mode").and_then(Value::as_str).unwrap_or("normal") {
                "preview" => ScreenMode::Preview,
                "bleed" => ScreenMode::Bleed,
                "slug" => ScreenMode::Slug,
                "presentation" => ScreenMode::Presentation,
                _ => ScreenMode::Normal,
            };
            set_screen_mode(app, mode);
            Ok(Value::Null)
        }
        "view.togglePreview" => {
            let mode = if app.ui.screen_mode == ScreenMode::Normal { ScreenMode::Preview } else { ScreenMode::Normal };
            set_screen_mode(app, mode);
            Ok(Value::Null)
        }
        "view.togglePresentation" => {
            let mode = match (app.ui.screen_mode, app.ui.presentation_return) {
                // A settings file can hold Presentation as the return mode; leaving must still leave.
                (ScreenMode::Presentation, ScreenMode::Presentation) => ScreenMode::Normal,
                (ScreenMode::Presentation, back) => back,
                _ => ScreenMode::Presentation,
            };
            set_screen_mode(app, mode);
            Ok(Value::Null)
        }
        "view.presentationBackground" => {
            if let Some(color) = p.get("color").filter(|c| !c.is_null()) {
                let pick = color.as_str().and_then(|c| crate::PresentationBackground::ALL.into_iter().find(|b| b.name() == c));
                let Some(pick) = pick else {
                    return Some(Err(format!("view.presentationBackground: color must be black, white or gray, not {color}")));
                };
                app.ui.presentation_background = pick;
            }
            Ok(json!(app.ui.presentation_background.name()))
        }
        "color.defaultFillStroke" => crate::toolbar::default_fill_stroke(app),
        "color.swapFillStroke" => crate::toolbar::swap_fill_stroke(app),
        "color.toggleFillStroke" => crate::toolbar::toggle_fill_stroke(app),
        "color.applyColor" => crate::toolbar::apply_color(app),
        "color.applyGradient" => crate::toolbar::apply_gradient(app),
        "color.applyNone" => crate::toolbar::apply_none(app),
        "view.frameEdges" => flag(&mut app.ui.frame_edges),
        "view.overprintPreview" => {
            app.canvas.shown = None;
            flag(&mut app.ui.overprint_preview)
        }
        "view.fastDisplay" | "view.typicalDisplay" | "view.highQualityDisplay" => {
            use designcraft_render::DisplayQuality as Q;
            app.ui.display_quality = match id {
                "view.fastDisplay" => Q::Fast,
                "view.typicalDisplay" => Q::Typical,
                _ => Q::High,
            };
            // Redraw everything at the new quality.
            app.canvas.shown = None;
            Ok(Value::Null)
        }
        "view.rulers" => flag(&mut app.ui.rulers),
        "view.guides" => flag(&mut app.ui.guides),
        "view.lockGuides" => {
            app.ui.guides_locked = p.get("on").and_then(Value::as_bool).unwrap_or(!app.ui.guides_locked);
            Ok(json!(app.ui.guides_locked))
        }
        "view.snapToGuides" => flag(&mut app.ui.snap_to_guides),
        "view.snapToDocumentGrid" => flag(&mut app.ui.snap_to_document_grid),
        "view.smartGuides" => flag(&mut app.ui.smart_guides),
        "view.baselineGrid" => flag(&mut app.ui.baseline_grid),
        "view.documentGrid" => {
            // The grid is drawn into the canvas texture.
            app.canvas.shown = None;
            flag(&mut app.ui.document_grid)
        }
        "view.textThreads" => flag(&mut app.ui.text_threads),
        "view.linkBadge" => flag(&mut app.ui.link_badge),
        "view.hiddenCharacters" => flag(&mut app.ui.hidden_characters),
        "view.taggedFrames" => flag(&mut app.ui.tagged_frames),
        "view.storyEditorStyleColumn" => {
            let on = p.get("on");
            let width = p.get("width");
            if on.is_some_and(|v| !v.is_boolean()) || width.is_some_and(|v| !v.is_number()) {
                return Some(Err(format!("{id}: `on` is a bool and `width` a number")));
            }
            match (on.and_then(Value::as_bool), width.and_then(Value::as_f64)) {
                (None, None) => app.ui.story_editor_style_column = !app.ui.story_editor_style_column,
                (on, width) => {
                    app.ui.story_editor_style_column = on.unwrap_or(app.ui.story_editor_style_column);
                    if let Some(w) = width {
                        app.ui.story_editor_style_width =
                            crate::story_editor::style_column_width(w.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32);
                    }
                }
            }
            Ok(json!({"on": app.ui.story_editor_style_column, "width": app.ui.story_editor_style_width}))
        }
        "view.storyEditorDepthRuler" => flag(&mut app.ui.story_editor_depth_ruler),
        "view.storyEditorParagraphMarks" => flag(&mut app.ui.story_editor_paragraph_marks),
        "window.hidePanels" | "window.hidePanelsExceptTools" => {
            let mode = if id == "window.hidePanels" { 1 } else { 2 };
            app.ui.hidden_panels = if app.ui.hidden_panels == mode { 0 } else { mode };
            Ok(json!(app.ui.hidden_panels))
        }
        "window.nextDocument" | "window.previousDocument" => {
            let visible: Vec<usize> =
                app.session.documents().iter().enumerate().filter(|(_, d)| Some(d.uid) != app.detached).map(|(i, _)| i).collect();
            if visible.len() > 1 {
                let cur = app.session.active_index();
                let at = cur.and_then(|c| visible.iter().position(|&i| i == c));
                let next = match at {
                    Some(at) if id == "window.nextDocument" => visible[(at + 1) % visible.len()],
                    Some(at) => visible[(at + visible.len() - 1) % visible.len()],
                    None if id == "window.nextDocument" => visible[0],
                    None => visible[visible.len() - 1],
                };
                app.session.set_active(next);
                crate::canvas::apply_view_shifts(app);
            }
            Ok(json!(app.session.active_index()))
        }
        "app.layerOptionsDialog" => crate::dialogs::open_layer_options(app, p.get("id").and_then(Value::as_u64)).map(|()| Value::Null),
        "app.swatchOptionsDialog" => {
            crate::dialogs::open_swatch_options(app, p.get("name").and_then(Value::as_str).unwrap_or("")).map(|()| Value::Null)
        }
        "app.colorGroupOptionsDialog" => {
            crate::dialogs::open_color_group_options(app, p.get("name").and_then(Value::as_str).unwrap_or("")).map(|()| Value::Null)
        }
        "app.layerOptions" => {
            let layers = match app.session.execute("object.pdfLayers", &json!({})) {
                Ok(v) => v,
                Err(e) => return Some(Err(e.to_string())),
            };
            app.ui.dialog = Some(crate::dialogs::Dialog::new(
                "layerOptions",
                json!({"useDefaults": !layers.as_array().and_then(|a| a.first()).and_then(|l| l["overridden"].as_bool()).unwrap_or(false), "layers": layers}),
            ));
            Ok(Value::Null)
        }
        "app.pdfPage" => {
            let info = match app.session.execute("object.pdfPageInfo", &json!({})) {
                Ok(v) => v,
                Err(e) => return Some(Err(e.to_string())),
            };
            let (ids, target, revision) = match app.session.active() {
                Some(d) => (d.selection.items.iter().map(|id| id.0).collect::<Vec<_>>(), Some(d.uid), Some(d.revision)),
                None => (Vec::new(), None, None),
            };
            app.ui.dialog = Some(crate::dialogs::Dialog::new(
                "pdfImport",
                json!({"replace": true, "page": info["page"].as_u64().unwrap_or(1).to_string(), "pages": info["pages"], "crop": info["crop"], "artboards": info["artboards"], "ids": ids, "target": target, "revision": revision}),
            ));
            Ok(Value::Null)
        }
        "view.rotateSpread" => {
            // Turns the spread in the middle of the view (InDesign's Rotate Spread).
            let angle = p.get("angle").and_then(Value::as_i64).unwrap_or(90);
            let Some(st) = app.session.active() else { return Some(Err("no document".into())) };
            let layout = st.canvas_layout();
            let Some(slot) = crate::canvas::current_slot(app, &layout).and_then(|i| layout.slots.get(i).copied()) else {
                return Some(Err("no spread".into()));
            };
            let designcraft_doc::SpreadRef::Doc(si) = slot.spread else { return Some(Err("parent spreads don't turn".into())) };
            let r = app.run("layout.rotateSpreadView", json!({"spread": si, "angle": angle}));
            if let Some(rect) = app.canvas_rect {
                crate::canvas::fit(app, rect, "spread");
            }
            app.canvas.shown = None;
            r.map(|v| v["rotation"].clone())
        }
        _ => return None,
    })
}

/// One slice of the UI commands: `None` if `id` isn't one of them.
fn run_ui_part4(app: &mut DesignApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    Some(match id {
        "view.proofColors" => {
            app.ui.proof_colors = p.get("on").and_then(Value::as_bool).unwrap_or(!app.ui.proof_colors);
            app.canvas.shown = None;
            Ok(json!(app.ui.proof_colors))
        }
        "view.proofSetup" => {
            if let Some(t) = p.get("target").and_then(Value::as_str) {
                let Some(t) = designcraft_color::cms::ProofTarget::parse(t) else { return Some(Err(format!("unknown proof target `{t}`"))) };
                app.ui.proof_setup.target = t;
                app.ui.proof_colors = true;
            }
            if let Some(i) = p.get("intent").and_then(Value::as_str) {
                let Some(i) = designcraft_color::cms::Intent::parse(i) else { return Some(Err(format!("unknown intent `{i}`"))) };
                app.ui.proof_setup.intent = i;
            }
            match p.get("simulatePaper") {
                Some(Value::Bool(b)) => app.ui.proof_setup.simulate_paper = *b,
                Some(Value::String(s)) if s == "toggle" => app.ui.proof_setup.simulate_paper = !app.ui.proof_setup.simulate_paper,
                _ => {}
            }
            app.canvas.shown = None;
            Ok(json!({"target": app.ui.proof_setup.target.id(), "simulatePaper": app.ui.proof_setup.simulate_paper, "on": app.ui.proof_colors}))
        }
        "app.colorSettings" => {
            let f = app.session.execute("color.settings", &json!({})).unwrap_or_default();
            app.ui.dialog = Some(crate::dialogs::Dialog::new("colorSettings", f));
            Ok(Value::Null)
        }
        "app.assignProfiles" => crate::dialogs::colormgmt_forms::open_assign_profiles(app),
        "app.imageColorSettings" => crate::dialogs::colormgmt_forms::open_image_color_settings(app),
        "app.inkManager" => crate::ink_manager::open(app),
        "view.separations" => separations_view(app, p),
        "view.firstPage" | "view.previousPage" | "view.nextPage" | "view.lastPage" => {
            let n = app.session.active().map_or(0, |d| d.doc.page_count());
            if n > 0 {
                let cur = crate::canvas::current_page(app).unwrap_or(0);
                let to = match id {
                    "view.firstPage" => 0,
                    "view.previousPage" => cur.saturating_sub(1),
                    "view.nextPage" => cur.saturating_add(1).min(n - 1),
                    _ => n - 1,
                };
                crate::canvas::go_to_page(app, to);
            }
            Ok(Value::Null)
        }
        "view.goBack" | "view.goForward" => {
            crate::canvas::go_through_history(app, if id == "view.goBack" { -1 } else { 1 });
            Ok(Value::Null)
        }
        "view.nextSpread" | "view.previousSpread" => {
            crate::canvas::step_spread(app, if id == "view.nextSpread" { 1 } else { -1 });
            Ok(Value::Null)
        }
        "view.goToPage" => {
            match p.get("page") {
                Some(Value::Number(n)) => crate::canvas::go_to_page(app, (n.as_u64().unwrap_or(1) as usize).saturating_sub(1)),
                Some(Value::String(s)) => match app.session.resolve_page(s) {
                    Some(abs) => crate::canvas::go_to_page(app, abs),
                    None => return Some(Err(format!("no page \"{s}\""))),
                },
                _ => app.ui.dialog = Some(crate::dialogs::Dialog::new("goToPage", json!({}))),
            }
            Ok(Value::Null)
        }
        "app.characterPanel"
        | "app.paragraphPanel"
        | "app.glyphsPanel"
        | "app.cellStylesPanel"
        | "app.characterStylesPanel"
        | "app.objectStylesPanel"
        | "app.tableStylesPanel"
        | "app.paragraphStylesPanel" => {
            let panel = match id {
                "app.characterPanel" => "character",
                "app.paragraphPanel" => "paragraph",
                "app.glyphsPanel" => "glyphs",
                "app.characterStylesPanel" => "characterStyles",
                "app.objectStylesPanel" => "objectStyles",
                "app.cellStylesPanel" => "cellStyles",
                "app.tableStylesPanel" => "tableStyles",
                _ => "paragraphStyles",
            };
            run_ui(app, "window.panel", &json!({"panel": panel})).unwrap_or(Ok(Value::Null))
        }
        "app.newCellStyle" | "app.newTableStyle" => {
            if crate::dialogs::table_style_forms::open_new(app, id == "app.newCellStyle") {
                Ok(Value::Null)
            } else {
                Err("no document open".into())
            }
        }
        "window.paragraphMenu" => crate::panels::properties::paragraph_menu::run_menu_row(app, p),
        "window.specialCharactersView" => match crate::panels::special_characters::view_is_grid(p) {
            Some(grid) => {
                app.ui.special_characters_grid = grid;
                Ok(Value::Null)
            }
            None => Err("`view` must be \"list\" or \"grid\"".into()),
        },
        "app.insertCurrentPageNumber" => app.run("text.insert", json!({"text": "\u{e000}", "raw": true})),
        "app.insertIndentToHere" => app.run("text.insert", json!({"text": designcraft_doc::INDENT_HERE.to_string(), "raw": true})),
        "app.insertEmSpace" | "app.insertEnSpace" => {
            if !menu_enabled(app, id) {
                return Some(Err("place the insertion point in text to insert a space".into()));
            }
            let space = if id == "app.insertEmSpace" { "\u{2003}" } else { "\u{2002}" };
            app.run("text.insert", json!({"text": space, "raw": true}))
        }
        // `panel_docking::command` takes the dock panels (and the Window › Styles group) first.
        "window.panel" => {
            let panel = p.get("panel").and_then(Value::as_str).unwrap_or("properties");
            if panel != "tabs" {
                return crate::panel_docking::command(app, "window.panel.activate", &json!({"panel": panel}));
            }
            toggle_tabs_panel(app);
            Ok(Value::Null)
        }
        "fit.fillFrameProportionally" | "fit.contentProportionally" | "fit.frameToContent" | "fit.contentToFrame" | "fit.centerContent" => {
            let mode = match id {
                "fit.fillFrameProportionally" => "fillProportionally",
                "fit.contentProportionally" => "fitProportionally",
                "fit.frameToContent" => "fitFrameToContent",
                "fit.contentToFrame" => "fitContentToFrame",
                _ => "centerContent",
            };
            app.run("object.fit", json!({"mode": mode}))
        }
        "app.keyboardShortcuts" => {
            let select = p.get("command").and_then(Value::as_str).map(|id| crate::keys::command_ref(id, p.get("params").unwrap_or(&Value::Null)));
            crate::shortcuts_dialog::open(app, select.as_ref());
            Ok(Value::Null)
        }
        "window.shortcutSets" => {
            let builtins = &crate::shortcuts_dialog::BUILTINS;
            if let Some(name) = p.get("select").and_then(Value::as_str) {
                if app.shortcut_dialog.is_some() {
                    return Some(Err("close the Keyboard Shortcuts dialog first".into()));
                }
                if let Err(e) = app.ui.shortcut_sets.select(name, builtins) {
                    return Some(Err(format!("{name}: {e}")));
                }
                crate::shortcuts_dialog::load_active_set(app);
            }
            let sets = &app.ui.shortcut_sets;
            Ok(
                json!({"active": sets.active_name(builtins), "sets": sets.names(builtins), "builtIn": builtins.iter().map(|(n, _)| *n).collect::<Vec<_>>()}),
            )
        }
        // The open Keyboard Shortcuts dialog edits the keys itself, and its Cancel puts back the
        // ones it started with, which would undo a change made here.
        "window.setShortcut" | "window.resetShortcuts" | "window.importShortcuts" if app.shortcut_dialog.is_some() => {
            Err("close the Keyboard Shortcuts dialog first".into())
        }
        "window.setShortcut" => {
            let Some(id) = p.get("id").and_then(Value::as_str) else { return Some(Err("missing id".into())) };
            let mut cmd = crate::keys::command_ref(id, p.get("params").unwrap_or(&Value::Null));
            // A bare tool id ("pen") names its tool.
            if app.keymap.bindable(&cmd).is_none() && designcraft_tools::tool_info(id).is_some() {
                cmd = crate::keys::tool(id);
            }
            let shortcut = match p.get("shortcut") {
                None | Some(Value::Null) => None,
                Some(Value::String(sc)) => Some(sc.as_str()),
                Some(_) => return Some(Err("shortcut: a string or null".into())),
            };
            let steal = p.get("steal").and_then(Value::as_bool).unwrap_or(false);
            let policy = if steal { craft_keymap::Policy::Steal } else { craft_keymap::Policy::Keep };
            let taken = match crate::keys::set(app, &cmd, shortcut, policy) {
                Ok(t) => t,
                Err(e) => return Some(Err(e)),
            };
            let mut conflicts: Vec<String> = taken.iter().filter(|c| !crate::keys::twins(&cmd, c)).map(|c| c.key()).collect();
            for key in crate::keys::conflicts(&app.keymap, &cmd) {
                if !conflicts.contains(&key) {
                    conflicts.push(key);
                }
            }
            Ok(json!({"shortcut": crate::keys::shortcut(&app.keymap, &cmd), "conflicts": conflicts}))
        }
        "window.resetShortcuts" => {
            app.keymap.reset_all();
            crate::keys::store(app);
            Ok(Value::Null)
        }
        "window.importShortcuts" => {
            let text = match (p.get("text").and_then(Value::as_str), p.get("path").and_then(Value::as_str)) {
                (Some(text), _) => text.to_string(),
                (None, Some(path)) => match crate::shortcut_import::read_file(path) {
                    Ok(text) => text,
                    Err(e) => return Some(Err(e)),
                },
                (None, None) => return Some(Err("give the set's path or text".into())),
            };
            crate::shortcut_import::import(app, &text)
        }
        "view.snapPreferences" => {
            let b = |k: &str| p.get(k).and_then(Value::as_bool);
            let ui = &mut app.ui;
            ui.align_edges = b("alignEdges").unwrap_or(ui.align_edges);
            ui.align_centers = b("alignCenters").unwrap_or(ui.align_centers);
            ui.smart_dimensions = b("smartDimensions").unwrap_or(ui.smart_dimensions);
            ui.smart_spacing = b("smartSpacing").unwrap_or(ui.smart_spacing);
            if let Some(z) = p.get("zone").and_then(Value::as_f64).filter(|z| z.is_finite()) {
                ui.snap_zone = z.max(0.0);
            }
            Ok(json!({
                "alignEdges": ui.align_edges,
                "alignCenters": ui.align_centers,
                "smartDimensions": ui.smart_dimensions,
                "smartSpacing": ui.smart_spacing,
                "zone": ui.snap_zone,
            }))
        }
        _ => return None,
    })
}

/// One slice of the UI commands: `None` if `id` isn't one of them.
fn run_ui_part5(app: &mut DesignApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    Some(match id {
        "app.formattingAffectsText" => {
            app.ui.formatting_affects_text = p.get("on").and_then(Value::as_bool).unwrap_or(!app.ui.formatting_affects_text);
            Ok(json!({"on": app.ui.formatting_affects_text}))
        }
        "window.richBlack" => {
            app.ui.rich_black = p.get("on").and_then(Value::as_bool).unwrap_or(!app.ui.rich_black);
            app.canvas.shown = None;
            Ok(json!({"on": app.ui.rich_black}))
        }
        "window.uiScale" => {
            let v = p.get("scale").and_then(Value::as_f64).unwrap_or(1.0) as f32;
            app.ui.ui_scale = v.clamp(0.5, 3.0);
            Ok(json!({"scale": app.ui.ui_scale}))
        }
        "window.controlBar" => {
            app.ui.control_bar = if app.ui.hidden_panels != 0 {
                app.ui.hidden_panels = 0;
                true
            } else {
                !app.ui.control_bar
            };
            Ok(json!(app.ui.control_bar))
        }
        "window.controlBarMode" => {
            let table = crate::selection_context::table_context(app);
            let next = match p.get("mode") {
                None | Some(Value::Null) => !app.ui.control_bar_para_mode,
                Some(v) if v == "character" => false,
                Some(v) if v == "paragraph" => true,
                Some(v) if v == "table" => {
                    let Some(t) = table else {
                        return Some(Err(
                            "window.controlBarMode: the table controls show only while the insertion point or a cell selection is in a table".into(),
                        ));
                    };
                    app.ui.control_bar_table_choice = Some((t.key(), true));
                    app.ui.control_bar_mode_chosen = true;
                    return Some(Ok(json!({"mode": "table"})));
                }
                Some(_) => return Some(Err("window.controlBarMode: `mode` must be \"character\", \"paragraph\" or \"table\"".into())),
            };
            // Naming A or ¶ inside a table chooses the text controls for that table; the toggle only flips A and ¶.
            if p.get("mode").is_some_and(|m| !m.is_null())
                && let Some(t) = table
            {
                app.ui.control_bar_table_choice = Some((t.key(), false));
            }
            app.ui.control_bar_para_mode = next;
            app.ui.control_bar_mode_chosen = true;
            Ok(json!(if next { "paragraph" } else { "character" }))
        }
        "links.editOriginal" => open_link(app, p, false),
        "links.reveal" => open_link(app, p, true),
        "links.findMissingDialog" => crate::dialogs::find_missing::open(app),
        "links.relinkExtensionDialog" => crate::dialogs::relink_forms::open_relink_extension(app, p),
        "links.searchChosenFolder" => {
            let on = p.get("on").and_then(Value::as_bool).unwrap_or(!app.ui.relink_search_folder);
            app.ui.relink_search_folder = on;
            Ok(json!({"on": on}))
        }
        "window.controlBarFocus" => {
            if app.session.active().is_none() {
                return Some(Err("window.controlBarFocus: the Control panel shows only while a document is open".into()));
            }
            if app.ui.screen_mode == crate::ScreenMode::Presentation {
                return Some(Err("window.controlBarFocus: the Control panel is hidden in Presentation mode".into()));
            }
            app.ui.hidden_panels = 0;
            app.ui.control_bar = true;
            app.ui.control_bar_focus_pending = true;
            Ok(Value::Null)
        }
        "window.controlBarDock" => {
            let next = match p.get("dock") {
                None | Some(Value::Null) => app.ui.control_bar_dock.toggled(),
                Some(v) => match v.as_str().and_then(crate::ControlBarDock::parse) {
                    Some(dock) => dock,
                    None => return Some(Err("window.controlBarDock: `dock` must be \"top\" or \"bottom\"".into())),
                },
            };
            app.ui.control_bar_dock = next;
            Ok(json!(app.ui.control_bar_dock))
        }
        "view.flattenerPreview" => crate::panels::flattener::run(app, p),
        "view.tagMarkers" => {
            app.canvas.shown = None;
            flag(&mut app.ui.tag_markers)
        }
        "edit.dynamicSpelling" => flag(&mut app.ui.dynamic_spelling),
        "window.split" => {
            let on = p.get("on").and_then(Value::as_bool).unwrap_or(!app.split);
            app.split = on;
            if on {
                reattach_detached(app);
                if app.second_window {
                    app.end_second_ime_viewport();
                }
                app.second_window = false;
            } else {
                app.switch_pane(0);
                app.focus_pane = 0;
            }
            Ok(json!(on))
        }
        "window.newWindow" => {
            // The second view moves into its own window (on the web: a floating window).
            let on = p.get("on").and_then(Value::as_bool).unwrap_or(true);
            if app.second_window && !on {
                app.end_second_ime_viewport();
            }
            if on {
                reattach_detached(app);
            }
            app.second_window = on;
            app.split = false;
            if !app.second_window {
                app.switch_pane(0);
                app.focus_pane = 0;
            }
            Ok(json!(app.second_window))
        }
        "window.detachDocument" => detach_document(app, p),
        "window.attachDocument" => attach_document(app),
        "window.taskBar" => flag(&mut app.ui.task_bar),
        "window.taskBarPin" => {
            let at = match p.get("at") {
                None | Some(Value::Null) => None,
                Some(v) => match v.as_array().map(|a| a.iter().map(Value::as_f64).collect::<Vec<_>>()).as_deref() {
                    Some([Some(x), Some(y)]) if x.is_finite() && y.is_finite() => Some([x.clamp(-1e6, 1e6) as f32, y.clamp(-1e6, 1e6) as f32]),
                    _ => return Some(Err("window.taskBarPin: `at` is [x, y] in points".into())),
                },
            };
            let on = p.get("on").and_then(Value::as_bool).unwrap_or(at.is_some() || app.ui.task_bar_pin.is_none());
            app.ui.task_bar_pin = match (on, at.or(app.ui.task_bar_pin).or(app.ui.task_bar_at)) {
                (false, _) => None,
                (true, Some(at)) => Some(at),
                (true, None) => return Some(Err("window.taskBarPin: the Contextual Task Bar isn't showing; give `at`".into())),
            };
            Ok(json!(app.ui.task_bar_pin))
        }
        "window.taskBarReset" => {
            app.ui.task_bar_pin = None;
            Ok(Value::Null)
        }
        "help.about" => {
            if let Some(tab) = p.get("tab").and_then(Value::as_str) {
                let Some(i) = crate::about::ABOUT_TABS.iter().position(|t| t.eq_ignore_ascii_case(tab)) else {
                    return Some(Err(format!("help.about: unknown tab `{tab}` (about, contributors, models)")));
                };
                app.ui.about_tab = u8::try_from(i).unwrap_or(0);
            }
            app.ui.about = p.get("open").and_then(Value::as_bool).unwrap_or(true);
            Ok(json!(app.ui.about))
        }
        "help.checkForUpdates" => crate::updates_ui::check(app),
        "help.app" => match p.get("app").and_then(Value::as_str) {
            Some(slug) if !slug.is_empty() && slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') => {
                let url = format!("{}/apps/{slug}", designcraft_engine::links::WEBSITE);
                app.ui.pending_urls.push(url.clone());
                Ok(json!({"url": url}))
            }
            _ => Err("help.app: give `app` (e.g. \"photocraft\")".into()),
        },
        h if h.starts_with("help.") && designcraft_engine::links::get(&h[5..]).is_some() => {
            let url = designcraft_engine::links::get(&h[5..]).unwrap_or_default().to_string();
            app.ui.pending_urls.push(url.clone());
            Ok(json!({"url": url}))
        }
        "window.preferences" => set_interface_preferences(app, p),
        "window.toolsDoubleColumn" => {
            app.ui.tools_double_column = p.get("on").and_then(Value::as_bool).unwrap_or(!app.ui.tools_double_column);
            Ok(json!(app.ui.tools_double_column))
        }
        "window.newWorkspace" => {
            let Some(name) = p.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()) else {
                app.ui.dialog =
                    Some(crate::dialogs::Dialog::new("newWorkspace", json!({"name": "", "panelLocations": true, "menuCustomization": true})));
                return Some(Ok(Value::Null));
            };
            remember_workspace(app);
            let mut w = crate::SavedWorkspace::capture(&app.ui, name);
            w.keep_panels = !p.get("panelLocations").and_then(Value::as_bool).unwrap_or(true);
            w.hidden_menu_items = p.get("menuCustomization").and_then(Value::as_bool).unwrap_or(true).then(|| app.ui.hidden_menu_items.clone());
            app.ui.custom_workspaces.retain(|x| x.name != name);
            app.ui.custom_workspaces.push(w);
            app.ui.workspace_layouts.retain(|x| x.name != name);
            app.ui.workspace = name.to_string();
            Ok(Value::Null)
        }
        "window.deleteWorkspace" => {
            let name = p.get("name").and_then(Value::as_str).unwrap_or("");
            let n = app.ui.custom_workspaces.len();
            app.ui.custom_workspaces.retain(|x| x.name != name);
            if app.ui.custom_workspaces.len() == n {
                return Some(Err(format!("no saved workspace `{name}`")));
            }
            app.ui.workspace_layouts.retain(|x| x.name != name);
            // Not `remember_workspace`: the deleted workspace's panels are not Essentials'.
            if app.ui.workspace == name {
                show_workspace(app, "Essentials");
            }
            Ok(Value::Null)
        }
        "window.resetWorkspace" => {
            let name = app.ui.workspace.clone();
            app.ui.workspace_layouts.retain(|w| w.name != name);
            show_workspace(app, &name);
            Ok(Value::Null)
        }
        "window.workspace" => {
            let name = p.get("name").and_then(Value::as_str).unwrap_or("Essentials").to_string();
            // Each workspace left keeps its panels in ui.json, so only real workspaces are taken.
            if !crate::menus::WORKSPACES.contains(&name.as_str()) && !app.ui.custom_workspaces.iter().any(|w| w.name == name) {
                return Some(Err(format!("window.workspace: there is no workspace named “{name}”")));
            }
            remember_workspace(app);
            show_workspace(app, &name);
            Ok(Value::Null)
        }
        // The old interface levels: each picks its suite theme, mode and contrast.
        "window.brightness" => {
            let given = p.get("brightness").and_then(Value::as_str);
            let scope = crate::appearance::Scope::parse(p, theme_scope(app));
            match (given.and_then(crate::theme::Brightness::parse), scope) {
                (_, Err(e)) => Err(format!("window.brightness: {e}")),
                (Some(b), Ok(scope)) => {
                    app.appearance.pick_level(b, scope, &mut app.ui.theme);
                    // Until the next frame shows the pick, the swatches and menu checks read the level picked.
                    app.ui.brightness = b;
                    app.restyle = true;
                    Ok(Value::Null)
                }
                (None, Ok(_)) => Err(format!(
                    "window.brightness: unknown brightness {}: use dark, mediumDark, mediumLight, light or highContrast",
                    given.map_or_else(|| "(none given)".to_owned(), |b| format!("`{b}`"))
                )),
            }
        }
        // The interface theme: each takes effect at once and is saved, as an OK in Preferences is.
        "window.theme" | "window.appearanceMode" | "window.contrast" | "window.motion" | "window.appearanceApplyMine" => {
            let given = |key: &str| -> Result<&str, String> { p.get(key).and_then(Value::as_str).ok_or_else(|| format!("`{key}` is needed")) };
            // Theme and mode go where DesignCraft's choice is: its own while it holds one.
            // Contrast and motion go to the suite unless DesignCraft sets that field itself, which would hide the change.
            let own = app.appearance.own();
            let default = match id {
                "window.theme" | "window.appearanceMode" => theme_scope(app),
                "window.contrast" if own.contrast.is_some() => crate::appearance::Scope::App,
                "window.motion" if own.motion.is_some() => crate::appearance::Scope::App,
                _ => crate::appearance::Scope::Suite,
            };
            let ran = crate::appearance::Scope::parse(p, default).and_then(|scope| {
                let (look, record) = (&mut app.appearance, &mut app.ui.theme);
                match id {
                    "window.theme" => match p.get("theme") {
                        Some(Value::Null) => look.set_theme(None, None, None, scope, record),
                        _ => {
                            let (slot, mode) = (p.get("slot").and_then(Value::as_str), p.get("mode").and_then(Value::as_str));
                            look.set_theme(Some(given("theme")?), slot, mode, scope, record)
                        }
                    },
                    "window.appearanceMode" => look.set_mode(given("mode")?, scope, record),
                    "window.contrast" => look.set_contrast(given("contrast")?, scope, record),
                    "window.motion" => look.set_motion(given("motion")?, scope, record),
                    _ => look.apply_mine(record),
                }
            });
            match ran {
                Ok(()) => {
                    app.restyle = true;
                    Ok(Value::Null)
                }
                Err(e) => Err(format!("{id}: {e}")),
            }
        }
        "window.appearance" => Ok(app.appearance.report()),
        _ => return None,
    })
}

/// `window.preferences`: the interface keys Preferences holds that have no command of their own. Every key is
/// checked before any is set, so a refused call changes nothing.
fn set_interface_preferences(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let empty = Map::new();
    let keys = match p {
        Value::Null => &empty,
        Value::Object(m) => m,
        _ => return Err("window.preferences: expected an object of preferences".to_owned()),
    };
    let (mut spelling, mut size, mut collapse) = (None, None, None);
    for (key, v) in keys {
        match key.as_str() {
            "dynamicSpelling" => spelling = Some(v.as_bool().ok_or("window.preferences: dynamicSpelling must be true or false")?),
            "autoCollapseIconicPanels" => collapse = Some(v.as_bool().ok_or("window.preferences: autoCollapseIconicPanels must be true or false")?),
            // A size that isn't finite is saved as `null`, and ui.json then fails to load.
            "storyEditorSize" => {
                size = Some(
                    v.as_f64()
                        .filter(|n| n.is_finite())
                        .ok_or("window.preferences: storyEditorSize must be a finite number of points")?
                        .clamp(8.0, 36.0) as f32,
                )
            }
            _ => return Err(format!("unknown preference {key}")),
        }
    }
    if let Some(on) = spelling {
        app.ui.dynamic_spelling = on;
    }
    if let Some(size) = size {
        app.ui.story_editor_size = size;
    }
    if let Some(on) = collapse {
        app.ui.dock_auto_collapse = on;
    }
    Ok(json!({
        "dynamicSpelling": app.ui.dynamic_spelling,
        "storyEditorSize": app.ui.story_editor_size,
        "autoCollapseIconicPanels": app.ui.dock_auto_collapse,
    }))
}

/// `links.editOriginal` (the linked file in its default application) or, with `reveal`, `links.reveal` (the file in
/// the file manager), for asset `asset` or else the selected placed image's.
fn open_link(app: &mut DesignApp, p: &Value, reveal: bool) -> Result<Value, String> {
    let cmd = if reveal { "links.reveal" } else { "links.editOriginal" };
    let st = app.session.active().ok_or_else(|| format!("{cmd}: no document is open"))?;
    let asset = match p.get("asset") {
        None | Some(Value::Null) => st
            .selection
            .items
            .first()
            .and_then(|id| st.doc.item(*id))
            .and_then(|it| it.graphic())
            .map(|g| g.asset)
            .ok_or_else(|| format!("{cmd}: select a placed image or give `asset`"))?,
        Some(v) => designcraft_doc::AssetId(v.as_u64().ok_or_else(|| format!("{cmd}: `asset` is an asset id"))?),
    };
    let a = st.doc.assets.get(&asset).ok_or_else(|| format!("{cmd}: no asset {}", asset.0))?;
    let link = a.link.clone().filter(|l| !l.is_empty()).ok_or_else(|| format!("{cmd}: {} has no linked file", a.name))?;
    // A relative link belongs to the document: resolved against its folder, not the app's working directory. A link
    // that can't be followed (another computer, a device) says so.
    let document = st.path.clone();
    let file = designcraft_engine::io::document_path(&link, document.as_deref().map(std::path::Path::new)).map_err(|e| e.to_string())?;
    // The link comes from the document, so it isn't trusted: only an existing file goes to the system's opener, and
    // Edit Original only opens what File › Place takes (not a program).
    crate::panels::properties::openable(&file, reveal).map_err(|e| crate::i18n::tr(&app.ui.language, e).to_string())?;
    // An agent's request opens only files inside its folders.
    designcraft_engine::file_access::check_read(&file)?;
    // A browser won't open file:// URLs, so the web build has no opener.
    let open = app.services.open_path.as_mut().ok_or_else(|| format!("{cmd}: files can't be opened with the system's opener here"))?;
    open(&file, reveal)?;
    Ok(json!({"path": file.to_string_lossy()}))
}

/// The bars and panels workspace `name` starts with, or comes back to with Reset: what a custom
/// workspace captured, else the built-in workspace's own. Bars a built-in workspace does not
/// choose (the Control bar's dock, the task bar, the toolbox's columns) stay as `ui` has them.
fn workspace_defaults(ui: &crate::UiState, name: &str) -> crate::SavedWorkspace {
    if let Some(w) = ui.custom_workspaces.iter().find(|w| w.name == name) {
        return w.clone();
    }
    let mut ui = ui.clone();
    ui.docking = None;
    ui.docking_hidden.clear();
    ui.control_bar = name != "Essentials";
    // Every built-in workspace: the open Properties · Pages (· Links) and Layers column, beside an
    // iconic column of the workspace's other panels in named groups (none in Essentials).
    let groups = workspace_groups(name);
    ui.icon_groups = groups.map(|groups| groups.iter().map(|g| g.iter().map(ToString::to_string).collect()).collect());
    ui.rail = None;
    ui.dock_expanded = true;
    ui.dock_tab = "properties".into();
    ui.open_panel = None;
    crate::SavedWorkspace::capture(&ui, name)
}

/// Keep the current workspace's panel arrangement, if the user changed it, for when the workspace
/// is chosen again (until Reset). A custom workspace saved without panel locations has none.
fn remember_workspace(app: &mut DesignApp) {
    let name = app.ui.workspace.clone();
    app.ui.workspace_layouts.retain(|w| w.name != name);
    let defaults = workspace_defaults(&app.ui, &name);
    if defaults.keep_panels {
        return;
    }
    let current = crate::SavedWorkspace::capture(&app.ui, &name);
    let comparable = |mut w: crate::SavedWorkspace| {
        (w.keep_panels, w.hidden_menu_items) = (false, None);
        serde_json::to_value(w).ok()
    };
    if comparable(current.clone()) != comparable(defaults) {
        app.ui.workspace_layouts.push(current);
    }
}

/// Show workspace `name`: the arrangement the user left it in, else its defaults
/// ([`workspace_defaults`]). A custom workspace also brings back the menu items it hides; one saved
/// without panel locations leaves the bars and panels as they are.
fn show_workspace(app: &mut DesignApp, name: &str) {
    app.ui.docking_generation = app.ui.docking_generation.wrapping_add(1);
    crate::panel_docking::forget_panels(app);
    app.ui.hidden_panels = 0;
    let defaults = workspace_defaults(&app.ui, name);
    if let Some(hidden) = defaults.hidden_menu_items.clone() {
        app.ui.hidden_menu_items = hidden;
    }
    if !defaults.keep_panels {
        let had_layout = app.ui.docking.is_some();
        let saved = app.ui.workspace_layouts.iter().find(|w| w.name == name).cloned();
        let custom = app.ui.custom_workspaces.iter().any(|w| w.name == name);
        let built_in = saved.is_none() && !custom;
        let mut chosen = saved.unwrap_or(defaults);
        // A built-in workspace doesn't choose these bars (see `workspace_defaults`), so the
        // arrangement remembered for it doesn't either: Preferences may have changed them since.
        if !custom {
            keep_preference_bars(&mut chosen, &app.ui);
        }
        chosen.apply_panels(&mut app.ui);
        // A built-in workspace's default layout keeps the float-only panels' windows while no
        // customized layout held them.
        if built_in && had_layout {
            app.ui.floating.clear();
        }
    }
    app.ui.workspace = name.to_string();
}

/// The bars Preferences sets (the Control bar's dock, the task bar, the toolbox's columns), as `ui` has them.
fn keep_preference_bars(w: &mut crate::SavedWorkspace, ui: &crate::UiState) {
    w.control_bar_dock = ui.control_bar_dock;
    w.task_bar = ui.task_bar;
    w.task_bar_pin = ui.task_bar_pin;
    w.tools_double_column = ui.tools_double_column;
}

/// Built-in workspace `ui.workspace` as Reset Workspace shows it, for preferences read at startup
/// (`prefs`): its customized layout, and the floating panels that layout held, give way.
pub(crate) fn reset_built_in_workspace(ui: &mut crate::UiState) {
    let mut defaults = workspace_defaults(ui, &ui.workspace);
    keep_preference_bars(&mut defaults, ui);
    defaults.floating.clear();
    defaults.apply_panels(ui);
}

/// Save by handing the serialized document to the host as a download (web).
/// Switch screen modes; entering Presentation remembers the mode to return to.
fn set_screen_mode(app: &mut DesignApp, mode: ScreenMode) {
    let presenting = app.ui.screen_mode == ScreenMode::Presentation;
    if mode == ScreenMode::Presentation && !presenting {
        app.ui.presentation_return = app.ui.screen_mode;
        // Presentation fits the spread to the screen; leaving it puts the user's view back.
        app.ui.presentation_view = app.view_key().zip(app.view().copied());
        app.ui.presentation_page = crate::canvas::page_in_view(app);
        app.ui.presentation_history = app.page_history().cloned();
        // Presentation is for viewing: Quick Apply, open from the menu bar, would apply its pick there.
        app.ui.palette = None;
    }
    if mode != ScreenMode::Presentation
        && presenting
        && let Some((k, v)) = app.ui.presentation_view.take()
        && app.views.contains_key(&k)
    {
        // Go Back sees the presentation as one jump to the last spread presented, and putting the
        // view back as a jump from there: the spreads in between would otherwise have replaced the
        // place the view was at with the presentation's.
        let shown = app.ui.presentation_page.take().zip(crate::canvas::page_in_view(app)).filter(|_| app.view_key() == Some(k));
        let h = app.page_history.entry(k).or_default();
        *h = app.ui.presentation_history.take().unwrap_or_default();
        if let Some(((from, at), (to, offset))) = shown {
            h.leave(from, at);
            h.visit(to, offset);
            h.visit(from, at);
        }
        if let Some(view) = app.views.get_mut(&k) {
            *view = v;
        }
    }
    // Presentation takes the whole screen: no menu bar, dock or window frame around it.
    let entering = mode == ScreenMode::Presentation;
    if entering != presenting {
        app.pending_window_commands.push(egui::ViewportCommand::Fullscreen(entering));
    }
    if app.ui.screen_mode != mode {
        // A refresh can enlarge an earlier spread and push the later ones down: both panes' views
        // (and the one Presentation will give back) follow the spread they show.
        let before = app.session.active_mut().and_then(|st| st.refresh_pasteboards_shifting().map(|old| (st.uid, old)));
        if let Some((uid, old)) = before {
            crate::canvas::keep_views_in_place(app, uid, &old);
        }
    }
    app.ui.screen_mode = mode;
}

/// The scope a theme, mode or level pick without `scope` goes to: DesignCraft's own choice while it holds one, else
/// the suite's.
fn theme_scope(app: &DesignApp) -> crate::appearance::Scope {
    if app.appearance.own_on() { crate::appearance::Scope::App } else { crate::appearance::Scope::Suite }
}
