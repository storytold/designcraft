use super::invoke::TEXT_FIELD_COMMANDS;
use super::ui_commands::ui_label;
use super::{DesignApp, Value};

/// Commands that act on the text being typed wait while an IME composes at the caret (its marked
/// text isn't typed yet): Undo and Redo (the native menu takes ⌘Z ahead of the IME), the clipboard
/// and the selection.
pub(crate) fn waits_for_ime(app: &DesignApp, id: &str) -> bool {
    app.session.tool_composing()
        && (matches!(
            id,
            "edit.undo" | "edit.redo" | "edit.cut" | "edit.copy" | "edit.clear" | "edit.duplicate" | "edit.selectAll" | "edit.deselectAll"
        ) || id.starts_with("edit.paste"))
}

/// The commands that act on the desktop window itself.
pub(super) fn is_window_control(id: &str) -> bool {
    matches!(id, "window.minimize" | "window.maximize" | "window.close" | "window.drag" | "window.resize")
}

/// Whether the host can run a window command: all of them with our own title bar, and Minimize
/// with the macOS menu bar (Window › Minimize, ⌘M).
pub(super) fn window_control_available(app: &DesignApp, id: &str) -> bool {
    app.custom_titlebar || (app.native_menu && id == "window.minimize")
}

/// Whether a UI command that needs a book, a service, a document or a selection can run; `None` for the
/// commands it doesn't decide. [`enabled`] and [`menu_enabled`] both ask it first.
fn ui_command_available(app: &DesignApp, id: &str) -> Option<bool> {
    if id == "app.exportBookPdf" {
        return Some(app.session.book.is_some());
    }
    if matches!(id, "app.preflightBook" | "app.openBookMemberWithErrors") {
        return Some(app.session.book.as_ref().is_some_and(|b| !b.documents.is_empty()));
    }
    if id == "app.inkManager" || id.starts_with("view.separations") {
        return Some(app.session.active().is_some());
    }
    if id == "app.storyEditorTable" {
        return Some(crate::story_editor::visible(app));
    }
    // Find Missing Links and Relink File Extension open only where they can act, in the menus as in the palette.
    if id == "links.findMissingDialog" {
        return Some(crate::dialogs::find_missing::enabled(app));
    }
    if id == "links.relinkExtensionDialog" {
        return Some(!cfg!(target_arch = "wasm32") && app.services.open_async.is_none() && app.session.active().is_some());
    }
    // The Control panel is drawn only over a document, and not in Presentation mode.
    if id == "window.controlBarFocus" {
        return Some(app.session.active().is_some() && app.ui.screen_mode != crate::ScreenMode::Presentation);
    }
    // The colour-management dialogs open only where their command can run. Image Color
    // Settings acts on the selection's raster images, so it needs one selected (its command
    // also runs with `ids` and no selection).
    let engine_id = match id {
        "app.assignProfiles" => "color.assignProfiles",
        "app.imageColorSettings" => "object.imageColorSettings",
        _ => return None,
    };
    let runs = designcraft_engine::find_command(engine_id).is_some_and(|c| (c.enabled)(&app.session).is_ok());
    Some(runs && (id != "app.imageColorSettings" || designcraft_engine::cmd::selection_has_raster(&app.session)))
}

/// Is a command enabled (for menu greying)?
pub fn enabled(app: &DesignApp, id: &str) -> bool {
    if let Some(available) = ui_command_available(app, id) {
        return available;
    }
    if id == crate::edit_original::EDIT_ORIGINAL {
        return (app.services.launch.is_some() || app.services.open_path.is_some()) && app.session.active().is_some();
    }
    if id == crate::reveal::REVEAL {
        return (app.services.reveal.is_some() || app.services.open_path.is_some()) && app.session.active().is_some();
    }
    if waits_for_ime(app, id) {
        return false;
    }
    if is_window_control(id) {
        return window_control_available(app, id);
    }
    // Shared docking commands DesignCraft does not provide (native panel windows, Lock Workspace).
    if matches!(id, "window.panel.window" | "window.workspace.lock") {
        return false;
    }
    match designcraft_engine::find_command(id) {
        Some(c) => (c.enabled)(&app.session).is_ok(),
        None => true,
    }
}

/// The default shortcut of a command.
pub fn default_shortcut(id: &str) -> Option<&'static str> {
    designcraft_engine::find_command(id).and_then(|c| c.shortcut).or_else(|| ui_label(id).and_then(|(_, s)| s))
}

/// The shortcut in effect for a command (the user's, else the default), as stored ("Cmd+Alt+K").
pub fn shortcut_of(app: &DesignApp, id: &str) -> Option<String> {
    crate::keys::shortcut(&app.keymap, &craft_keymap::CommandRef::new(id))
}

/// Whether the macOS menu bar can carry a shortcut ("Cmd+Shift+]") as an item's key equivalent.
/// It needs Cmd, Ctrl or Option; modifier-less shortcuts stay in the app so typing works. Option
/// (with or without Shift) on a letter, digit, symbol or Space types a character on macOS, so the
/// window takes that key before the bar sees it: such a shortcut stays in the app too, or it would
/// run nowhere (#2710).
pub fn native_key_equivalent(sc: &str) -> bool {
    let Ok(binding) = craft_keymap::Binding::parse(sc) else { return false };
    let Some(chord) = binding.trigger.chord() else { return false };
    let (mods, key) = (chord.mods, chord.key);
    if mods.cmd || mods.ctrl {
        return true;
    }
    mods.alt && !(key.is_letter() || key.is_digit() || key.is_symbol() || key == craft_keymap::Key::Space)
}

/// The shortcut a menu row shows: its own binding (a panel's), else its command's.
pub fn shortcut_label(app: &DesignApp, id: &str, params: &Value) -> Option<String> {
    let cmd = crate::keys::command_ref(id, params);
    let cmd = if app.keymap.bindable(&cmd).is_some() { cmd } else { craft_keymap::CommandRef::new(id) };
    crate::keys::shortcut_display(&app.keymap, &cmd)
}

/// The shortcut of a tool, for its button's tooltip.
pub fn tool_shortcut_label(app: &DesignApp, tool: &str) -> Option<String> {
    crate::keys::shortcut_display(&app.keymap, &crate::keys::tool(tool))
}

/// A shortcut for display: ⌃⌥⇧⌘K on macOS, Ctrl+Alt+Shift+K elsewhere.
pub fn shortcut_text(sc: &str) -> String {
    match craft_keymap::Binding::parse(sc) {
        Ok(b) => b.trigger.display(crate::keys::platform()),
        Err(_) => sc.to_string(),
    }
}

/// Check state of a toggle command (None = not a toggle).
pub fn checked(app: &DesignApp, id: &str, params: &Value) -> Option<bool> {
    Some(match id {
        "window.workspace" => params.get("name").and_then(Value::as_str) == Some(app.ui.workspace.as_str()),
        "view.rulers" => app.ui.rulers,
        "window.quickApplyTypes" => {
            let kind = params.get("type").and_then(Value::as_str).and_then(super::QuickType::parse)?;
            super::shown_types(&app.ui).contains(&kind)
        }
        "view.frameEdges" => app.ui.frame_edges,
        "app.trapPresetsSmallRows" => app.ui.trap_presets_small_rows,
        "view.showHiddenSpreads" => crate::canvas::shows_hidden_spreads(app),
        "view.overprintPreview" => app.ui.overprint_preview,
        _ if id == "view.separationsAll" || id.starts_with(crate::separations::PLATE_COMMAND) => crate::separations::plate_command_checked(app, id),
        "view.separations" => {
            if let Some(view) = params.get("view").and_then(Value::as_str) {
                return Some(crate::separations::View::of(&app.ui).name() == view);
            }
            let sep = app.ui.separations.as_ref();
            if let Some(ink) = params.get("toggle").and_then(Value::as_str) {
                return Some(sep.is_some_and(|x| x.shows(ink, crate::separations::cached_sheet(app).as_deref())));
            }
            match (params.get("plate"), params.get("inkLimit")) {
                (Some(Value::Null), _) => sep.is_none(),
                (Some(Value::String(s)), _) if s == "all" => sep.is_some_and(|x| x.plate.is_none()),
                (Some(Value::String(s)), _) => sep.and_then(|x| x.plate.as_deref()).is_some_and(|p| {
                    // Checked when picking `s` now would keep the plate already picked.
                    p == crate::separations::stored_name_on(crate::separations::cached_sheet(app).as_deref(), s)
                }),
                (None, Some(v)) => sep.and_then(|x| x.ink_limit).is_some_and(|l| Some(f64::from(l)) == v.as_f64()),
                _ => false,
            }
        }
        "view.fastDisplay" => app.ui.display_quality == designcraft_render::DisplayQuality::Fast,
        "view.typicalDisplay" => app.ui.display_quality == designcraft_render::DisplayQuality::Typical,
        "view.highQualityDisplay" => app.ui.display_quality == designcraft_render::DisplayQuality::High,
        "view.guides" => app.ui.guides,
        "view.lockGuides" => app.ui.guides_locked,
        "view.lockColumnGuides" => app.session.active().is_some_and(|d| d.doc.settings.column_guides_locked),
        "view.snapToGuides" => app.ui.snap_to_guides,
        "view.snapToDocumentGrid" => app.ui.snap_to_document_grid,
        "view.smartGuides" => app.ui.smart_guides,
        "view.baselineGrid" => app.ui.baseline_grid,
        "view.documentGrid" => app.ui.document_grid,
        "view.textThreads" => app.ui.text_threads,
        "view.linkBadge" => app.ui.link_badge,
        "view.hiddenCharacters" => app.ui.hidden_characters,
        "view.taggedFrames" => app.ui.tagged_frames,
        "view.storyEditorStyleColumn" => app.ui.story_editor_style_column,
        "view.storyEditorDepthRuler" => app.ui.story_editor_depth_ruler,
        "view.storyEditorParagraphMarks" => app.ui.story_editor_paragraph_marks,
        "changes.track" => app.session.active().is_some_and(|d| d.doc.settings.track_changes),
        // Start Row: checked when every body row the command targets starts where the item says.
        // Rows inside cells merged across rows take no Start Row, as the command skips them. Without
        // a table target the item is unchecked, so the native menu still builds it checkable.
        "table.setKeepOptions" => {
            let start: designcraft_doc::StartParagraph = serde_json::from_value(params.get("start")?.clone()).ok()?;
            start_row_checked(app, start).unwrap_or(false)
        }
        // Pressed, as the Bulleted and Numbered List buttons: every paragraph the command applies
        // to (selected text, cells or text frames) has it.
        "list.bullets" | "list.numbers" => {
            app.session.selection_has_list(if id == "list.bullets" { designcraft_doc::ListType::Bullets } else { designcraft_doc::ListType::Numbers })
        }
        "window.controlBar" => app.ui.control_bar && app.ui.hidden_panels == 0,
        "window.controlBarMode" => {
            let table = crate::selection_context::control_bar_mode(app) == crate::state::ControlBarMode::Table;
            match params.get("mode").and_then(Value::as_str) {
                Some("character") => !table && !app.ui.control_bar_para_mode,
                Some("paragraph") => !table && app.ui.control_bar_para_mode,
                Some("table") => table,
                None => app.ui.control_bar_para_mode,
                Some(_) => return None,
            }
        }
        "window.controlBarDock" => match params.get("dock").and_then(Value::as_str) {
            Some("top") => app.ui.control_bar_dock == crate::ControlBarDock::Top,
            Some("bottom") => app.ui.control_bar_dock == crate::ControlBarDock::Bottom,
            None => app.ui.control_bar_dock == crate::ControlBarDock::Bottom,
            Some(_) => return None,
        },
        "window.split" => app.split,
        "window.newWindow" => app.second_window,
        "view.proofColors" => app.ui.proof_colors,
        "view.flattenerPreview" => app.ui.flattener_highlight != crate::state::FlattenerHighlight::None,
        "view.tagMarkers" => app.ui.tag_markers,
        "view.screenMode" => {
            let mode = match params.get("mode").and_then(Value::as_str) {
                Some("normal") => crate::ScreenMode::Normal,
                Some("preview") => crate::ScreenMode::Preview,
                Some("bleed") => crate::ScreenMode::Bleed,
                Some("slug") => crate::ScreenMode::Slug,
                Some("presentation") => crate::ScreenMode::Presentation,
                _ => return None,
            };
            app.ui.screen_mode == mode
        }
        "view.rotateSpread" => match params.get("angle").and_then(Value::as_i64) {
            Some(0) => app.session.active().is_some_and(|st| st.doc.spreads.iter().all(|sp| sp.pages.first().is_none_or(|p| p.view_rotation == 0))),
            _ => return None,
        },
        "view.proofSetup" => match (params.get("target").and_then(Value::as_str), params.get("simulatePaper")) {
            (Some(t), _) => app.ui.proof_setup.target.id() == t,
            (None, Some(_)) => app.ui.proof_setup.simulate_paper,
            _ => return None,
        },
        "edit.dynamicSpelling" => app.ui.dynamic_spelling,
        "app.preflightForAll" => app.session.prefs.preflight.enable_for_all,
        "app.preflightBeforeOutput" => app.session.prefs.preflight.check_before_output,
        "app.language" => app.ui.language == params.get("lang").and_then(Value::as_str).unwrap_or(""),
        "app.flattener" => app.ui.pdf_export.resolved_flatten(&app.ui.flattener) == params.get("preset").and_then(Value::as_str).unwrap_or(""),
        "window.taskBar" => app.ui.task_bar,
        "window.taskBarPin" => app.ui.task_bar_pin.is_some(),
        "window.toolsDoubleColumn" => app.ui.tools_double_column,
        "view.togglePreview" => app.ui.screen_mode == crate::ScreenMode::Preview,
        "view.togglePresentation" => app.ui.screen_mode == crate::ScreenMode::Presentation,
        "window.brightness" => params.get("brightness").and_then(Value::as_str) == Some(app.ui.brightness.id()),
        "window.theme" => {
            let theme = params.get("theme").and_then(Value::as_str);
            match params.get("slot").and_then(Value::as_str) {
                // An Appearance row: the theme its mode's slot holds, whichever mode shows.
                Some(slot @ ("light" | "dark")) => {
                    // Unchecked until the first sync, so a native menu built before it makes the row checkable.
                    let Some(selection) = app.appearance.selection() else { return Some(false) };
                    let pair = &selection.theme;
                    theme == Some(if slot == "dark" { pair.dark.as_str() } else { pair.light.as_str() })
                }
                _ => theme == Some(app.appearance.look().theme.as_str()),
            }
        }
        // The Appearance menu's mode toggle is a plain row.
        "window.appearanceMode" if params.get("mode").and_then(Value::as_str) == Some("next") => return None,
        "window.appearanceMode" => {
            let mode = app.appearance.selection().and_then(|sel| serde_json::to_value(sel.mode).ok());
            params.get("mode").is_some_and(|m| Some(m) == mode.as_ref())
        }
        "type.storyDirection" => {
            let st = app.session.active()?;
            let sid = st
                .selection
                .text
                .map(|t| t.story)
                .or_else(|| st.selection.items.iter().find_map(|i| st.doc.item(*i)?.text_frame().map(|t| t.story)))?;
            st.doc.story(sid)?.vertical == params.get("vertical").and_then(Value::as_bool)?
        }
        // The rows that set a direction show the one the selection has.
        "type.para" => {
            let direction = serde_json::from_value(params.get("attrs")?.get("direction")?.clone()).ok()?;
            app.session.selection_has_para_direction(direction)
        }
        "story.setDirection" => {
            let direction: designcraft_doc::TextDirection = serde_json::from_value(params.get("direction")?.clone()).ok()?;
            // No document yet: a check row all the same, so the native menu bar builds it as one.
            let Some(st) = app.session.active() else { return Some(false) };
            let stories = st.selected_story_ids();
            !stories.is_empty() && stories.iter().all(|sid| st.doc.story(*sid).is_some_and(|story| story.direction == direction))
        }
        _ => return None,
    })
}

/// Enablement for menu display (UI commands need a document unless they're app/window-level).
pub fn menu_enabled(app: &DesignApp, id: &str) -> bool {
    if waits_for_ime(app, id) {
        return false;
    }
    if is_window_control(id) {
        return window_control_available(app, id);
    }
    if id == "app.loadGlyphInFind" {
        return super::run::selected_glyph_char(app).is_some();
    }
    if let Some(available) = ui_command_available(app, id) {
        return available;
    }
    if matches!(id, "app.justificationDialog" | "app.hyphenationDialog") {
        return enabled(app, "type.para");
    }
    // The dialogs edit the selected cells; `table.setCell` also takes a table by id, so it is
    // enabled without one.
    if matches!(
        id,
        "app.cellOptionsTextDialog"
            | "app.cellOptionsGraphicsDialog"
            | "app.cellOptionsDialog"
            | "app.cellOptionsRowsDialog"
            | "app.diagonalLinesDialog"
    ) {
        return enabled(app, "table.options");
    }
    if id == "app.insertIndentToHere" {
        return enabled(app, "text.insert");
    }
    // With no insertion point it opens Create Table, so its shortcut works (a disabled macOS menu
    // item would swallow the key).
    if id == "app.insertTableDialog" {
        return app.session.active().is_some();
    }
    if id == "app.createTableDialog" {
        return crate::dialogs::table_forms::create_table_enabled(app) || app.ui.table_cursor.is_some();
    }
    if matches!(
        id,
        "app.alternatingFillsDialog" | "app.alternatingRowStrokesDialog" | "app.alternatingColumnStrokesDialog" | "app.tableOptionsDialog"
    ) {
        return enabled(app, "table.options");
    }
    if id == "app.graphicCell" {
        return enabled(app, "table.placeGraphic");
    }
    if id == "app.fittingOptions" {
        // The dialog reads the first selected item. The other graphic commands look at the whole selection.
        return app.session.active().is_some_and(|st| {
            let first = st.selection.items.first().and_then(|id| st.doc.item(*id));
            first.is_some_and(|it| it.graphic().is_some() && !it.locked && st.doc.layer(it.layer).is_none_or(|layer| !layer.locked))
        });
    }
    if id.starts_with("fit.") || id == "object.clearFittingOptions" {
        if app.session.active().is_some_and(|st| st.selection.anchored.is_some()) {
            return id == "fit.contentProportionally" && enabled(app, "object.fit");
        }
        let command = if id == "object.clearFittingOptions" { id } else { "object.fit" };
        return enabled(app, command)
            && (id == "fit.frameToContent"
                || app.session.active().is_some_and(|st| {
                    st.selection
                        .items
                        .iter()
                        .filter_map(|id| st.doc.item(*id))
                        .any(|it| it.graphic().is_some() && !it.locked && st.doc.layer(it.layer).is_none_or(|layer| !layer.locked))
                }));
    }
    // Em Space and En Space go in at an insertion point only; they do not replace selected text.
    if matches!(id, "app.insertEmSpace" | "app.insertEnSpace") {
        let caret = app.session.active().and_then(|d| d.selection.text).is_some_and(|t| t.is_caret());
        return caret && enabled(app, "text.insert");
    }
    // Go to Row runs on a named table from anywhere; the menu item needs the selection in a table.
    if id == "table.goToRow" {
        return enabled(app, "table.selectColumn");
    }
    // Story Direction runs on a named story/frame from anywhere; the menu items need selected text or a text frame.
    if id == "story.setDirection" {
        return enabled(app, "type.storyDirection");
    }
    if id == "guide.selectAll" && (!app.ui.guides || app.ui.guides_locked) {
        return false;
    }
    // As InDesign's: Convert Text to Table wants selected text outside a table, Convert Table to
    // Text a table.
    if id == "app.convertTextToTableDialog" {
        let selected = app.session.active().and_then(|d| d.selection.text).is_some_and(|t| t.cell.is_none() && !t.is_caret());
        return selected && enabled(app, "table.convertFromText");
    }
    if id == "app.convertTableToTextDialog" {
        return enabled(app, "table.convertToText");
    }
    if id == "view.goBack" || id == "view.goForward" {
        return crate::canvas::can_go_through_history(app, if id == "view.goBack" { -1 } else { 1 });
    }
    if id == crate::edit_original::EDIT_ORIGINAL || id == crate::edit_original::EDIT_WITH {
        return crate::edit_original::available(app);
    }
    if id == crate::reveal::REVEAL {
        return crate::reveal::available(app);
    }
    if ui_label(id).is_some() {
        return app.session.active().is_some() || id.starts_with("app.") || id.starts_with("window.") || id.starts_with("help.");
    }
    enabled(app, id)
}

/// A menu row's enablement: [`menu_enabled`], and a Start Row item (`table.setKeepOptions` with a
/// `start`) also needs a target table that takes one. Keep with Next Row applies to any table.
pub fn menu_item_enabled(app: &DesignApp, id: &str, params: &Value) -> bool {
    if id == "table.setKeepOptions"
        && params.get("start").is_some()
        && let Some((story, table)) = app.session.active().and_then(|st| selected_table(st).map(|t| (st.doc.story(t.0), t.1)))
        && story.is_some_and(|host| !host.takes_row_start(table))
    {
        return false;
    }
    menu_enabled(app, id)
}

/// Whether a native menu bar item can be chosen: as in the in-window menus, but the editing
/// commands a focused text field takes are always available to it.
pub fn native_menu_enabled(app: &DesignApp, ctx: &egui::Context, id: &str) -> bool {
    (ctx.text_edit_focused() && TEXT_FIELD_COMMANDS.contains(&id)) || (presentation_allows(app, id) && menu_enabled(app, id))
}

/// The commands keys and the macOS menu bar run while presenting: screen modes and Presentation's own, zoom and fit,
/// pages and spreads, the display quality, Save and Quit. None of them changes the document; Go to Page, Save and Quit
/// may open their dialogs.
const PRESENTATION_COMMANDS: &[&str] = &[
    "view.screenMode",
    "view.togglePreview",
    "view.togglePresentation",
    "view.presentationBackground",
    "view.zoomIn",
    "view.zoomOut",
    "view.zoom",
    "view.actualSize",
    "view.fitPage",
    "view.fitSpread",
    "view.entirePasteboard",
    "view.firstPage",
    "view.lastPage",
    "view.nextPage",
    "view.previousPage",
    "view.nextSpread",
    "view.previousSpread",
    "view.goBack",
    "view.goForward",
    "view.goToPage",
    "view.typicalDisplay",
    "view.highQualityDisplay",
    "view.fastDisplay",
    "app.save",
    "app.quit",
];

/// Whether a key or the macOS menu bar may run command `id` now. Presentation is for viewing: there they run only
/// [`PRESENTATION_COMMANDS`] and the window controls; editing, tools, panels and the other View commands wait until it
/// ends. Automation (`DesignApp::run`, the control channel) is not limited.
pub fn presentation_allows(app: &DesignApp, id: &str) -> bool {
    app.ui.screen_mode != crate::ScreenMode::Presentation || PRESENTATION_COMMANDS.contains(&id) || is_window_control(id)
}

/// The table a table command with no target acts on: the selected cells', or the one holding the
/// caret or the selection's focus. `None` outside a table (footnote text is addressed as a cell
/// too, but isn't in one).
fn selected_table(st: &designcraft_engine::DocState) -> Option<(designcraft_doc::StoryId, u64)> {
    match (st.selection.cells, st.selection.text) {
        (Some(c), _) => Some((c.story, c.table)),
        (None, Some(t)) => match t.cell {
            Some(c) if c.footnote_id().is_none() => Some((t.story, c.table)),
            Some(_) => None,
            None => Some((t.story, st.doc.story(t.story)?.table_at(t.focus)?)),
        },
        (None, None) => None,
    }
}

/// Whether every body row the Start Row command targets, other than rows inside cells merged
/// across rows, starts at `start`; `None` without a table target or for a table nested in a cell,
/// which takes no Start Row. A caret in a cell addresses its owner cell's row, as the break
/// character does.
fn start_row_checked(app: &DesignApp, start: designcraft_doc::StartParagraph) -> Option<bool> {
    let st = app.session.active()?;
    let (story, table) = selected_table(st)?;
    let host = st.doc.story(story)?;
    if !host.takes_row_start(table) {
        return None;
    }
    let t = host.find_table(table)?;
    let (r0, r1) = match (st.selection.cells, st.selection.text.and_then(|t| t.cell)) {
        (Some(c), _) => (c.range.r0, c.range.r1),
        (None, Some(c)) => {
            let (row, _) = t.owner(c.row, c.col);
            (row, row)
        }
        (None, None) => (0, t.rows.len().saturating_sub(1)),
    };
    let groups = t.row_group_starts();
    let mut body = (r0..=r1)
        .zip(t.rows.get(r0..=r1)?)
        .filter(|&(r, row)| row.kind == designcraft_doc::RowKind::Body && groups.get(r).copied().unwrap_or(false))
        .peekable();
    Some(body.peek().is_some() && body.all(|(_, row)| row.start == start))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Regression: the rows of the colour-management dialogs grey out where their command can't run, though the
    /// in-window menus otherwise enable every `app.` command.
    #[test]
    fn colour_dialog_rows_need_a_document_and_a_selected_raster() {
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        assert!(!menu_enabled(&app, "app.assignProfiles"), "no document");
        app.run("file.new", json!({})).unwrap();
        assert!(menu_enabled(&app, "app.assignProfiles"));
        assert!(!menu_enabled(&app, "app.imageColorSettings"), "no raster image selected");
        let png = designcraft_render::Rendered { width: 8, height: 8, pixels: vec![200; 256] }.to_png();
        let placed = app.run("file.place", json!({"base64": designcraft_engine::cmd::base64_encode(&png), "name": "a.png", "x": 0, "y": 0}));
        app.run("selection.set", json!({"ids": [placed.unwrap()["id"]]})).unwrap();
        assert!(menu_enabled(&app, "app.imageColorSettings"));
    }

    /// The in-window menus grey Find Missing Links as the command palette does: with a document but no missing
    /// graphic there is nothing to find.
    #[test]
    fn find_missing_links_row_needs_a_missing_graphic() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        assert_eq!(menu_enabled(&app, "links.findMissingDialog"), enabled(&app, "links.findMissingDialog"));
        assert!(!menu_enabled(&app, "links.findMissingDialog"), "no missing graphic");
    }

    #[test]
    fn story_set_direction_menu_requires_text_or_frame_selection() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        assert!(!menu_enabled(&app, "story.setDirection"));
        let frame = app.run("frame.create", json!({"rect": [0, 0, 100, 100], "content": "text", "text": "a"})).unwrap();
        let fid = frame["id"].as_u64().unwrap();
        app.run("selection.set", json!({"ids": [fid]})).unwrap();
        assert!(menu_enabled(&app, "story.setDirection"));
        app.run("selection.set", json!({"ids": []})).unwrap();
        assert!(!menu_enabled(&app, "story.setDirection"));
    }

    #[test]
    fn direction_menu_rows_are_check_rows_without_a_document() {
        let app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        assert_eq!(checked(&app, "story.setDirection", &json!({"direction": "rightToLeft"})), Some(false));
        assert_eq!(checked(&app, "type.para", &json!({"attrs": {"direction": "rightToLeft"}, "mirrorAlign": true})), Some(false));
    }

    #[test]
    fn direction_menu_rows_check_the_direction_of_the_selection() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let frame = app.run("frame.create", json!({"rect": [0, 0, 100, 100], "content": "text", "text": "a"})).unwrap();
        app.run("selection.set", json!({"ids": [frame["id"].as_u64().unwrap()]})).unwrap();
        let (para, story) = (|dir: &str| json!({"attrs": {"direction": dir}, "mirrorAlign": true}), |dir: &str| json!({"direction": dir}));
        assert_eq!(checked(&app, "type.para", &para("leftToRight")), Some(true));
        assert_eq!(checked(&app, "type.para", &para("rightToLeft")), Some(false));
        assert_eq!(checked(&app, "story.setDirection", &story("leftToRight")), Some(true));
        app.run("story.setDirection", story("rightToLeft")).unwrap();
        app.run("type.para", para("rightToLeft")).unwrap();
        assert_eq!(checked(&app, "type.para", &para("rightToLeft")), Some(true));
        assert_eq!(checked(&app, "type.para", &para("leftToRight")), Some(false));
        assert_eq!(checked(&app, "story.setDirection", &story("rightToLeft")), Some(true));
        assert_eq!(checked(&app, "story.setDirection", &story("leftToRight")), Some(false));
        assert_eq!(checked(&app, "type.para", &json!({"attrs": {"align": "left"}})), None);
    }

    /// A table nested in a cell takes no Start Row: the item stays unchecked and the command is
    /// refused. The table that holds it still takes one.
    #[test]
    fn start_row_is_unchecked_and_refused_in_a_nested_table() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let sid = app.run("frame.create", json!({"rect": [72, 72, 372, 672], "content": "text", "caret": false})).unwrap()["story"].clone();
        app.run("text.select", json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
        let outer = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap()["table"].clone();
        // The caret is in the new table's first cell, so this table nests there and keeps the caret.
        app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
        let next_frame = json!({"start": "nextFrame"});
        assert_eq!(checked(&app, "table.setKeepOptions", &next_frame), Some(false));
        for start in ["anywhere", "nextColumn", "nextFrame", "nextPage", "nextOddPage", "nextEvenPage"] {
            assert!(!menu_item_enabled(&app, "table.setKeepOptions", &json!({"start": start})), "{start} in a nested table");
        }
        assert!(menu_item_enabled(&app, "table.setKeepOptions", &json!({"keepWithNext": true})), "Keep with Next still applies");
        assert!(app.run("table.setKeepOptions", next_frame.clone()).is_err());
        assert_eq!(checked(&app, "table.setKeepOptions", &next_frame), Some(false));
        app.run("table.select", json!({"story": sid, "table": outer, "rows": [1, 1], "cols": [0, 1]})).unwrap();
        app.run("table.setKeepOptions", next_frame.clone()).unwrap();
        assert_eq!(checked(&app, "table.setKeepOptions", &next_frame), Some(true));
        assert!(menu_item_enabled(&app, "table.setKeepOptions", &next_frame));
    }
}
