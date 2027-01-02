//! Paragraph Styles, Character Styles and Object Styles panels, and the style rows, group menus and panel menu items
//! every style panel (also Table Styles and Cell Styles) shares.

use crate::DesignApp;

pub fn paragraph(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::list(app, ui, true);
}

pub fn character(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::list(app, ui, false);
}

/// A row of a style panel: a style group's folder (its path) or a style (its full name).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum StyleRow {
    Group(String),
    Style(String),
}

impl StyleRow {
    /// The style's full name; none for a group.
    pub fn style(&self) -> Option<&str> {
        match self {
            StyleRow::Style(name) => Some(name),
            StyleRow::Group(_) => None,
        }
    }

    /// The group's path; none for a style.
    pub fn group(&self) -> Option<&str> {
        match self {
            StyleRow::Group(path) => Some(path),
            StyleRow::Style(_) => None,
        }
    }
}

/// The style panels: rows, menus, commands and Undo steps, drawn with the framework's components. Each pass collects
/// what the user asked for and runs it after the components are shown.
pub(crate) mod framework {
    use std::borrow::Cow;
    use std::collections::HashMap;

    use craft_behavior::{DisplayOrder, IconId, ItemSource};
    use craft_ui_widgets::buttons::{Button, IconButton};
    use craft_ui_widgets::contract::{
        ActivateOn, Bind, CollectionEvent, PopupKind, Props as _, Show as _, ShowCollection as _, ShowContainer as _, Sizing, Trigger,
    };
    use craft_ui_widgets::display::{Divider, Shade, Text};
    use craft_ui_widgets::layout_components::{Row, Stack};
    use craft_ui_widgets::list::{List, ListRow};
    use craft_ui_widgets::menu::{Menu, MenuItem};
    use craft_ui_widgets::primitives::{ContentPainterCx, IconSpec};
    use craft_ui_widgets::runtime::focus::{self, FocusTarget};
    use craft_ui_widgets::style::{TypeRole, Variant};
    use designcraft_doc::{StyleGroupNode, StyleKind, Styles};
    use serde_json::{Value, json};

    use super::{StyleRow, object_style_of_selection, selection_overrides_styles};

    use crate::DesignApp;
    use crate::dialogs::framework::style_forms;
    use crate::list_select::{ListSelection, NameSelect, SELECT_BY_NAME, StyleGesture, applies, multi, style_gesture};
    use crate::theme::Tokens;

    /// Open state of the style groups, by kind and path.
    pub(crate) type GroupsOpen = HashMap<(StyleKind, String), bool>;

    /// What a pass of a panel asks for.
    pub(in crate::panels) enum Act {
        /// A command.
        Run(&'static str, Value),
        /// The options dialog of a text style (paragraph when true).
        Options(bool, String),
        /// The options dialog of an object style.
        ObjectOptions(String),
        /// The New Object Style dialog.
        ObjectNew,
        /// The Delete Style dialog for these styles of the kind.
        Delete(StyleKind, Vec<String>),
        /// A line in the status bar.
        Status(String),
        /// Style groups of the kind opened (true) or closed.
        Open(StyleKind, Vec<(String, bool)>),
        /// The New Style Group dialog: a group inside the path (`""`: the root) that takes the named styles in.
        NewGroup(StyleKind, String, Vec<String>),
        /// The Rename Style Group dialog of the group.
        RenameGroup(StyleKind, String),
        /// The Copy To Group dialog for these styles and groups.
        CopyToGroup(StyleKind, Vec<String>, Vec<String>),
        /// The Delete Style Group dialog of the group.
        DeleteGroup(StyleKind, String),
    }

    impl Act {
        /// Whether the act opens a dialog: the panel takes the focus back when it closes.
        pub(in crate::panels) fn opens_dialog(&self) -> bool {
            matches!(
                self,
                Act::Options(..)
                    | Act::ObjectOptions(_)
                    | Act::ObjectNew
                    | Act::Delete(..)
                    | Act::NewGroup(..)
                    | Act::RenameGroup(..)
                    | Act::CopyToGroup(..)
                    | Act::DeleteGroup(..)
            )
        }
    }

    pub(in crate::panels) fn finish(app: &mut DesignApp, acts: Vec<Act>) {
        for act in acts {
            match act {
                Act::Run(id, params) => run(app, id, &params),
                Act::Options(para, name) => {
                    crate::dialogs::open_style_options(app, para, &name);
                }
                Act::ObjectOptions(name) => {
                    let _ = crate::object_style_dialog::open_edit(app, &name);
                }
                Act::ObjectNew => {
                    crate::object_style_dialog::open_new(app);
                }
                Act::Delete(kind, names) => style_forms::open_delete(app, kind, &names),
                Act::Status(line) => app.status(line),
                Act::Open(kind, changes) => {
                    for (group, open) in changes {
                        app.ui.style_groups_open.insert((kind, group), open);
                    }
                }
                Act::NewGroup(kind, parent, names) => style_forms::open_new_group(app, kind, &parent, names),
                Act::RenameGroup(kind, group) => style_forms::open_rename_group(app, kind, &group),
                Act::CopyToGroup(kind, names, groups) => style_forms::open_copy_to_group(app, kind, names, groups),
                Act::DeleteGroup(kind, group) => style_forms::open_delete_group(app, kind, &group),
            }
        }
    }

    /// Runs a panel command; after a move or rename of styles or groups the selected rows follow their new names.
    fn run(app: &mut DesignApp, id: &'static str, params: &Value) {
        let Ok(done) = app.run(id, params.clone()) else { return };
        let Some(kind) = params["kind"].as_str().and_then(StyleKind::parse) else { return };
        let groups: Vec<(String, String)> = match id {
            "style.group" => done["groups"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(from, to)| to.as_str().map(|to| (from.clone(), to.to_owned())))
                .collect(),
            "style.group.rename" => match (params["group"].as_str(), done["group"].as_str()) {
                (Some(from), Some(to)) => vec![(from.to_owned(), to.to_owned())],
                _ => Vec::new(),
            },
            "style.group.create" => Vec::new(),
            _ => return,
        };
        crate::list_select::styles_moved(app, kind, &done, &groups);
    }

    /// `leaf` inside the group `parent` (`""`: the root).
    pub(crate) fn join(parent: &str, leaf: &str) -> String {
        if parent.is_empty() { leaf.to_owned() } else { format!("{parent}/{leaf}") }
    }

    /// A group path as menus show it: "A › B".
    pub(crate) fn shown_path(path: &str) -> String {
        path.replace('/', " › ")
    }

    /// A row of a style menu; whether it ran.
    pub(in crate::panels) fn item(ui: &mut egui::Ui, salt: &str, label: String, enabled: bool) -> bool {
        MenuItem::new(label).id_salt(salt.to_owned()).enabled(enabled).show(ui).ran
    }

    /// A button at a panel's foot with the app's glyph; one that opens a menu says so.
    pub(in crate::panels) fn glyph_button(
        ui: &mut egui::Ui,
        salt: &str,
        glyph: &'static str,
        label: &str,
        enabled: bool,
        menu: bool,
    ) -> craft_ui_widgets::buttons::ButtonOutput {
        let button = IconButton::new(IconSpec::svg(crate::icons::id(glyph)))
            .id_salt(salt.to_owned())
            .label(label.to_owned())
            .tooltip(label.to_owned())
            .enabled(enabled);
        if menu { button.popup(PopupKind::Menu).show(ui) } else { button.show(ui) }
    }

    /// The footer's New Style Group button; whether it was clicked.
    pub(in crate::panels) fn new_group_button(ui: &mut egui::Ui, lang: &str, salt: &str, enabled: bool) -> bool {
        let label = crate::i18n::tr(lang, "New Style Group").to_owned();
        IconButton::new(IconSpec::svg(IconId::new("new_folder")))
            .id_salt(salt.to_owned())
            .label(label.clone())
            .tooltip(label)
            .enabled(enabled)
            .show(ui)
            .clicked()
    }

    /// The label of a panel's menu button: "{Panel} Menu".
    pub(in crate::panels) fn menu_label(lang: &str, panel: &str) -> String {
        crate::i18n::tr(lang, "{Panel} Menu").replace("{Panel}", crate::i18n::tr(lang, panel))
    }

    /// Where the list was last pass: an Alt+Cmd press there arms select-by-name before the list shows again.
    pub(in crate::panels) fn last_rect(ui: &egui::Ui, list: egui::Id) -> egui::Rect {
        ui.data(|d| d.get_temp(list.with("rect"))).unwrap_or(egui::Rect::NOTHING)
    }

    pub(in crate::panels) fn keep_rect(ui: &egui::Ui, list: egui::Id, rect: egui::Rect) {
        ui.data_mut(|d| d.insert_temp(list.with("rect"), rect));
    }

    /// The menu of a list's empty area, opened by a secondary click there (`asked`) and shown until it closes; none while
    /// a row's menu is open. True when its Select by Name ran.
    pub(in crate::panels) fn empty_menu(
        ui: &mut egui::Ui,
        lang: &str,
        (list, label): (egui::Id, &str),
        opener: &egui::Response,
        asked: bool,
        row_menu: bool,
    ) -> bool {
        let open = list.with("empty-menu");
        if row_menu {
            ui.data_mut(|d| d.remove::<bool>(open));
            return false;
        }
        if asked {
            ui.data_mut(|d| d.insert_temp(open, true));
        }
        if !ui.data(|d| d.get_temp::<bool>(open)).unwrap_or(false) {
            return false;
        }
        let shown = Menu::context(label.to_owned(), opener)
            .id(list.with("empty-menu-popup"))
            .show(ui, |ui, _| item(ui, "select_by_name", crate::i18n::tr(lang, SELECT_BY_NAME).to_owned(), true));
        if shown.output.closed.is_some() {
            ui.data_mut(|d| d.remove::<bool>(open));
        }
        shown.inner.unwrap_or(false)
    }

    // -----------------------------------------------------------------------------------------------------------------
    // Rows

    /// Whether the panel of `kind` leaves `name` out: [No Paragraph Style] and [No table style] are no style to pick.
    pub(crate) fn hidden(kind: StyleKind, name: &str) -> bool {
        match kind {
            StyleKind::Paragraph => name == designcraft_doc::NO_PARA_STYLE,
            StyleKind::Table => name == designcraft_doc::NO_TABLE_STYLE,
            StyleKind::Character | StyleKind::Object | StyleKind::Cell => false,
        }
    }

    /// Whether a style of `kind` can be duplicated or copied, as `style.duplicate` and `style.copyToGroup` allow: not the
    /// paragraph, character or object "no style" ([No Paragraph Style], [None]) nor [No table style]. Cell style [None]
    /// and a table style that a loaded document names [None] are copied as ordinary styles.
    pub(crate) fn duplicable(kind: StyleKind, name: &str) -> bool {
        match kind {
            StyleKind::Paragraph | StyleKind::Character | StyleKind::Object => name != kind.plain(),
            StyleKind::Table => name != designcraft_doc::NO_TABLE_STYLE,
            // Cell style [None] copies to an ordinary style.
            StyleKind::Cell => true,
        }
    }

    /// Whether the group `path` shows its contents: open unless closed.
    pub(crate) fn is_open(open: &GroupsOpen, kind: StyleKind, path: &str) -> bool {
        open.get(&(kind, path.to_owned())).copied().unwrap_or(true)
    }

    /// The rows of the style panel of `kind` in display order, each with its depth: at each level its styles, then each
    /// group's row followed, while the group is open, by its contents.
    pub(crate) fn style_rows(styles: &Styles, kind: StyleKind, open: &GroupsOpen) -> Vec<(StyleRow, usize)> {
        fn walk(node: &StyleGroupNode, kind: StyleKind, depth: usize, open: &GroupsOpen, rows: &mut Vec<(StyleRow, usize)>) {
            rows.extend(node.styles.iter().filter(|n| !hidden(kind, n)).map(|n| (StyleRow::Style(n.clone()), depth)));
            for group in &node.groups {
                rows.push((StyleRow::Group(group.path.clone()), depth));
                if is_open(open, kind, &group.path) {
                    walk(group, kind, depth + 1, open, rows);
                }
            }
        }
        let mut rows = Vec::new();
        walk(&styles.group_tree(kind), kind, 0, open, &mut rows);
        rows
    }

    /// A row of a style list.
    pub(in crate::panels) struct StyleLine {
        pub(in crate::panels) key: StyleRow,
        /// What the row shows: a style's name without its group path (a built-in one translated), or a group's name.
        pub(in crate::panels) text: String,
        pub(in crate::panels) depth: usize,
        /// `Some(open)` for a group's folder.
        pub(in crate::panels) open: Option<bool>,
    }

    /// The rows of a style list in display order.
    pub(in crate::panels) struct StyleLines(pub(in crate::panels) Vec<StyleLine>);

    impl DisplayOrder<StyleRow> for StyleLines {
        fn len(&self) -> usize {
            self.0.len()
        }

        fn key(&self, at: usize) -> StyleRow {
            self.0[at].key.clone()
        }

        fn index_of(&self, key: &StyleRow) -> Option<usize> {
            self.0.iter().position(|line| line.key == *key)
        }

        fn depth(&self, at: usize) -> usize {
            self.0.get(at).map_or(0, |line| line.depth)
        }

        fn has_children(&self, at: usize) -> bool {
            self.0.get(at).is_some_and(|line| line.open.is_some())
        }

        fn open(&self, at: usize) -> bool {
            self.0.get(at).is_some_and(|line| line.open == Some(true))
        }

        fn text(&self, at: usize) -> Option<Cow<'_, str>> {
            self.0.get(at).map(|line| Cow::Borrowed(line.text.as_str()))
        }
    }

    impl ItemSource<StyleRow> for StyleLines {}

    /// A style's name as its row shows it: without its group path; a built-in one translated.
    pub(in crate::panels) fn style_text<'a>(lang: &str, name: &'a str) -> &'a str {
        if name.contains('/') { designcraft_doc::leaf_of(name) } else { crate::i18n::style_name(lang, name) }
    }

    /// What one pass of a style panel lists: its rows, every group path and every style it shows.
    pub(in crate::panels) struct Kit {
        pub(in crate::panels) kind: StyleKind,
        pub(in crate::panels) lines: StyleLines,
        pub(in crate::panels) groups: Vec<String>,
        pub(in crate::panels) names: Vec<String>,
    }

    impl Kit {
        pub(in crate::panels) fn new(styles: &Styles, kind: StyleKind, open: &GroupsOpen, lang: &str) -> Self {
            let lines = style_rows(styles, kind, open)
                .into_iter()
                .map(|(key, depth)| {
                    let (text, shown) = match &key {
                        StyleRow::Style(n) => (style_text(lang, n).to_owned(), None),
                        StyleRow::Group(g) => (designcraft_doc::leaf_of(g).to_owned(), Some(is_open(open, kind, g))),
                    };
                    StyleLine { key, text, depth, open: shown }
                })
                .collect();
            let names = styles.names(kind).into_iter().filter(|n| !hidden(kind, n)).map(str::to_owned).collect();
            Kit { kind, lines: StyleLines(lines), groups: styles.groups_of(kind), names }
        }

        /// Whether a selected row still exists.
        pub(in crate::panels) fn shows(&self, key: &StyleRow) -> bool {
            match key {
                StyleRow::Style(n) => self.names.contains(n),
                StyleRow::Group(g) => self.groups.contains(g),
            }
        }

        /// The group row of a rows' tree: its folder, its disclosure and its name.
        pub(in crate::panels) fn group_row<'a>(line: &StyleLine, state: craft_ui_widgets::contract::RowState) -> ListRow<'a> {
            ListRow::new(line.text.clone()).depth(line.depth).state(state).group(line.open == Some(true)).icon(IconSpec::svg(IconId::new("folder")))
        }
    }

    /// When the current style changed since the last pass, the groups holding it open. A rename of the current style
    /// (or of a group holding it) is no change: [`crate::list_select::styles_moved`] follows it.
    pub(in crate::panels) fn reveal_current(app: &mut DesignApp, kind: StyleKind, identity: (u64, u64), current: Option<&str>) {
        let shown = current.map(str::to_owned);
        if app.ui.style_current_shown.get(&(kind, identity)) == Some(&shown) {
            return;
        }
        app.ui.style_current_shown.insert((kind, identity), shown);
        let group = current.map(designcraft_doc::group_of).unwrap_or_default();
        if group.is_empty() {
            return;
        }
        for (at, _) in group.match_indices('/').chain(std::iter::once((group.len(), ""))) {
            app.ui.style_groups_open.insert((kind, group[..at].to_owned()), true);
        }
    }

    /// What the list's events ask of its groups: a plain click or Enter on a group's row folds or opens it, a disclosure
    /// opens or closes it; with Cmd (macOS) or Ctrl held, or the list's own every-descendant gesture, its subgroups
    /// follow. `double`: the activation is a double click's second click; `keyboard`: it came from Enter.
    pub(in crate::panels) fn group_events<E>(
        ctx: &egui::Context,
        kit: &Kit,
        open: &GroupsOpen,
        events: &[CollectionEvent<StyleRow, E>],
        (double, keyboard): (bool, bool),
    ) -> Vec<(String, bool)> {
        let mods = craft_ui_widgets::runtime::pointer::mods(ctx);
        let mut changes: Vec<(String, bool)> = Vec::new();
        let mut set = |group: &str, to: bool, deep: bool| {
            changes.push((group.to_owned(), to));
            if deep {
                let inside = kit.groups.iter().filter(|p| p.strip_prefix(group).is_some_and(|rest| rest.starts_with('/')));
                changes.extend(inside.map(|p| (p.clone(), to)));
            }
        };
        for event in events {
            match event {
                // A Cmd-click picks the row; Shift extends the selection.
                CollectionEvent::Activate(StyleRow::Group(g)) if !double && !mods.shift && (keyboard || !mods.cmd) => {
                    set(g, !is_open(open, kit.kind, g), mods.cmd);
                }
                CollectionEvent::Open(change) => {
                    if let StyleRow::Group(g) = &change.key {
                        set(g, change.open, change.all || mods.cmd);
                    }
                }
                _ => {}
            }
        }
        changes
    }

    /// Delete or Backspace in a style list (`CollectionEvent::Delete`, which names the selected rows when the focused row is
    /// selected, else that row): the Delete Style dialog for its styles, built-in ones left out. Nothing while
    /// select-by-name takes the keys, or when no style is left.
    pub(in crate::panels) fn delete_key<E>(kind: StyleKind, event: &CollectionEvent<StyleRow, E>, names: &NameSelect) -> Option<Act> {
        let CollectionEvent::Delete(keys) = event else { return None };
        if names.armed() {
            return None;
        }
        let styles: Vec<String> = keys.iter().filter_map(StyleRow::style).filter(|n| !kind.is_builtin(n)).map(str::to_owned).collect();
        (!styles.is_empty()).then_some(Act::Delete(kind, styles))
    }

    /// What the selected rows of a style panel give its menus.
    pub(in crate::panels) struct Picked {
        /// The selected styles a group command moves: no built-in one.
        pub(in crate::panels) names: Vec<String>,
        /// The selected styles Duplicate Style and Copy To Group copy, or the current style when none is selected.
        pub(in crate::panels) copies: Vec<String>,
        /// The selected groups.
        pub(in crate::panels) groups: Vec<String>,
        /// The group whose row has the focus: the focused row, else the selection's lead.
        pub(in crate::panels) lead_group: Option<String>,
    }

    /// The row that last had the key focus inside the list `list` (`shown`: the rows it drew, `list_focus`: its own
    /// node, focused with no row). A screen reader's Focus and the focus coming back from a dialog land on a row
    /// without moving the selection's lead, so the panel menu's group items follow this row. It lapses when the list
    /// itself takes the focus, when the lead moves or when the row is no longer shown (`shows`).
    pub(in crate::panels) fn focused_row(
        ctx: &egui::Context,
        (list, list_focus): (egui::Id, egui::Id),
        shown: &[craft_ui_widgets::contract::ShownRow<StyleRow>],
        lead: Option<&StyleRow>,
        shows: impl Fn(&StyleRow) -> bool,
    ) -> Option<StyleRow> {
        let id = list.with("focused-row");
        // The node assistive technology was told has the focus: the list's focused row, not the list's own id.
        let focus = craft_ui_widgets::runtime::access::focused_node(ctx);
        if let Some(row) = focus.and_then(|f| shown.iter().find(|row| row.id == f)) {
            ctx.data_mut(|d| d.insert_temp(id, (row.key.clone(), lead.cloned())));
        } else if focus == Some(list_focus) {
            ctx.data_mut(|d| d.remove::<(StyleRow, Option<StyleRow>)>(id));
        }
        match ctx.data(|d| d.get_temp::<(StyleRow, Option<StyleRow>)>(id)) {
            Some((row, at)) if at.as_ref() == lead && shows(&row) => Some(row),
            Some(_) => {
                ctx.data_mut(|d| d.remove::<(StyleRow, Option<StyleRow>)>(id));
                None
            }
            None => None,
        }
    }

    impl Picked {
        /// `focused`: the row [`focused_row`] gives.
        pub(in crate::panels) fn of(store: &ListSelection<StyleRow>, kind: StyleKind, current: Option<&str>, focused: Option<&StyleRow>) -> Self {
            let styles = || store.keys().iter().filter_map(StyleRow::style);
            let mut copies: Vec<String> = styles().filter(|n| duplicable(kind, n)).map(str::to_owned).collect();
            // The current style stands in only when no row is picked: a picked [None] or group copies no other style.
            if store.keys().is_empty() {
                copies.extend(current.filter(|n| duplicable(kind, n)).map(str::to_owned));
            }
            Picked {
                names: styles().filter(|n| !kind.is_builtin(n)).map(str::to_owned).collect(),
                copies,
                groups: store.keys().iter().filter_map(StyleRow::group).map(str::to_owned).collect(),
                lead_group: focused.or(store.lead()).and_then(StyleRow::group).map(str::to_owned),
            }
        }

        /// Where a new group goes: inside the focused group, else at the root.
        fn parent(&self) -> String {
            self.lead_group.clone().unwrap_or_default()
        }
    }

    /// The panel menu's group items: New Style Group…, New Group From Styles…, Copy To Group…, Duplicate Style and Delete
    /// Style Group….
    pub(in crate::panels) fn panel_group_items(ui: &mut egui::Ui, lang: &str, kind: StyleKind, picked: &Picked, acts: &mut Vec<Act>) {
        let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
        if item(ui, "new_group", tr("New Style Group…"), true) {
            acts.push(Act::NewGroup(kind, picked.parent(), Vec::new()));
        }
        if item(ui, "new_group_from_styles", tr("New Group From Styles…"), !picked.names.is_empty()) {
            acts.push(Act::NewGroup(kind, picked.parent(), picked.names.clone()));
        }
        if item(ui, "copy_to_group", tr("Copy To Group…"), !picked.copies.is_empty() || !picked.groups.is_empty()) {
            acts.push(Act::CopyToGroup(kind, picked.copies.clone(), picked.groups.clone()));
        }
        if item(ui, "duplicate_style", tr("Duplicate Style"), !picked.copies.is_empty()) {
            acts.push(Act::Run("style.duplicate", json!({"kind": kind.id(), "names": picked.copies})));
        }
        if item(ui, "delete_group", tr("Delete Style Group…"), picked.lead_group.is_some())
            && let Some(g) = &picked.lead_group
        {
            acts.push(Act::DeleteGroup(kind, g.clone()));
        }
    }

    /// The Save Styles… item: the panel's styles to a file other documents load from.
    pub(in crate::panels) fn save_item(ui: &mut egui::Ui, lang: &str, kind: StyleKind, enabled: bool, acts: &mut Vec<Act>) {
        if item(ui, "save_styles", crate::i18n::tr(lang, "Save Styles…").to_owned(), enabled) {
            acts.push(Act::Run("app.saveStyles", json!({"kind": kind.id()})));
        }
    }

    /// The menu of a group's row (right click, the Menu key, Shift+F10). `targets`: the styles and groups Copy To Group
    /// copies. True when Select by Name ran.
    pub(in crate::panels) fn group_menu(
        ui: &mut egui::Ui,
        (opener, menu_id): (&egui::Response, egui::Id),
        lang: &str,
        (kind, group): (StyleKind, &str),
        targets: (Vec<String>, Vec<String>),
        acts: &mut Vec<Act>,
    ) -> bool {
        let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
        let shown = Menu::context(designcraft_doc::leaf_of(group).to_owned(), opener).id(menu_id).show(ui, |ui, _| {
            if item(ui, "new_group", tr("New Style Group…"), true) {
                acts.push(Act::NewGroup(kind, group.to_owned(), Vec::new()));
            }
            if item(ui, "rename_group", tr("Rename Group…"), true) {
                acts.push(Act::RenameGroup(kind, group.to_owned()));
            }
            if item(ui, "duplicate_group", tr("Duplicate Group"), true) {
                acts.push(Act::Run("style.duplicate", json!({"kind": kind.id(), "group": group})));
            }
            if item(ui, "copy_to_group", tr("Copy To Group…"), true) {
                acts.push(Act::CopyToGroup(kind, targets.0.clone(), targets.1.clone()));
            }
            if item(ui, "delete_group", tr("Delete Style Group…"), true) {
                acts.push(Act::DeleteGroup(kind, group.to_owned()));
            }
            Divider::horizontal().show(ui);
            item(ui, "select_by_name", tr(SELECT_BY_NAME), true)
        });
        shown.inner.unwrap_or(false)
    }

    /// A style row menu's group items: Duplicate Style and Copy To Group… on `copies`, Move to Group › on `names` (to the
    /// root, an existing group, or a new one named in the group name dialog).
    pub(in crate::panels) fn style_group_items(
        ui: &mut egui::Ui,
        lang: &str,
        kind: StyleKind,
        (names, copies): (&[String], &[String]),
        groups: &[String],
        acts: &mut Vec<Act>,
    ) {
        let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
        if item(ui, "duplicate", tr("Duplicate Style"), !copies.is_empty()) {
            acts.push(Act::Run("style.duplicate", json!({"kind": kind.id(), "names": copies})));
        }
        if item(ui, "copy_to_group", tr("Copy To Group…"), !copies.is_empty()) {
            acts.push(Act::CopyToGroup(kind, copies.to_vec(), Vec::new()));
        }
        if names.is_empty() {
            return;
        }
        let _ = Menu::submenu_row(ui, tr("Move to Group"), |ui, _| {
            let into = |group: &str| Act::Run("style.group", json!({"kind": kind.id(), "names": names, "group": group}));
            if names.iter().any(|t| t.contains('/')) && item(ui, "root", tr("[Root]"), true) {
                acts.push(into(""));
            }
            for g in groups {
                let all_in = names.iter().all(|t| designcraft_doc::group_of(t) == g);
                if !all_in && item(ui, &format!("group:{g}"), shown_path(g), true) {
                    acts.push(into(g));
                }
            }
            Divider::horizontal().show(ui);
            if item(ui, "new_group", tr("New Group…"), true) {
                acts.push(Act::NewGroup(kind, String::new(), names.to_vec()));
            }
        });
    }

    /// The id of the style list of `kind` in one document's panel.
    pub(in crate::panels) fn list_id(kind: StyleKind, identity: (u64, u64)) -> egui::Id {
        egui::Id::unique(("style-list", kind.id(), identity))
    }

    /// The temp-data key of the list a dialog was opened from, and how many more passes it asks for the focus.
    fn opener_id() -> egui::Id {
        egui::Id::unique("style_panel_dialog_opener")
    }

    /// How many passes the list asks for the focus once the dialog it opened has closed. The dialog host hands the focus
    /// back to the menu item the dialog opened from in a later pass; that item is gone, so the list asks again until it
    /// keeps the focus.
    const FOCUS_RETURN_PASSES: u8 = 3;

    /// Before a panel draws its list: gives the list the focus back once the dialog it opened has closed.
    pub(in crate::panels) fn before_list(app: &mut DesignApp, ctx: &egui::Context, list: egui::Id) {
        let Some((opener, left)) = ctx.data(|d| d.get_temp::<(egui::Id, u8)>(opener_id())) else { return };
        if app.ui.dialog.is_some() || opener != list {
            return;
        }
        focus::request(ctx, FocusTarget::Id(list));
        if left > 1 {
            ctx.data_mut(|d| d.insert_temp(opener_id(), (list, left - 1)));
            ctx.request_repaint();
        } else {
            ctx.data_mut(|d| d.remove::<(egui::Id, u8)>(opener_id()));
        }
    }

    /// After a panel's pass: when it opens a dialog (`opens`), the list is where the focus returns.
    pub(in crate::panels) fn remember_opener(ctx: &egui::Context, list: egui::Id, opens: bool) {
        if opens {
            ctx.data_mut(|d| d.insert_temp(opener_id(), (list, FOCUS_RETURN_PASSES)));
        }
    }

    // -----------------------------------------------------------------------------------------------------------------
    // Paragraph and Character Styles

    pub(super) fn list(app: &mut DesignApp, ui: &mut egui::Ui, para: bool) {
        let kind = if para { StyleKind::Paragraph } else { StyleKind::Character };
        let Some(identity) = app.session.active().map(|st| (st.uid, st.identity_epoch)) else { return };
        let attrs = crate::panels::text_attrs(app);
        let current = attrs.as_ref().and_then(|a| a[if para { "paragraphStyle" } else { "characterStyle" }].as_str().map(str::to_string));
        let overrides = attrs
            .as_ref()
            .map(|a| {
                if para {
                    a["charOverrides"].as_u64().unwrap_or(0) + a["paraOverrides"].as_u64().unwrap_or(0)
                } else {
                    a["characterStyleOverrides"].as_u64().unwrap_or(0)
                }
            })
            .unwrap_or(0);
        let ctx = ui.ctx().clone();
        reveal_current(app, kind, identity, current.as_deref());
        let lang = app.ui.language.clone();
        let Some(st) = app.session.active() else { return };
        let styles = std::sync::Arc::clone(&st.doc.styles);
        let kit = Kit::new(&styles, kind, &app.ui.style_groups_open, &lang);
        // Each style's shortcut as menus show it and as a screen reader names it, by style name.
        let platform = app.keymap.platform();
        let held: Vec<(&String, &String)> = if para {
            styles.paragraph.iter().map(|s| (&s.name, &s.shortcut)).collect()
        } else {
            styles.character.iter().map(|s| (&s.name, &s.shortcut)).collect()
        };
        let shortcuts: HashMap<String, (String, String)> = held
            .into_iter()
            .filter(|(_, sc)| !sc.is_empty())
            .map(|(n, sc)| {
                let texts = craft_keymap::Chord::parse(sc).map_or_else(|_| (sc.clone(), sc.clone()), |c| (c.display(platform), c.spoken(platform)));
                (n.clone(), texts)
            })
            .collect();
        let open = app.ui.style_groups_open.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
        let summary = match &current {
            Some(c) => format!("{}{}", crate::i18n::style_name(&lang, c), if overrides > 0 { "+" } else { "" }),
            None => tr("No text selected"),
        };
        let state = (current.as_deref(), overrides > 0);
        let panel = if para { "Paragraph Styles" } else { "Character Styles" };
        let list_label = tr(panel);
        let mut acts: Vec<Act> = Vec::new();
        let mut create = false;
        let list_id = list_id(kind, identity);
        before_list(app, &ctx, list_id);
        let store = app.ui.lists.styles(kind).of(identity);
        ui.push_id(("framework-styles", para, identity), |ui| {
            Stack::new().id_salt("styles").fill().show(ui, |ui, _| {
                Text::new(summary.clone()).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
                let mut names_sel = NameSelect::load(&ctx, list_id, &lang);
                let held = names_sel.before(ui, last_rect(ui, list_id), list_id);
                let before = store.bound().clone();
                let current_row = current.clone().filter(|c| !hidden(kind, c)).map(StyleRow::Style);
                let lines = &kit.lines;
                let mut out = multi(List::<StyleRow>::new(list_label.clone()), &names_sel)
                    .id(list_id)
                    .activate(ActivateOn::Click)
                    .tree(true)
                    .deletable(true)
                    .sizing(Sizing::Fill)
                    .current(current_row)
                    .selection(Bind::bound(store.bound()))
                    .show_items(ui, lines, &mut |_, icx| {
                        let Some(line) = lines.0.get(icx.at) else { return ListRow::spacer() };
                        match &line.key {
                            StyleRow::Group(_) => Kit::group_row(line, icx.row.clone()),
                            StyleRow::Style(n) => {
                                let plus = state.0 == Some(n.as_str()) && state.1;
                                let row =
                                    ListRow::new(format!("{}{}", line.text, if plus { "+" } else { "" })).depth(line.depth).state(icx.row.clone());
                                match shortcuts.get(n) {
                                    Some((shown, spoken)) => row.trailing(shown.clone()).description(format!("{} {spoken}", tr("Shortcut"))),
                                    None => row,
                                }
                            }
                        }
                    });
                keep_rect(ui, list_id, out.response.rect);
                let mut events = std::mem::take(&mut out.events);
                names_sel.after(ui, held, before, store.bound(), &mut events);
                store.settle(|key| kit.shows(key));
                let changes = group_events(&ctx, &kit, &open, &events, (out.activation_clicks >= 2, out.activation_clicks == 0));
                if !changes.is_empty() {
                    acts.push(Act::Open(kind, changes));
                }
                let apply = if para { "style.paragraph.apply" } else { "style.character.apply" };
                let mods = craft_ui_widgets::runtime::pointer::mods(&ctx);
                let gesture = style_gesture(&ctx);
                let mut empty_asked = false;
                for event in &events {
                    match event {
                        CollectionEvent::Activate(StyleRow::Style(n)) if applies(&ctx) || gesture.is_some() => {
                            let editable = n != if para { designcraft_doc::NO_PARA_STYLE } else { designcraft_doc::NO_CHAR_STYLE };
                            if gesture.is_some() {
                                store.set(vec![StyleRow::Style(n.clone())]);
                            }
                            if out.activation_clicks >= 2 {
                                // A double click: the options (its first click applied the style, except with Cmd+Shift+Alt).
                                if editable {
                                    acts.push(Act::Options(para, n.clone()));
                                }
                            } else if out.activation_clicks == 0 && store.keys().iter().filter(|k| k.style().is_some()).count() > 1 {
                                acts.push(Act::Status(crate::list_select::select_one_to_apply(&ctx, &lang)));
                            } else if gesture != Some(StyleGesture::OptionsOnly) {
                                acts.push(Act::Run(apply, json!({"name": n, "clearOverrides": mods.alt && !mods.cmd})));
                            }
                        }
                        CollectionEvent::Delete(_) => acts.extend(delete_key(kind, event, &names_sel)),
                        CollectionEvent::EmptyContextMenu { .. } => empty_asked = true,
                        _ => {}
                    }
                }
                let mut arm = false;
                if let Some(row) = out.menu.as_ref().map(|request| request.key.clone()) {
                    let menu_id = list_id.with("row-menu");
                    let names = store.targets(&row, |k| k.style().filter(|n| !kind.is_builtin(n)).map(str::to_owned));
                    match &row {
                        StyleRow::Style(n) => {
                            let menu = StyleMenu {
                                lang: &lang,
                                para,
                                current: state,
                                has_next: para && styles.next_para_style(n).is_some(),
                                groups: &kit.groups,
                                copies: store.targets(&row, |k| k.style().filter(|n| duplicable(kind, n)).map(str::to_owned)),
                                targets: names,
                            };
                            arm |= style_menu(ui, (&out.response, menu_id), n, &menu, &mut acts);
                        }
                        StyleRow::Group(g) => {
                            let groups = store.targets(&row, |k| k.group().map(str::to_owned));
                            arm |= group_menu(ui, (&out.response, menu_id), &lang, (kind, g), (names, groups), &mut acts);
                        }
                    }
                }
                arm |= empty_menu(ui, &lang, (list_id, &list_label), &out.response, empty_asked, out.menu.is_some());
                if arm {
                    names_sel.arm(&ctx, list_id);
                }
                names_sel.keep(&ctx);
                let focused = focused_row(&ctx, (list_id, out.response.id), &out.shown, store.lead(), |key| kit.shows(key));
                let picked = Picked::of(store, kind, current.as_deref(), focused.as_ref());
                Row::new().id_salt("styles_footer").fill_width().show(ui, |ui, _| {
                    let hint = if cfg!(target_os = "macos") { "⌥-click clears overrides" } else { "Alt-click clears overrides" };
                    Text::new(tr(hint)).role(TypeRole::Caption).shade(Shade::Faint).sizing(Sizing::FillWidth).show(ui);
                    let (load, command) = if para {
                        ("Load Paragraph Styles…", "app.loadParagraphStyles")
                    } else {
                        ("Load Character Styles…", "app.loadCharacterStyles")
                    };
                    let label = menu_label(&lang, panel);
                    let opener = glyph_button(ui, "styles_menu_opener", "menu", &label, true, true);
                    let _ = Menu::new(label).id_salt(("styles_menu", para)).opened_by(&opener.response, Trigger::Click).show(ui, |ui, _| {
                        panel_group_items(ui, &lang, kind, &picked, &mut acts);
                        Divider::horizontal().show(ui);
                        for (label, id) in [(load, command), ("Load All Text Styles…", "app.loadTextStyles")] {
                            if item(ui, id, tr(label), true) {
                                acts.push(Act::Run(id, json!({})));
                            }
                        }
                        save_item(ui, &lang, kind, true, &mut acts);
                    });
                    if new_group_button(ui, &lang, "styles_new_group", true) {
                        acts.push(Act::NewGroup(kind, picked.lead_group.clone().unwrap_or_default(), Vec::new()));
                    }
                    create |= create_button(app_label(&lang), ui, para, identity);
                });
            });
        });
        if create {
            let cmd = if para { "style.paragraph.create" } else { "style.character.create" };
            let base = if para { "Paragraph Style 1" } else { "Character Style 1" };
            acts.push(Act::Run(cmd, json!({"name": base, "fromSelection": true})));
        }
        remember_opener(&ctx, list_id, acts.iter().any(Act::opens_dialog));
        finish(app, acts);
    }

    fn app_label(lang: &str) -> String {
        crate::i18n::tr(lang, crate::i18n::tr(lang, "Create New Style from Selection")).to_string()
    }

    /// The compact create action; its label is also its accessible name.
    fn create_button(label: String, ui: &mut egui::Ui, para: bool, identity: (u64, u64)) -> bool {
        Button::new(label.clone())
            .id_salt(("text-style-create", para, Some(identity)))
            .painted("+")
            .variant(Variant::GHOST)
            .tooltip(label)
            .show(ui)
            .clicked()
    }

    /// What a text style row's menu acts on besides its row.
    struct StyleMenu<'a> {
        lang: &'a str,
        para: bool,
        /// The text's style, and whether the text overrides it.
        current: (Option<&'a str>, bool),
        groups: &'a [String],
        /// The style has a Next Style other than itself.
        has_next: bool,
        /// The styles Move to Group and Delete take: every selected style but the built-in ones when the menu's row is
        /// selected, else the row's.
        targets: Vec<String>,
        /// The styles Duplicate Style and Copy To Group copy, chosen as `targets` are.
        copies: Vec<String>,
    }

    /// The menu of the text style `n`, hung from the list's response: Edit, Apply, Redefine, Apply and Clear Overrides
    /// and Break Link act on `n`; Duplicate, Copy To Group, Move to Group and Delete on the menu's targets. True when
    /// Select by Name ran.
    fn style_menu(ui: &mut egui::Ui, (opener, menu_id): (&egui::Response, egui::Id), n: &str, m: &StyleMenu<'_>, acts: &mut Vec<Act>) -> bool {
        let (lang, para) = (m.lang, m.para);
        let kind = if para { StyleKind::Paragraph } else { StyleKind::Character };
        let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
        let label = style_text(lang, n);
        let (current, overridden) = m.current;
        let is_current = current == Some(n);
        let row_label = format!("{label}{}", if is_current && overridden { "+" } else { "" });
        let editable = n != if para { designcraft_doc::NO_PARA_STYLE } else { designcraft_doc::NO_CHAR_STYLE };
        let apply = if para { "style.paragraph.apply" } else { "style.character.apply" };
        let menu = Menu::context(row_label, opener).id(menu_id).show(ui, |ui, _| {
            if editable && item(ui, "edit", tr("Edit \"{name}\"…").replace("{name}", label), true) {
                acts.push(Act::Options(para, n.to_owned()));
            }
            if item(ui, "apply", format!("{} \"{}\"", tr("Apply"), label), true) {
                acts.push(Act::Run(apply, json!({"name": n})));
            }
            if m.has_next && item(ui, "apply_next", tr("Apply \"{name}\", then Next Style").replace("{name}", label), true) {
                acts.push(Act::Run(apply, json!({"name": n, "thenNextStyle": true})));
            }
            if editable && is_current && item(ui, "redefine", tr("Redefine Style"), true) {
                let command = if para { "style.paragraph.redefine" } else { "style.character.redefine" };
                acts.push(Act::Run(command, json!({"name": n})));
            }
            if item(ui, "clear", tr("Apply \"{name}\", Clear Overrides").replace("{name}", label), true) {
                acts.push(Act::Run(apply, json!({"name": n, "clearOverrides": true})));
            }
            if is_current && item(ui, "break", tr("Break Link to Style"), true) {
                acts.push(Act::Run("style.breakLink", json!({"kind": kind.id()})));
            }
            Divider::horizontal().show(ui);
            style_group_items(ui, lang, kind, (m.targets.as_slice(), m.copies.as_slice()), m.groups, acts);
            if !m.targets.is_empty() {
                Divider::horizontal().show(ui);
                let label = if para { "Delete Paragraph Style…" } else { "Delete Character Style…" };
                if item(ui, "delete", tr(label), true) {
                    acts.push(Act::Delete(kind, m.targets.clone()));
                }
            }
            Divider::horizontal().show(ui);
            item(ui, "select_by_name", tr(SELECT_BY_NAME), true)
        });
        menu.inner.unwrap_or(false)
    }

    // -----------------------------------------------------------------------------------------------------------------
    // Object Styles

    pub(super) fn object(app: &mut DesignApp, ui: &mut egui::Ui) {
        let kind = StyleKind::Object;
        let t = Tokens::get(ui.ctx());
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
        let Some(identity) = app.session.active().map(|st| (st.uid, st.identity_epoch)) else { return };
        let current = object_style_of_selection(app);
        let ctx = ui.ctx().clone();
        reveal_current(app, kind, identity, current.as_ref().map(|(n, _)| n.as_str()));
        let Some(st) = app.session.active() else { return };
        let kit = Kit::new(&st.doc.styles, kind, &app.ui.style_groups_open, &lang);
        let (default_graphic, default_text) = (st.doc.styles.default_graphic_frame.clone(), st.doc.styles.default_text_frame.clone());
        let open = app.ui.style_groups_open.clone();
        let selected = current.is_some();
        let over = selection_overrides_styles(app);
        let shown = |n: &str, over: bool| format!("{}{}", style_text(&lang, n), if over { "+" } else { "" });
        let summary =
            current.as_ref().map_or_else(String::new, |(n, over)| format!("{}{}", crate::i18n::style_name(&lang, n), if *over { "+" } else { "" }));
        let icon = t.icon;
        let mut acts: Vec<Act> = Vec::new();
        let (mut create, mut clear, mut trash) = (None, false, None::<String>);
        // The style Delete acts on: the selection's, unless it is a built-in one.
        let deletable = current.as_ref().map(|(n, _)| n.clone()).filter(|n| !designcraft_doc::is_builtin_object_style(n));
        let list_label = tr("Object Styles");
        let list_id = list_id(kind, identity);
        before_list(app, &ctx, list_id);
        let store = app.ui.lists.styles(kind).of(identity);
        ui.push_id(("framework-object-styles", identity), |ui| {
            Stack::new().id_salt("object_styles").fill().show(ui, |ui, _| {
                if !summary.is_empty() {
                    Text::new(summary.clone()).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
                }
                let mut names_sel = NameSelect::load(&ctx, list_id, &lang);
                let held = names_sel.before(ui, last_rect(ui, list_id), list_id);
                let before = store.bound().clone();
                let lines = &kit.lines;
                let mut out = multi(List::<StyleRow>::new(list_label.clone()), &names_sel)
                    .id(list_id)
                    .activate(ActivateOn::Click)
                    .tree(true)
                    .deletable(true)
                    .sizing(Sizing::Fill)
                    .current(current.as_ref().map(|(n, _)| StyleRow::Style(n.clone())))
                    .selection(Bind::bound(store.bound()))
                    .show_items(ui, lines, &mut |_, icx| {
                        let Some(line) = lines.0.get(icx.at) else { return ListRow::spacer() };
                        let StyleRow::Style(n) = &line.key else { return Kit::group_row(line, icx.row.clone()) };
                        let is_current = current.as_ref().is_some_and(|(c, _)| c == n);
                        let label = shown(n, is_current && current.as_ref().is_some_and(|c| c.1));
                        let (graphic, text) = (*n == default_graphic, *n == default_text);
                        // The marks' meaning, for a screen reader.
                        let marks: Vec<String> =
                            [graphic.then(|| tr("Default style for new graphic frames")), text.then(|| tr("Default style for new text frames"))]
                                .into_iter()
                                .flatten()
                                .collect();
                        // The default styles of new graphic and text frames, as InDesign marks them.
                        let row = ListRow::new(label).depth(line.depth).state(icx.row.clone()).lead_painter(
                            move |cx: &ContentPainterCx<'_>, rect: egui::Rect| {
                                if graphic || text {
                                    let mark = egui::Rect::from_center_size(rect.center(), egui::vec2(11.0, 11.0));
                                    cx.painter.rect_stroke(mark, 0.0, egui::Stroke::new(1.0, icon), egui::StrokeKind::Inside);
                                    if text {
                                        cx.painter.text(mark.center(), egui::Align2::CENTER_CENTER, "T", egui::FontId::proportional(8.5), icon);
                                    }
                                }
                            },
                        );
                        if marks.is_empty() { row } else { row.description(marks.join(", ")) }
                    });
                keep_rect(ui, list_id, out.response.rect);
                let mut events = std::mem::take(&mut out.events);
                names_sel.after(ui, held, before, store.bound(), &mut events);
                store.settle(|key| kit.shows(key));
                let changes = group_events(&ctx, &kit, &open, &events, (out.activation_clicks >= 2, out.activation_clicks == 0));
                if !changes.is_empty() {
                    acts.push(Act::Open(kind, changes));
                }
                let several = store.keys().iter().filter(|k| k.style().is_some()).count() > 1;
                let mut empty_asked = false;
                for event in &events {
                    match event {
                        CollectionEvent::Activate(StyleRow::Style(n)) if applies(&ctx) => {
                            if out.activation_clicks >= 2 {
                                if n != designcraft_doc::NO_OBJECT_STYLE {
                                    acts.push(Act::ObjectOptions(n.clone()));
                                }
                            } else if out.activation_clicks == 0 && several {
                                acts.push(Act::Status(crate::list_select::select_one_to_apply(&ctx, &lang)));
                            } else if selected {
                                acts.push(Act::Run("style.object.apply", json!({"name": n})));
                            }
                        }
                        CollectionEvent::Delete(_) => acts.extend(delete_key(kind, event, &names_sel)),
                        CollectionEvent::EmptyContextMenu { .. } => empty_asked = true,
                        _ => {}
                    }
                }
                let mut arm = false;
                if let Some(row) = out.menu.as_ref().map(|request| request.key.clone()) {
                    let menu_id = list_id.with("row-menu");
                    let names = store.targets(&row, |k| k.style().filter(|n| !kind.is_builtin(n)).map(str::to_owned));
                    match &row {
                        StyleRow::Group(g) => {
                            let groups = store.targets(&row, |k| k.group().map(str::to_owned));
                            arm |= group_menu(ui, (&out.response, menu_id), &lang, (kind, g), (names, groups), &mut acts);
                        }
                        StyleRow::Style(n) => {
                            let copies = store.targets(&row, |k| k.style().filter(|n| duplicable(kind, n)).map(str::to_owned));
                            let editable = n != designcraft_doc::NO_OBJECT_STYLE;
                            let name = style_text(&lang, n);
                            let label = shown(n, current.as_ref().is_some_and(|(c, over)| c == n && *over));
                            let menu = Menu::context(label, &out.response).id(menu_id).show(ui, |ui, _| {
                                if editable && item(ui, "edit", tr("Edit \"{name}\"…").replace("{name}", name), true) {
                                    acts.push(Act::ObjectOptions(n.clone()));
                                }
                                if item(ui, "apply", format!("{} \"{}\"", tr("Apply"), name), selected) {
                                    acts.push(Act::Run("style.object.apply", json!({"name": n})));
                                }
                                Divider::horizontal().show(ui);
                                style_group_items(ui, &lang, kind, (names.as_slice(), copies.as_slice()), &kit.groups, &mut acts);
                                if item(ui, "delete", tr("Delete Style…"), !names.is_empty()) {
                                    acts.push(Act::Delete(kind, names.clone()));
                                }
                                Divider::horizontal().show(ui);
                                item(ui, "select_by_name", tr(SELECT_BY_NAME), true)
                            });
                            arm |= menu.inner.unwrap_or(false);
                        }
                    }
                }
                arm |= empty_menu(ui, &lang, (list_id, &list_label), &out.response, empty_asked, out.menu.is_some());
                if arm {
                    names_sel.arm(&ctx, list_id);
                }
                names_sel.keep(&ctx);
                let focused = focused_row(&ctx, (list_id, out.response.id), &out.shown, store.lead(), |key| kit.shows(key));
                let picked = Picked::of(store, kind, current.as_ref().map(|(n, _)| n.as_str()), focused.as_ref());
                Row::new().id_salt("object_styles_footer").fill_width().show(ui, |ui, _| {
                    let label = menu_label(&lang, "Object Styles");
                    let opener = glyph_button(ui, "object_styles_menu_opener", "menu", &label, true, true);
                    let _ = Menu::new(label).id_salt("object_styles_menu").opened_by(&opener.response, Trigger::Click).show(ui, |ui, _| {
                        if item(ui, "new", tr("New Object Style…"), true) {
                            acts.push(Act::ObjectNew);
                        }
                        if let Some((n, _)) = current.as_ref().filter(|(n, _)| n != designcraft_doc::NO_OBJECT_STYLE)
                            && item(ui, "options", tr("Object Style Options…"), true)
                        {
                            acts.push(Act::ObjectOptions(n.clone()));
                        }
                        if item(ui, "delete_current", tr("Delete Style…"), deletable.is_some())
                            && let Some(n) = &deletable
                        {
                            acts.push(Act::Delete(kind, vec![n.clone()]));
                        }
                        Divider::horizontal().show(ui);
                        panel_group_items(ui, &lang, kind, &picked, &mut acts);
                        Divider::horizontal().show(ui);
                        save_item(ui, &lang, kind, true, &mut acts);
                    });
                    clear |= glyph_button(ui, "object_styles_clear", "style-clear", &tr("Clear Overrides"), over, false).clicked() && over;
                    if new_group_button(ui, &lang, "object_styles_new_group", true) {
                        acts.push(Act::NewGroup(kind, picked.lead_group.clone().unwrap_or_default(), Vec::new()));
                    }
                    let new = glyph_button(ui, "object_styles_new", "style-new", &tr("Create New Style"), true, false);
                    if new.clicked() {
                        create = Some(new.mods.alt);
                    }
                    if glyph_button(ui, "object_styles_delete", "trash", &tr("Delete Style"), deletable.is_some(), false).clicked() {
                        trash = deletable.clone();
                    }
                });
            });
        });
        if let Some(n) = trash {
            acts.push(Act::Delete(kind, vec![n]));
        }
        if clear {
            acts.push(Act::Run("style.object.clearOverrides", json!({})));
        }
        // Alt-click, or nothing selected: the New Object Style dialog; otherwise the selection's style is captured.
        match create {
            Some(alt) if alt || !selected => acts.push(Act::ObjectNew),
            Some(_) => acts.push(Act::Run("style.object.create", json!({"name": "Object Style 1", "fromSelection": true}))),
            None => {}
        }
        remember_opener(&ctx, list_id, acts.iter().any(Act::opens_dialog));
        finish(app, acts);
    }
}

/// The selected object's style, and whether the object differs from it (an override: `+`): its
/// own attributes, or a text frame's paragraphs in other styles than the object style gives them.
fn object_style_of_selection(app: &DesignApp) -> Option<(String, bool)> {
    let st = app.session.active()?;
    let it = st.selection.items.first().and_then(|i| st.doc.item(*i))?;
    Some((it.object_style.clone(), overrides_its_style(&st.doc, it)))
}

/// Whether `it` differs from its object style: its own attributes, or a text frame's paragraphs
/// in other styles than the object style gives them.
fn overrides_its_style(doc: &designcraft_doc::Document, it: &designcraft_doc::Item) -> bool {
    let Some(os) = doc.styles.object_style(&it.object_style) else { return false };
    let mut styled = it.clone();
    os.apply_to(&mut styled);
    styled != *it || it.text_frame().is_some_and(|tf| doc.story(tf.story).is_some_and(|s| !os.story_follows(&doc.styles, s)))
}

/// Whether any selected object differs from its object style (Clear Overrides clears them all).
pub(crate) fn selection_overrides_styles(app: &DesignApp) -> bool {
    app.session.active().is_some_and(|st| st.selection.items.iter().filter_map(|i| st.doc.item(*i)).any(|it| overrides_its_style(&st.doc, it)))
}

/// Window › Styles › Object Styles, as InDesign's: the selected object's style on top (`+` when
/// it is overridden), the document's object styles (a click applies one to the selection, a
/// double-click opens its options; the default graphic and text frame styles are marked), and at
/// the bottom Clear Overrides and Create New Style (⌥/Alt-click: the New Object Style dialog).
pub fn object(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::object(app, ui);
}

#[cfg(test)]
mod tests {
    use egui::vec2;
    use egui_kittest::kittest::NodeT as _;
    use egui_kittest::{Harness, kittest::Queryable};
    use serde_json::json;

    use super::*;

    /// A text frame whose paragraphs left its object style's paragraph style shows the override
    /// mark, and Clear Overrides puts them back.
    #[test]
    fn a_paragraph_style_change_is_an_object_style_override() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        app.run("file.new", serde_json::json!({})).unwrap();
        app.run("style.paragraph.create", serde_json::json!({"name": "Caption"})).unwrap();
        app.run("style.object.create", serde_json::json!({"name": "Captioned", "fromSelection": false, "paragraphStyle": "Caption"})).unwrap();
        let f = app.run("frame.create", serde_json::json!({"rect": [36, 36, 300, 200], "content": "text", "text": "One"})).unwrap();
        app.run("style.object.apply", serde_json::json!({"name": "Captioned", "ids": [f["id"]]})).unwrap();
        app.run("selection.set", serde_json::json!({"ids": [f["id"]]})).unwrap();
        assert_eq!(object_style_of_selection(&app), Some(("Captioned".into(), false)));
        app.run("text.select", serde_json::json!({"story": f["story"], "anchor": 0, "focus": 3})).unwrap();
        app.run("style.paragraph.apply", serde_json::json!({"name": designcraft_doc::BASIC_PARAGRAPH})).unwrap();
        app.run("selection.set", serde_json::json!({"ids": [f["id"]]})).unwrap();
        assert_eq!(object_style_of_selection(&app), Some(("Captioned".into(), true)), "the + mark");
        app.run("style.object.clearOverrides", serde_json::json!({})).unwrap();
        assert_eq!(object_style_of_selection(&app), Some(("Captioned".into(), false)));
    }

    #[test]
    fn selected_style_context_menu_redefines_its_format() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let frame = app.run("frame.create", json!({"rect":[36,36,300,200],"content":"text","text":"Headline"})).unwrap();
        app.run("text.select", json!({"story":frame["story"],"anchor":0,"focus":8})).unwrap();
        app.run("style.paragraph.create", json!({"name":"Header","chars":{"size":18}})).unwrap();
        app.run("style.paragraph.apply", json!({"name":"Header"})).unwrap();
        app.run("type.char", json!({"size":24})).unwrap();
        let mut h = text_style_harness(app, true, true);
        text_style_row_press(&mut h, "Header+", egui::PointerButton::Secondary, egui::Modifiers::NONE);
        let at = h.get_by_label("Redefine Style").rect().center();
        text_style_event(&mut h, egui::Event::PointerMoved(at));
        text_style_pointer(&mut h, at, true);
        text_style_pointer(&mut h, at, false);
        text_style_steps(&mut h, 3);
        assert_eq!(h.state().session.doc().unwrap().doc.styles.para("Header").unwrap().chars.size, Some(24.0));
    }

    /// The Object Styles panel: the selected frame's style is marked (`+` once overridden), a
    /// click applies a style, the eraser clears the overrides, + makes a style from the selection.
    #[test]
    fn object_styles_panel_applies_marks_overrides_and_creates() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let id = app.run("frame.create", json!({"rect": [36, 36, 136, 136], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
        app.run("selection.set", json!({"ids": [id]})).unwrap();
        app.run("style.object.create", json!({"name": "Framed", "fromSelection": false, "stroke": {"swatch": "[Paper]", "weight": 3}})).unwrap();
        let mut h = panel_harness(app, vec2(320.0, 260.0), true, object);
        text_style_steps(&mut h, 4);
        text_style_row_click(&mut h, "Framed");
        text_style_steps(&mut h, 3);
        // The style on top and its row.
        assert_eq!(h.get_all_by_label("Framed").count(), 2);
        let style = |h: &Harness<DesignApp>| h.state().session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().clone();
        assert_eq!((style(&h).object_style.as_str(), style(&h).stroke.weight), ("Framed", 3.0));
        h.state_mut().run("object.stroke", json!({"weight": 1})).unwrap();
        text_style_steps(&mut h, 3);
        assert_eq!(h.get_all_by_label("Framed+").count(), 2);
        text_style_click(&mut h, "Clear Overrides");
        text_style_steps(&mut h, 3);
        assert_eq!(style(&h).stroke.weight, 3.0);
        assert_eq!(h.get_all_by_label("Framed").count(), 2);
        text_style_click(&mut h, "Create New Style");
        text_style_steps(&mut h, 3);
        let styles = h.state().session.active().unwrap().doc.styles.object.iter().map(|o| o.name.clone()).collect::<Vec<_>>();
        assert!(styles.contains(&"Object Style 1".to_string()), "{styles:?}");
    }

    /// The trash button opens Delete Object Style for the selected frame's style; confirming with a
    /// replacement removes the style and moves the frame to the replacement.
    #[test]
    fn object_styles_panel_deletes_the_selected_style_with_a_replacement() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let id = app.run("frame.create", json!({"rect": [36, 36, 136, 136], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
        app.run("selection.set", json!({"ids": [id]})).unwrap();
        app.run("style.object.create", json!({"name": "Framed", "fromSelection": false, "stroke": {"swatch": "[Paper]", "weight": 3}})).unwrap();
        app.run("style.object.create", json!({"name": "Plain", "fromSelection": false})).unwrap();
        app.run("style.object.apply", json!({"name": "Framed"})).unwrap();
        let mut h = panel_harness(app, vec2(320.0, 300.0), true, object);
        text_style_steps(&mut h, 4);
        text_style_click(&mut h, "Delete Style");
        text_style_steps(&mut h, 3);
        let dialog = h.state().ui.dialog.as_ref().expect("the delete dialog opens");
        assert_eq!((dialog.id.as_str(), dialog.s("name")), ("deleteObjectStyle", "Framed".to_string()));
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("replaceWith".into(), json!("Plain"));
        crate::dialogs::confirm(h.state_mut()).unwrap();
        text_style_steps(&mut h, 3);
        let app = h.state();
        let doc = &app.session.active().unwrap().doc;
        assert!(doc.styles.object_style("Framed").is_none());
        assert_eq!(doc.item(designcraft_doc::ItemId(id)).unwrap().object_style, "Plain");
    }

    /// A Delete Object Style dialog opened on one document does nothing once another is active.
    #[test]
    fn delete_object_style_dialog_refuses_after_the_document_changed() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("style.object.create", json!({"name": "Framed", "fromSelection": false})).unwrap();
        let first = app.session.active().unwrap().uid;
        let doc = crate::object_style_dialog::document_key(&app);
        app.ui.dialog = Some(crate::dialogs::Dialog::new("deleteObjectStyle", json!({"name": "Framed", "doc": doc})));
        app.run("file.new", json!({})).unwrap();
        app.run("style.object.create", json!({"name": "Framed", "fromSelection": false})).unwrap();
        assert_ne!(app.session.active().unwrap().uid, first);
        assert!(crate::dialogs::confirm(&mut app).is_err());
        assert!(app.session.active().unwrap().doc.styles.object_style("Framed").is_some());
        let open = app.ui.dialog.as_ref().expect("the refused dialog stays open");
        assert!(!open.s("status").is_empty(), "the refusal is shown");

        // Opened through the control channel, the dialog binds the active document and confirms.
        app.ui.dialog = None;
        let ctx = egui::Context::default();
        let (req, _) = crate::control::ControlRequest::new("ui.dialog.open", json!({"id": "deleteObjectStyle", "fields": {"name": "Framed"}}));
        crate::control::handle(&mut app, &ctx, &req);
        crate::dialogs::confirm(&mut app).unwrap();
        assert!(app.session.active().unwrap().doc.styles.object_style("Framed").is_none());
    }

    /// Clear Overrides is on when any selected frame differs from its style, not only the first;
    /// the label on top describes the first.
    #[test]
    fn clear_overrides_is_on_when_a_later_selected_frame_is_overridden() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let frame = |app: &mut DesignApp, x: f64| {
            app.run("frame.create", json!({"rect": [x, 36, x + 100.0, 136], "content": "graphic"})).unwrap()["id"].as_u64().unwrap()
        };
        let (a, b) = (frame(&mut app, 36.0), frame(&mut app, 200.0));
        app.run("style.object.create", json!({"name": "Framed", "fromSelection": false, "stroke": {"swatch": "[Paper]", "weight": 3}})).unwrap();
        app.run("style.object.apply", json!({"name": "Framed", "ids": [a, b]})).unwrap();
        app.run("object.stroke", json!({"weight": 1, "ids": [b]})).unwrap();
        app.run("selection.set", json!({"ids": [a, b]})).unwrap();
        let mut h = panel_harness(app, vec2(320.0, 260.0), true, object);
        text_style_steps(&mut h, 4);
        assert_eq!(h.get_all_by_label("Framed").count(), 2, "the first frame follows its style");
        text_style_click(&mut h, "Clear Overrides");
        text_style_steps(&mut h, 3);
        let weight = |h: &Harness<DesignApp>| h.state().session.active().unwrap().doc.item(designcraft_doc::ItemId(b)).unwrap().stroke.weight;
        assert_eq!(weight(&h), 3.0);
    }

    /// Only a style with a Next Style offers it in the row's menu.
    #[test]
    fn apply_then_next_style_from_the_row_menu() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect": [36,36,300,200], "content": "text", "text": "Title\nFirst\nSecond"})).unwrap();
        app.run("style.paragraph.create", json!({"name": "Body"})).unwrap();
        app.run("style.paragraph.create", json!({"name": "Header", "nextStyle": "Body"})).unwrap();
        app.run("text.select", json!({"story": f["story"], "anchor": 0, "focus": 18})).unwrap();
        let mut h = panel_harness(app, vec2(460.0, 400.0), true, paragraph);
        text_style_steps(&mut h, 3);
        text_style_row_press(&mut h, "Body", egui::PointerButton::Secondary, egui::Modifiers::NONE);
        assert!(h.query_by_label("Apply \"Body\", Clear Overrides").is_some(), "the menu is open");
        assert!(h.query_by_label("Apply \"Body\", then Next Style").is_none());
        h.key_press(egui::Key::Escape);
        text_style_steps(&mut h, 3);
        text_style_row_press(&mut h, "Header", egui::PointerButton::Secondary, egui::Modifiers::NONE);
        text_style_click_item(&mut h, "Apply \"Header\", then Next Style");
        text_style_steps(&mut h, 3);
        let story = designcraft_doc::StoryId(f["story"].as_u64().unwrap());
        let doc = &h.state().session.active().unwrap().doc;
        let styles: Vec<&str> = doc.story(story).unwrap().paras.iter().map(|p| p.style.as_str()).collect();
        assert_eq!(styles, ["Header", "Body", "Body"]);
    }

    #[test]
    fn paragraph_color_override_is_marked_and_cleared_from_the_row_menu() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect": [36,36,300,200], "content": "text", "text": "Header"})).unwrap();
        app.run("text.select", json!({"story": f["story"], "anchor": 0, "focus": 6})).unwrap();
        app.run("style.paragraph.create", json!({"name": "Header", "chars": {"fill": "[Black]"}})).unwrap();
        app.run("style.paragraph.apply", json!({"name": "Header"})).unwrap();
        app.run("style.character.create", json!({"name": "Emphasis", "chars": {"underline": true}})).unwrap();
        app.run("style.character.apply", json!({"name": "Emphasis"})).unwrap();
        app.run("type.char", json!({"fill": "[Paper]"})).unwrap();
        let mut h = panel_harness(app, vec2(460.0, 300.0), true, paragraph);
        text_style_steps(&mut h, 3);
        text_style_row_press(&mut h, "Header+", egui::PointerButton::Secondary, egui::Modifiers::NONE);
        text_style_click_item(&mut h, "Apply \"Header\", Clear Overrides");
        text_style_steps(&mut h, 3);
        let app = h.state_mut();
        let a = app.run("type.selectionAttrs", json!({})).unwrap();
        assert_eq!(a["chars"]["fill"], "[Black]");
        assert_eq!(a["chars"]["underline"], true);
        assert_eq!(a["characterStyle"], "Emphasis");
        assert_eq!(a["charOverrides"], 0);
        assert_eq!(a["paraOverrides"], 0);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.run("type.selectionAttrs", json!({})).unwrap()["chars"]["fill"], "[Paper]");
    }

    #[test]
    fn named_character_styles_and_redundant_local_values_are_not_paragraph_overrides() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect": [36,36,300,200], "content": "text", "text": "Body text"})).unwrap();
        app.run("text.select", json!({"story": f["story"], "anchor": 0, "focus": 4})).unwrap();
        app.run("style.paragraph.create", json!({"name": "Body", "para": {"spaceAfter": 6}, "chars": {"size": 10}})).unwrap();
        app.run("style.paragraph.apply", json!({"name": "Body"})).unwrap();
        app.run("style.character.create", json!({"name": "Italic", "chars": {"fontStyle": "Italic"}})).unwrap();
        app.run("style.character.apply", json!({"name": "Italic"})).unwrap();
        app.run("type.char", json!({"size": 10, "fontStyle": "Italic"})).unwrap();
        app.run("type.para", json!({"spaceAfter": 6})).unwrap();
        let a = app.run("type.selectionAttrs", json!({})).unwrap();
        assert_eq!((a["paraOverrides"].as_u64(), a["charOverrides"].as_u64()), (Some(0), Some(0)));
        let mut h = panel_harness(app, vec2(360.0, 240.0), true, paragraph);
        text_style_steps(&mut h, 3);
        assert!(h.query_by_label("Body+").is_none());
        assert!(h.query_all_by_label("Body").next().is_some());
    }

    #[test]
    fn character_style_plus_captures_selection_for_reuse() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let frame = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "alpha beta"})).unwrap();
        app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 5})).unwrap();
        app.run("type.char", json!({"underline": true})).unwrap();
        let selection = app.session.doc().unwrap().selection.clone();
        let undo_len = app.session.doc().unwrap().history.undo.len();
        let mut h = panel_harness(app, vec2(360.0, 240.0), true, character);
        text_style_steps(&mut h, 3);
        text_style_click(&mut h, "Create New Style from Selection");
        text_style_steps(&mut h, 3);
        let app = h.state_mut();
        let style = app.session.doc().unwrap().doc.styles.char_style("Character Style 1").unwrap();
        assert_eq!(style.chars, designcraft_doc::CharAttrs { underline: Some(true), ..Default::default() });
        assert_eq!(app.session.doc().unwrap().selection, selection);
        assert_eq!(app.session.doc().unwrap().history.undo.len(), undo_len + 1);
        app.run("text.select", json!({"story": frame["story"], "anchor": 6, "focus": 10})).unwrap();
        app.run("style.character.apply", json!({"name": "Character Style 1"})).unwrap();
        assert_eq!(app.run("type.selectionAttrs", json!({})).unwrap()["chars"]["underline"], true);
    }

    #[test]
    fn character_style_override_is_marked_and_cleared_from_the_row_menu() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Italic text"})).unwrap();
        app.run("text.select", json!({"story": f["story"], "anchor": 0, "focus": 6})).unwrap();
        app.run("style.paragraph.create", json!({"name": "Body", "para": {"spaceAfter": 6}, "chars": {"size": 12}})).unwrap();
        app.run("style.paragraph.apply", json!({"name": "Body"})).unwrap();
        app.run("type.para", json!({"spaceAfter": 14})).unwrap();
        app.run("style.character.create", json!({"name": "Italic", "chars": {"fontStyle": "Italic"}})).unwrap();
        app.run("type.char", json!({"fontStyle": "Regular", "size": 18})).unwrap();
        app.run("style.character.apply", json!({"name": "Italic"})).unwrap();
        let mut h = panel_harness(app, vec2(460.0, 300.0), true, character);
        text_style_row_press(&mut h, "Italic+", egui::PointerButton::Secondary, egui::Modifiers::NONE);
        text_style_click_item(&mut h, "Apply \"Italic\", Clear Overrides");
        text_style_steps(&mut h, 3);
        assert!(h.query_by_label("Italic+").is_none());
        let app = h.state_mut();
        let a = app.run("type.selectionAttrs", json!({})).unwrap();
        assert_eq!(a["characterStyle"], "Italic");
        assert_eq!(a["chars"]["fontStyle"], "Italic");
        assert_eq!(a["chars"]["size"], 12.0);
        assert_eq!(a["characterStyleOverrides"], 0);
        assert_eq!(a["charOverrides"], 0);
        assert_eq!(a["para"]["spaceAfter"], 14.0);
        app.run("edit.undo", json!({})).unwrap();
        let undone = app.run("type.selectionAttrs", json!({})).unwrap();
        assert_eq!(undone["chars"]["fontStyle"], "Regular");
        assert_eq!(undone["chars"]["size"], 18.0);
    }

    #[test]
    fn character_style_click_and_alt_click_apply_and_clear_overrides() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Italic text"})).unwrap();
        app.run("text.select", json!({"story": f["story"], "anchor": 0, "focus": 6})).unwrap();
        app.run("style.character.create", json!({"name": "Italic", "chars": {"fontStyle": "Italic"}})).unwrap();
        app.run("type.char", json!({"fontStyle": "Regular", "underline": true})).unwrap();
        let mut h = panel_harness(app, vec2(460.0, 300.0), true, character);
        text_style_row_click(&mut h, "Italic");
        let kept = h.state_mut().run("type.selectionAttrs", json!({})).unwrap();
        assert_eq!(kept["characterStyle"], "Italic");
        assert_eq!(kept["chars"]["fontStyle"], "Regular");
        assert_eq!(kept["chars"]["underline"], true);
        text_style_row_press(&mut h, "Italic+", egui::PointerButton::Primary, egui::Modifiers::ALT);
        text_style_steps(&mut h, 2);
        assert!(h.query_by_label("Italic+").is_none());
        let a = h.state_mut().run("type.selectionAttrs", json!({})).unwrap();
        assert_eq!(a["characterStyle"], "Italic");
        assert_eq!(a["chars"]["fontStyle"], "Italic");
        assert_eq!(a["chars"]["underline"], false);
        assert_eq!(a["characterStyleOverrides"], 0);
        assert_eq!(a["charOverrides"], 0);
    }

    /// `panel` of a size drawn each pass in a context that has the framework's runtime installed.
    fn panel_harness(app: DesignApp, size: egui::Vec2, enabled: bool, panel: fn(&mut DesignApp, &mut egui::Ui)) -> Harness<'static, DesignApp> {
        panel_harness_stepped(app, size, enabled, panel, 0.25)
    }

    /// [`panel_harness`] with frames `step_dt` seconds apart: 0.05 makes two clicks a frame apart a double click.
    fn panel_harness_stepped(
        mut app: DesignApp,
        size: egui::Vec2,
        enabled: bool,
        panel: fn(&mut DesignApp, &mut egui::Ui),
        step_dt: f32,
    ) -> Harness<'static, DesignApp> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(size).with_step_dt(step_dt).build_ui_state(
            move |ui, app: &mut DesignApp| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), "");
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                ui.add_enabled_ui(enabled, |ui| panel(app, ui));
            },
            app,
        );
        h.input_mut().max_texture_side = Some(8192);
        text_style_steps(&mut h, 3);
        h
    }

    /// Whether the accessible name `label` names the list row `name`: the visible label, then any trailing text after ", ".
    fn names_row(label: &str, name: &str) -> bool {
        label.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with(", "))
    }

    /// Where the style list's row `name` is.
    fn style_row(h: &Harness<'_, DesignApp>, name: &str) -> egui::Rect {
        use egui::accesskit::Role;
        h.get_by(|node| matches!(node.role(), Role::TreeItem | Role::ListItem) && node.label().is_some_and(|label| names_row(&label, name))).rect()
    }

    /// A press and release of `button` on the style list's row `name` with `mods` held.
    fn text_style_row_press(h: &mut Harness<'_, DesignApp>, name: &str, button: egui::PointerButton, mods: egui::Modifiers) {
        let at = style_row(h, name).center();
        text_style_event(h, egui::Event::ModifiersChanged(mods));
        text_style_event(h, egui::Event::PointerMoved(at));
        for pressed in [true, false] {
            text_style_event(h, egui::Event::PointerButton { pos: at, button, pressed, modifiers: mods });
            text_style_steps(h, 2);
        }
        text_style_event(h, egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        text_style_steps(h, 2);
    }

    /// Two clicks a frame apart on the style list's row `name` with `mods` held.
    fn text_style_row_double(h: &mut Harness<'_, DesignApp>, name: &str, mods: egui::Modifiers) {
        let at = style_row(h, name).center();
        text_style_event(h, egui::Event::ModifiersChanged(mods));
        text_style_event(h, egui::Event::PointerMoved(at));
        for _ in 0..2 {
            for pressed in [true, false] {
                text_style_event(h, egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: mods });
            }
        }
        text_style_event(h, egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        text_style_steps(h, 10);
    }

    fn text_style_row_click(h: &mut Harness<'_, DesignApp>, name: &str) {
        text_style_row_press(h, name, egui::PointerButton::Primary, egui::Modifiers::NONE);
    }

    /// A key typed as a keyboard sends it: the key, the text it types, the release.
    fn text_style_type(h: &mut Harness<'_, DesignApp>, key: egui::Key, text: Option<&str>) {
        let none = egui::Modifiers::NONE;
        text_style_event(h, egui::Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: none });
        if let Some(text) = text {
            text_style_event(h, egui::Event::Text(text.to_owned()));
        }
        text_style_event(h, egui::Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers: none });
        text_style_steps(h, 2);
    }

    /// The paragraph style rows the panel has selected in the active document, in pick order.
    fn picked_paragraph_styles(h: &Harness<'_, DesignApp>) -> Vec<String> {
        let app = h.state();
        let st = app.session.active().unwrap();
        let report = app.ui.lists.report(Some(st));
        report["paragraphStyles"].as_array().map(|names| names.iter().filter_map(|n| n.as_str().map(str::to_owned)).collect()).unwrap_or_default()
    }

    fn text_style_harness(app: DesignApp, para: bool, enabled: bool) -> Harness<'static, DesignApp> {
        panel_harness(app, vec2(380.0, 520.0), enabled, if para { paragraph } else { character })
    }

    fn text_style_event(h: &mut Harness<'_, DesignApp>, event: egui::Event) {
        let mut raw = std::mem::take(h.input_mut());
        raw.events.push(event);
        let ctx = h.ctx.clone();
        h.state_mut().raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }

    fn text_style_steps(h: &mut Harness<'_, DesignApp>, count: usize) {
        for _ in 0..count {
            let mut raw = std::mem::take(h.input_mut());
            let ctx = h.ctx.clone();
            h.state_mut().raw_input_hook(&ctx, &mut raw);
            *h.input_mut() = raw;
            h.step();
        }
    }

    fn text_style_pointer(h: &mut Harness<'_, DesignApp>, at: egui::Pos2, pressed: bool) {
        text_style_event(h, egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
    }

    fn text_style_click(h: &mut Harness<'_, DesignApp>, label: &str) {
        let at = h.get_by_role_and_label(egui::accesskit::Role::Button, label).rect().center();
        text_style_event(h, egui::Event::PointerMoved(at));
        text_style_pointer(h, at, true);
        text_style_pointer(h, at, false);
        text_style_steps(h, 3);
    }

    /// Clicks the menu row (or any control) named `label`.
    fn text_style_click_item(h: &mut Harness<'_, DesignApp>, label: &str) {
        let at = h.get_by_label(label).rect().center();
        text_style_event(h, egui::Event::PointerMoved(at));
        text_style_pointer(h, at, true);
        text_style_pointer(h, at, false);
        text_style_steps(h, 3);
    }

    fn text_style_space(h: &mut Harness<'_, DesignApp>) {
        for pressed in [true, false] {
            text_style_event(
                h,
                egui::Event::Key { key: egui::Key::Space, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE },
            );
        }
        text_style_steps(h, 3);
    }

    fn text_style_commands(h: &Harness<'_, DesignApp>) -> Vec<(String, serde_json::Value)> {
        h.state().session.journal.iter().filter(|(id, _)| id.starts_with("style.")).cloned().collect()
    }

    fn text_style_undo_len(h: &Harness<'_, DesignApp>) -> usize {
        h.state().session.doc().unwrap().history.undo.len()
    }

    fn text_style_select(app: &mut DesignApp, story: designcraft_doc::StoryId, anchor: usize, focus: usize) {
        app.run("text.select", json!({"story": story.0, "anchor": anchor, "focus": focus})).unwrap();
    }

    fn text_style_fixture(para: bool) -> (DesignApp, designcraft_doc::StoryId, designcraft_doc::StoryId) {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({})).unwrap();
        let source = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "source\nunchanged"})).unwrap();
        let target = app.run("frame.create", json!({"rect": [36, 220, 300, 400], "content": "text", "text": "zero béta tail\nother"})).unwrap();
        let source = designcraft_doc::StoryId(source["story"].as_u64().unwrap());
        let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
        text_style_select(&mut app, source, 0, 6);
        if para {
            app.run("type.char", json!({"size": 23, "tracking": 42, "underline": true})).unwrap();
            app.run("type.para", json!({"align": "center", "spaceAfter": 9})).unwrap();
        } else {
            // A character style must capture local character attributes, not the paragraph's size/spacing.
            app.run("style.paragraph.create", json!({"name": "Source base", "chars": {"size": 29}, "para": {"spaceAfter": 17}})).unwrap();
            app.run("style.paragraph.apply", json!({"name": "Source base"})).unwrap();
            app.run("type.char", json!({"tracking": 37, "underline": true})).unwrap();
        }
        (app, source, target)
    }

    fn text_style_create_apply_journey(para: bool) {
        let (app, source, target) = text_style_fixture(para);
        let source_selection = app.session.doc().unwrap().selection.clone();
        let source_before = app.session.doc().unwrap().doc.story(source).unwrap().clone();
        let target_before = app.session.doc().unwrap().doc.story(target).unwrap().clone();
        let mut h = text_style_harness(app, para, true);
        let before = text_style_undo_len(&h);
        let create = if para { "style.paragraph.create" } else { "style.character.create" };
        let apply = if para { "style.paragraph.apply" } else { "style.character.apply" };
        let name = if para { "Paragraph Style 1" } else { "Character Style 1" };
        text_style_click(&mut h, "Create New Style from Selection");
        assert_eq!(text_style_commands(&h).last().unwrap(), &(create.into(), json!({"name": name, "fromSelection": true})));
        assert_eq!(text_style_undo_len(&h), before + 1);
        assert_eq!(h.state().session.doc().unwrap().selection, source_selection, "creation must not apply or retarget the selection");
        assert_eq!(h.state().session.doc().unwrap().doc.story(source).unwrap(), &source_before);
        assert_eq!(h.state().session.doc().unwrap().doc.story(target).unwrap(), &target_before);
        created_style_is_the_selections(&h, para, name);
        let commands = text_style_commands(&h);
        text_style_steps(&mut h, 3);
        assert_eq!(text_style_commands(&h), commands, "an idle pass must not replay creation");
        text_style_select(h.state_mut(), target, 5, "zero béta".len());
        let selection = h.state().session.doc().unwrap().selection.clone();
        let target_attrs = h.state_mut().run("type.selectionAttrs", json!({})).unwrap();
        text_style_steps(&mut h, 3);
        // The panel's own list row, not a replacement apply button or direct apply setter.
        text_style_row_click(&mut h, name);
        assert_eq!(text_style_commands(&h).last().unwrap(), &(apply.into(), json!({"name": name, "clearOverrides": false})));
        assert_eq!(text_style_undo_len(&h), before + 2, "create and apply are independent Undo steps");
        assert_eq!(h.state().session.doc().unwrap().selection, selection);
        applied_style_reaches_only_the_selection(&mut h, para, name, target, &target_before, &target_attrs);
        assert_eq!(h.state().session.doc().unwrap().doc.story(source).unwrap(), &source_before);
        two_undos_restore_target_and_styles(&mut h, para, name, target, &target_before, before);
        assert_eq!(h.state().session.doc().unwrap().selection, source_selection);
    }

    /// The style made from the selection captured the selection's own attributes, as its kind's style holds them.
    fn created_style_is_the_selections(h: &Harness<'_, DesignApp>, para: bool, name: &str) {
        if para {
            let style = h.state().session.doc().unwrap().doc.styles.para(name).unwrap();
            assert_eq!((style.chars.size, style.chars.tracking, style.chars.underline), (Some(23.0), Some(42.0), Some(true)));
            assert_eq!(style.para.space_after, Some(9.0));
        } else {
            let style = h.state().session.doc().unwrap().doc.styles.char_style(name).unwrap();
            assert_eq!(style.chars, designcraft_doc::CharAttrs { tracking: Some(37.0), underline: Some(true), ..Default::default() });
        }
    }

    /// The applied style reached `target` and only its own text run: the source paragraph formatting is left alone.
    fn applied_style_reaches_only_the_selection(
        h: &mut Harness<'_, DesignApp>,
        para: bool,
        name: &str,
        target: designcraft_doc::StoryId,
        target_before: &designcraft_doc::Story,
        target_attrs: &serde_json::Value,
    ) {
        let attrs = h.state_mut().run("type.selectionAttrs", json!({})).unwrap();
        let story = h.state().session.doc().unwrap().doc.story(target).unwrap();
        assert_eq!(story.text, target_before.text);
        if para {
            assert_eq!(story.paras[0].style, name);
            assert_eq!(story.paras[1], target_before.paras[1], "the other paragraph is unchanged");
            assert_eq!(attrs["paragraphStyle"], name);
            assert_eq!(attrs["chars"]["size"], 23.0);
            assert_eq!(attrs["chars"]["tracking"], 42.0);
            assert_eq!(attrs["para"]["spaceAfter"], 9.0);
            assert_eq!(attrs["para"]["align"], "center");
        } else {
            assert_eq!(story.paras, target_before.paras, "a character style must not freeze source paragraph formatting");
            assert_eq!(attrs["characterStyle"], name);
            assert_eq!(attrs["chars"]["size"], target_attrs["chars"]["size"], "size stays inherited from the target");
            assert_eq!(attrs["chars"]["tracking"], 37.0);
            assert_eq!(attrs["chars"]["underline"], true);
            for (pos, _) in story.text.char_indices() {
                assert_eq!(story.char_format_of(pos).style == name, (5.."zero béta".len()).contains(&pos), "exact byte {pos}");
            }
        }
    }

    /// The two Undo steps an apply and a creation made: the target's text formatting first, then the style itself.
    fn two_undos_restore_target_and_styles(
        h: &mut Harness<'_, DesignApp>,
        para: bool,
        name: &str,
        target: designcraft_doc::StoryId,
        target_before: &designcraft_doc::Story,
        before: usize,
    ) {
        h.state_mut().run("edit.undo", json!({})).unwrap();
        text_style_steps(h, 3);
        assert_eq!(h.state().session.doc().unwrap().doc.story(target).unwrap(), target_before);
        assert_eq!(text_style_undo_len(h), before + 1);
        let styles = &h.state().session.doc().unwrap().doc.styles;
        assert!(if para { styles.para(name).is_some() } else { styles.char_style(name).is_some() });
        h.state_mut().run("edit.undo", json!({})).unwrap();
        text_style_steps(h, 3);
        let styles = &h.state().session.doc().unwrap().doc.styles;
        assert!(if para { styles.para(name).is_none() } else { styles.char_style(name).is_none() });
        assert_eq!(text_style_undo_len(h), before);
    }

    #[test]
    fn sdk_paragraph_create_from_selection_applies_through_real_row_and_undo() {
        text_style_create_apply_journey(true);
    }

    #[test]
    fn sdk_character_create_from_selection_applies_through_real_row_and_undo() {
        text_style_create_apply_journey(false);
    }

    #[test]
    fn sdk_text_style_create_no_selection_unique_names_keyboard_and_no_replay() {
        for para in [true, false] {
            let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
            app.run("file.new", json!({})).unwrap();
            let mut h = text_style_harness(app, para, true);
            let before = text_style_undo_len(&h);
            let name = if para { "Paragraph Style 1" } else { "Character Style 1" };
            let command = if para { "style.paragraph.create" } else { "style.character.create" };
            assert!(!h.get_by_label("Create New Style from Selection").accesskit_node().is_disabled(), "no new no-selection gate");
            text_style_click(&mut h, "Create New Style from Selection");
            // SDK Button has a keyboard stop but no TAKE_FOCUS sense: its pointer click must not
            // be treated as keyboard focus. Reach the actual control with an ordinary Tab before
            // Space, keeping the same unique-name, command, Undo-count and no-replay assertions.
            assert!(
                !h.get_by_label("Create New Style from Selection").is_focused(),
                "the pointer click alone must not be mistaken for keyboard focus"
            );
            // The style list is a keyboard stop of its own, so natural Tab passes through it before it reaches the
            // create control: press it until the control is focused.
            let create_focused =
                |h: &Harness<'_, DesignApp>| h.get_by_role_and_label(egui::accesskit::Role::Button, "Create New Style from Selection").is_focused();
            for _ in 0..24 {
                if create_focused(&h) {
                    break;
                }
                for pressed in [true, false] {
                    text_style_event(
                        &mut h,
                        egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE },
                    );
                }
                text_style_steps(&mut h, 3);
            }
            assert!(
                h.get_by_role_and_label(egui::accesskit::Role::Button, "Create New Style from Selection").is_focused(),
                "natural Tab reaches the create control before Space; focused widget: {:?}",
                h.ctx.memory(|m| m.focused())
            );
            text_style_space(&mut h);
            assert_eq!(text_style_undo_len(&h), before + 2);
            assert_eq!(
                text_style_commands(&h),
                vec![(command.into(), json!({"name": name, "fromSelection": true})), (command.into(), json!({"name": name, "fromSelection": true})),]
            );
            let styles = &h.state().session.doc().unwrap().doc.styles;
            if para {
                assert_eq!(styles.para(name).unwrap().chars, designcraft_doc::CharAttrs::default());
                assert!(styles.para(&format!("{name} 2")).is_some());
            } else {
                assert_eq!(styles.char_style(name).unwrap().chars, designcraft_doc::CharAttrs::default());
                assert!(styles.char_style(&format!("{name} 2")).is_some());
            }
            let commands = text_style_commands(&h);
            text_style_steps(&mut h, 3);
            assert_eq!(text_style_commands(&h), commands);
            assert_eq!(text_style_undo_len(&h), before + 2);
            for remaining in [before + 1, before] {
                h.state_mut().run("edit.undo", json!({})).unwrap();
                text_style_steps(&mut h, 3);
                assert_eq!(text_style_undo_len(&h), remaining);
            }
        }
    }

    #[test]
    fn sdk_text_style_create_captured_invalid_paragraph_is_refused_without_edit() {
        let (mut app, source, target) = text_style_fixture(true);
        // Synthetic imported-document fixture: unlike a UI edit, imported formatting can be invalid.
        // Only fixture setup writes it directly; the refusal is exercised through the real create control.
        let doc = std::sync::Arc::make_mut(&mut app.session.doc_mut().unwrap().doc);
        let story = std::sync::Arc::make_mut(doc.stories.get_mut(&source).unwrap());
        story.paras[0].para.left_indent = Some(-1.0);
        let original = app.session.doc().unwrap().doc.clone();
        let selection = app.session.doc().unwrap().selection.clone();
        let mut h = text_style_harness(app, true, true);
        let before = text_style_undo_len(&h);
        let commands = text_style_commands(&h);
        text_style_click(&mut h, "Create New Style from Selection");
        assert!(h.state().ui.status.contains("style.paragraph.create"));
        assert!(h.state().ui.status.contains("leftIndent"));
        assert_eq!(h.state().session.doc().unwrap().doc, original);
        assert_eq!(h.state().session.doc().unwrap().selection, selection);
        assert_eq!(h.state().session.doc().unwrap().doc.story(target).unwrap(), original.story(target).unwrap());
        assert_eq!(text_style_undo_len(&h), before);
        assert_eq!(text_style_commands(&h), commands, "a refusal is not journaled as a successful create");
    }

    #[test]
    fn sdk_text_style_create_compact_localized_disabled() {
        for para in [true, false] {
            for enabled in [true, false] {
                let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
                app.run("file.new", json!({})).unwrap();
                app.ui.language = "ja".into();
                let mut h = text_style_harness(app, para, enabled);
                let label = crate::i18n::tr("ja", "Create New Style from Selection");
                let control = h.get_by_role_and_label(egui::accesskit::Role::Button, label);
                let size = control.rect().size();
                assert!(
                    size.x > 0.0 && size.x <= 64.0 && size.y > 0.0 && size.y <= 48.0,
                    "the plus stays compact at the SDK default footprint: {size:?}"
                );
                assert!(control.rect().right() <= 380.0, "the action fits the actual panel parent");
                assert_eq!(control.accesskit_node().is_disabled(), !enabled);
                let before = text_style_undo_len(&h);
                text_style_click(&mut h, label);
                assert_eq!(text_style_undo_len(&h), before + usize::from(enabled));
                assert_eq!(text_style_commands(&h).len(), usize::from(enabled));
            }
        }
    }

    #[test]
    fn sdk_text_style_create_document_identity_rejects_old_pointer_release() {
        for para in [true, false] {
            let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
            app.run("file.new", json!({})).unwrap();
            app.run("file.new", json!({})).unwrap();
            app.run("file.activate", json!({"index": 0})).unwrap();
            let first = app.session.doc().unwrap().uid;
            let mut h = text_style_harness(app, para, true);
            let label = "Create New Style from Selection";
            let at = h.get_by_role_and_label(egui::accesskit::Role::Button, label).rect().center();
            text_style_event(&mut h, egui::Event::PointerMoved(at));
            text_style_pointer(&mut h, at, true);
            h.state_mut().run("file.activate", json!({"index": 1})).unwrap();
            text_style_steps(&mut h, 3);
            assert_ne!(h.state().session.doc().unwrap().uid, first);
            text_style_pointer(&mut h, at, false);
            text_style_steps(&mut h, 3);
            assert!(text_style_commands(&h).is_empty(), "a pressed control from another document cannot create here");
            assert_eq!(text_style_undo_len(&h), 0);
            text_style_click(&mut h, label);
            assert_eq!(text_style_commands(&h).len(), 1, "positive control on the current document");
            assert_eq!(text_style_undo_len(&h), 1);
            h.state_mut().run("file.activate", json!({"index": 0})).unwrap();
            text_style_steps(&mut h, 3);
            assert_eq!(h.state().session.doc().unwrap().uid, first);
            assert_eq!(text_style_undo_len(&h), 0);
            let styles = &h.state().session.doc().unwrap().doc.styles;
            assert!(if para { styles.para("Paragraph Style 1").is_none() } else { styles.char_style("Character Style 1").is_none() });
        }
    }

    /// The window's key dispatch, then the Paragraph Styles panel, in the order the app runs them.
    fn keys_then_paragraph(app: &mut DesignApp, ui: &mut egui::Ui) {
        crate::menus::shortcuts(app, &ui.ctx().clone());
        paragraph(app, ui);
    }

    /// Select-by-name: unarmed, a tool letter reaches the tools and leaves the list's selection; a Shift+Alt+Cmd press
    /// doesn't arm it; armed by an Alt+Cmd press, typed letters select the style whose name starts with them, reach no tool and apply nothing, and Escape
    /// stops without changing the selection.
    #[test]
    fn paragraph_styles_select_by_name_takes_letters_only_while_armed() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("style.paragraph.create", json!({"name": "Body"})).unwrap();
        app.run("style.paragraph.create", json!({"name": "Heading"})).unwrap();
        let f = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Words"})).unwrap();
        app.run("selection.set", json!({"ids": [f["id"]]})).unwrap();
        let story = designcraft_doc::StoryId(f["story"].as_u64().unwrap());
        let paragraph_styles = |h: &Harness<'_, DesignApp>| {
            h.state().session.active().unwrap().doc.story(story).unwrap().paras.iter().map(|p| p.style.clone()).collect::<Vec<_>>()
        };
        let caption = crate::list_select::TYPE_A_NAME;
        let mut h = panel_harness(app, vec2(380.0, 520.0), true, keys_then_paragraph);
        let styled = paragraph_styles(&h);
        text_style_row_press(&mut h, "Body", egui::PointerButton::Primary, egui::Modifiers::COMMAND);
        let picked = picked_paragraph_styles(&h);
        assert!(picked.contains(&"Body".to_owned()), "a Cmd-click selects the row: {picked:?}");

        let tool = h.state().session.tool_id().to_owned();
        text_style_type(&mut h, egui::Key::P, Some("p"));
        assert_ne!(h.state().session.tool_id(), tool, "an unarmed list leaves tool letters to the tools");
        assert_eq!(picked_paragraph_styles(&h), picked, "and its selection as it was");
        assert!(h.query_by_label(caption).is_none());

        let shifted = egui::Modifiers::ALT | egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        text_style_row_press(&mut h, "Body", egui::PointerButton::Primary, shifted);
        assert!(h.query_by_label(caption).is_none(), "a Shift+Alt+Cmd press leaves the list unarmed");
        let picked = picked_paragraph_styles(&h);

        text_style_row_press(&mut h, "Body", egui::PointerButton::Primary, egui::Modifiers::ALT | egui::Modifiers::COMMAND);
        assert!(h.query_by_label(caption).is_some(), "an Alt+Cmd press arms the list");
        assert_eq!(picked_paragraph_styles(&h), picked, "the arming press selects nothing");
        let tool = h.state().session.tool_id().to_owned();
        text_style_type(&mut h, egui::Key::H, Some("h"));
        text_style_type(&mut h, egui::Key::E, Some("e"));
        assert_eq!(picked_paragraph_styles(&h), vec!["Heading".to_owned()], "typed letters select the style they start");
        assert_eq!(h.state().session.tool_id(), tool, "an armed list keeps the letters from the tools");
        assert_eq!(paragraph_styles(&h), styled, "selecting by name applies nothing");

        text_style_type(&mut h, egui::Key::Escape, None);
        assert!(h.query_by_label(caption).is_none(), "Escape stops");
        assert_eq!(picked_paragraph_styles(&h), vec!["Heading".to_owned()], "and leaves the selection");
    }

    /// Move to Group on one of several selected style rows moves all of them, in one `style.group` run.
    #[test]
    fn paragraph_styles_move_every_selected_style_to_a_group_at_once() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        for name in ["One", "Two", "Kit/Three"] {
            app.run("style.paragraph.create", json!({"name": name})).unwrap();
        }
        let mut h = text_style_harness(app, true, true);
        text_style_row_press(&mut h, "One", egui::PointerButton::Primary, egui::Modifiers::COMMAND);
        text_style_row_press(&mut h, "Two", egui::PointerButton::Primary, egui::Modifiers::SHIFT);
        let picked = picked_paragraph_styles(&h);
        assert!(picked.contains(&"One".to_owned()) && picked.contains(&"Two".to_owned()), "{picked:?}");
        let groupings = |h: &Harness<'_, DesignApp>| text_style_commands(h).iter().filter(|(id, _)| id == "style.group").count();
        let (runs, undo) = (groupings(&h), text_style_undo_len(&h));

        text_style_row_press(&mut h, "Two", egui::PointerButton::Secondary, egui::Modifiers::NONE);
        text_style_click_item(&mut h, "Move to Group");
        let at = h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "Kit").rect().center();
        text_style_event(&mut h, egui::Event::PointerMoved(at));
        text_style_pointer(&mut h, at, true);
        text_style_pointer(&mut h, at, false);
        text_style_steps(&mut h, 3);

        let styles = &h.state().session.active().unwrap().doc.styles;
        assert!(styles.para("Kit/One").is_some() && styles.para("Kit/Two").is_some(), "both selected styles land in the group");
        assert!(styles.para("One").is_none() && styles.para("Two").is_none());
        assert_eq!(groupings(&h), runs + 1, "one command moves them");
        assert_eq!(text_style_undo_len(&h), undo + 1);
    }

    /// The Paragraph Styles panel, then the window's dialogs, in the order the app draws them.
    fn paragraph_and_dialogs(app: &mut DesignApp, ui: &mut egui::Ui) {
        paragraph(app, ui);
        crate::dialogs::show(app, &ui.ctx().clone());
    }

    /// A document with paragraph styles `names`, and a text frame whose caret sits in text styled `current`.
    fn grouped_styles_app(names: &[&str], current: &str) -> DesignApp {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = "en".to_owned();
        app.run("file.new", json!({})).unwrap();
        for name in names {
            app.run("style.paragraph.create", json!({"name": name})).unwrap();
        }
        let f = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Words"})).unwrap();
        app.run("text.select", json!({"story": f["story"], "anchor": 0, "focus": 0})).unwrap();
        app.run("style.paragraph.apply", json!({"name": current})).unwrap();
        app
    }

    /// A collapsed group renamed through Rename Style Group stays collapsed, and so does its collapsed subgroup, though
    /// the current style sits in it and changes name with it.
    #[test]
    fn a_group_renamed_through_its_dialog_keeps_its_collapsed_state() {
        use crate::dialogs::framework::style_forms::tests::{click, type_into};
        use designcraft_doc::StyleKind;
        let app = grouped_styles_app(&["G/A", "G/S/B"], "G/A");
        let mut h = panel_harness(app, vec2(1000.0, 800.0), true, paragraph_and_dialogs);
        let open = |h: &Harness<'_, DesignApp>, group: &str| framework::is_open(&h.state().ui.style_groups_open, StyleKind::Paragraph, group);
        for group in ["G", "G/S"] {
            h.state_mut().ui.style_groups_open.insert((StyleKind::Paragraph, group.to_owned()), false);
        }
        text_style_steps(&mut h, 3);
        assert!(!open(&h, "G") && !open(&h, "G/S"), "both groups start collapsed");

        crate::dialogs::framework::style_forms::open_rename_group(h.state_mut(), StyleKind::Paragraph, "G");
        text_style_steps(&mut h, 3);
        type_into(&mut h, egui::accesskit::Role::TextInput, "Name:", "H");
        click(&mut h, egui::accesskit::Role::Button, "OK");
        text_style_steps(&mut h, 3);

        assert!(h.state().session.active().unwrap().doc.styles.para("H/A").is_some(), "the group is renamed");
        assert!(!open(&h, "H"), "the renamed group stays collapsed");
        assert!(!open(&h, "H/S"), "and so does its subgroup");
    }

    /// Delete with two styles selected in the list opens the Delete Style dialog for both, as the panel's Delete does.
    #[test]
    fn paragraph_styles_delete_key_asks_to_delete_the_selected_styles() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        for name in ["Alpha", "Beta", "Gamma"] {
            app.run("style.paragraph.create", json!({"name": name})).unwrap();
        }
        let mut h = panel_harness(app, vec2(380.0, 520.0), true, keys_then_paragraph);
        text_style_row_press(&mut h, "Alpha", egui::PointerButton::Primary, egui::Modifiers::COMMAND);
        text_style_row_press(&mut h, "Beta", egui::PointerButton::Primary, egui::Modifiers::COMMAND);
        let mut picked = picked_paragraph_styles(&h);
        picked.sort();
        assert_eq!(picked, ["Alpha", "Beta"], "both rows are selected");
        assert!(h.state().ui.dialog.is_none());

        text_style_type(&mut h, egui::Key::Delete, None);
        text_style_steps(&mut h, 2);
        let dialog = h.state().ui.dialog.as_ref().expect("Delete opens the Delete Style dialog");
        assert_eq!(dialog.id, "deleteParagraphStyle");
        let mut names: Vec<String> = dialog.fields["names"].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(str::to_owned)).collect();
        names.sort();
        assert_eq!(names, ["Alpha", "Beta"], "for every selected style");
        assert!(h.state().session.active().unwrap().doc.styles.para("Alpha").is_some(), "the dialog only asks");
    }

    /// Duplicate Style and Copy To Group are offered for a kind's "no style" exactly when the engine copies it: cell
    /// style [None] and [Basic Table] are, the paragraph, character and object ones are not.
    #[test]
    fn duplicate_is_offered_for_a_no_style_name_exactly_when_the_engine_copies_it() {
        use designcraft_doc::StyleKind;
        let kinds = [StyleKind::Paragraph, StyleKind::Character, StyleKind::Object, StyleKind::Cell, StyleKind::Table];
        for kind in kinds {
            let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({})).unwrap();
            let name = kind.plain();
            let copied = app.run("style.duplicate", json!({"kind": kind.id(), "names": [name]})).is_ok();
            assert_eq!(framework::duplicable(kind, name), copied, "{name} ({kind:?}): the panel and the engine agree");
        }
    }

    /// A group row focused without the arrow keys (a screen reader's Focus) is the group the panel menu's Delete Style
    /// Group… deletes, though the selection's lead is another row.
    #[test]
    fn the_panel_menu_deletes_the_focused_group_row() {
        use egui::accesskit::Role;
        let app = grouped_styles_app(&["Body", "G/A"], "Body");
        let mut h = panel_harness(app, vec2(1000.0, 800.0), true, paragraph_and_dialogs);
        text_style_row_click(&mut h, "Body");
        h.get_by(|node| node.role() == Role::TreeItem && node.label().is_some_and(|label| names_row(&label, "G"))).focus();
        text_style_steps(&mut h, 3);
        let menu = h.query_all_by_label("Paragraph Styles Menu").next().expect("the footer's menu button").rect().center();
        text_style_event(&mut h, egui::Event::PointerMoved(menu));
        text_style_pointer(&mut h, menu, true);
        text_style_pointer(&mut h, menu, false);
        text_style_steps(&mut h, 3);
        assert!(!h.get_by_label("Delete Style Group…").accesskit_node().is_disabled(), "the focused group can be deleted");
        text_style_click_item(&mut h, "Delete Style Group…");
        let dialog = h.state().ui.dialog.as_ref().filter(|d| d.id == crate::dialogs::framework::style_forms::DELETE_GROUP_ID);
        assert_eq!(dialog.and_then(|d| d.fields.get("group").cloned()), Some(json!("G")), "its dialog opens for the focused group");
    }

    /// With more styles than the panel has room for, the list scrolls and the footer keeps its place inside the panel.
    #[test]
    fn a_long_style_list_leaves_the_footer_inside_the_panel() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        for n in 1..=30 {
            app.run("style.paragraph.create", json!({"name": format!("Style {n}")})).unwrap();
        }
        let size = vec2(380.0, 300.0);
        let h = panel_harness(app, size, true, paragraph);
        let panel = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let menu = h.query_all_by_label("Paragraph Styles Menu").next().expect("the footer's menu button").rect();
        assert!(menu.height() > 0.0 && menu.width() > 0.0, "the footer's menu button is shown: {menu:?}");
        assert!(panel.contains_rect(menu), "and lies inside the panel: {menu:?} in {panel:?}");
    }

    /// The current style's row tells a screen reader it is current (AccessKit `aria-current`), apart from the selection;
    /// another row does not.
    #[test]
    fn the_current_style_row_reports_itself_current() {
        use egui::accesskit::{AriaCurrent, Role};
        let h = text_style_harness(grouped_styles_app(&["Body", "Other"], "Body"), true, true);
        let current = |name: &str| {
            h.get_by(|node| matches!(node.role(), Role::TreeItem | Role::ListItem) && node.label().is_some_and(|label| names_row(&label, name)))
                .accesskit_node()
                .aria_current()
        };
        assert!(current("Body").is_some_and(|state| state != AriaCurrent::False), "the current style's row is current");
        assert!(current("Other").is_none_or(|state| state == AriaCurrent::False), "another row is not");
        assert!(picked_paragraph_styles(&h).is_empty(), "though no row is selected");
    }

    /// A double click on a paragraph style row opens its options (its first click applies). Cmd+Shift+Alt opens them
    /// and applies nothing; an Alt+Shift click applies and clears overrides. Both make the row the selection alone.
    #[test]
    fn paragraph_style_double_click_opens_options_and_shift_gestures_select_one_row() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        for name in ["Body", "Heading", "Cedar"] {
            app.run("style.paragraph.create", json!({"name": name})).unwrap();
        }
        let f = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Words"})).unwrap();
        app.run("selection.set", json!({"ids": [f["id"]]})).unwrap();
        let mut h = panel_harness_stepped(app, vec2(380.0, 520.0), true, paragraph, 0.05);
        let applied =
            |h: &Harness<'_, DesignApp>| text_style_commands(h).into_iter().filter(|(id, _)| id == "style.paragraph.apply").collect::<Vec<_>>();
        let options = |h: &Harness<'_, DesignApp>| {
            h.state().ui.dialog.as_ref().filter(|d| d.id == "paragraphStyleOptions").and_then(|d| d.fields.get("name").cloned())
        };

        text_style_row_double(&mut h, "Cedar", egui::Modifiers::NONE);
        assert_eq!(options(&h), Some(json!("Cedar")), "a double click opens the options");
        assert_eq!(applied(&h).len(), 1, "its first click applied");
        h.state_mut().ui.dialog = None;
        text_style_steps(&mut h, 10);

        text_style_row_press(&mut h, "Heading", egui::PointerButton::Primary, egui::Modifiers::COMMAND);
        text_style_steps(&mut h, 10);
        let gesture = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT | egui::Modifiers::ALT;
        text_style_row_double(&mut h, "Body", gesture);
        assert_eq!(options(&h), Some(json!("Body")), "a Cmd+Shift+Alt double click opens the options");
        assert_eq!(applied(&h).len(), 1, "and applies nothing");
        assert_eq!(picked_paragraph_styles(&h), vec!["Body".to_owned()], "the row alone is selected");
        h.state_mut().ui.dialog = None;
        text_style_steps(&mut h, 10);

        text_style_row_press(&mut h, "Heading", egui::PointerButton::Primary, egui::Modifiers::COMMAND);
        text_style_steps(&mut h, 10);
        text_style_row_press(&mut h, "Cedar", egui::PointerButton::Primary, egui::Modifiers::ALT | egui::Modifiers::SHIFT);
        assert_eq!(applied(&h).last().map(|(_, p)| p.clone()), Some(json!({"name": "Cedar", "clearOverrides": true})), "Alt+Shift applies, clearing");
        assert_eq!(picked_paragraph_styles(&h), vec!["Cedar".to_owned()], "and selects the row alone");
    }
}
