//! The menus as a `craft_menu` model: [`super::menu_tree`] with translated labels, the shortcuts in effect, the CJK and Edit ›
//! Menus filtering, Open Recent's files and the workspace labels, built again only when one of those inputs changes.

use std::collections::HashSet;
use std::hash::{Hash as _, Hasher as _};
use std::sync::OnceLock;

use craft_keymap::{Chord, CommandRef, PressKind, Trigger};
use craft_menu::{ItemRole, ItemState, LayoutOptions, Menu, MenuBar, MenuRole, Node, Platforms};
use craft_ui::contract::Tracked;

use super::state::{checked, menu_item_enabled, presentation_allows, shortcut_command};
use super::tree::{APPEARANCE, OPEN_RECENT, menu_key, recent_items, shared_menu_tree};
use super::ui_commands::shown;
use super::{DesignApp, Item, Value};

/// The command of the Show All Menu Items row: the rows Edit › Menus hid show again. The menus run it themselves; it is
/// no command of the engine or of [`super::UI_COMMANDS`].
pub const SHOW_ALL_MENU_ITEMS: &str = "app.showAllMenuItems";

/// The Quit row's command.
pub(super) const QUIT: &str = "app.quit";

/// The app's name in the rows the layout writes (About, Quit).
pub(super) const APP_NAME: &str = "DesignCraft";

/// The menu model and the in-window bar laid out from it, with the fingerprint of the inputs they were built from. Each
/// is replaced only when a rebuild gives different menus, so its revision (the bar's memo key) stays otherwise.
pub(crate) struct MenuModel {
    key: u64,
    /// Open Recent's files, each with whether it was there when last looked up ([`look_up_recent`]).
    recent: Vec<(String, bool)>,
    source: Tracked<MenuBar>,
    in_window: Tracked<MenuBar>,
    /// How many times the model was built.
    #[cfg(test)]
    pub(super) builds: usize,
}

/// A fingerprint of everything the model reads: the interface language, CJK features, the `recent` files, the current
/// workspace, Edit › Menus' hidden rows and Show All, and the shortcuts in effect (the keymap's platform and the user's
/// overrides).
fn model_key(app: &DesignApp, recent: &[(String, bool)]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    app.ui.language.hash(&mut h);
    crate::cjk_features(app).hash(&mut h);
    recent.hash(&mut h);
    app.ui.workspace.hash(&mut h);
    app.ui.hidden_menu_items.hash(&mut h);
    app.ui.show_full_menus.hash(&mut h);
    keymap_key(app).hash(&mut h);
    h.finish()
}

/// A fingerprint of the shortcuts in effect: the keymap's platform and the user's overrides.
pub(super) fn keymap_key(app: &DesignApp) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    app.keymap.platform().hash(&mut h);
    app.keymap.overrides().iter().for_each(|entry| entry.hash(&mut h));
    h.finish()
}

/// The recent files with whether each is there. The files are looked up when the list changed and, with a menu open, at
/// most as often as the start screen looks; with none open the last answers stay, so nothing touches the disk.
fn look_up_recent(app: &DesignApp, ctx: &egui::Context, menu_open: bool) -> Vec<(String, bool)> {
    let files = &app.session.prefs.recent_files;
    let held = app.menu_model.as_ref().map(|m| &m.recent);
    if !menu_open && let Some(held) = held.filter(|held| held.iter().map(|(path, _)| path).eq(files)) {
        return held.clone();
    }
    files.iter().map(|path| (path.clone(), crate::chrome::recent_file_stat(ctx, path).exists)).collect()
}

/// Builds the model again when its inputs changed since the last build. `menu_open` says whether one of its menus is open.
pub(super) fn refresh(app: &mut DesignApp, ctx: &egui::Context, menu_open: bool) {
    let recent = look_up_recent(app, ctx, menu_open);
    let key = model_key(app, &recent);
    if app.menu_model.as_ref().is_some_and(|m| m.key == key) {
        return;
    }
    let source = build(app, &recent);
    let in_window = lay_out(&source, &app.ui.language);
    match &mut app.menu_model {
        Some(held) => {
            held.key = key;
            held.recent = recent;
            if *held.source != source {
                *held.source = source;
            }
            if *held.in_window != in_window {
                *held.in_window = in_window;
            }
            #[cfg(test)]
            {
                held.builds += 1;
            }
        }
        None => {
            app.menu_model = Some(MenuModel {
                key,
                recent,
                source: Tracked::new(source),
                in_window: Tracked::new(in_window),
                #[cfg(test)]
                builds: 1,
            });
        }
    }
}

/// Builds the menu model again when its inputs changed: run it each frame before [`super::menu_bar`] draws the bar.
pub fn refresh_model(app: &mut DesignApp, ctx: &egui::Context) {
    refresh(app, ctx, craft_menu::bar::is_open(ctx));
}

/// The model as [`refresh_model`] last built it, with the state [`apply_model_state`] last gave it; none before its first
/// build.
pub(super) fn source(app: &DesignApp) -> Option<&Tracked<MenuBar>> {
    app.menu_model.as_ref().map(|held| &held.source)
}

/// Sets every item's enabled and checked state in the model from `state` (`craft_menu::apply_state`): the macOS menu bar
/// shows the model's state. The model's revision moves only when an item changes.
pub(super) fn apply_model_state(app: &mut DesignApp, mut state: impl FnMut(&DesignApp, &CommandRef) -> ItemState) {
    let Some(mut held) = app.menu_model.take() else { return };
    craft_menu::apply_state(&mut held.source, |command| state(app, command));
    app.menu_model = Some(held);
}

/// The model laid out for the in-window bar of this build ([`craft_menu::desktop_layout`] on the desktop,
/// [`craft_menu::web_layout`] in a browser), as [`refresh_model`] last built it; none before its first build.
pub(super) fn in_window_bar(app: &DesignApp) -> Option<&Tracked<MenuBar>> {
    app.menu_model.as_ref().map(|held| &held.in_window)
}

/// A label a layout writes itself (About, Preferences…, Hide, Quit), in `lang`.
pub(super) fn layout_label(lang: &str, english: &'static str) -> String {
    // The catalogs translate the app's own About, Hide and Quit rows by their full English text.
    let key = match english {
        "About {app}" => "About DesignCraft",
        "Hide {app}" => "Hide DesignCraft",
        "Quit {app}" => "Quit DesignCraft",
        other => other,
    };
    crate::i18n::tr(lang, key).to_owned()
}

/// `source` laid out for the in-window bar, with the layout's own words (About, Preferences…, Exit or Quit) in `lang`.
fn lay_out(source: &MenuBar, lang: &str) -> MenuBar {
    let label = |english: &'static str| layout_label(lang, english);
    let options = LayoutOptions::new(APP_NAME).label(&label);
    #[cfg(target_arch = "wasm32")]
    let laid = craft_menu::web_layout(source, &options);
    #[cfg(not(target_arch = "wasm32"))]
    let laid = craft_menu::desktop_layout(source, craft_menu::Target::current(), &options);
    laid.bar
}

/// The role of a top-level menu, by its English title.
fn menu_role(title: &str) -> MenuRole {
    match title {
        "File" => MenuRole::File,
        "Edit" => MenuRole::Edit,
        "View" => MenuRole::View,
        "Window" => MenuRole::Window,
        "Help" => MenuRole::Help,
        _ => MenuRole::Other,
    }
}

/// The whole model: one menu per entry of [`super::menu_tree`], each ending with Show All Menu Items when Edit › Menus hid a row
/// of it, with the roles the layouts place About, Preferences, Quit and Appearance by. Edit also holds the Language
/// submenu, which only the macOS layout shows (in the app menu).
fn build(app: &DesignApp, recent: &[(String, bool)]) -> MenuBar {
    let lang = &app.ui.language;
    let menus = shared_menu_tree()
        .iter()
        .map(|&(title, ref entries)| {
            let mut hidden = 0;
            let mut children = nodes(app, recent, entries, title, &mut hidden);
            if title == "Edit" {
                children.push(language_node(app));
            }
            if hidden > 0 && !app.ui.show_full_menus {
                children.push(Node::Separator);
                children.push(show_all_item(lang).into());
            }
            Menu::new(crate::i18n::tr(lang, title), children).english(title).role(menu_role(title))
        })
        .collect();
    let mut bar = MenuBar::new(menus);
    bar.tag_item(&CommandRef::new("help.about"), ItemRole::About);
    bar.tag_item(&CommandRef::new("app.preferences"), ItemRole::Settings);
    bar.tag_item(&CommandRef::new(QUIT), ItemRole::Quit);
    bar
}

/// The Language submenu, macOS only: each interface language in its own name (`app.language {lang}`), the current one
/// selected. Windows and Linux choose the language in Preferences.
fn language_node(app: &DesignApp) -> Node {
    let rows = crate::i18n::picker_languages()
        .into_iter()
        .map(|(code, name)| {
            let params = serde_json::json!({ "lang": code });
            let on = checked(app, "app.language", &params).unwrap_or(false);
            craft_menu::Item::new(CommandRef::with_params("app.language", params), name).english(name).radio(on).into()
        })
        .collect();
    Node::submenu(crate::i18n::tr(&app.ui.language, "Language"), rows).english("Language").role(ItemRole::Language).platforms(Platforms::MAC)
}

/// The nodes of `items`, whose menu path (Edit › Menus' key) is `path`: commands that aren't shown in this interface
/// (CJK-only ones without CJK features) are left out, and so are the rows Edit › Menus hid unless Show All is on, each
/// counted in `hidden`. Quit is never hidden: a menu without the app's own gets the layout's, which the keymap doesn't know.
/// `recent` are Open Recent's files ([`look_up_recent`]). Separators stay as they are; the layouts' `tidy` drops one that has nothing after it. Canvas
/// context menus build their rows with this too.
fn nodes(app: &DesignApp, recent: &[(String, bool)], items: &[Item], path: &str, hidden: &mut usize) -> Vec<Node> {
    let lang = &app.ui.language;
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        match it {
            Item::Sep => out.push(Node::Separator),
            Item::Sub(name, children) => {
                let sub = format!("{path}/{name}");
                let mut rows = if sub == OPEN_RECENT { recent_nodes(app, recent) } else { Vec::new() };
                rows.extend(nodes(app, recent, children, &sub, hidden));
                let mut node = Node::submenu(crate::i18n::tr(lang, name), rows).english(name.clone());
                if name == APPEARANCE {
                    node = node.role(ItemRole::Appearance);
                }
                out.push(node);
            }
            Item::Cmd { id, .. } if !shown(app, id) => {}
            Item::Cmd { label, id, .. } if id != QUIT && !app.ui.show_full_menus && app.ui.hidden_menu_items.contains(&menu_key(path, label)) => {
                *hidden += 1
            }
            Item::Cmd { label, id, params, .. } => out.push(command_item(app, label, id, params).into()),
        }
    }
    out
}

/// A command's item: its label in the interface language (a workspace as "[Essentials]", Reset with the current
/// workspace's name) with the English one, its shortcut in effect, and a check or radio mark for a toggle.
fn command_item(app: &DesignApp, label: &str, id: &str, params: &Value) -> craft_menu::Item {
    let lang = &app.ui.language;
    let (shown, english) = match id {
        "window.workspace" => (format!("[{}]", crate::i18n::workspace_name(lang, label)), format!("[{label}]")),
        "window.resetWorkspace" => (
            format!("{} {}", crate::i18n::tr(lang, "Reset"), crate::i18n::workspace_name(lang, &app.ui.workspace)),
            format!("Reset {}", app.ui.workspace),
        ),
        _ => (crate::i18n::tr(lang, label).to_owned(), label.to_owned()),
    };
    let mut item = craft_menu::Item::new(command_ref(id, params), shown).english(english);
    if let Some(chord) = shortcut_chord(app, id, params) {
        item = item.shortcut(chord);
    }
    if let Some(on) = checked(app, id, params) {
        // The Appearance rows are one choice, shown as radio rows as in the suite's other apps.
        item = if matches!(id, "window.theme" | "window.appearanceMode") { item.radio(on) } else { item.check(on) };
    }
    item
}

/// The command a row runs: `id` with `params`, none when they are null.
fn command_ref(id: &str, params: &Value) -> CommandRef {
    if params.is_null() { CommandRef::new(id) } else { CommandRef::with_params(id, params.clone()) }
}

/// The chord the row of `id` shows: the binding [`super::shortcut_label`] writes, when it is a single press of a key
/// chord, as the keymap's platform reads it (Ctrl is Cmd off macOS). A double press, a hold or a click has no chord, so
/// its row shows no shortcut.
fn shortcut_chord(app: &DesignApp, id: &str, params: &Value) -> Option<Chord> {
    match crate::keys::shown_binding(&app.keymap, &shortcut_command(app, id, params))?.trigger {
        Trigger::Keys { chord, press: PressKind::Single } => Some(chord.effective(app.keymap.platform())),
        _ => None,
    }
}

/// File › Open Recent's files (`app.openRecent {index}`): the file name, the full path as the tooltip, then a separator.
fn recent_nodes(app: &DesignApp, recent: &[(String, bool)]) -> Vec<Node> {
    recent_items(app)
        .into_iter()
        .map(|it| match it {
            Item::Cmd { label, id, params, .. } => {
                let (path, exists) = params["index"].as_u64().and_then(|i| recent.get(i as usize)).cloned().unwrap_or_default();
                missing_recent(craft_menu::Item::new(command_ref(&id, &params), label).tooltip(path), !exists, &app.ui.language).into()
            }
            Item::Sep | Item::Sub(..) => Node::Separator,
        })
        .collect()
}

/// A recent file's item, with "Not found" in `lang` under its name when the file is gone. Choosing it still says so.
fn missing_recent(item: craft_menu::Item, missing: bool, lang: &str) -> craft_menu::Item {
    if missing { item.detail(crate::i18n::tr(lang, "Not found")) } else { item }
}

/// The Show All Menu Items row that ends a menu (or a canvas context menu) with rows Edit › Menus hid. Choosing it leaves
/// an in-window menu open, showing the rows that were hidden; a macOS menu closes on every choice and shows them when it
/// opens again.
pub(super) fn show_all_item(lang: &str) -> craft_menu::Item {
    craft_menu::Item::new(CommandRef::new(SHOW_ALL_MENU_ITEMS), crate::i18n::tr(lang, "Show All Menu Items"))
        .english("Show All Menu Items")
        .role(ItemRole::ShowAllMenuItems)
        .keep_open(true)
}

/// The state DesignCraft gives a menu row's command: greyed when it can't run or Presentation doesn't run it
/// ([`presentation_allows`]), checked for a toggle that is on. Show All Menu Items can always be chosen, and a recent
/// file whenever Presentation allows it.
pub fn item_state(app: &DesignApp, command: &CommandRef) -> ItemState {
    let id = command.id.as_str();
    match id {
        SHOW_ALL_MENU_ITEMS => ItemState::default(),
        "app.openRecent" => ItemState::default().enabled(presentation_allows(app, id)),
        _ => ItemState::default().enabled(menu_item_enabled(app, id, &command.params) && presentation_allows(app, id)).checked(checked(
            app,
            id,
            &command.params,
        )),
    }
}

/// Every command a menu row can run (the menu bar's, the canvas context menus', a recent file, a language and Show All Menu Items),
/// each once, with the English label of its first row.
fn menu_commands() -> &'static [(String, String)] {
    static COMMANDS: OnceLock<Vec<(String, String)>> = OnceLock::new();
    COMMANDS.get_or_init(|| {
        fn walk(items: &[Item], seen: &mut HashSet<String>, out: &mut Vec<(String, String)>) {
            for it in items {
                match it {
                    Item::Sub(_, children) => walk(children, seen, out),
                    Item::Cmd { label, id, .. } if seen.insert(id.clone()) => out.push((id.clone(), label.clone())),
                    Item::Cmd { .. } | Item::Sep => {}
                }
            }
        }
        use super::context::{CONTEXT_CANVAS, CONTEXT_FITTING, CONTEXT_OBJECT, CONTEXT_OBJECT_TAIL, CONTEXT_TEXT, CONTEXT_TEXT_FRAME, context_parse};
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (_, entries) in shared_menu_tree() {
            walk(entries, &mut seen, &mut out);
        }
        for table in [CONTEXT_OBJECT, CONTEXT_FITTING, CONTEXT_OBJECT_TAIL, CONTEXT_TEXT_FRAME, CONTEXT_TEXT, CONTEXT_CANVAS] {
            for (_, items) in context_parse(table) {
                walk(&items, &mut seen, &mut out);
            }
        }
        for (id, label) in [("app.openRecent", "Open Recent"), ("app.language", "Language"), (SHOW_ALL_MENU_ITEMS, "Show All Menu Items")] {
            if seen.insert(id.to_owned()) {
                out.push((id.to_owned(), label.to_owned()));
            }
        }
        out
    })
}

/// The English label of the first menu row of command `id`; none for a command no row runs.
pub(super) fn menu_label(id: &str) -> Option<&'static str> {
    menu_commands().iter().find(|(c, _)| c == id).map(|(_, label)| label.as_str())
}

/// The menu rows' commands that the framework's editing set (`EditCommands`) defines: Undo, Redo, Cut, Copy, Paste and
/// the like. The board resolves those itself, so a row of one is greyed only by the state the app gives the board for it
/// (`CommandInput::states`); a focused text field answers for its own.
pub(crate) fn edit_menu_commands() -> &'static [CommandRef] {
    use craft_ui::runtime::commands::{CommandSet as _, EditCommands};
    static COMMANDS: OnceLock<Vec<CommandRef>> = OnceLock::new();
    COMMANDS.get_or_init(|| {
        menu_commands().iter().map(|(id, _)| CommandRef::new(id.as_str())).filter(|command| EditCommands::from_ref(command).is_some()).collect()
    })
}

/// Whether a menu row runs `id`: a fired row of it goes to [`run_menu_command`].
pub fn is_menu_command(id: &str) -> bool {
    static IDS: OnceLock<HashSet<&'static str>> = OnceLock::new();
    IDS.get_or_init(|| menu_commands().iter().map(|(id, _)| id.as_str()).collect()).contains(id)
}

/// Runs a menu row's command as the menus always have: through [`super::activate`], and Show All Menu Items by showing
/// every row. A command from a canvas context menu (`from_context`) also drops the text menu's spelling section: the
/// command may have changed the word or made it known. Show All Menu Items only shows more rows, so it keeps the section.
pub fn run_menu_command(app: &mut DesignApp, id: &str, params: &Value, from_context: bool) {
    if id == SHOW_ALL_MENU_ITEMS {
        app.ui.show_full_menus = true;
        return;
    }
    if from_context {
        app.spelling_context = None;
    }
    super::activate(app, id, params);
}

/// A canvas context menu's nodes: each run of `runs` built as the menu bar's rows ([`nodes`]) with the menu path Edit ›
/// Menus hides its rows by, then Show All Menu Items when a row is hidden. Separators left at an end or doubled by a
/// left-out row are dropped, and so is a submenu with no row left. The menu is built for each pass it is open; each
/// item is greyed by [`item_state`] here too, so a submenu whose rows are all greyed is greyed itself (the drawn rows ask
/// [`item_state`] again, `craft_menu::context::rows_with_state`).
pub(super) fn context_nodes<P: AsRef<str>, I: AsRef<[Item]>>(app: &DesignApp, runs: &[(P, I)]) -> Vec<Node> {
    let mut hidden = 0;
    let mut out: Vec<Node> = Vec::new();
    for (path, items) in runs {
        out.extend(nodes(app, &[], items.as_ref(), path.as_ref(), &mut hidden));
    }
    if hidden > 0 && !app.ui.show_full_menus {
        out.push(Node::Separator);
        out.push(show_all_item(&app.ui.language).into());
    }
    craft_menu::tidy(&mut out);
    with_state(app, &mut out);
    out
}

/// `nodes` with each item greyed when its command can't run now ([`item_state`]), submenus included, so that a submenu
/// row is greyed when all of its rows are. Their check marks are the app's already: [`nodes`] reads them as it builds.
fn with_state(app: &DesignApp, nodes: &mut [Node]) {
    for node in nodes {
        match node {
            Node::Item(item) => item.enabled = item_state(app, &item.command).enabled,
            Node::Submenu { children, .. } => with_state(app, children),
            _ => {}
        }
    }
}

/// `base` (the frame's Quick Apply or tools catalog) with every menu command added that neither it nor the framework's
/// editing set (`EditCommands`) defines, so the board knows every menu row's command: it resolves them without a warning,
/// and fires them only from their rows. Each says the app runs
/// its keys itself (`Dispatch::App`) and has no default chord, so DesignCraft's keymap stays the one dispatcher of every
/// key. One catalog per base catalog generation; a new generation for each one built.
pub(crate) fn with_menu_commands(base: Option<craft_ui::runtime::commands::AppCatalog>) -> Option<craft_ui::runtime::commands::AppCatalog> {
    use craft_keymap::{CommandDef, Dispatch, Scope};
    use craft_ui::runtime::commands::{AppCatalog, CommandSet as _, EditCommands};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, PoisonError};
    /// The catalogs built, by the generation of the base they were built on; the newest last.
    static HELD: Mutex<Vec<(Option<u64>, AppCatalog)>> = Mutex::new(Vec::new());
    /// Generations apart from `tool_catalog`'s (from 1) and `quick_apply_catalog`'s (from 1 << 32).
    static GENERATION: AtomicU64 = AtomicU64::new(1 << 48);
    /// Catalogs kept: Quick Apply opening and closing switches between two bases.
    const KEPT: usize = 4;
    let base_generation = base.as_ref().map(AppCatalog::generation);
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, catalog)) = held.iter().find(|(generation, _)| *generation == base_generation) {
        return Some(catalog.clone());
    }
    let mut defs: Vec<CommandDef> = base.as_ref().map(|base| base.defs().to_vec()).unwrap_or_default();
    let taken: HashSet<String> = defs.iter().map(|def| def.command.key_text().into_owned()).collect();
    for (id, label) in menu_commands() {
        // The framework's own editing set defines Undo, Redo, Cut, Copy and Paste; the board knows those already.
        if !taken.contains(id) && EditCommands::from_ref(&CommandRef::new(id.as_str())).is_none() {
            defs.push(CommandDef::new(CommandRef::new(id.as_str()), label.as_str(), Scope::app()).with_dispatch(Dispatch::App));
        }
    }
    let catalog = match AppCatalog::new(defs, GENERATION.fetch_add(1, Ordering::Relaxed)) {
        Ok(catalog) => catalog,
        Err(error) => {
            log::warn!("the menu commands are not on the framework's board: {error}");
            return base;
        }
    };
    if held.len() == KEPT {
        held.remove(0);
    }
    held.push((base_generation, catalog.clone()));
    Some(catalog)
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
