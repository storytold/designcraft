//! Keyboard shortcuts on `craft-keymap`: the catalog (UI commands, engine commands, panels and
//! tools with their default keys and menu paths), shortcut text, and the edits that
//! `window.setShortcut` and the shortcut-set importer make.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use craft_keymap::{
    AssignError, Binding, Chord, CommandDef, CommandKind, CommandRef, Key, Keymap, Mods, Overrides, Platform, Policy, Scope, Scopes, Trigger,
};
use serde_json::{Value, json};

use crate::DesignApp;
use crate::menus::{self, Item};

/// The context bindings such as `Text: Cmd+B` name; active while text is being typed on the canvas.
pub const TEXT_CONTEXT: &str = "Text";

/// The command that opens a panel. The keymap holds each panel as a command of its own, `window.panel.show.<panel id>`
/// ([`panel`]), so every command has a unique id; the menus and the control channel still run `window.panel` with the panel in
/// its params ([`runs`]).
pub const PANEL_COMMAND: &str = "window.panel";
/// The command that selects a tool. The keymap holds each tool as a command of its own, `tool.select.<tool id>` ([`tool`]);
/// running one is `tool.select` with the tool in its params ([`runs`]).
pub const TOOL_COMMAND: &str = "tool.select";
/// The id prefix of a panel's command in the keymap.
const PANEL_PREFIX: &str = "window.panel.show.";
/// The id prefix of a tool's command in the keymap.
const TOOL_PREFIX: &str = "tool.select.";

/// InDesign's default keys for the panels DesignCraft has, where DesignCraft's own defaults leave
/// the key free.
const PANEL_KEYS: &[(&str, &str)] = &[
    ("swatches", "F5"),
    ("color", "F6"),
    ("layers", "F7"),
    ("info", "F8"),
    ("stroke", "F10"),
    ("paragraphStyles", "F11"),
    ("characterStyles", "Shift+F11"),
    ("pages", "F12"),
    ("align", "Shift+F7"),
];

/// Other names shortcut sets use for a command (InDesign's feature names), by command id.
const IMPORT_ALIASES: &[(&str, &str)] = &[
    ("app.quit", "Exit"),
    ("app.preferences", "Preferences: General…"),
    ("app.insertTableDialog", "Insert Table"),
    ("view.togglePresentation", "Presentation"),
    ("color.defaultFillStroke", "Apply Default Fill and Stroke Colors"),
    ("color.swapFillStroke", "Swap Fill and Stroke Colors"),
    ("view.togglePreview", "Toggle View Setting Between Default and Preview"),
    ("type.bold", "Apply Bold"),
    ("type.italic", "Apply Italic"),
    ("window.hidePanels", "Show/Hide All Panels"),
    ("window.hidePanelsExceptTools", "Show/Hide All Panels Except Toolbox"),
    ("window.nextDocument", "Next Window"),
    ("window.previousDocument", "Previous Window"),
];

/// Commands that show and hide something without "Show/Hide" in their label. A shortcut set may
/// name a toggle by what it does now (`Hide Hidden Characters`); the importer matches such names
/// only to toggles.
const TOGGLES: &[&str] = &["view.hiddenCharacters", "view.tagMarkers"];

/// Paths only the importer reads, where an alias would leave two commands on one name: InDesign's
/// Tools area has Apply Color, which is also `object.color`'s label.
const IMPORT_PATHS: &[(&str, &[&str])] = &[("color.applyColor", &["Tools", "Apply Color"])];

/// Commands on text-editing chords (Cmd+Z, Cmd+A, and Ctrl+Y off macOS) that run while typing on the
/// canvas too: the text tool has no undo or select-all of its own, and Story Editor toggles from the
/// text. Their defaults get a copy in the Text context, which takes the chords from the text field.
const TYPING_COMMANDS: &[&str] = &["edit.undo", "edit.redo", "edit.selectAll", "app.storyEditor"];

/// Commands that open a panel, by panel id. The panel's binding gets the command's default key
/// too, so the two are twins: a shortcut set that gives either one the key leaves both with it.
const PANEL_TWINS: &[(&str, &str)] = &[
    ("character", "app.characterPanel"),
    ("paragraph", "app.paragraphPanel"),
    ("glyphs", "app.glyphsPanel"),
    ("characterStyles", "app.characterStylesPanel"),
    ("objectStyles", "app.objectStylesPanel"),
    ("paragraphStyles", "app.paragraphStylesPanel"),
    ("table", "app.tablePanel"),
    ("textWrap", "object.textWrap"),
];

/// The keymap's command that opens the panel `id`.
pub fn panel(id: &str) -> CommandRef {
    CommandRef::new(format!("{PANEL_PREFIX}{id}"))
}

/// The keymap's command that selects the tool `id`.
pub fn tool(id: &str) -> CommandRef {
    CommandRef::new(format!("{TOOL_PREFIX}{id}"))
}

/// The panel a keymap command opens, if it is a panel's.
pub fn panel_of(command: &CommandRef) -> Option<&str> {
    command.id.strip_prefix(PANEL_PREFIX)
}

/// The tool a keymap command selects, if it is a tool's.
pub fn tool_of(command: &CommandRef) -> Option<&str> {
    command.id.strip_prefix(TOOL_PREFIX)
}

/// What running a keymap command is: the command id and params the menus and the engine take. A panel's command is
/// `window.panel` with the panel, a tool's is `tool.select` with the tool, any other is itself.
pub fn runs(command: &CommandRef) -> (String, Value) {
    if let Some(panel) = panel_of(command) {
        return (PANEL_COMMAND.to_owned(), json!({ "panel": panel }));
    }
    if let Some(tool) = tool_of(command) {
        return (TOOL_COMMAND.to_owned(), json!({ "tool": tool }));
    }
    (command.id.clone(), command.params.clone())
}

/// The keymap command a menu row or a `window.setShortcut` call names: `window.panel` with a panel and `tool.select` with a
/// tool are that panel's and that tool's own commands.
pub fn command_ref(id: &str, params: &Value) -> CommandRef {
    match (id, params) {
        (PANEL_COMMAND, p) if p.get("panel").and_then(Value::as_str).is_some() => panel(p["panel"].as_str().unwrap_or_default()),
        (TOOL_COMMAND, p) if p.get("tool").and_then(Value::as_str).is_some() => tool(p["tool"].as_str().unwrap_or_default()),
        (_, Value::Null) => CommandRef::new(id),
        (_, Value::Object(m)) if m.is_empty() => CommandRef::new(id),
        (_, p) => CommandRef::with_params(id, p.clone()),
    }
}

/// The key a saved shortcut used for a panel's or a tool's command before each had an id of its own
/// (`window.panel {"panel":"layers"}`, `tool.select {"tool":"pen"}`): the key that command has now. `None` for any other key.
pub fn migrated_key(key: &str) -> Option<String> {
    let (id, params) = key.split_once(' ')?;
    if id != PANEL_COMMAND && id != TOOL_COMMAND {
        return None;
    }
    let params: Value = serde_json::from_str(params).ok()?;
    let command = command_ref(id, &params);
    (command.params.is_null() && command.id != id).then(|| command.key())
}

/// `overrides` (a saved map or list of shortcut entries) with the keys of earlier versions replaced by the commands' keys now.
/// An entry under a key that is already current stays; the old one is dropped.
pub fn migrate_overrides_value(overrides: &mut Value) {
    match overrides {
        Value::Object(map) => {
            let old: Vec<String> = map.keys().filter(|key| migrated_key(key).is_some()).cloned().collect();
            for key in old {
                let Some(value) = map.remove(&key) else { continue };
                if let Some(now) = migrated_key(&key) {
                    map.entry(now).or_insert(value);
                }
            }
        }
        Value::Array(items) => {
            let current: Vec<String> = items.iter().filter_map(|item| item.get("command").and_then(Value::as_str).map(str::to_owned)).collect();
            items.retain(|item| {
                let Some(now) = item.get("command").and_then(Value::as_str).and_then(migrated_key) else { return true };
                !current.contains(&now)
            });
            for item in items.iter_mut() {
                if let Some(now) = item.get("command").and_then(Value::as_str).and_then(migrated_key) {
                    item["command"] = Value::String(now);
                }
            }
        }
        _ => {}
    }
}

/// `value` with every `overrides` it holds migrated ([`migrate_overrides_value`]): a stored set list
/// (`{version, active, sets: [{name, overrides}]}`) and an exported set (`{format, name, overrides}`).
pub fn migrate_sets_value(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map.iter_mut() {
                if key == "overrides" { migrate_overrides_value(inner) } else { migrate_sets_value(inner) }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(migrate_sets_value),
        _ => {}
    }
}

/// The browser's operating system as [`note_platform`] recorded it, by [`platform_code`]; 0
/// before the first frame.
static WEB_PLATFORM: AtomicU8 = AtomicU8::new(0);

fn platform_code(p: Platform) -> u8 {
    match p {
        Platform::Mac => 1,
        Platform::Windows => 2,
        Platform::Linux => 3,
        _ => 0,
    }
}

/// The platform shortcuts follow: the build's, and on the web the browser's operating system, so a
/// browser on a Mac reads ⌘ as Cmd and leaves Control as Control.
pub fn platform() -> Platform {
    if !cfg!(target_arch = "wasm32") {
        return Platform::current();
    }
    match WEB_PLATFORM.load(Ordering::Relaxed) {
        1 => Platform::Mac,
        2 => Platform::Windows,
        3 => Platform::Linux,
        _ => Platform::current(),
    }
}

/// Records the platform egui reports, which the web build reads from the browser's user agent.
pub fn note_platform(ctx: &egui::Context) {
    if cfg!(target_arch = "wasm32") {
        WEB_PLATFORM.store(platform_code(craft_keymap::egui::platform(ctx)), Ordering::Relaxed);
    }
}

/// The keymap with the user's overrides, for [`platform`].
pub fn new_keymap(overrides: Overrides) -> Keymap {
    keymap_for(platform(), overrides)
}

/// The keymap for `platform`: the system's own chords are reserved, so neither a user edit nor an
/// imported set can take them.
pub fn keymap_for(platform: Platform, overrides: Overrides) -> Keymap {
    Keymap::new(catalog().to_vec(), Scopes::new().with_context(TEXT_CONTEXT), platform)
        .with_reserved(craft_keymap::reserved::system(platform))
        .with_overrides(overrides)
}

/// Every bindable command, in dispatch order: where two share keys the earlier one runs. UI
/// commands come first (⌘N is the New Document dialog, not a bare `file.new`), then engine
/// commands, panels and tools, and last the plate commands of Separations Preview, so that a key a
/// user gave another command before those had one still runs that command.
pub fn catalog() -> &'static [CommandDef] {
    &built().0
}

/// Whether the Keyboard Shortcuts dialog lists `b`. Engine commands with neither a menu row nor a
/// default key are for scripts and the control channel (`file.save`, `selection.set`): the dialog
/// leaves them out, and they still take keys and count in conflicts.
pub fn listed(b: &CommandDef) -> bool {
    !(b.command.params.is_null() && built().1.contains(b.command.id.as_str()))
}

fn built() -> &'static (Vec<CommandDef>, HashSet<&'static str>) {
    static CATALOG: OnceLock<(Vec<CommandDef>, HashSet<&'static str>)> = OnceLock::new();
    CATALOG.get_or_init(build_catalog)
}

/// The catalog and the engine commands [`listed`] leaves out.
fn build_catalog() -> (Vec<CommandDef>, HashSet<&'static str>) {
    let paths = menu_paths();
    // An engine command's own menu placement counts only where no menu row stands: a row there
    // runs a UI command in its place (File › Save is the Save dialog when needed), and two
    // commands on one path leave the importer unable to pick either.
    let normalized = |path: &[String]| path.iter().map(|s| craft_keymap::import::normalize_label(s)).collect::<Vec<_>>();
    let rows: HashSet<Vec<String>> = paths.values().flatten().map(|p| normalized(p)).collect();
    let app = Scope::app();
    let mut out = Vec::new();
    let mut add = |command: CommandRef, label: &str, defaults: &[&str], fallback_path: Option<Vec<String>>, kind: CommandKind| {
        let mut b = CommandDef::new(command, label, app.clone()).with_kind(kind);
        match paths.get(&b.command.key()) {
            Some(found) => b.paths.extend(found.iter().cloned()),
            None => b.paths.extend(fallback_path.filter(|p| !rows.contains(&normalized(p)))),
        }
        for binding in defaults.iter().filter_map(|d| Binding::parse(d).ok()) {
            b = b.with_default(binding);
        }
        out.push(b);
    };
    for (id, label, _, _) in menus::UI_COMMANDS {
        add(CommandRef::new(*id), label, menus::default_shortcut(id).as_slice(), None, CommandKind::Command);
    }
    // A UI command's default key runs it, never the engine command it stands in for (⌘S is the
    // Save dialog when needed, not a bare `file.save`): the engine command does not get that key.
    let ui_keys: Vec<Trigger> = menus::UI_COMMANDS
        .iter()
        .filter_map(|(id, ..)| menus::default_shortcut(id))
        .filter_map(|d| Binding::parse(d).ok())
        .map(|b| b.trigger)
        .collect();
    let mut internal = HashSet::new();
    for c in designcraft_engine::command_specs() {
        let shortcut = c.shortcut.filter(|d| Binding::parse(d).is_ok_and(|b| !ui_keys.contains(&b.trigger)));
        if c.menu.is_empty() && shortcut.is_none() && !paths.contains_key(c.id) {
            internal.insert(c.id);
        }
        let path = (!c.menu.is_empty()).then(|| c.menu.iter().map(|s| s.to_string()).chain([c.label.to_string()]).collect());
        add(CommandRef::new(c.id), c.label, shortcut.as_slice(), path, CommandKind::Command);
    }
    let mut seen = Vec::new();
    for (id, label, _) in crate::dock::DOCK_TABS.iter().chain(crate::dock::ICON_PANELS) {
        if seen.contains(id) {
            continue;
        }
        seen.push(id);
        let own = PANEL_KEYS.iter().find(|(p, _)| p == id).map(|(_, k)| *k);
        let twin = PANEL_TWINS.iter().find(|(p, _)| p == id).and_then(|(_, c)| menus::default_shortcut(c));
        let defaults: Vec<&str> = own.into_iter().chain(twin).collect();
        add(panel(id), label, &defaults, Some(vec!["Window".into(), (*label).into()]), CommandKind::Command);
    }
    for group in designcraft_tools::TOOL_GROUPS {
        let Some(first) = group.first() else { continue };
        for t in group.iter() {
            let kind = CommandKind::Tool { group: Some(first.id.to_string()) };
            add(tool(t.id), t.label, t.shortcut.as_slice(), None, kind);
        }
    }
    out.sort_by_key(|b| picks_plates(&b.command));
    for b in &mut out {
        // Shortcut sets file tools under Tools, which is no menu here.
        if matches!(b.kind, CommandKind::Tool { .. }) {
            b.import_paths.push(vec!["Tools".into(), b.label.clone()]);
        }
        if !b.command.params.is_null() || panel_of(&b.command).is_some() || tool_of(&b.command).is_some() {
            continue;
        }
        let id = b.command.id.as_str();
        if (b.label.starts_with("Show/Hide ") || TOGGLES.contains(&id)) && b.kind == CommandKind::Command {
            b.kind = CommandKind::Toggle;
        }
        if TYPING_COMMANDS.contains(&id)
            && let Some(text) = Scope::new(TEXT_CONTEXT)
        {
            let copies: Vec<Binding> = b.defaults.iter().filter(|d| d.scope.is_none()).map(|d| Binding::in_scope(d.trigger, text.clone())).collect();
            b.defaults.extend(copies);
        }
        b.aliases.extend(IMPORT_ALIASES.iter().filter(|(c, _)| *c == id).map(|(_, a)| a.to_string()));
        b.import_paths.extend(IMPORT_PATHS.iter().filter(|(c, _)| *c == id).map(|(_, p)| p.iter().map(|s| s.to_string()).collect()));
    }
    (out, internal)
}

/// Menu paths (menu, submenus, label) of every menu row, by command key.
fn menu_paths() -> HashMap<String, Vec<Vec<String>>> {
    fn walk(items: &[Item], path: &mut Vec<String>, out: &mut HashMap<String, Vec<Vec<String>>>) {
        for it in items {
            match it {
                Item::Sub(name, children) => {
                    path.push(name.clone());
                    walk(children, path, out);
                    path.pop();
                }
                Item::Cmd { label, id, params, .. } => {
                    let mut full = path.clone();
                    full.push(label.clone());
                    out.entry(command_ref(id, params).key()).or_default().push(full);
                }
                Item::Sep => {}
            }
        }
    }
    let mut out = HashMap::new();
    for (menu, entries) in menus::menu_tree() {
        walk(&entries, &mut vec![menu.to_string()], &mut out);
    }
    out
}

/// Whether `cmd` is one of Separations Preview's plate commands, whose default keys give way to a key set for any
/// other command.
fn picks_plates(cmd: &CommandRef) -> bool {
    cmd.id == "view.separationsAll" || cmd.id.starts_with(crate::separations::PLATE_COMMAND)
}

/// The bindings of a command that menus and lists may show. A plate command shows no key that another command holds in
/// any scope: the macOS menu bar takes the keys its items show before the keymap sees them.
pub(crate) fn shown_bindings(keymap: &Keymap, cmd: &CommandRef) -> Vec<Binding> {
    let mut bindings = keymap.bindings(cmd);
    if picks_plates(cmd) {
        // The plate commands are the last of the catalog, so any other holder comes first.
        bindings.retain(|b| b.trigger.chord().is_some_and(|chord| keymap.holders(&chord).first() == Some(cmd)));
    }
    bindings
}

/// The binding of `bindings` to name: the first in the command's home scope, else the first.
fn named(bindings: &[Binding]) -> Option<&Binding> {
    bindings.iter().find(|b| b.scope.is_none()).or_else(|| bindings.first())
}

/// The shortcut set for a command, also where another command holds the key and runs instead.
pub(crate) fn assigned(keymap: &Keymap, cmd: &CommandRef) -> Option<String> {
    named(&keymap.bindings(cmd)).map(|b| text_of(keymap, cmd, b))
}

fn text_of(keymap: &Keymap, cmd: &CommandRef, b: &Binding) -> String {
    let home = keymap.bindable(cmd).map_or_else(Scope::app, |c| c.scope.clone());
    b.text(&home)
}

/// The shortcut in effect for a command, as stored and sent ("Cmd+Alt+K", "Text: F7").
pub fn shortcut(keymap: &Keymap, cmd: &CommandRef) -> Option<String> {
    named(&shown_bindings(keymap, cmd)).map(|b| text_of(keymap, cmd, b))
}

/// The shortcut in effect for a command, for menus and lists (⌥⌘K on macOS, Ctrl+Alt+K elsewhere).
pub fn shortcut_display(keymap: &Keymap, cmd: &CommandRef) -> Option<String> {
    named(&shown_bindings(keymap, cmd)).map(|b| b.trigger.display(keymap.platform()))
}

/// A key press as shortcut text ("Cmd+Shift+K"); `None` for a key the keymap has no name for.
pub fn chord_text(m: egui::Modifiers, key: egui::Key) -> Option<String> {
    let key = Key::from_egui(key)?;
    Some(Chord::new(Mods::from_egui(&m, platform()), key).to_string())
}

/// Copies the keymap's overrides to the saved UI state and, outside the Keyboard Shortcuts
/// dialog (which saves sets itself), to the active shortcut set.
pub fn store(app: &mut DesignApp) {
    if app.ui.shortcuts != *app.keymap.overrides() {
        app.ui.shortcuts = app.keymap.overrides().clone();
    }
    if app.shortcut_dialog.is_none() {
        store_in_set(&mut app.ui);
    }
}

/// Saves `ui.shortcuts` to the active shortcut set when they differ. Edits of the built-in set go
/// to a new set, Custom, which becomes active.
pub fn store_in_set(ui: &mut crate::UiState) {
    let builtins = &crate::shortcuts_dialog::BUILTINS;
    if ui.shortcut_sets.active_overrides(builtins) == &ui.shortcuts {
        return;
    }
    let custom = crate::i18n::tr(&ui.language, crate::shortcuts_dialog::CUSTOM_SET);
    // Refused only with the most sets already made: ui.json still saves the shortcuts themselves,
    // and the next frame tries again.
    let _ = ui.shortcut_sets.store(ui.shortcuts.clone(), builtins, custom);
}

/// Gives a command keys (replacing its others), no keys (`""`), or its defaults back (`None`).
/// Other commands on the same keys keep them unless `policy` is [`Policy::Steal`]. Returns the
/// commands it took the keys from.
pub fn set(app: &mut DesignApp, cmd: &CommandRef, shortcut: Option<&str>, policy: Policy) -> Result<Vec<CommandRef>, String> {
    app.sync_keymap();
    if app.keymap.bindable(cmd).is_none() {
        return Err(format!("unknown command `{cmd}`"));
    }
    let mut taken = Vec::new();
    match shortcut.map(str::trim) {
        None => {
            app.keymap.reset(cmd);
        }
        Some("") => {
            if !app.keymap.clear(cmd) {
                return Err("too many changed shortcuts".into());
            }
        }
        Some(sc) => {
            let binding = Binding::parse(sc).map_err(|e| format!("can't read shortcut `{sc}`: {e}"))?;
            let done = app.keymap.set_bindings(cmd, vec![binding], policy).map_err(|e| assign_error(&app.keymap, sc, &e))?;
            taken = done.taken_from.into_iter().map(|h| h.command).collect();
        }
    }
    store(app);
    Ok(taken)
}

/// Why the keymap refused `sc`. A chord the system takes is named as the menus show it
/// ("⌘Tab is reserved by the system").
fn assign_error(keymap: &Keymap, sc: &str, e: &AssignError) -> String {
    match e {
        AssignError::Reserved(t) => format!("{} is reserved by the system", t.display(keymap.platform())),
        e => format!("can't assign `{sc}`: {e}"),
    }
}

/// Whether `a` and `b` are a panel and the command that opens it ([`PANEL_TWINS`]).
pub fn twins(a: &CommandRef, b: &CommandRef) -> bool {
    let one_way = |p: &CommandRef, c: &CommandRef| c.params.is_null() && panel_of(p).is_some_and(|id| PANEL_TWINS.contains(&(id, c.id.as_str())));
    one_way(a, b) || one_way(b, a)
}

/// Other commands on the keys `cmd` holds, by command key. A panel's twin is not a conflict: both
/// open the panel.
pub fn conflicts(keymap: &Keymap, cmd: &CommandRef) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in keymap.conflicts_with(cmd) {
        if twins(cmd, &c.b.0) {
            continue;
        }
        let key = c.b.0.key();
        if !out.contains(&key) {
            out.push(key);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLATFORMS: [Platform; 3] = [Platform::Mac, Platform::Windows, Platform::Linux];

    /// No default shortcut sits on a chord an operating system takes before the app sees it.
    #[test]
    fn defaults_avoid_reserved_chords() {
        for p in PLATFORMS {
            let km = keymap_for(p, Overrides::new());
            let reserved: Vec<String> = km
                .catalog()
                .iter()
                .flat_map(|b| km.default_bindings(&b.command).into_iter().map(move |d| (b.command.key(), d)))
                .filter(|(_, d)| d.trigger.chord().is_some_and(|c| km.is_reserved(&c)))
                .map(|(k, d)| format!("{k} {}", d.trigger))
                .collect();
            assert_eq!(reserved, Vec::<String>::new(), "{p:?}: defaults on reserved chords");
        }
    }

    /// A chord the operating system takes, per platform.
    fn os_chord(p: Platform) -> &'static str {
        match p {
            Platform::Mac => "Cmd+Tab",
            Platform::Windows => "Alt+F4",
            _ => "Cmd+Alt+F2",
        }
    }

    /// Binding a chord the system takes is refused with a message naming it, and a saved override
    /// on one leaves the command its default.
    #[test]
    fn a_reserved_chord_is_refused() {
        let cmd = CommandRef::new("app.palette");
        for p in PLATFORMS {
            let mut km = keymap_for(p, Overrides::new());
            let before = km.bindings(&cmd);
            let sc = os_chord(p);
            let binding = Binding::parse(sc).unwrap();
            let shown = binding.trigger.display(p);
            let err = km.set_bindings(&cmd, vec![binding], Policy::Steal).unwrap_err();
            assert_eq!(assign_error(&km, sc, &err), format!("{shown} is reserved by the system"), "{p:?}");
            assert_eq!(km.bindings(&cmd), before, "{p:?}");
            let mut saved = Overrides::new();
            saved.insert(cmd.key(), vec![sc.to_string()]);
            assert_eq!(keymap_for(p, saved).bindings(&cmd), before, "{p:?}: a saved reserved chord");
        }
        // Through `window.setShortcut`, as the Keyboard Shortcuts dialog and the control channel set keys.
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let sc = os_chord(platform());
        let r = menus::run_ui(&mut app, "window.setShortcut", &json!({"id": "app.palette", "shortcut": sc, "steal": true})).unwrap();
        assert!(r.unwrap_err().ends_with("is reserved by the system"));
        assert_eq!(menus::shortcut_of(&app, "app.palette").as_deref(), Some("Cmd+Enter"));
    }

    /// A key set for a command, a panel or a tool before the plate commands took it by default still runs it.
    #[test]
    fn a_users_own_key_wins_over_a_plate_commands_default() {
        let chord = "Cmd+Alt+Shift+1";
        let engine = CommandRef::new("object.group");
        assert!(catalog().iter().any(|b| b.command == engine));
        let anywhere = [engine.clone(), panel("stroke"), tool("pen")].map(|command| (command, chord.to_string()));
        for (command, binding) in anywhere.into_iter().chain([(engine, format!("Text: {chord}"))]) {
            assert!(catalog().iter().any(|b| b.command == command), "{} is bindable", command.key());
            let mut saved = Overrides::new();
            saved.insert(command.key(), vec![binding]);
            let km = keymap_for(Platform::Mac, saved);
            let trigger = Binding::parse(chord).unwrap().trigger;
            let first = km.catalog().iter().find(|b| km.bindings(&b.command).iter().any(|held| held.trigger == trigger));
            assert_eq!(first.map(|b| b.command.key()), Some(command.key()));
            assert_eq!(shortcut(&km, &CommandRef::new("view.separationsPlate1")), None, "the menu bar would take the key for Cyan");
            assert_eq!(shortcut(&km, &CommandRef::new("view.separationsPlate2")).as_deref(), Some("Cmd+Alt+Shift+2"));
        }
    }

    /// Every command of the catalog has an id of its own and no params: the framework's command catalog indexes by id alone,
    /// so a panel and a tool are commands of their own, and each runs what the menus and the engine take (`runs`).
    #[test]
    fn every_command_has_an_id_of_its_own_and_panels_and_tools_run_their_old_commands() {
        let mut seen = HashSet::new();
        for b in catalog() {
            assert!(b.command.params.is_null(), "{} has params", b.command.key());
            assert!(seen.insert(b.command.id.as_str()), "{} is in the catalog twice", b.command.id);
        }
        assert_eq!(runs(&tool("pen")), ("tool.select".to_owned(), json!({"tool": "pen"})));
        assert_eq!(runs(&panel("layers")), ("window.panel".to_owned(), json!({"panel": "layers"})));
        assert_eq!(runs(&CommandRef::new("file.save")), ("file.save".to_owned(), Value::Null));
        assert_eq!(command_ref("tool.select", &json!({"tool": "pen"})), tool("pen"));
        assert_eq!(command_ref("window.panel", &json!({"panel": "layers"})), panel("layers"));
        assert_eq!(migrated_key(r#"window.panel {"panel":"layers"}"#), Some(panel("layers").key()));
        assert_eq!(migrated_key(r#"tool.select {"tool":"pen"}"#), Some(tool("pen").key()));
        assert_eq!(migrated_key("file.save"), None);
        for command in [tool("pen"), panel("layers")] {
            assert!(catalog().iter().any(|b| b.command == command), "{} is bindable", command.key());
        }
    }

    /// The web build follows the operating system in the browser's user agent; an iPad counts as a
    /// Mac.
    #[test]
    fn browser_user_agent_picks_the_platform() {
        use egui::os::OperatingSystem as Os;
        let ctx = egui::Context::default();
        let of = |ua: &str| {
            ctx.set_os(Os::from_user_agent(ua));
            craft_keymap::egui::platform(&ctx)
        };
        let mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.4 Safari/605.1.15";
        let ipad = "Mozilla/5.0 (iPad; CPU OS 17_4 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.4 Mobile/15E148 Safari/604.1";
        let windows = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";
        let linux = "Mozilla/5.0 (X11; Linux x86_64; rv:125.0) Gecko/20100101 Firefox/125.0";
        let android = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Mobile Safari/537.36";
        assert_eq!(of(mac), Platform::Mac);
        assert_eq!(of(ipad), Platform::Mac);
        assert_eq!(of(windows), Platform::Windows);
        assert_eq!(of(linux), Platform::Linux);
        assert_eq!(of(android), Platform::Linux);
        // Native builds keep their own platform whatever egui reports.
        if !cfg!(target_arch = "wasm32") {
            ctx.set_os(Os::Mac);
            note_platform(&ctx);
            assert_eq!(platform(), Platform::current());
        }
    }

    /// An app typing in a text frame holding "Page ", with the caret at its end, and a function
    /// that runs one frame of the whole UI with `events` and `modifiers` held.
    fn typing_in_a_text_frame() -> (DesignApp, Value, impl FnMut(&mut DesignApp, egui::Modifiers, Vec<egui::Event>)) {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let story = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Page "})).unwrap()["story"].clone();
        app.select_tool("type");
        app.run("text.select", json!({"story": story, "anchor": 5, "focus": 5})).unwrap();
        assert!(app.session.wants_text());
        let ctx = crate::test_window::context();
        let frame = move |app: &mut DesignApp, modifiers: egui::Modifiers, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
                events: [egui::Event::ModifiersChanged(modifiers)].into_iter().chain(events).collect(),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            });
            out.textures_delta.clear();
        };
        (app, story, frame)
    }

    fn story_text(app: &mut DesignApp, story: &Value) -> String {
        app.session.execute("story.get", &json!({"story": story})).unwrap()["text"].as_str().unwrap().to_string()
    }

    /// A key press as egui sends it, with its release.
    fn press(key: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
        [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }).into()
    }

    /// The command modifier as egui reports it on this platform.
    fn cmd() -> egui::Modifiers {
        if platform().is_mac() { egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND } else { egui::Modifiers::CTRL | egui::Modifiers::COMMAND }
    }

    /// Off macOS, Ctrl+Alt+Shift+N inserts the page number while typing; AltGr+E, which a browser
    /// on Windows reports as Ctrl+Alt+E (Fit Content to Frame) followed by the text it typed,
    /// types `€`.
    #[test]
    fn ctrl_alt_chords_run_while_typing_unless_they_type_text() {
        if platform().is_mac() {
            return;
        }
        let (mut app, story, mut frame) = typing_in_a_text_frame();
        frame(&mut app, Default::default(), vec![]);
        let ctrl_alt = egui::Modifiers::CTRL | egui::Modifiers::COMMAND | egui::Modifiers::ALT;
        frame(&mut app, ctrl_alt | egui::Modifiers::SHIFT, press(egui::Key::N, ctrl_alt | egui::Modifiers::SHIFT));
        assert_eq!(story_text(&mut app, &story), "Page \u{e000}");
        let mut altgr = press(egui::Key::E, ctrl_alt);
        altgr.insert(1, egui::Event::Text("€".into()));
        frame(&mut app, ctrl_alt, altgr);
        assert_eq!(story_text(&mut app, &story), "Page \u{e000}€");
    }

    /// While typing, Cmd+Z undoes the document's last edit and Cmd+A selects the story's text: the
    /// text tool has neither of its own.
    #[test]
    fn undo_and_select_all_work_while_typing() {
        let (mut app, story, mut frame) = typing_in_a_text_frame();
        frame(&mut app, Default::default(), vec![]);
        frame(&mut app, Default::default(), vec![egui::Event::Text("X".into())]);
        assert_eq!(story_text(&mut app, &story), "Page X");
        frame(&mut app, cmd(), press(egui::Key::Z, cmd()));
        assert_eq!(story_text(&mut app, &story), "Page ");
        assert!(app.session.wants_text(), "the caret stays");
        frame(&mut app, cmd(), press(egui::Key::A, cmd()));
        frame(&mut app, Default::default(), vec![egui::Event::Text("Y".into())]);
        assert_eq!(story_text(&mut app, &story), "Y");
    }

    /// Cmd+Shift+C centers the paragraph while typing, both as egui-winit sends it (a Copy event
    /// with the modifiers held) and as the web build does (the press, then Copy); nothing is
    /// copied.
    #[test]
    fn cmd_shift_c_centers_the_paragraph_while_typing() {
        let cmd_shift = cmd() | egui::Modifiers::SHIFT;
        let mut web = press(egui::Key::C, cmd_shift);
        web.insert(1, egui::Event::Copy);
        for (form, events) in [("desktop", vec![egui::Event::Copy]), ("web", web)] {
            let (mut app, _, mut frame) = typing_in_a_text_frame();
            // The first frame installs the fonts; the canvas takes egui focus at the end of the second, as in the shipping
            // window, where the keyboard is used after many frames.
            frame(&mut app, Default::default(), vec![]);
            frame(&mut app, Default::default(), vec![]);
            frame(&mut app, cmd_shift, events);
            let align = crate::panels::text_attrs(&mut app).unwrap()["para"]["align"].clone();
            assert_eq!(align, "center", "{form}");
        }
    }

    /// An engine command only scripts run has no row in the dialog, yet takes keys and conflicts.
    #[test]
    fn an_unlisted_engine_command_is_still_bindable_and_conflicts() {
        let find = |id: &str| catalog().iter().find(|b| b.command == CommandRef::new(id));
        let internal = find("selection.set").unwrap();
        assert!(!listed(internal));
        assert!(listed(find("edit.undo").unwrap()));
        assert!(catalog().iter().filter(|b| matches!(b.kind, CommandKind::Tool { .. })).all(listed));
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let r = menus::run_ui(&mut app, "window.setShortcut", &json!({"id": "selection.set", "shortcut": "Cmd+Z"})).unwrap().unwrap();
        assert_eq!(r["conflicts"], json!(["edit.undo"]));
    }

    /// A panel and the command that opens it share their key without a reported conflict.
    #[test]
    fn a_panels_twin_is_not_a_conflict() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        for steal in [false, true] {
            let r = menus::run_ui(&mut app, "window.setShortcut", &json!({"id": "app.characterPanel", "shortcut": "Cmd+T", "steal": steal}))
                .unwrap()
                .unwrap();
            assert_eq!(r["conflicts"], json!([]), "steal: {steal}");
        }
    }
}
