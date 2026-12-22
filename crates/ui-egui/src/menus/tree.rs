use super::tables::{MENUS, WORKSPACES};
use super::{DesignApp, Item, Value, cmd_item, json};

pub(super) fn parse_entries(entries: &[&str]) -> Vec<Item> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < entries.len() {
        let e = entries[i];
        i += 1;
        if e == "-" {
            out.push(Item::Sep);
        } else if let Some(name) = e.strip_prefix('>') {
            // Find the matching `<` (submenus nest).
            let start = i;
            let mut depth = 1;
            while i < entries.len() {
                if entries[i].starts_with('>') {
                    depth += 1;
                } else if entries[i] == "<" {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                i += 1;
            }
            let sub = parse_entries(&entries[start..i]);
            i += 1;
            out.push(Item::Sub(name.to_string(), sub));
        } else if e == "ui:window.panel" {
            let items = crate::dock::DOCK_TABS
                .iter()
                .chain(crate::dock::ICON_PANELS)
                .map(|(id, label, _)| Item::Cmd { label: label.to_string(), id: "window.panel".into(), params: json!({"panel": id}), shortcut: None })
                .collect();
            out.push(Item::Sub("Panels".into(), items));
        } else if e == "ui:window.workspace" {
            // Shown as InDesign's "[Essentials]"; Reset names the current workspace (see `model::command_item`).
            let mut items: Vec<Item> = WORKSPACES
                .iter()
                .map(|w| Item::Cmd { label: w.to_string(), id: "window.workspace".into(), params: json!({"name": w}), shortcut: None })
                .collect();
            items.push(Item::Sep);
            items.push(cmd_item("window.resetWorkspace", Value::Null));
            items.push(cmd_item("window.newWorkspace", Value::Null));
            out.push(Item::Sub("Workspace".into(), items));
        } else if e == "ui:window.theme" {
            out.push(Item::Sub(APPEARANCE.into(), appearance_items()));
        } else {
            let (_, id) = e.split_once(':').unwrap_or(("cmd", e));
            // `id|Label|{params}`: a fixed-parameter variant of a command; `id|Label`: the command
            // under a menu label of its own.
            let mut parts = id.splitn(3, '|');
            let id = parts.next().unwrap_or(id);
            let label = parts.next();
            let params = match parts.next() {
                Some(j) => serde_json::from_str::<Value>(j).ok(),
                None => label.map(|_| Value::Null),
            };
            match (label, params) {
                (Some(label), Some(params)) => {
                    let mut it = cmd_item(id, params);
                    if let Item::Cmd { label: l, .. } = &mut it {
                        *l = label.to_string();
                    }
                    out.push(it);
                }
                _ => out.push(cmd_item(id, Value::Null)),
            }
        }
    }
    out
}

/// The Appearance submenu's title: in Window on Windows and Linux; the macOS layout moves it to the app menu.
pub const APPEARANCE: &str = "Appearance";

/// The Appearance submenu's rows, the suite's shared ones (`craft_menu::ThemeMenu`): the mode radios (Sync with
/// System, Light, Dark), a Light Theme and a Dark Theme submenu with the built-in themes that have that variant, and
/// the mode toggle. Every row writes DesignCraft's own choice (`scope: app`); All Apps is Preferences' to choose. A
/// theme row sets its slot and the mode in one pick (`window.theme {theme, slot, mode}`); a mode row and the toggle are
/// `window.appearanceMode {mode}`. The check marks come from `checked`, so the rows don't depend on the current choice. The shared menu's Import Theme… and Appearance Settings… rows are left out: Preferences ›
/// Interface has both.
pub fn appearance_items() -> Vec<Item> {
    use craft_menu::{Node, ThemeChoice, ThemeLabels, ThemeMenu};
    fn item(node: Node) -> Option<Item> {
        match node {
            Node::Separator => Some(Item::Sep),
            Node::Item(it) => {
                let (id, params) = match ThemeChoice::from_command(&it.command)? {
                    ThemeChoice::Mode(mode) => ("window.appearanceMode", json!({ "mode": mode, "scope": "app" })),
                    ThemeChoice::NextMode => ("window.appearanceMode", json!({"mode": "next", "scope": "app"})),
                    ThemeChoice::Theme { id, dark, .. } => {
                        let mode = if dark { "dark" } else { "light" };
                        ("window.theme", json!({"theme": id.as_str(), "slot": mode, "mode": mode, "scope": "app"}))
                    }
                    _ => return None,
                };
                Some(Item::Cmd { label: it.label, id: id.into(), params, shortcut: None })
            }
            Node::Submenu { label, children, .. } => Some(Item::Sub(label, tidy(children.into_iter().filter_map(item).collect()))),
            _ => None,
        }
    }
    /// No separator first, last or next to another.
    fn tidy(items: Vec<Item>) -> Vec<Item> {
        let mut out: Vec<Item> = Vec::new();
        for it in items {
            if matches!(it, Item::Sep) && matches!(out.last(), None | Some(Item::Sep)) {
                continue;
            }
            out.push(it);
        }
        if matches!(out.last(), Some(Item::Sep)) {
            out.pop();
        }
        out
    }
    let shown = craft_theme::SuiteChoice::default().with_defaults(&crate::appearance::defaults());
    tidy(ThemeMenu::of(craft_theme::builtins(), &shown).items(&ThemeLabels::default()).into_iter().filter_map(item).collect())
}

/// The whole menu tree (InDesign order).
pub fn menu_tree() -> Vec<(&'static str, Vec<Item>)> {
    shared_menu_tree().to_vec()
}

/// [`menu_tree`], parsed once for the whole run, for the menu model and the context menus. The tree comes only
/// from static tables: labels are translated, enabled and checked states read and the rows that
/// change (Open Recent, the current workspace) added where the menu model is built (`super::model`), so it
/// holds for every language, document and preference.
pub(crate) fn shared_menu_tree() -> &'static [(&'static str, Vec<Item>)] {
    static TREE: std::sync::LazyLock<Vec<(&'static str, Vec<Item>)>> =
        std::sync::LazyLock::new(|| MENUS.iter().map(|(m, e)| (*m, parse_entries(e))).collect());
    &TREE
}

/// The key a menu item is hidden by (Edit › Menus).
pub fn menu_key(menu: &str, label: &str) -> String {
    format!("{menu}/{label}")
}

/// The File › Open Recent submenu, whose files come before its fixed items.
pub const OPEN_RECENT: &str = "File/Open Recent";

/// A recent file's menu label: its file name.
pub fn recent_label(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().to_string())
}

/// File › Open Recent's files (`app.openRecent {index}`), then a separator; nothing when empty.
pub fn recent_items(app: &DesignApp) -> Vec<Item> {
    let mut out: Vec<Item> = app
        .session
        .prefs
        .recent_files
        .iter()
        .enumerate()
        .map(|(i, path)| Item::Cmd { label: recent_label(path), id: "app.openRecent".into(), params: json!({"index": i}), shortcut: None })
        .collect();
    if !out.is_empty() {
        out.push(Item::Sep);
    }
    out
}

/// Every menu item as (menu path, label), for Edit › Menus. Rows with the same path and label (a theme in Appearance's
/// light and dark groups) are one item: a hidden item is keyed by both, so it hides them together.
pub fn all_menu_items() -> Vec<(String, String)> {
    fn walk(items: &[Item], path: &str, out: &mut Vec<(String, String)>) {
        for it in items {
            match it {
                Item::Sub(name, children) => walk(children, &format!("{path}/{name}"), out),
                // Quit always shows (`model::nodes`).
                Item::Cmd { id, .. } if id == super::model::QUIT => {}
                Item::Cmd { label, .. } if out.iter().any(|(p, l)| p == path && l == label) => {}
                Item::Cmd { label, .. } => out.push((path.to_string(), label.clone())),
                Item::Sep => {}
            }
        }
    }
    let mut out = Vec::new();
    for (menu, entries) in shared_menu_tree() {
        walk(entries, menu, &mut out);
    }
    out
}
