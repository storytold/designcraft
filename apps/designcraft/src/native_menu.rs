//! macOS: DesignCraft's menu tree as the native system menu bar (like InDesign on the Mac).
//! Items dispatch through the same command path as the in-window menus; enablement and check
//! marks are refreshed a few times per second.

use std::collections::HashMap;
use std::str::FromStr;
use std::sync::mpsc::{Receiver, channel};

use designcraft_ui_egui::DesignApp;
use designcraft_ui_egui::menus::{self, AppMenuItem, Item};
use muda::accelerator::Accelerator;
use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use serde_json::Value;

enum Handle {
    Plain(MenuItem),
    Check(CheckMenuItem),
}

pub struct NativeMenu {
    _menu: Menu,
    items: HashMap<String, (String, Value, Handle)>,
    events: Receiver<MenuEvent>,
    last_refresh: f64,
    /// The interface language the titles are in, whether CJK features are shown and whether the
    /// Keyboard Shortcuts dialog records keys (the menu then has no key equivalents, so the keys
    /// reach the dialog): the menu is rebuilt when any of them changes.
    shown_for: (String, bool, bool),
    /// File › Open Recent, rebuilt when the list of recent files changes.
    recent: Option<RecentMenu>,
    /// Type › Document Installed Fonts, rebuilt when the active document's own families change.
    document_fonts: Option<DocumentFontsMenu>,
    /// The commands with key equivalents and the shortcut each was given: the menu is rebuilt
    /// when one changes, so a shortcut moved to another command leaves its old item.
    keys: Vec<(String, Option<String>)>,
}

struct RecentMenu {
    submenu: Submenu,
    /// The files shown, and the native items standing for them (with their trailing separator).
    shown: Vec<String>,
    ids: Vec<String>,
    separator: Option<PredefinedMenuItem>,
}

struct DocumentFontsMenu {
    submenu: Submenu,
    /// The rows shown as (label, params), `None` without a document; `None` before the first refresh.
    shown: Option<Option<Vec<(String, Value)>>>,
    /// The native items standing for the families.
    ids: Vec<String>,
    /// The disabled "No Document Fonts" row, while it is shown.
    empty: Option<MenuItem>,
}

/// Accelerator for "Cmd+Shift+]". Shortcuts the bar would never see, such as modifier-less ones
/// or Option on a character key, stay in the app (`menus::native_key_equivalent`).
fn accel(sc: &str) -> Option<Accelerator> {
    if !menus::native_key_equivalent(sc) {
        return None;
    }
    Accelerator::from_str(&sc.replace("Cmd", "CMD").replace("Alt", "ALT").replace("Shift", "SHIFT").replace("Ctrl", "CTRL")).ok()
}

/// A menu or item label in the interface language, as the native menu bar takes it.
fn menu_title(app: &DesignApp, label: &str) -> String {
    menus::native_label(designcraft_ui_egui::i18n::tr(&app.ui.language, label))
}

/// A command's shortcut in effect (the user's, else the default), as the in-window menus show it.
fn shortcut(app: &DesignApp, id: &str) -> Option<String> {
    menus::shortcut_of(app, id)
}

impl NativeMenu {
    pub fn install(app: &mut DesignApp, ctx: &egui::Context) -> Self {
        // A click in the menu bar reaches the app with no input over the window, so nothing would
        // draw the frame that runs the command until the pointer or a key comes back: wake egui.
        // muda keeps the first handler for the life of the process, so this channel serves every
        // menu bar built later (`build_bar`).
        let (tx, events) = channel();
        let notify = app.native_action_notifier(ctx.clone());
        MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
            if tx.send(e).is_ok() {
                notify();
            }
        }));
        Self::build_bar(app, events)
    }

    /// The menu bar for the current language and settings, fed by `events`.
    fn build_bar(app: &mut DesignApp, events: Receiver<MenuEvent>) -> Self {
        let menu = Menu::new();
        let mut items = HashMap::new();
        let mut counter = 0usize;
        let mut recent = None;
        let mut document_fonts = None;
        // Application menu: our own About splash (with the community links) instead of the stock
        // panel, and Settings… (Edit › Preferences… on the other platforms).
        let app_menu = Submenu::new("DesignCraft", true);
        for entry in menus::MAC_APP_MENU {
            let _ = match *entry {
                AppMenuItem::Cmd { id, label, command } => {
                    let sc = shortcut(app, command).filter(|_| !app.shortcut_recording()).as_deref().and_then(accel);
                    let item = MenuItem::with_id(id, menu_title(app, label), true, sc);
                    let appended = app_menu.append(&item);
                    items.insert(id.into(), (command.into(), Value::Null, Handle::Plain(item)));
                    appended
                }
                AppMenuItem::Language => {
                    let sub = Submenu::new(menu_title(app, "Language"), true);
                    for (code, name) in designcraft_ui_egui::i18n::picker_languages() {
                        let id = format!("dc-language-{}", if code.is_empty() { "en" } else { code });
                        let params = serde_json::json!({ "lang": code });
                        let checked = menus::checked(app, "app.language", &params).unwrap_or(false);
                        let item = CheckMenuItem::with_id(id.clone(), menus::native_label(name), true, checked, None);
                        let _ = sub.append(&item);
                        items.insert(id, ("app.language".into(), params, Handle::Check(item)));
                    }
                    app_menu.append(&sub)
                }
                // Window › Appearance on the other platforms; `native_menu_tree` leaves it out of Window.
                AppMenuItem::Appearance => {
                    let sub = Submenu::new(menu_title(app, menus::APPEARANCE), true);
                    let path = format!("DesignCraft/{}", menus::APPEARANCE);
                    build(app, &sub, &menus::appearance_items(), &mut items, &mut counter, &path, (&mut recent, &mut document_fonts));
                    app_menu.append(&sub)
                }
                AppMenuItem::Sep => app_menu.append(&PredefinedMenuItem::separator()),
                AppMenuItem::Services => app_menu.append(&PredefinedMenuItem::services(None)),
                AppMenuItem::Hide => app_menu.append(&PredefinedMenuItem::hide(None)),
                AppMenuItem::HideOthers => app_menu.append(&PredefinedMenuItem::hide_others(None)),
                AppMenuItem::ShowAll => app_menu.append(&PredefinedMenuItem::show_all(None)),
            };
        }
        let _ = menu.append(&app_menu);
        for (title, entries) in menus::native_menu_tree() {
            let sub = Submenu::new(menu_title(app, title), true);
            build(app, &sub, &entries, &mut items, &mut counter, title, (&mut recent, &mut document_fonts));
            let _ = menu.append(&sub);
        }
        menu.init_for_nsapp();
        app.native_menu = true;
        let keys: Vec<(String, Option<String>)> =
            items.values().filter(|(_, p, _)| p.is_null()).map(|(id, _, _)| (id.clone(), shortcut(app, id))).collect();
        let recording = app.shortcut_recording();
        app.native_shortcuts = keys
            .iter()
            .filter_map(|(id, sc)| sc.as_ref().filter(|sc| !recording && accel(sc).is_some()).map(|sc| (id.clone(), sc.clone())))
            .collect();
        let recent = recent.map(|submenu| RecentMenu { submenu, shown: Vec::new(), ids: Vec::new(), separator: None });
        let document_fonts = document_fonts.map(|submenu| DocumentFontsMenu { submenu, shown: None, ids: Vec::new(), empty: None });
        Self {
            _menu: menu,
            items,
            events,
            last_refresh: 0.0,
            shown_for: (app.ui.language.clone(), designcraft_ui_egui::cjk_features(app), app.shortcut_recording()),
            recent,
            document_fonts,
            keys,
        }
    }

    /// Put the current recent files at the top of File › Open Recent when they changed.
    fn refresh_recent(&mut self, app: &DesignApp) {
        let Some(r) = self.recent.as_mut() else { return };
        if r.shown == app.session.prefs.recent_files {
            return;
        }
        for id in r.ids.drain(..) {
            if let Some((_, _, Handle::Plain(item))) = self.items.remove(&id) {
                let _ = r.submenu.remove(&item);
            }
        }
        if let Some(sep) = r.separator.take() {
            let _ = r.submenu.remove(&sep);
        }
        let mut position = 0;
        for it in menus::recent_items(app) {
            match it {
                Item::Cmd { label, id, params, .. } => {
                    let mid = format!("dc-recent{position}");
                    let item = MenuItem::with_id(mid.clone(), menus::native_label(&label), true, None);
                    let _ = r.submenu.insert(&item, position);
                    self.items.insert(mid.clone(), (id, params, Handle::Plain(item)));
                    r.ids.push(mid);
                }
                Item::Sep => {
                    let sep = PredefinedMenuItem::separator();
                    let _ = r.submenu.insert(&sep, position);
                    r.separator = Some(sep);
                }
                Item::Sub(..) => continue,
            }
            position += 1;
        }
        r.shown = app.session.prefs.recent_files.clone();
    }

    /// Put the active document's own families in Type › Document Installed Fonts when they changed: one disabled "No
    /// Document Fonts" row when it has none, the submenu disabled without a document. The rows' enabled state follows
    /// `type.char` with every other item's.
    fn refresh_document_fonts(&mut self, app: &DesignApp, ctx: &egui::Context) {
        let Some(f) = self.document_fonts.as_mut() else { return };
        // A document with fonts of its own: wait for the background read of its families rather than read them here.
        let pending = app.session.active().is_some()
            && designcraft_ui_egui::panels::font_scope(app) != 0
            && designcraft_ui_egui::panels::font_sets(app, ctx, false).is_none();
        if pending {
            return;
        }
        let items = menus::document_font_items(app, ctx);
        let rows: Option<Vec<(String, Value)>> = items.as_ref().map(|items| {
            items
                .iter()
                .filter_map(|it| match it {
                    Item::Cmd { label, params, .. } => Some((label.clone(), params.clone())),
                    _ => None,
                })
                .collect()
        });
        if f.shown.as_ref() == Some(&rows) {
            return;
        }
        for id in f.ids.drain(..) {
            if let Some((_, _, Handle::Plain(item))) = self.items.remove(&id) {
                let _ = f.submenu.remove(&item);
            }
        }
        if let Some(row) = f.empty.take() {
            let _ = f.submenu.remove(&row);
        }
        f.submenu.set_enabled(items.is_some());
        match items {
            Some(items) if items.is_empty() => {
                let row = MenuItem::new(menu_title(app, menus::NO_DOCUMENT_FONTS), false, None);
                let _ = f.submenu.append(&row);
                f.empty = Some(row);
            }
            Some(items) => {
                for (n, it) in items.into_iter().enumerate() {
                    let Item::Cmd { label, id, params, .. } = it else { continue };
                    let mid = format!("dc-docfont{n}");
                    let item = MenuItem::with_id(mid.clone(), menus::native_label(&label), true, None);
                    let _ = f.submenu.append(&item);
                    self.items.insert(mid.clone(), (id, params, Handle::Plain(item)));
                    f.ids.push(mid);
                }
            }
            None => {}
        }
        f.shown = Some(rows);
    }

    pub fn poll(&mut self, app: &mut DesignApp, ctx: &egui::Context) {
        app.poll_native_actions(ctx, || {
            loop {
                let ev = self.events.try_recv().ok()?;
                if let Some((cmd, params, _)) = self.items.get(ev.id.as_ref()) {
                    return Some((cmd.clone(), params.clone()));
                }
            }
        });
        // Interface Language and Show CJK Features (set in Preferences or by `app.language`, or put
        // back by Cancel): the system menu bar follows at once, like the panels (the new menu
        // replaces the old one as the application's menu before that one is dropped). While the
        // Keyboard Shortcuts dialog records, the bar has no key equivalents.
        if app.ui.language != self.shown_for.0
            || designcraft_ui_egui::cjk_features(app) != self.shown_for.1
            || app.shortcut_recording() != self.shown_for.2
        {
            let events = std::mem::replace(&mut self.events, channel().1);
            *self = Self::build_bar(app, events);
        }
        let now = designcraft_ui_egui::now_ms();
        if now - self.last_refresh < 250.0 {
            return;
        }
        self.last_refresh = now;
        // A shortcut set in the Keyboard Shortcuts dialog: macOS gives key equivalents to the
        // menu bar before the window sees the key, so the bar must carry the new keys.
        if self.keys.iter().any(|(id, sc)| shortcut(app, id) != *sc) {
            let events = std::mem::replace(&mut self.events, channel().1);
            *self = Self::build_bar(app, events);
            return;
        }
        self.refresh_recent(app);
        self.refresh_document_fonts(app, ctx);
        for (cmd, params, h) in self.items.values() {
            let en = menus::native_menu_enabled(app, ctx, cmd);
            match h {
                Handle::Plain(i) => i.set_enabled(en),
                Handle::Check(c) => {
                    c.set_enabled(en);
                    c.set_checked(menus::checked(app, cmd, params).unwrap_or(false));
                }
            }
        }
    }
}

fn build(
    app: &DesignApp,
    parent: &Submenu,
    entries: &[Item],
    items: &mut HashMap<String, (String, Value, Handle)>,
    counter: &mut usize,
    path: &str,
    (recent, document_fonts): (&mut Option<Submenu>, &mut Option<Submenu>),
) {
    for (i, e) in entries.iter().enumerate() {
        match e {
            Item::Sep => {
                if menus::has_shown_item(app, &entries[i + 1..]) {
                    let _ = parent.append(&PredefinedMenuItem::separator());
                }
            }
            Item::Sub(label, children) => {
                let sub = Submenu::new(menu_title(app, label), true);
                let path = format!("{path}/{label}");
                build(app, &sub, children, items, counter, &path, (&mut *recent, &mut *document_fonts));
                if path == menus::OPEN_RECENT {
                    *recent = Some(sub.clone());
                }
                if path == menus::DOCUMENT_FONTS {
                    *document_fonts = Some(sub.clone());
                }
                let _ = parent.append(&sub);
            }
            // Hidden CJK commands; `NativeMenu::poll` rebuilds the bar when Show CJK Features changes.
            Item::Cmd { id, .. } if !menus::shown(app, id) => {}
            Item::Cmd { label, id, params, .. } => {
                *counter += 1;
                let mid = format!("dc{counter}");
                let sc = if params.is_null() && !app.shortcut_recording() { shortcut(app, id).as_deref().and_then(accel) } else { None };
                let label = menu_title(app, label);
                let handle = if menus::checked(app, id, params).is_some() {
                    let c = CheckMenuItem::with_id(mid.clone(), label, true, false, sc);
                    let _ = parent.append(&c);
                    Handle::Check(c)
                } else {
                    let i = MenuItem::with_id(mid.clone(), label, true, sc);
                    let _ = parent.append(&i);
                    Handle::Plain(i)
                };
                items.insert(mid, (id.clone(), params.clone(), handle));
            }
        }
    }
}
