use super::invoke::{activate, pointer_zoom_params};
use super::{DesignApp, ScreenMode, json};

/// The command a paste event stands for besides plain Paste. egui-winit turns every ⌘+V chord into
/// `Event::Paste` with the clipboard's text and drops the key press, and the keymap reads the chord
/// from the frame's final modifiers, which miss a chord released within the frame; the modifiers
/// held when it went down tell them apart. `None` when the chord is another one. The macOS menu
/// bar hands plain ⌘V back as a paste, and any other chord as a key press.
#[cfg(not(target_arch = "wasm32"))]
pub fn paste_chord_command(app: &DesignApp, modifiers: egui::Modifiers) -> Option<&'static str> {
    let id = "edit.pasteInPlace";
    let platform = app.keymap.platform();
    let held = craft_keymap::Mods::from_egui(&modifiers, platform);
    let pressed = craft_keymap::Chord::new(held, craft_keymap::Key::V);
    let bound = app
        .keymap
        .bindings(&craft_keymap::CommandRef::new(id))
        .iter()
        .any(|b| !b.trigger.is_double() && b.trigger.chord().is_some_and(|c| c.effective(platform) == pressed));
    bound.then_some(id)
}

/// Global keyboard shortcuts: menu commands, panels and tools, through the keymap.
pub fn shortcuts(app: &mut DesignApp, ctx: &egui::Context) {
    app.sync_keymap();
    // Only a focused text field takes the keys: the canvas (or a button) having focus after a click
    // must not swallow tool shortcuts until Esc clears it.
    #[cfg(target_os = "macos")]
    if quit_key_through_dialog(app, ctx) {
        return;
    }
    if ctx.text_edit_focused() || keys_taken(app, ctx) {
        return;
    }
    // Nothing is typed in Presentation, so a text caret left from before doesn't keep letters from their shortcuts.
    let typing = app.session.wants_text() && app.ui.screen_mode != ScreenMode::Presentation;
    let keys = ctx.input_mut(|i| take_keys(app, i, typing));
    run_keys(app, ctx, keys, typing);
}

/// Whether a dialog alone has the keys: no Quick Apply, IME composition, context menu or menu search, no shortcut being
/// recorded and no focused text field.
#[cfg(any(target_os = "macos", test))]
pub(super) fn dialog_alone_has_keys(dialog_open: bool, other_takes: bool, recording: bool, text_focused: bool) -> bool {
    dialog_open && !other_takes && !recording && !text_focused
}

/// Takes the press of a key bound to Quit out of `events` and says whether there was one.
#[cfg(any(target_os = "macos", test))]
pub(super) fn take_quit_press(app: &DesignApp, events: &mut Vec<egui::Event>) -> bool {
    let platform = app.keymap.platform();
    let bindings = app.keymap.bindings(&craft_keymap::CommandRef::new("app.quit"));
    let at = events.iter().position(|e| {
        let egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } = e else { return false };
        bindings.iter().any(|b| {
            !b.trigger.is_double()
                && b.trigger.chord().is_some_and(|c| craft_keymap::egui::matches(&c.effective(platform), *key, modifiers, platform))
        })
    });
    at.map(|i| events.remove(i)).is_some()
}

/// macOS only: the menu hands ⌘Q back as a key press, which a dialog would take. Quit runs as the menu's click does, as
/// the window's close button does, while a dialog alone has the keys. Returns whether it ran.
#[cfg(target_os = "macos")]
fn quit_key_through_dialog(app: &mut DesignApp, ctx: &egui::Context) -> bool {
    let other =
        app.ui.palette.is_some() || app.session.tool_composing() || crate::canvas::context_menu_open(ctx) || crate::chrome::search_had_focus(ctx);
    if !dialog_alone_has_keys(app.ui.dialog.is_some(), other, app.shortcut_recording(), ctx.text_edit_focused()) {
        return false;
    }
    if !ctx.input_mut(|i| take_quit_press(app, &mut i.events)) {
        return false;
    }
    activate(app, "app.quit", &serde_json::Value::Null);
    true
}

/// Keys that a floating panel in its own OS window left over (craft-ui's
/// `DockOutput::forwarded_events`, with the modifiers held in that window): they run the main
/// window's shortcuts, clipboard and tool keys in the frame they arrive, so the keyboard works
/// while a floating window has focus. They act on the current pane, as in the main window. craft-ui
/// forwards nothing while one of that window's widgets has keyboard focus.
pub fn forwarded_shortcuts(app: &mut DesignApp, ctx: &egui::Context, events: Vec<egui::Event>, modifiers: egui::Modifiers) {
    if events.is_empty() || keys_taken(app, ctx) {
        return;
    }
    app.sync_keymap();
    // The panels are drawn with the main window's pane; the keys act on the current one, which can be New Window's.
    let drawn = (app.pane != app.focus_pane).then_some(app.pane);
    app.switch_pane(app.focus_pane);
    // Nothing is typed in Presentation, so a text caret left from before doesn't keep letters from their shortcuts.
    let typing = app.session.wants_text() && app.ui.screen_mode != ScreenMode::Presentation;
    // The keymap dispatches from an input state: the main window's, with the floating window's
    // keys and modifiers in place of its own.
    let mut input = ctx.input(|i| i.clone());
    input.events = events;
    input.modifiers = modifiers;
    let keys = take_keys(app, &mut input, typing);
    run_keys(app, ctx, keys, typing);
    crate::canvas::forwarded_keys(app, input.events, modifiers);
    if let Some(pane) = drawn {
        app.switch_pane(pane);
    }
}

/// The Escape the craft UI runtime kept from egui for itself and no component took this pass (read last in the UI, as the
/// runtime asks): with nothing focused and no egui widget or popup of the app's holding focus, the key stage strips Escape
/// and routes it to the window. It does what Escape does in the app: cancels the open dialog, closes Quick Apply, leaves
/// Presentation, and goes back to the Selection tool.
pub fn window_escape(app: &mut DesignApp, ctx: &egui::Context) {
    use craft_ui::runtime::keys::{Intent, with_window_intents};
    if !with_window_intents(ctx, false, |window| window.take(Intent::Cancel)) {
        return;
    }
    if app.ui.dialog.is_some() {
        crate::dialogs::cancel(app);
    } else if app.ui.palette.is_some() {
        app.ui.palette = None;
    } else if app.ui.screen_mode == ScreenMode::Presentation {
        let _ = app.run("view.togglePresentation", json!({}));
    } else if !app.session.wants_text() && app.session.tool_id() != "selection" && !app.session.tool_busy() && app.ui.flyout.is_none() {
        app.select_tool("selection");
    }
}

/// Whether something other than the shortcuts has the keyboard: a dialog or Quick Apply, an input
/// method composing at the text caret, an open canvas context menu (Escape closes it, as a
/// native menu would) or the menu search.
pub(super) fn keys_taken(app: &DesignApp, ctx: &egui::Context) -> bool {
    app.ui.dialog.is_some()
        || app.ui.palette.is_some()
        || app.session.tool_composing()
        || crate::canvas::context_menu_open(ctx)
        || crate::chrome::search_had_focus(ctx)
}

/// The key presses [`take_keys`] took from an input, run by [`run_keys`] once the input is
/// released: commands may read the context.
struct Keys {
    /// Presentation keys in order.
    presentation: Vec<PresentationKey>,
    hits: Vec<craft_keymap::Hit>,
    /// The styles whose shortcuts were pressed.
    styles: Vec<StylePress>,
    /// An Esc press that nothing took.
    escape: bool,
}

/// Takes the presentation keys and the command, panel and tool shortcuts out of `input`'s key
/// presses.
fn take_keys(app: &mut DesignApp, input: &mut egui::InputState, typing: bool) -> Keys {
    let presentation = if app.ui.screen_mode == ScreenMode::Presentation { presentation_keys(app, input, typing) } else { Vec::new() };
    let contexts: &[&str] = if typing { &[crate::keys::TEXT_CONTEXT] } else { &[] };
    let active = craft_keymap::Active { panel: None, contexts, typing };
    // Presses the dispatcher leaves alone: Clear (the active tool deletes). Copy, Cut and Paste
    // stay too (the dispatcher's default): the canvas and text tools handle them, and Paste
    // carries the text.
    let accept = |hit: &craft_keymap::Hit| !(hit.exact && hit.cycle.is_empty() && hit.command.id == "edit.clear");
    let hits = app.key_dispatcher.dispatch_filtered(input, &app.keymap, &active, accept);
    let styles = style_keys(app, input, typing);
    let escape = input.events.iter().any(
        |e| matches!(e, egui::Event::Key { key: egui::Key::Escape, pressed: true, repeat: false, modifiers, .. } if !modifiers.command && !modifiers.alt),
    );
    Keys { presentation, hits, styles, escape }
}

/// Takes the presses of style shortcuts out of `input`: paragraph and character style shortcuts while the active
/// document has a text caret or selection, cell and table style shortcuts while it has a target table (the caret in a
/// table, or a cell selection). A chord an app command holds is never a style's.
fn style_keys(app: &mut DesignApp, input: &mut egui::InputState, typing: bool) -> Vec<StylePress> {
    let platform = app.keymap.platform();
    // Where Apply Cell Style is enabled, a cell or table style has cells to apply to.
    let in_table = designcraft_engine::find_command("style.cell.apply").is_some_and(|c| (c.enabled)(&app.session).is_ok());
    let Some(st) = app.session.active() else { return Vec::new() };
    let in_text = st.selection.text.is_some();
    let document = (st.uid, st.identity_epoch);
    let styles = &st.doc.styles;
    let mut kinds: Vec<(StyleKind, &String, &String)> = Vec::new();
    if in_text {
        kinds.extend(styles.paragraph.iter().map(|s| (StyleKind::Paragraph, &s.name, &s.shortcut)));
        kinds.extend(styles.character.iter().map(|s| (StyleKind::Character, &s.name, &s.shortcut)));
    }
    if in_table {
        kinds.extend(styles.cell.iter().map(|s| (StyleKind::Cell, &s.name, &s.shortcut)));
        kinds.extend(styles.table.iter().map(|s| (StyleKind::Table, &s.name, &s.shortcut)));
    }
    let held: Vec<(craft_keymap::Chord, StyleKind, String)> = kinds
        .into_iter()
        .filter(|(_, _, sc)| !sc.is_empty())
        .filter_map(|(kind, name, sc)| Some((craft_keymap::Chord::parse(sc).ok()?.effective(platform), kind, name.clone())))
        .collect();
    if held.is_empty() {
        return Vec::new();
    }
    let keymap = &app.keymap;
    let mut presses = app.key_dispatcher.take_chords(input, platform, typing, |candidates| {
        let candidates: Vec<craft_keymap::Chord> = candidates.iter().map(|c| c.effective(platform)).collect();
        // A chord an app command holds stays the command's, also where the dispatcher left its press (Clear).
        if candidates.iter().any(|c| !keymap.holders(c).is_empty()) {
            return None;
        }
        let (_, kind, name) =
            candidates.iter().filter(|c| keymap.typing_rule().fires(c, platform)).find_map(|c| held.iter().find(|(h, _, _)| h == c))?;
        Some(StylePress { kind: *kind, name: name.clone(), document, table: None })
    });
    for press in &mut presses {
        press.table = table_target(app, press.kind);
    }
    presses
}

/// The table a cell or table style press applies to, as the apply commands find it: `[story, table, range]`, the range
/// (the target cells) only for a cell style. `None` for paragraph and character styles.
fn table_target(app: &mut DesignApp, kind: StyleKind) -> Option<serde_json::Value> {
    let cell = match kind {
        StyleKind::Cell => true,
        StyleKind::Table => false,
        StyleKind::Paragraph | StyleKind::Character => return None,
    };
    let info = app.session.execute("table.get", &json!({"cells": false})).ok()?;
    Some(json!([info["story"], info["table"], if cell { info["range"].clone() } else { serde_json::Value::Null }]))
}

/// The kinds of style whose shortcut a press can fire.
#[derive(Clone, Copy)]
enum StyleKind {
    Paragraph,
    Character,
    Cell,
    Table,
}

/// A press of a style's shortcut: the style, the document `(uid, identity epoch)` it was pressed in and, for a cell or
/// table style, the [`table_target`] it was pressed at.
struct StylePress {
    kind: StyleKind,
    name: String,
    document: (u64, u64),
    table: Option<serde_json::Value>,
}

/// Runs what [`take_keys`] took, then Esc's return to the Selection tool.
fn run_keys(app: &mut DesignApp, ctx: &egui::Context, keys: Keys, typing: bool) {
    for key in keys.presentation {
        match key {
            // A second Esc in the same pass must not enter Presentation again.
            PresentationKey::Leave if app.ui.screen_mode == ScreenMode::Presentation => {
                let _ = app.run("view.togglePresentation", json!({}));
            }
            PresentationKey::Leave => {}
            PresentationKey::Step(step) => crate::canvas::step_spread(app, step),
            PresentationKey::Background(bg) => {
                let _ = app.run("view.presentationBackground", json!({"color": bg.name()}));
            }
        }
    }
    for hit in keys.hits {
        // No editing, tool or panel change while presenting, also after a Shift+W earlier in the pass: the press was taken
        // and does nothing.
        let presenting = app.ui.screen_mode == ScreenMode::Presentation;
        if presenting && (!hit.cycle.is_empty() || !super::state::presentation_allows(app, &crate::keys::runs(&hit.command).0)) {
            continue;
        }
        if !hit.cycle.is_empty() {
            // Tools sharing a key: the press after the group's current tool selects the next one.
            let current = app.session.tool_id();
            let tools: Vec<&str> = hit.cycle.iter().filter_map(crate::keys::tool_of).collect();
            let next = tools.iter().position(|t| *t == current).and_then(|i| tools.get((i + 1) % tools.len())).or(tools.first());
            if let Some(tool) = next.map(|t| t.to_string()) {
                log::debug!("tool shortcut -> {tool}");
                app.select_tool(&tool);
            }
        } else if let Some(tool) = crate::keys::tool_of(&hit.command).map(str::to_string) {
            log::debug!("tool shortcut -> {tool}");
            app.select_tool(&tool);
        } else {
            // Like choosing the menu item: "…" commands open their dialog.
            // Zoom In/Out by key zoom around the pointer while it is over the canvas.
            // A panel's command opens the panel the way its menu row does: `window.panel` with the panel.
            let (id, params) = crate::keys::runs(&hit.command);
            match pointer_zoom_params(ctx, &id) {
                Some(p) => activate(app, &id, &p),
                None => activate(app, &id, &params),
            }
        }
    }
    // A style shortcut applies the style as a menu item does.
    // App commands run first; one that changed the active document (Close, Next Window), or the target table or cells
    // (an Undo that put the selection back in another table), leaves the style unapplied.
    for press in keys.styles {
        if app.ui.screen_mode == ScreenMode::Presentation || app.session.active().map(|st| (st.uid, st.identity_epoch)) != Some(press.document) {
            continue;
        }
        if press.table.is_some() && table_target(app, press.kind) != press.table {
            continue;
        }
        let params = json!({"name": press.name});
        let (id, applied) = match press.kind {
            StyleKind::Paragraph => ("style.paragraph.apply", None),
            StyleKind::Character => ("style.character.apply", None),
            StyleKind::Cell => ("style.cell.apply", Some("Applied cell style {name}")),
            StyleKind::Table => ("style.table.apply", Some("Applied table style {name}")),
        };
        match applied {
            None => activate(app, id, &params),
            // The cells change away from the keyboard focus, so screen readers hear what changed.
            Some(applied) => {
                if app.run(id, params).is_ok() {
                    let lang = &app.ui.language;
                    let message = crate::i18n::tr(lang, applied).replace("{name}", crate::i18n::style_name(lang, &press.name));
                    craft_ui::runtime::access::announce(ctx, message, craft_ui::runtime::access::Politeness::Polite);
                }
            }
        }
    }
    // Esc with no shortcut of its own goes back to the Selection tool.
    if keys.escape && !typing && app.session.tool_id() != "selection" && !app.session.tool_busy() && app.ui.flyout.is_none() {
        app.select_tool("selection");
    }
}

/// A key press Presentation takes.
enum PresentationKey {
    /// Leave Presentation for the mode it was entered from.
    Leave,
    /// Move through the spreads: ±1, or `isize::MIN` / `isize::MAX` for the first and last.
    Step(isize),
    Background(crate::PresentationBackground),
}

/// Takes the Presentation keys out of `input`. Presentation hides every control, so Esc always
/// leaves it, and only that: the canvas must not also see the press and switch tools or deselect.
/// The arrow keys, Page Up/Down, Home and End go through the spreads, and B, W and G set the
/// background: no tool or command (W's Preview toggle) sees those presses, and the canvas doesn't
/// see the letter they typed once Presentation ends in the same pass.
fn presentation_keys(app: &DesignApp, input: &mut egui::InputState, typing: bool) -> Vec<PresentationKey> {
    use crate::PresentationBackground as Bg;
    app.key_dispatcher.take_presses(input, typing, |e| {
        let egui::Event::Key { key, pressed: true, modifiers, repeat: false, .. } = e else { return None };
        match key {
            egui::Key::Escape => Some(PresentationKey::Leave),
            _ if modifiers.command || modifiers.alt => None,
            egui::Key::ArrowRight | egui::Key::ArrowDown | egui::Key::PageDown => Some(PresentationKey::Step(1)),
            egui::Key::ArrowLeft | egui::Key::ArrowUp | egui::Key::PageUp => Some(PresentationKey::Step(-1)),
            egui::Key::Home => Some(PresentationKey::Step(isize::MIN)),
            egui::Key::End => Some(PresentationKey::Step(isize::MAX)),
            // Shift+W stays Toggle Presentation's, and a Control chord its command's (macOS).
            _ if modifiers.shift || modifiers.ctrl => None,
            egui::Key::B => Some(PresentationKey::Background(Bg::Black)),
            egui::Key::W => Some(PresentationKey::Background(Bg::White)),
            egui::Key::G => Some(PresentationKey::Background(Bg::Gray)),
            _ => None,
        }
    })
}
