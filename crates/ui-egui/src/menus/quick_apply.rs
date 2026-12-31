use craft_keymap::CommandRef;
use craft_ui::menu::search::{HelpEntry, SearchIndex, SearchWords, Synonyms};
use craft_ui_widgets::primitives::IconSpec;

use super::bar::in_app_env;
use super::state::shortcut_of;
use super::ui_commands::{CJK_ONLY, UI_COMMANDS, shown};
use super::{DesignApp, Value, json};

/// Quick Apply (⌘Return): the framework's command palette over the document's styles and every searched command, of the
/// kinds the user lists (`window.quickApplyTypes`). The palette lists, ranks and picks; the app runs what was picked, as
/// Quick Apply always did (`app.run`). An empty query lists the items picked last, newest first, then the commands:
/// the other styles need a query, else they would crowd the commands out.
pub fn palette(app: &mut DesignApp, ctx: &egui::Context) {
    use craft_ui::contract::Bind;
    use craft_ui::patterns::panels::CommandPalette;
    use craft_ui::runtime::env::Label;
    if app.ui.palette.is_none() {
        return;
    }
    let lang = app.ui.language.clone();
    let shown = shown_types(&app.ui);
    let entries = palette_entries(app, &shown);
    let listed = |command: &CommandRef| entries.iter().any(|entry| entry.command() == command);
    // The palette keeps the picks newest first in `recents` and ranks them above results that match as well.
    let mut recents: Vec<CommandRef> = app.ui.quick_apply_recent.iter().map(|id| CommandRef::new(id.clone())).collect();
    let recent: Vec<CommandRef> = recents.iter().filter(|command| listed(command)).take(RECENT_SHOWN).cloned().collect();
    let mut suggested = recent.clone();
    if shown.contains(&QuickType::Commands) {
        for item in quick_apply_items(&app.session, "", crate::cjk_features(app)) {
            let command = CommandRef::new(listed_command(&item.id));
            if !suggested.contains(&command) {
                suggested.push(command);
            }
        }
    }
    let heading = match (recent.is_empty(), suggested.len() > recent.len()) {
        (true, _) => "Commands",
        (false, true) => "Recent and suggested",
        (false, false) => "Recent",
    };
    let heading = crate::i18n::tr(&lang, heading).to_owned();
    let placeholder = placeholder(&lang, &shown);
    let mut open = true;
    // This area only supplies a parent: the palette mounts its own modal layer. The area spans the window from its
    // corner, so the palette's box centres in the window (an auto-placed area put it wherever egui found room).
    let screen = ctx.content_rect();
    let shown_palette =
        egui::Area::new(egui::Id::unique("designcraft-quick-apply-host")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            ui.set_max_size(screen.size());
            in_app_env(ui, &lang, |ui| {
                // The palette ranks through a word index of its entries, built here in the interface language's words; the
                // entries are this pass's (the document's styles change them).
                let env = craft_ui::runtime::env::Env::of(ui);
                let synonyms = Synonyms::of(&env.words::<SearchWords>());
                let index = SearchIndex::new(&env.view(), &entries, &synonyms);
                let palette = CommandPalette::new(crate::i18n::tr(&lang, "Quick Apply").to_owned(), &entries, &index, Bind::bound(&mut open))
                    .placeholder(placeholder)
                    .recents(Bind::bound(&mut recents));
                // With nothing to suggest (no picks yet and commands left out) the palette lists the first items.
                let palette = if suggested.is_empty() { palette } else { palette.suggested((Label::from(heading), suggested)) };
                palette.show(ui)
            })
        });
    let before = std::mem::replace(&mut app.ui.quick_apply_recent, recents.into_iter().map(|command| command.id).collect());
    // The palette fired its pick on the framework's board too; the app drops what the board fires
    // (`DesignApp::raw_input_hook`), so the command runs once, here.
    if let Some(command) = shown_palette.inner.picked {
        app.ui.palette = None;
        let (id, params) = picked_run(&command);
        // A refused pick says why in the status bar, as a refused menu command does, and isn't kept as recent.
        if let Err(error) = app.run(&id, params) {
            app.ui.quick_apply_recent = before;
            app.status_error("Quick Apply", error);
        }
    } else if !open {
        app.ui.palette = None;
    }
}

/// The palette's entries of the kinds in `shown`, each with its kind's icon: the document's styles (named, with their
/// kind as the path), then the searched commands in the interface language, found by their English label too.
pub(super) fn palette_entries(app: &DesignApp, shown: &[QuickType]) -> Vec<HelpEntry> {
    let lang = app.ui.language.as_str();
    let cjk = crate::cjk_features(app);
    let icon = |kind: QuickType| IconSpec::svg(crate::icons::id(kind.icon()));
    let mut out: Vec<HelpEntry> = Vec::new();
    if let Some(st) = app.session.active() {
        for (kind, names) in style_names(&st.doc.styles) {
            if !shown.contains(&kind) {
                continue;
            }
            let (Some(apply), path) = (kind.apply(), crate::i18n::tr(lang, kind.style_kind()).to_owned()) else { continue };
            out.extend(
                names.into_iter().map(|name| HelpEntry::new(style_command(apply, &name), name).with_path([path.clone()]).with_icon(icon(kind))),
            );
        }
    }
    if shown.contains(&QuickType::Commands) {
        let commands = quick_commands().filter(|(id, _, _)| cjk || !CJK_ONLY.contains(id));
        out.extend(commands.map(|(id, label, _)| {
            HelpEntry::new(CommandRef::new(listed_command(id)), crate::i18n::tr(lang, label).to_owned())
                .with_english(label)
                .with_icon(icon(QuickType::Commands))
        }));
    }
    out
}

/// The most items picked last an empty query lists, newest first, before the commands.
const RECENT_SHOWN: usize = 8;

/// A kind of item Quick Apply lists. The user picks which (`window.quickApplyTypes`; Preferences › Interface; Edit ›
/// Quick Apply Options); it lists every kind unless told otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QuickType {
    ParagraphStyles,
    CharacterStyles,
    ObjectStyles,
    TableStyles,
    CellStyles,
    Commands,
}

impl QuickType {
    pub const ALL: [QuickType; 6] = [
        QuickType::ParagraphStyles,
        QuickType::CharacterStyles,
        QuickType::ObjectStyles,
        QuickType::TableStyles,
        QuickType::CellStyles,
        QuickType::Commands,
    ];

    /// Its name in `window.quickApplyTypes`, the saved preferences and the Preferences fields.
    pub fn key(self) -> &'static str {
        match self {
            QuickType::ParagraphStyles => "paragraphStyles",
            QuickType::CharacterStyles => "characterStyles",
            QuickType::ObjectStyles => "objectStyles",
            QuickType::TableStyles => "tableStyles",
            QuickType::CellStyles => "cellStyles",
            QuickType::Commands => "commands",
        }
    }

    pub fn parse(key: &str) -> Option<QuickType> {
        QuickType::ALL.into_iter().find(|kind| kind.key() == key)
    }

    /// Its name in menus, Preferences and the search field's hint (English, the translation key).
    pub fn label(self) -> &'static str {
        match self {
            QuickType::ParagraphStyles => "Paragraph Styles",
            QuickType::CharacterStyles => "Character Styles",
            QuickType::ObjectStyles => "Object Styles",
            QuickType::TableStyles => "Table Styles",
            QuickType::CellStyles => "Cell Styles",
            QuickType::Commands => "Commands",
        }
    }

    /// The icon its rows show.
    fn icon(self) -> &'static str {
        match self {
            QuickType::ParagraphStyles => "panel-pstyles",
            QuickType::CharacterStyles => "panel-cstyles",
            QuickType::ObjectStyles => "panel-object-styles",
            QuickType::TableStyles => "table-style",
            QuickType::CellStyles => "cell-style",
            QuickType::Commands => "menu-command",
        }
    }

    /// The command that applies a style of this kind; `None` for commands.
    fn apply(self) -> Option<&'static str> {
        match self {
            QuickType::ParagraphStyles => Some(PARAGRAPH),
            QuickType::CharacterStyles => Some(CHARACTER),
            QuickType::ObjectStyles => Some(OBJECT),
            QuickType::TableStyles => Some(TABLE),
            QuickType::CellStyles => Some(CELL),
            QuickType::Commands => None,
        }
    }

    /// One style of this kind, as a style row's path and `QuickItem::kind` name it.
    fn style_kind(self) -> &'static str {
        match self {
            QuickType::ParagraphStyles => "Paragraph Style",
            QuickType::CharacterStyles => "Character Style",
            QuickType::ObjectStyles => "Object Style",
            QuickType::TableStyles => "Table Style",
            QuickType::CellStyles => "Cell Style",
            QuickType::Commands => "",
        }
    }
}

/// The kinds Quick Apply lists, in [`QuickType::ALL`] order: all but those the user left out. A saved kind this version
/// does not know is ignored; when that leaves none (a later version's file that lists only kinds it added), all.
pub fn shown_types(ui: &crate::UiState) -> Vec<QuickType> {
    let shown: Vec<QuickType> = QuickType::ALL.into_iter().filter(|kind| !ui.quick_apply_hidden.iter().any(|key| key == kind.key())).collect();
    if shown.is_empty() { QuickType::ALL.to_vec() } else { shown }
}

/// `window.quickApplyTypes`: `{types: [...]}` lists exactly those kinds, `{type, on?}` turns one on or off (toggles
/// without `on`), `{}` reports. Refuses to leave out every kind. Answers the kinds listed.
pub(super) fn set_types(ui: &mut crate::UiState, p: &Value) -> Result<Value, String> {
    let mut shown = shown_types(ui);
    let parse = |v: &Value| v.as_str().and_then(QuickType::parse).ok_or_else(|| format!("window.quickApplyTypes: unknown type {v}"));
    if let Some(list) = p.get("types") {
        let list = list.as_array().ok_or("window.quickApplyTypes: `types` must be a list")?;
        shown = list.iter().map(parse).collect::<Result<Vec<_>, _>>()?;
    } else if let Some(kind) = p.get("type") {
        let kind = parse(kind)?;
        let on = p.get("on").and_then(Value::as_bool).unwrap_or(!shown.contains(&kind));
        shown.retain(|held| *held != kind);
        if on {
            shown.push(kind);
        }
    }
    if shown.is_empty() {
        return Err("window.quickApplyTypes: Quick Apply needs at least one type to list".to_owned());
    }
    ui.quick_apply_hidden = QuickType::ALL.into_iter().filter(|kind| !shown.contains(kind)).map(|kind| kind.key().to_owned()).collect();
    let listed: Vec<&str> = shown_types(ui).into_iter().map(QuickType::key).collect();
    Ok(json!({ "types": listed }))
}

/// The search field's hint: what Quick Apply searches, naming the kinds when some are left out.
fn placeholder(lang: &str, shown: &[QuickType]) -> String {
    if shown.len() == QuickType::ALL.len() {
        return crate::i18n::tr(lang, "Search styles and commands…").to_owned();
    }
    let names: Vec<&str> = shown.iter().map(|kind| crate::i18n::tr(lang, kind.label())).collect();
    // The separator between the kinds' names, translated with the hint.
    crate::i18n::tr(lang, "Search {types}…").replace("{types}", &names.join(crate::i18n::tr(lang, ", ")))
}

/// The command the palette lists for the searched command `id`: for an engine command whose default key a UI command
/// stands in for (`keys::build_catalog`: ⌘N is the New Document dialog, ⌘S `app.save`), that UI command, else `id`. The
/// key, the menu row and the palette's row then run the same command, so the row shows the key, and its pick works
/// without the path an engine command such as `file.saveAs` needs. The UI command's own entry lists the same command,
/// which the palette lists once.
pub(super) fn listed_command(id: &str) -> &str {
    let trigger = |shortcut: Option<&str>| shortcut.and_then(|key| craft_keymap::Binding::parse(key).ok()).map(|binding| binding.trigger);
    let Some(key) = designcraft_engine::find_command(id).and_then(|spec| trigger(spec.shortcut)) else { return id };
    UI_COMMANDS.iter().find(|command| trigger(command.2) == Some(key)).map_or(id, |command| command.0)
}

/// Each kind of style Quick Apply applies and the document's styles of that kind it lists (not the bracketed built-in
/// ones).
fn style_names(styles: &designcraft_doc::Styles) -> [(QuickType, Vec<String>); 5] {
    let named = |names: Vec<&String>| names.into_iter().filter(|name| !name.starts_with('[')).cloned().collect::<Vec<String>>();
    [
        (QuickType::ParagraphStyles, named(styles.paragraph.iter().map(|s| &s.name).collect())),
        (QuickType::CharacterStyles, named(styles.character.iter().map(|s| &s.name).collect())),
        (QuickType::ObjectStyles, named(styles.object.iter().map(|s| &s.name).collect())),
        (QuickType::TableStyles, named(styles.table.iter().map(|s| &s.name).collect())),
        (QuickType::CellStyles, named(styles.cell.iter().map(|s| &s.name).collect())),
    ]
}

const PARAGRAPH: &str = "style.paragraph.apply";
const CHARACTER: &str = "style.character.apply";
const OBJECT: &str = "style.object.apply";
const TABLE: &str = "style.table.apply";
const CELL: &str = "style.cell.apply";

/// The palette's command for applying the style `name` with `apply`: a command of its own on the board, which holds no
/// parameters (`style.paragraph.apply.Body_20Copy`). Bytes other than ASCII letters and digits are written `_XX`.
pub(super) fn style_command(apply: &str, name: &str) -> CommandRef {
    use std::fmt::Write as _;
    let mut id = format!("{apply}.");
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() {
            id.push(char::from(byte));
        } else {
            let _ = write!(id, "_{byte:02X}");
        }
    }
    CommandRef::new(id)
}

/// The style command `command` names, as the command that applies it and the style's name.
fn style_of(command: &CommandRef) -> Option<(&'static str, String)> {
    let (apply, encoded) = [PARAGRAPH, CHARACTER, OBJECT, TABLE, CELL]
        .into_iter()
        .find_map(|apply| Some((apply, command.id.strip_prefix(apply)?.strip_prefix('.')?)))?;
    let mut bytes = Vec::with_capacity(encoded.len());
    let mut rest = encoded.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        if byte == b'_' {
            let hex = std::str::from_utf8(tail.get(..2)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            rest = &tail[2..];
        } else {
            bytes.push(byte);
            rest = tail;
        }
    }
    Some((apply, String::from_utf8(bytes).ok()?))
}

/// What running the palette's pick is: a style's apply command with its name, a keymap command as the menus run it
/// (`keys::runs`), and a searched command without parameters (`{}`), as Quick Apply has always run them.
pub(super) fn picked_run(command: &CommandRef) -> (String, Value) {
    if let Some((apply, name)) = style_of(command) {
        return (apply.to_owned(), json!({ "name": name }));
    }
    let (id, params) = crate::keys::runs(command);
    (id, if params.is_null() { json!({}) } else { params })
}

/// The app's commands on the framework's board while Quick Apply is open: the tools (as `toolbar::tool_catalog` has
/// them, for the Tools rail), every command Quick Apply searches and the document's styles, so the palette resolves
/// and picks each of them. The keymap's commands say the app runs their keys itself (`Dispatch::App`), so the rail and
/// the palette's rows show their chords while the app's keymap stays the one dispatcher of every key; the styles have
/// none. `None` while Quick Apply is closed, and when the board refuses the rows (a repeated id): the board then has
/// the tools alone.
///
/// One catalog per interface language and set of style names; the generation changes whenever the rows do.
#[cfg(not(target_arch = "wasm32"))]
pub fn quick_apply_catalog(app: &DesignApp) -> Option<craft_ui::runtime::commands::AppCatalog> {
    use craft_ui::runtime::commands::AppCatalog;
    use std::hash::{Hash as _, Hasher as _};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, PoisonError};
    /// The last catalog, by language and the hash of the style names; a new generation for each one built.
    static LAST: Mutex<Option<(String, u64, AppCatalog)>> = Mutex::new(None);
    /// Generations apart from `tool_catalog`'s, which counts its languages from 1.
    static GENERATION: AtomicU64 = AtomicU64::new(1 << 32);
    app.ui.palette.as_ref()?;
    let lang = app.ui.language.as_str();
    let styles = app.session.active().map(|st| style_names(&st.doc.styles));
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    styles.hash(&mut hasher);
    // The shown chords follow the keymap's platform and the user's overrides.
    app.keymap.platform().hash(&mut hasher);
    app.keymap.overrides().iter().for_each(|entry| entry.hash(&mut hasher));
    let key = hasher.finish();
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((held, held_key, catalog)) = last.as_ref()
        && held == lang
        && *held_key == key
    {
        return Some(catalog.clone());
    }
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
    let defs = board_defs(lang, styles.as_ref(), &app.keymap);
    let catalog = match AppCatalog::new(defs, generation) {
        Ok(catalog) => catalog,
        // The board refuses a repeated id; with none, the frame keeps the tools' catalog alone, as it does while Quick
        // Apply is closed.
        Err(error) => {
            log::warn!("Quick Apply's commands are not on the framework's board: {error}");
            return None;
        }
    };
    *last = Some((lang.to_owned(), key, catalog.clone()));
    Some(catalog)
}

/// The definitions of [`quick_apply_catalog`], labelled in `lang`: the keymap's tool and searched commands with the
/// chords `keymap` binds them to, which the app's own key handling runs (`Dispatch::App`), then a command for each style.
#[cfg(not(target_arch = "wasm32"))]
fn board_defs(lang: &str, styles: Option<&[(QuickType, Vec<String>); 5]>, keymap: &craft_keymap::Keymap) -> Vec<craft_keymap::CommandDef> {
    use craft_ui::runtime::commands::Dispatch;
    let searched: std::collections::HashSet<&str> = quick_commands().map(|(id, _, _)| id).collect();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut defs: Vec<craft_keymap::CommandDef> = Vec::new();
    for def in crate::keys::catalog() {
        let tool = crate::keys::tool_of(&def.command);
        let quick = def.command.params.is_null() && searched.contains(def.command.id.as_str());
        if !(tool.is_some() || quick) || !seen.insert(def.command.id.clone()) {
            continue;
        }
        // Every keymap command on the board keeps the chords the app's keymap binds it to and says the app runs them:
        // the rail's tools and the palette's rows show them, and the app's keymap dispatches them.
        let mut def = def.clone();
        def.defaults = crate::keys::shown_bindings(keymap, &def.command);
        def.label = crate::i18n::tr(lang, &def.label).to_owned();
        if let Some(icon) =
            designcraft_tools::TOOL_GROUPS.iter().flat_map(|g| g.iter()).find(|t| Some(t.id) == tool).and_then(|t| crate::icons::registered(t.icon))
        {
            def = def.with_icon(icon);
        }
        defs.push(def.with_dispatch(Dispatch::App));
    }
    for (kind, names) in styles.into_iter().flatten() {
        let Some(apply) = kind.apply() else { continue };
        for name in names {
            let command = style_command(apply, name);
            if seen.insert(command.id.clone()) {
                defs.push(craft_keymap::CommandDef::new(command, name.clone(), craft_keymap::Scope::app()));
            }
        }
    }
    defs
}

/// One Quick Apply entry: a style to apply or a command to run.
#[derive(Clone, Debug, PartialEq)]
pub struct QuickItem {
    pub label: String,
    pub id: String,
    pub params: Value,
    pub shortcut: Option<String>,
    /// "Paragraph Style", "Character Style", "Object Style", "Table Style", "Cell Style", or "" for commands.
    pub kind: &'static str,
}

/// Quick Apply matches (styles first, as InDesign lists them), at most 14.
pub fn quick_apply_items(session: &designcraft_engine::Session, query: &str, cjk: bool) -> Vec<QuickItem> {
    let ql = query.to_lowercase();
    let hit = |label: &str, id: &str| quick_match(&ql, &[label, id]);
    let mut out = Vec::new();
    if let Some(st) = session.active() {
        let styles = &st.doc.styles;
        let mut add = |name: &str, id: &str, kind: &'static str| {
            if name.starts_with('[') || !hit(name, "") {
                return;
            }
            out.push(QuickItem { label: name.to_string(), id: id.into(), params: json!({"name": name}), shortcut: None, kind });
        };
        for p in &styles.paragraph {
            add(&p.name, "style.paragraph.apply", "Paragraph Style");
        }
        for c in &styles.character {
            add(&c.name, "style.character.apply", "Character Style");
        }
        for o in &styles.object {
            add(&o.name, "style.object.apply", "Object Style");
        }
        for t in &styles.table {
            add(&t.name, "style.table.apply", "Table Style");
        }
        for c in &styles.cell {
            add(&c.name, "style.cell.apply", "Cell Style");
        }
    }
    // Styles need a query, else they would crowd out the commands.
    if ql.is_empty() {
        out.clear();
    }
    let commands = quick_commands().filter(|(id, l, _)| hit(l, id) && (cjk || !CJK_ONLY.contains(id))).map(|(id, l, sc)| QuickItem {
        label: l.to_string(),
        id: id.to_string(),
        params: json!({}),
        shortcut: sc.map(str::to_string),
        kind: "",
    });
    out.extend(commands);
    out.truncate(14);
    out
}

/// UI commands search leaves out: they only run with a parameter search can't supply and have no
/// dialog to ask for it, or without one they reset a setting, or their names would come before the
/// user's styles. Each stays in the menu, panel or dialog that gives it the value (the workspace
/// menus, Keyboard Shortcuts, Preferences…).
const NOT_SEARCHED: &[&str] = &[
    // A style panel's group and file commands: each acts on the kind of the panel it is run from.
    "app.saveStyles",
    "app.newStyleGroup",
    "app.newGroupFromStyles",
    "app.copyToGroup",
    "app.deleteStyleGroup",
    // The one selected character, which the text context menu loads in Find/Change.
    "app.loadGlyphInFind",
    // The Print dialog on a section: File › Print… (`file.print`) is the entry people search for.
    "file.printDialog",
    // The agent settings, which Preferences › AI Agents shows.
    "app.agentSettings",
    // The interface keys Preferences sets; without a value it only reads them.
    "window.preferences",
    // The Special Characters panel's view and the Paragraph panel's menu rows, which their panel menus run.
    "window.specialCharactersView",
    "window.paragraphMenu",
    // The Trap Presets panel's commands for the presets selected in it.
    "window.trapPresetsMenu",
    "app.trapPresetDelete",
    // It changes how that panel lists them, which the panel's menu offers.
    "app.trapPresetsSmallRows",
    // The Preflight panel's Pages field, which takes the pages.
    "app.preflightPageRange",
    // A Story Editor table block's view, which its header row and context menu set.
    "app.storyEditorTable",
    // The Presentation background, which B, W and G set while presenting.
    "view.presentationBackground",
    // The document to open, by its place in the book, which a double-click in the Book panel gives.
    "app.openBookMemberWithErrors",
    // The workspace to switch to or delete.
    "window.workspace",
    "window.deleteWorkspace",
    // A command and its shortcut, a menu item, a shortcut set; Reset Shortcuts clears every
    // custom shortcut, and the Keyboard Shortcuts dialog offers it.
    "window.setShortcut",
    "window.resetShortcuts",
    "window.importShortcuts",
    "window.hideMenuItem",
    // Quick Apply's own list of kinds, which Edit › Quick Apply Options and Preferences set.
    "window.quickApplyTypes",
    // The preset manager's file steps, which need its kind (and the preset to export); the manager offers them.
    "app.importPresets",
    "app.exportPresets",
    // Without a value `window.uiScale` resets the interface to 100%; `window.brightness` needs one and refuses without.
    "window.uiScale",
    "window.brightness",
    // The interface theme commands take their value from the Appearance menu and Preferences; the report
    // and Apply Mine are for automation and the Preferences notice.
    "window.theme",
    "window.appearanceMode",
    "window.contrast",
    "window.motion",
    "window.appearance",
    "window.appearanceApplyMine",
    // A panel, and where it goes.
    "window.floatPanel",
    "window.dockPanel",
    "window.panel.layout",
    "window.panel.move",
    "window.panel.float",
    "window.panel.dock",
    "window.panel.activate",
    "window.panel.close",
    "window.panel.closeGroup",
    // A placed image's linked file, which Properties › Quick Actions opens or reveals.
    "links.editOriginal",
    "links.reveal",
    // A window edge, an app page, a recent file, a swatch or color group.
    "window.resize",
    "help.app",
    "app.openRecent",
    "app.swatchOptionsDialog",
    "app.colorGroupOptionsDialog",
    // Without a value these clear the flattener preset, go to Normal screen mode or 100% zoom.
    "app.flattener",
    "view.screenMode",
    "view.zoom",
    // One plate of Separations Preview: an ink's bare name ("Magenta") would come before a style named for the color.
    // The View menu, the panel and the keys show them; Show All Plates is searched.
    "view.separationsPlate1",
    "view.separationsPlate2",
    "view.separationsPlate3",
    "view.separationsPlate4",
    "view.separationsPlate5",
    "view.separationsPlate6",
    "view.separationsPlate7",
    // Where to pin the Contextual Task Bar.
    "window.taskBarPin",
    // Shared docking commands DesignCraft doesn't provide, those that need a panel or a name,
    // and older ids that share a label with a searched docking command.
    "window.panel",
    "window.panel.window",
    "window.workspace.lock",
    "window.panel.closeOthers",
    "window.panel.minimize",
    "window.panel.iconic",
    "window.workspace.new",
    "window.workspace.delete",
    "ui.dock",
    "ui.dock.reset",
    "window.resetWorkspace",
];

/// The commands Quick Apply and the application bar's search find: (id, label, default shortcut).
pub(super) fn quick_commands() -> impl Iterator<Item = (&'static str, &'static str, Option<&'static str>)> {
    designcraft_engine::command_specs()
        .iter()
        .filter(|c| !c.menu.is_empty() || c.shortcut.is_some())
        .map(|c| (c.id, c.label, c.shortcut))
        .chain(UI_COMMANDS.iter().filter(|c| !NOT_SEARCHED.contains(&c.0)).map(|c| (c.0, c.1, c.2)))
}

/// Whether any of `texts` contains the lowercased query (an empty query matches everything).
fn quick_match(query_lower: &str, texts: &[&str]) -> bool {
    query_lower.is_empty() || texts.iter().any(|t| t.to_lowercase().contains(query_lower))
}

/// The application bar's search: the commands whose label in the interface language, English
/// label or id contains `query`, labelled in the interface language with the shortcut in effect.
/// An engine command a UI command stands in for (⌘S `app.save`) is listed as that command, as
/// Quick Apply lists it. Nothing for an empty query; at most 14.
pub fn command_search(app: &DesignApp, query: &str) -> Vec<QuickItem> {
    let ql = query.trim().to_lowercase();
    if ql.is_empty() {
        return Vec::new();
    }
    let lang = app.ui.language.as_str();
    let mut out: Vec<QuickItem> = Vec::new();
    for (id, label, _) in quick_commands() {
        let shown = crate::i18n::tr(lang, label);
        // The command the key and the menu row run for it (`listed_command`), so the row shows that key.
        let listed = listed_command(id);
        if out.len() >= 14 || !self::shown(app, id) || out.iter().any(|it| it.id == listed) || !quick_match(&ql, &[shown, label, id]) {
            continue;
        }
        out.push(QuickItem { label: shown.to_string(), id: listed.to_string(), params: Value::Null, shortcut: shortcut_of(app, listed), kind: "" });
    }
    out
}
