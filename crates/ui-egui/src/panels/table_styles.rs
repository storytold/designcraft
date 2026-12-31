//! Window › Styles › Table Styles and Cell Styles: the document's table or cell styles as a list. A click applies a
//! style to the target table or cells, a double click opens its options; in the Table Styles panel with no table at
//! the insertion point, a double click makes the style the default for new tables first. Alt-click applies a style and
//! clears overrides; in Table Styles, Alt+Shift-click also clears the cells' own cell styles. The current style shows
//! `+` when the target differs from it, with the differing attributes in its tooltip. Rows, menus and the footer are
//! the `framework` helpers of the Paragraph and Object Styles panels.

use craft_ui_widgets::contract::{
    ActivateOn, Bind, CollectionEvent, Props as _, Show as _, ShowCollection as _, ShowContainer as _, Sizing, Trigger,
};
use craft_ui_widgets::display::{Divider, Shade, Text};
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::list::{List, ListRow};
use craft_ui_widgets::menu::Menu;
use craft_ui_widgets::primitives::ContentPainterCx;
use craft_ui_widgets::style::TypeRole;
use designcraft_doc::{CellRange, StoryId, StyleKind};
use serde_json::{Value, json};

use super::styles::StyleRow;
use super::styles::framework::{
    Act, Kit, Picked, StyleLine, before_list, delete_key, duplicable, empty_menu, finish, focused_row, glyph_button, group_events, group_menu, item,
    keep_rect, last_rect, list_id, menu_label, new_group_button, panel_group_items, remember_opener, reveal_current, save_item, style_group_items,
    style_text,
};
use crate::DesignApp;
use crate::dialogs::table_style_forms;
use crate::list_select::{NameSelect, SELECT_BY_NAME, multi};
use crate::panels::table_read;
use crate::theme::Tokens;

/// The Table Styles panel.
pub fn table(app: &mut DesignApp, ui: &mut egui::Ui) {
    list(app, ui, Kind::Table);
}

/// The Cell Styles panel.
pub fn cell(app: &mut DesignApp, ui: &mut egui::Ui) {
    list(app, ui, Kind::Cell);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Cell,
    Table,
}

impl Kind {
    fn is_cell(self) -> bool {
        self == Kind::Cell
    }

    /// The `kind` the style commands take.
    fn key(self) -> &'static str {
        if self.is_cell() { "cell" } else { "table" }
    }

    fn apply(self) -> &'static str {
        if self.is_cell() { "style.cell.apply" } else { "style.table.apply" }
    }

    fn create(self) -> &'static str {
        if self.is_cell() { "style.cell.create" } else { "style.table.create" }
    }

    fn redefine(self) -> &'static str {
        if self.is_cell() { "style.cell.redefine" } else { "style.table.redefine" }
    }

    fn clear_overrides(self) -> &'static str {
        if self.is_cell() { "style.cell.clearOverrides" } else { "style.table.clearOverrides" }
    }

    fn break_link(self) -> &'static str {
        if self.is_cell() { "style.cell.breakLink" } else { "style.table.breakLink" }
    }

    /// Whether `n` is one of the kind's built-in styles, which can't be deleted: [None] for cells, [Basic Table] and
    /// [No table style] for tables. A style the user named in brackets is an ordinary style.
    fn built_in(self, n: &str) -> bool {
        if self.is_cell() { n == designcraft_doc::NO_CELL_STYLE } else { n == designcraft_doc::BASIC_TABLE || n == designcraft_doc::NO_TABLE_STYLE }
    }

    /// Whether style `n` has an options dialog and can be duplicated: all but the cell style [None], which holds no
    /// formatting.
    fn editable(self, n: &str) -> bool {
        !(self.is_cell() && n == designcraft_doc::NO_CELL_STYLE)
    }

    fn first_name(self) -> &'static str {
        if self.is_cell() { "Cell Style 1" } else { "Table Style 1" }
    }

    /// The panel's title, which names its list and its menu.
    fn title(self) -> &'static str {
        if self.is_cell() { "Cell Styles" } else { "Table Styles" }
    }

    fn style_kind(self) -> StyleKind {
        if self.is_cell() { StyleKind::Cell } else { StyleKind::Table }
    }

    fn new_label(self) -> &'static str {
        if self.is_cell() { "New Cell Style…" } else { "New Table Style…" }
    }

    fn options_label(self) -> &'static str {
        if self.is_cell() { "Cell Style Options…" } else { "Table Style Options…" }
    }
}

/// The style of the target table or cells.
#[derive(Clone, Debug, PartialEq)]
enum Current {
    /// One style: its name ([None] or [Basic Table] for none), and whether a cell style is the one the table style
    /// gives every target cell.
    Style { name: String, from_table: bool },
    /// The target cells have different cell styles.
    Mixed,
}

impl Current {
    fn name(&self) -> Option<&str> {
        match self {
            Current::Style { name, .. } => Some(name),
            Current::Mixed => None,
        }
    }
}

/// The target table and its selected cells: story, table, and the range's first row, first column, last row and last
/// column.
type Target = (u64, u64, usize, usize, usize, usize);

/// The current style of the target table (Table Styles) or of the target cells' owner cells (Cell Styles), with the
/// target; `None` without a target table.
fn current(app: &mut DesignApp, kind: Kind) -> Option<(Current, Target)> {
    let info = app.session.execute("table.get", &json!({"cells": false})).ok()?;
    let story = StoryId(info["story"].as_u64()?);
    let id = info["table"].as_u64()?;
    let at = |k: &str| info["range"][k].as_u64().map(|v| v as usize);
    let range = CellRange { r0: at("r0")?, c0: at("c0")?, r1: at("r1")?, c1: at("c1")? };
    let target = (story.0, id, range.r0, range.c0, range.r1, range.c1);
    let st = app.session.active()?;
    let t = st.doc.story(story)?.find_table(id)?;
    let table_style = if t.style.is_empty() { designcraft_doc::BASIC_TABLE } else { t.style.as_str() };
    if !kind.is_cell() {
        return Some((Current::Style { name: table_style.to_owned(), from_table: false }, target));
    }
    // Each owner cell's style: its direct style, else the region style its table style gives it (a cell an IDML
    // import left without a style name included), else [None]; and whether it comes from the table style.
    let chains: Vec<designcraft_doc::CellChain> =
        t.selected_owners(range).into_iter().map(|(r, c)| designcraft_doc::CellChain::of_cell(&st.doc.styles, t, r, c)).collect();
    let styles: Vec<(&str, bool)> = chains
        .iter()
        .map(|ch| match (ch.direct.as_deref(), ch.region()) {
            (Some(direct), _) => (direct, false),
            (None, Some(region)) => (region, true),
            (None, None) => (designcraft_doc::NO_CELL_STYLE, false),
        })
        .collect();
    let (first, _) = *styles.first()?;
    if styles.iter().any(|(s, _)| *s != first) {
        return Some((Current::Mixed, target));
    }
    let from_table = styles.iter().all(|&(_, region)| region);
    Some((Current::Style { name: first.to_owned(), from_table }, target))
}

/// What differs from the styles at the target, as `table.styleOverrides` reports it: the attribute names of the
/// table's overrides and of the owner cells' overrides (their union), and the cells' region style.
#[derive(Clone, Debug, Default)]
struct Overrides {
    table: Vec<String>,
    cells: Vec<String>,
    region: Option<String>,
}

impl Overrides {
    fn of(&self, kind: Kind) -> &[String] {
        if kind.is_cell() { &self.cells } else { &self.table }
    }
}

/// The overrides at `target`. The query runs again only when the document, its revision or the target changes, and
/// both panels share its answer.
fn overrides(app: &mut DesignApp, ctx: &egui::Context, target: Target) -> Overrides {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (app.session.active().map(|st| (st.uid, st.identity_epoch, st.revision)), target).hash(&mut hasher);
    let key = hasher.finish();
    let id = egui::Id::unique("table_style_overrides");
    if let Some((cached, found)) = ctx.data(|d| d.get_temp::<(u64, Overrides)>(id))
        && cached == key
    {
        return found;
    }
    let names = |v: &Value| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|n| n.as_str().map(str::to_owned)).collect() };
    let found = app
        .session
        .execute("table.styleOverrides", &json!({}))
        .ok()
        .map(|v| Overrides {
            table: names(&v["table"]["overrides"]),
            cells: names(&v["cells"]["overrides"]),
            region: v["cells"]["region"].as_str().map(str::to_owned),
        })
        .unwrap_or_default();
    ctx.data_mut(|d| d.insert_temp(id, (key, found.clone())));
    found
}

/// The attributes a style can set, by the names `table.styleOverrides` reports, with their labels, in the order the
/// tooltip lists them.
const ATTR_LABELS: [(&str, &str); 24] = [
    ("fill", "Fill"),
    ("fillTint", "Tint"),
    ("insetTop", "Top Inset"),
    ("insetLeft", "Left Inset"),
    ("insetBottom", "Bottom Inset"),
    ("insetRight", "Right Inset"),
    ("vj", "Vertical Justification"),
    ("firstBaseline", "First Baseline"),
    ("firstBaselineMin", "First Baseline Minimum"),
    ("strokeTop", "Top Stroke"),
    ("strokeLeft", "Left Stroke"),
    ("strokeBottom", "Bottom Stroke"),
    ("strokeRight", "Right Stroke"),
    ("paragraphStyle", "Paragraph Style"),
    ("borderTop", "Top Border"),
    ("borderLeft", "Left Border"),
    ("borderBottom", "Bottom Border"),
    ("borderRight", "Right Border"),
    ("rowFills", "Row Fills"),
    ("columnFills", "Column Fills"),
    ("rowStrokes", "Row Strokes"),
    ("columnStrokes", "Column Strokes"),
    ("spaceBefore", "Space Before"),
    ("spaceAfter", "Space After"),
];

/// "Overrides: Fill, Top Inset" for the overridden attributes `names`; `None` when there are none.
fn overrides_text(lang: &str, names: &[String]) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let labels: Vec<&str> = ATTR_LABELS.iter().filter(|(n, _)| names.iter().any(|x| x == n)).map(|(_, label)| crate::i18n::tr(lang, label)).collect();
    Some(format!("{}{}", crate::i18n::tr(lang, "Overrides: "), labels.join(", ")))
}

/// The panel's caption: the current style, "(Mixed)", or a cell style the table style gives "{name} (from table
/// style)"; `overridden` marks a target that differs from its style with `+`.
fn caption(lang: &str, current: &Current, overridden: bool) -> String {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let plus = if overridden { "+" } else { "" };
    match current {
        Current::Mixed => tr("(Mixed)"),
        Current::Style { name, from_table: true } => {
            tr("{name} (from table style)").replace("{name}", &format!("{}{plus}", crate::i18n::style_name(lang, name)))
        }
        Current::Style { name, from_table: false } => format!("{}{plus}", crate::i18n::style_name(lang, name)),
    }
}

/// What a pass of the panel asks for, run in order once the panel is drawn.
enum Step {
    /// A command, as the other style panels run them.
    Framework(Act),
    /// The options dialog of the named style.
    Options(String),
    /// The New Cell Style or New Table Style dialog.
    New,
    /// Redefine the current style from the target; announced, as the change happens away from the focus.
    Redefine,
    /// Clear the target's overrides; announced.
    ClearOverrides,
    /// Clear the attributes the target cells' styles leave open; announced.
    ClearUndefined,
    /// Break the target's link to the named style (none for Mixed cells); announced.
    BreakLink(Option<String>),
}

impl Step {
    /// Whether the step opens a dialog: the list takes the focus back when it closes.
    fn opens_dialog(&self) -> bool {
        match self {
            Step::Framework(act) => {
                matches!(act, Act::Delete(..) | Act::NewGroup(..) | Act::RenameGroup(..) | Act::CopyToGroup(..) | Act::DeleteGroup(..))
            }
            Step::Options(_) | Step::New => true,
            Step::Redefine | Step::ClearOverrides | Step::ClearUndefined | Step::BreakLink(_) => false,
        }
    }
}

fn announce(ctx: &egui::Context, text: String) {
    craft_ui::runtime::access::announce(ctx, text, craft_ui::runtime::access::Politeness::Polite);
}

fn run(id: &'static str, params: Value) -> Step {
    Step::Framework(Act::Run(id, params))
}

fn finish_steps(app: &mut DesignApp, ctx: &egui::Context, kind: Kind, steps: Vec<Step>) {
    for step in steps {
        match step {
            Step::Framework(act) => finish(app, vec![act]),
            Step::Options(name) => table_style_forms::open_options(app, kind.is_cell(), &name),
            Step::New => {
                table_style_forms::open_new(app, kind.is_cell());
            }
            Step::Redefine => {
                if let Ok(done) = app.run(kind.redefine(), json!({})) {
                    let name = done["name"].as_str().unwrap_or_default();
                    let lang = app.ui.language.clone();
                    let name = crate::i18n::style_name(&lang, name);
                    let text = crate::i18n::tr(&lang, "Redefined {name}").replace("{name}", name);
                    announce(ctx, text);
                }
            }
            Step::ClearOverrides => {
                if app.run(kind.clear_overrides(), json!({})).is_ok() {
                    announce(ctx, crate::i18n::tr(&app.ui.language, "Cleared overrides").to_owned());
                }
            }
            Step::ClearUndefined => {
                if app.run("style.cell.clearUndefined", json!({})).is_ok() {
                    announce(ctx, crate::i18n::tr(&app.ui.language, "Cleared attributes not defined by style").to_owned());
                }
            }
            Step::BreakLink(name) => {
                if app.run(kind.break_link(), json!({})).is_ok() {
                    let lang = app.ui.language.clone();
                    let text = match name {
                        Some(name) => crate::i18n::tr(&lang, "Broke link to {name}").replace("{name}", crate::i18n::style_name(&lang, &name)),
                        None => crate::i18n::tr(&lang, "Broke link to style").to_owned(),
                    };
                    announce(ctx, text);
                }
            }
        }
    }
}

/// What every row needs to know about the panel.
struct Panel<'a> {
    lang: &'a str,
    kind: Kind,
    /// The current style's name; none with no target or Mixed cells.
    current: Option<&'a str>,
    /// Whether a table is at the insertion point or holds the selected cells.
    target: bool,
    /// The default table style (Table Styles only).
    default: Option<&'a str>,
    /// "Overrides: …" when the target differs from the current style.
    overrides: Option<&'a str>,
}

fn list(app: &mut DesignApp, ui: &mut egui::Ui, kind: Kind) {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    // Both read the table and its owner cells, so they run again only when the document or selection changes.
    let (current, can_redefine) = table_read::per_state(app, ui.ctx(), ("table-style-current", kind), |app| {
        let current = current(app, kind);
        let can_redefine = designcraft_engine::cmd::find_command(kind.redefine()).is_some_and(|c| (c.enabled)(&app.session).is_ok())
            && current.as_ref().and_then(|(c, _)| c.name()).is_some_and(|n| n != designcraft_doc::NO_TABLE_STYLE);
        (current, can_redefine)
    });
    let (current, found, target_now) = match current {
        Some((c, target)) => (Some(c), overrides(app, ui.ctx(), target), Some(target)),
        None => (None, Overrides::default(), None),
    };
    let over = !found.of(kind).is_empty();
    let over_text = overrides_text(&lang, found.of(kind));
    let icon = Tokens::get(ui.ctx()).icon;
    let platform = app.keymap.platform();
    let ctx = ui.ctx().clone();
    let style_kind = kind.style_kind();
    let target = current.is_some();
    let current_name = current.as_ref().and_then(Current::name).map(str::to_owned);
    let Some(identity) = app.session.active().map(|st| (st.uid, st.identity_epoch)) else { return };
    reveal_current(app, style_kind, identity, current_name.as_deref());
    let doc = app.session.active().map(|st| {
        let styles = &st.doc.styles;
        let held: Vec<(String, String)> = if kind.is_cell() {
            styles.cell.iter().map(|s| (s.name.clone(), s.shortcut.clone())).collect()
        } else {
            styles.table.iter().map(|s| (s.name.clone(), s.shortcut.clone())).collect()
        };
        let default = if styles.default_table.is_empty() { designcraft_doc::BASIC_TABLE.to_owned() } else { styles.default_table.clone() };
        (Kit::new(styles, style_kind, &app.ui.style_groups_open, &lang), held, default)
    });
    let Some((kit, held, default)) = doc else { return };
    // Each style's shortcut as menus show it and as a screen reader names it, by style name.
    let shortcuts: std::collections::HashMap<String, (String, String)> = held
        .into_iter()
        .filter(|(_, sc)| !sc.is_empty())
        .map(|(n, sc)| {
            let texts = craft_keymap::Chord::parse(&sc).map_or_else(|_| (sc.clone(), sc.clone()), |c| (c.display(platform), c.spoken(platform)));
            (n, texts)
        })
        .collect();
    let open = app.ui.style_groups_open.clone();
    // The style Delete acts on: the current one, unless it is a built-in one.
    let deletable = current_name.clone().filter(|n| !kind.built_in(n));
    // [No table style] (a table whose link was broken) is no style to edit, copy or redefine.
    let editable_current = current_name.clone().filter(|n| kind.editable(n) && n != designcraft_doc::NO_TABLE_STYLE);
    // Whether Break Link to Style applies, and the style it breaks from: any table style but [No table style]
    // ([Basic Table] too, so its edits stop reaching the table), or the cells' cell style, their own or their
    // region's. Mixed cells have one at least, with no single name.
    let linked: Option<Option<String>> = match &current {
        Some(Current::Style { name, .. }) if kind.is_cell() => {
            (name != designcraft_doc::NO_CELL_STYLE).then(|| name.clone()).or_else(|| found.region.clone()).map(Some)
        }
        Some(Current::Style { name, .. }) => (name != designcraft_doc::NO_TABLE_STYLE).then(|| Some(name.clone())),
        Some(Current::Mixed) => Some(None),
        None => None,
    };
    let panel = Panel {
        lang: &lang,
        kind,
        current: current_name.as_deref(),
        target,
        default: (!kind.is_cell()).then_some(default.as_str()),
        overrides: over_text.as_deref(),
    };
    let list_id = list_id(style_kind, identity);
    before_list(app, &ctx, list_id);
    let mut steps: Vec<Step> = Vec::new();
    let mut create = None;
    let store = app.ui.lists.styles(style_kind).of(identity);
    ui.push_id(("framework-table-styles", kind, identity), |ui| {
        Stack::new().id_salt("table_styles").fill().show(ui, |ui, _| {
            match &current {
                Some(c) => {
                    Text::new(caption(&lang, c, over)).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
                }
                None => {
                    let hint = Text::new(tr("Place the insertion point in a table to apply a style"))
                        .role(TypeRole::Caption)
                        .shade(Shade::Muted)
                        .sizing(Sizing::FillWidth)
                        .show(ui);
                    ui.ctx().accesskit_node_builder(hint.id, |b| b.set_live(egui::accesskit::Live::Polite));
                }
            }
            let list_label = tr(kind.title());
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
                .current(panel.current.map(|n| StyleRow::Style(n.to_owned())))
                .selection(Bind::bound(store.bound()))
                .show_items(ui, lines, &mut |_, icx| {
                    let Some(line) = lines.0.get(icx.at) else { return ListRow::spacer() };
                    match &line.key {
                        StyleRow::Group(_) => Kit::group_row(line, icx.row.clone()),
                        StyleRow::Style(n) => style_row(&panel, line, (n, shortcuts.get(n)), icon).state(icx.row.clone()),
                    }
                });
            keep_rect(ui, list_id, out.response.rect);
            let mut events = std::mem::take(&mut out.events);
            names_sel.after(ui, held, before, store.bound(), &mut events);
            store.settle(|key| kit.shows(key));
            let changes = group_events(&ctx, &kit, &open, &events, (out.activation_clicks >= 2, out.activation_clicks == 0));
            if !changes.is_empty() {
                steps.push(Step::Framework(Act::Open(style_kind, changes)));
            }
            let several = store.keys().iter().filter(|k| k.style().is_some()).count() > 1;
            let mods = craft_ui_widgets::runtime::pointer::mods(&ctx);
            let mut empty_asked = false;
            for event in &events {
                match event {
                    // Cmd picks rows and Shift extends the pick; Alt and Alt+Shift are apply variants.
                    CollectionEvent::Activate(StyleRow::Style(n)) if !mods.cmd && (mods.alt || !mods.shift) => {
                        if out.activation_clicks == 0 && several {
                            steps.push(Step::Framework(Act::Status(crate::list_select::select_one_to_apply(&ctx, &lang))));
                        } else {
                            steps.extend(click_steps(&panel, n, out.activation_clicks >= 2, (mods.alt, mods.shift)));
                        }
                    }
                    CollectionEvent::Delete(_) => steps.extend(delete_key(style_kind, event, &names_sel).map(Step::Framework)),
                    CollectionEvent::EmptyContextMenu { .. } => empty_asked = true,
                    _ => {}
                }
            }
            let mut arm = false;
            if let Some(row) = out.menu.as_ref().map(|request| request.key.clone()) {
                let menu_id = list_id.with("row-menu");
                let names = store.targets(&row, |k| k.style().filter(|n| !style_kind.is_builtin(n)).map(str::to_owned));
                let mut acts: Vec<Act> = Vec::new();
                match &row {
                    StyleRow::Group(g) => {
                        let groups = store.targets(&row, |k| k.group().map(str::to_owned));
                        arm |= group_menu(ui, (&out.response, menu_id), &lang, (style_kind, g), (names, groups), &mut acts);
                    }
                    StyleRow::Style(n) => {
                        let copies = store.targets(&row, |k| k.style().filter(|n| duplicable(style_kind, n)).map(str::to_owned));
                        arm |= style_menu(ui, (&out.response, menu_id), &panel, n, (names.as_slice(), copies.as_slice()), &kit.groups, &mut steps);
                    }
                }
                steps.extend(acts.into_iter().map(Step::Framework));
            }
            arm |= empty_menu(ui, &lang, (list_id, &list_label), &out.response, empty_asked, out.menu.is_some());
            if arm {
                names_sel.arm(&ctx, list_id);
            }
            names_sel.keep(&ctx);
            let focused = focused_row(&ctx, (list_id, out.response.id), &out.shown, store.lead(), |key| kit.shows(key));
            let picked = Picked::of(store, style_kind, editable_current.as_deref(), focused.as_ref());
            Row::new().id_salt("table_styles_footer").fill_width().show(ui, |ui, _| {
                let hint = if cfg!(target_os = "macos") { "⌥-click clears overrides" } else { "Alt-click clears overrides" };
                Text::new(tr(hint)).role(TypeRole::Caption).shade(Shade::Faint).sizing(Sizing::FillWidth).show(ui);
                let label = menu_label(&lang, kind.title());
                let opener = glyph_button(ui, "table_styles_menu_opener", "menu", &label, true, true);
                let _ = Menu::new(label).id_salt(("table_styles_menu", kind)).opened_by(&opener.response, Trigger::Click).show(ui, |ui, _| {
                    if item(ui, "new", tr(kind.new_label()), true) {
                        steps.push(Step::New);
                    }
                    if item(ui, "delete_current", tr("Delete Style…"), deletable.is_some())
                        && let Some(n) = &deletable
                    {
                        steps.push(Step::Framework(Act::Delete(style_kind, vec![n.clone()])));
                    }
                    if item(ui, "options", tr(kind.options_label()), editable_current.is_some())
                        && let Some(n) = &editable_current
                    {
                        steps.push(Step::Options(n.clone()));
                    }
                    if item(ui, "redefine", tr("Redefine Style"), can_redefine) {
                        steps.push(Step::Redefine);
                    }
                    if item(ui, "sort", tr("Sort By Name"), true) {
                        steps.push(run("style.sort", json!({"kind": kind.key()})));
                    }
                    Divider::horizontal().show(ui);
                    if item(ui, "clear_overrides", tr("Clear Overrides"), over) {
                        steps.push(Step::ClearOverrides);
                    }
                    if kind.is_cell() && item(ui, "clear_undefined", tr("Clear Attributes Not Defined By Style"), target) {
                        steps.push(Step::ClearUndefined);
                    }
                    if item(ui, "break_link", tr("Break Link to Style"), linked.is_some())
                        && let Some(n) = &linked
                    {
                        steps.push(Step::BreakLink(n.clone()));
                    }
                    Divider::horizontal().show(ui);
                    let mut acts: Vec<Act> = Vec::new();
                    panel_group_items(ui, &lang, style_kind, &picked, &mut acts);
                    Divider::horizontal().show(ui);
                    for (id, label) in [
                        ("app.loadCellStyles", "Load Cell Styles…"),
                        ("app.loadTableStyles", "Load Table Styles…"),
                        ("app.loadTableAndCellStyles", "Load Table and Cell Styles…"),
                    ] {
                        if item(ui, id, tr(label), true) {
                            acts.push(Act::Run(id, json!({})));
                        }
                    }
                    save_item(ui, &lang, style_kind, true, &mut acts);
                    steps.extend(acts.into_iter().map(Step::Framework));
                });
                if glyph_button(ui, "table_styles_clear", "style-clear", &tr("Clear Overrides"), over, false).clicked() && over {
                    steps.push(Step::ClearOverrides);
                }
                if new_group_button(ui, &lang, "table_styles_new_group", true) {
                    steps.push(Step::Framework(Act::NewGroup(style_kind, picked.lead_group.clone().unwrap_or_default(), Vec::new())));
                }
                let new = glyph_button(ui, "table_styles_new", "style-new", &tr("Create New Style"), true, false);
                // The target a pointer press began on: automation can change the selection while the button is held,
                // and the release then creates nothing rather than capture another range.
                let pressed_on = ui.make_persistent_id(("table_styles_new_press", kind));
                let held: Option<Option<Target>> = ui.data(|d| d.get_temp(pressed_on));
                let down = new.response.is_pointer_button_down_on();
                if down && held.is_none() {
                    ui.data_mut(|d| d.insert_temp(pressed_on, target_now));
                }
                if new.clicked() && held.is_none_or(|at| at == target_now) {
                    create = Some(new.mods.alt);
                }
                if !down {
                    ui.data_mut(|d| d.remove::<Option<Target>>(pressed_on));
                }
                if glyph_button(ui, "table_styles_delete", "trash", &tr("Delete Style"), deletable.is_some(), false).clicked()
                    && let Some(n) = &deletable
                {
                    steps.push(Step::Framework(Act::Delete(style_kind, vec![n.clone()])));
                }
            });
        });
    });
    // Alt-click, or no table: the New dialog; otherwise the target's look is captured.
    match create {
        Some(alt) if alt || !target => steps.push(Step::New),
        Some(_) => steps.push(run(kind.create(), json!({"name": kind.first_name(), "fromSelection": true}))),
        None => {}
    }
    remember_opener(&ctx, list_id, steps.iter().any(Step::opens_dialog));
    finish_steps(app, &ctx, kind, steps);
}

/// Apply the named style; `clear_overrides` also clears the overrides, `clear_cell_styles` (Table Styles) the cells'
/// own cell styles.
fn apply(kind: Kind, n: &str, clear_overrides: bool, clear_cell_styles: bool) -> Step {
    let mut params = json!({"name": n});
    if clear_overrides {
        params["clearOverrides"] = json!(true);
    }
    if clear_cell_styles && !kind.is_cell() {
        params["clearCellStyles"] = json!(true);
    }
    run(kind.apply(), params)
}

/// What a click on a row asks for (`double`: a double click's second click; `(alt, shift)`: the modifiers held). The
/// first click of a double click applies the style (with a target), the second opens its options; in Table Styles with
/// no target, the second makes the style the default for new tables first. Alt clears overrides as it applies;
/// Alt+Shift in Table Styles also clears the cells' own cell styles.
fn click_steps(panel: &Panel<'_>, n: &str, double: bool, (alt, shift): (bool, bool)) -> Vec<Step> {
    let editable = panel.kind.editable(n);
    let mut steps = Vec::new();
    if double {
        if !panel.kind.is_cell() && !panel.target {
            steps.push(run("style.table.setDefault", json!({"name": n})));
        }
        if editable {
            steps.push(Step::Options(n.to_owned()));
        }
    } else if panel.target {
        steps.push(apply(panel.kind, n, alt, alt && shift));
    }
    steps
}

/// One style's row: its shortcut dimmed at the end and, in Table Styles, the default style's mark. The current style
/// reads "{name}+" when the target differs from it, and its tooltip and description list the differing attributes.
fn style_row<'a>(panel: &Panel<'_>, line: &StyleLine, (n, shortcut): (&str, Option<&(String, String)>), icon: egui::Color32) -> ListRow<'a> {
    let tr = |s: &str| crate::i18n::tr(panel.lang, s).to_owned();
    let is_current = panel.current == Some(n);
    let overrides = panel.overrides.filter(|_| is_current);
    let is_default = panel.default == Some(n);
    let description: Vec<String> = [
        overrides.map(str::to_owned),
        is_current.then(|| tr("Current style")),
        is_default.then(|| tr("Default style for new tables")),
        shortcut.map(|(_, spoken)| format!("{} {spoken}", tr("Shortcut"))),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut row = ListRow::new(format!("{}{}", line.text, if overrides.is_some() { "+" } else { "" })).depth(line.depth);
    if !description.is_empty() {
        row = row.description(description.join(", "));
    }
    if let Some(text) = overrides {
        row = row.tooltip(text.to_owned());
    }
    if let Some((shown, _)) = shortcut {
        row = row.trailing(shown.clone());
    }
    if panel.default.is_some() {
        // The default style for new tables, marked as the Object Styles panel marks its defaults.
        row = row.lead_painter(move |cx: &ContentPainterCx<'_>, rect: egui::Rect| {
            if is_default {
                let mark = egui::Rect::from_center_size(rect.center(), egui::vec2(11.0, 11.0));
                cx.painter.rect_stroke(mark, 0.0, egui::Stroke::new(1.0, icon), egui::StrokeKind::Inside);
            }
        });
    }
    row
}

/// The menu of the style `n`: edit and the apply variants act on `n`; Duplicate Style, Copy To Group, Move to Group and
/// Delete on the menu's targets (`names`: no built-in style; `copies`: every style that can be copied). True when Select
/// by Name ran.
fn style_menu(
    ui: &mut egui::Ui,
    opener: (&egui::Response, egui::Id),
    panel: &Panel<'_>,
    n: &str,
    (names, copies): (&[String], &[String]),
    groups: &[String],
    steps: &mut Vec<Step>,
) -> bool {
    let lang = panel.lang;
    let kind = panel.kind;
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let label = style_text(lang, n);
    let editable = kind.editable(n);
    let row_label = format!("{label}{}", if panel.current == Some(n) && panel.overrides.is_some() { "+" } else { "" });
    let menu = Menu::context(row_label, opener.0).id(opener.1).show(ui, |ui, _| {
        if editable && item(ui, "edit", tr("Edit \"{name}\"…").replace("{name}", label), true) {
            steps.push(Step::Options(n.to_owned()));
        }
        if item(ui, "apply", format!("{} \"{}\"", tr("Apply"), label), panel.target) {
            steps.push(run(kind.apply(), json!({"name": n})));
        }
        // The modifier clicks as menu items, so the keyboard reaches them.
        if item(ui, "apply_clear", tr("Apply \"{name}\", Clear Overrides").replace("{name}", label), panel.target) {
            steps.push(apply(kind, n, true, false));
        }
        if !kind.is_cell() {
            if item(ui, "apply_clear_cells", tr("Apply \"{name}\", Clear Cell Styles").replace("{name}", label), panel.target) {
                steps.push(apply(kind, n, false, true));
            }
            let both = tr("Apply \"{name}\", Clear Cell Styles and Overrides").replace("{name}", label);
            if item(ui, "apply_clear_all", both, panel.target) {
                steps.push(apply(kind, n, true, true));
            }
        }
        Divider::horizontal().show(ui);
        let mut acts: Vec<Act> = Vec::new();
        style_group_items(ui, lang, kind.style_kind(), (names, copies), groups, &mut acts);
        if !names.is_empty() {
            Divider::horizontal().show(ui);
            if item(ui, "delete", tr("Delete Style…"), true) {
                acts.push(Act::Delete(kind.style_kind(), names.to_vec()));
            }
        }
        steps.extend(acts.into_iter().map(Step::Framework));
        Divider::horizontal().show(ui);
        item(ui, "select_by_name", tr(SELECT_BY_NAME), true)
    });
    menu.inner.unwrap_or(false)
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod tests {
    use egui::{Event, Modifiers, PointerButton};
    use egui_kittest::{Harness, kittest::Queryable};
    use serde_json::json;

    use crate::DesignApp;

    fn harness(mut app: DesignApp) -> Harness<'static, DesignApp> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(360.0, 420.0)).build_ui_state(
            move |ui, app: &mut DesignApp| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                let _ = craft_ui_widgets::runtime::inspect::record(ui, egui::Id::NULL.with("table_styles_test_region"), |ui| super::table(app, ui));
            },
            app,
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 3);
        h
    }

    fn event(h: &mut Harness<'_, DesignApp>, event: Option<Event>) {
        events(h, event.into_iter().collect());
    }

    fn events(h: &mut Harness<'_, DesignApp>, events: Vec<Event>) {
        let mut raw = std::mem::take(h.input_mut());
        raw.events.extend(events);
        let ctx = h.ctx.clone();
        h.state_mut().raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }

    fn idle(h: &mut Harness<'_, DesignApp>, count: usize) {
        for _ in 0..count {
            event(h, None);
        }
    }

    fn double_click(h: &mut Harness<'_, DesignApp>, label: &str) {
        use egui::accesskit::Role;
        // A row's accessible name is its label, then any description after ", ".
        let names = |name: &str| name.strip_prefix(label).is_some_and(|rest| rest.is_empty() || rest.starts_with(", "));
        let at =
            h.get_by(|node| matches!(node.role(), Role::TreeItem | Role::ListItem) && node.label().is_some_and(|name| names(&name))).rect().center();
        event(h, Some(Event::PointerMoved(at)));
        // Each click's press and release share a frame, so the second press comes within the double-click time.
        for _ in 0..2 {
            let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            events(h, vec![button(true), button(false)]);
        }
        idle(h, 3);
    }

    fn default_table(h: &Harness<'_, DesignApp>) -> String {
        h.state().session.active().unwrap().doc.styles.default_table.clone()
    }

    /// With no table, a double click on a Table Styles row makes the style the default for new tables (and opens its
    /// options); with a table at the insertion point it applies the style and opens its options, and leaves the
    /// default alone.
    #[test]
    fn double_click_in_table_styles_sets_the_default_only_without_a_table() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("style.table.create", json!({"name": "Grid", "spaceBefore": 6})).unwrap();
        let mut h = harness(app);
        double_click(&mut h, "Grid");
        assert_eq!(default_table(&h), "Grid");
        assert_eq!(h.state_mut().ui.dialog.take().map(|d| d.id), Some("tableStyleOptions".to_owned()));

        let app = h.state_mut();
        app.run("style.table.setDefault", json!({"name": designcraft_doc::BASIC_TABLE})).unwrap();
        let frame = app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "text": ""})).unwrap();
        app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 0})).unwrap();
        let made = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
        app.run("table.select", json!({"story": made["story"], "table": made["table"], "rows": [0, 0], "cols": [0, 0]})).unwrap();
        let before = default_table(&h);
        idle(&mut h, 3);
        double_click(&mut h, "Grid");
        assert_eq!(default_table(&h), before, "no setDefault with a table");
    }

    /// A table style a loaded document names `[None]` is an ordinary table style: it has options. Only the cell
    /// style of that name holds no formatting.
    #[test]
    fn a_table_style_named_like_the_empty_cell_style_has_options() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.session
            .edit(|d, _| {
                d.styles_mut().table.push(designcraft_doc::TableStyle { name: designcraft_doc::NO_CELL_STYLE.into(), ..Default::default() });
                Ok(())
            })
            .unwrap();
        let mut h = harness(app);
        double_click(&mut h, designcraft_doc::NO_CELL_STYLE);
        assert_eq!(h.state_mut().ui.dialog.take().map(|d| d.id), Some("tableStyleOptions".to_owned()));
    }

    /// Cells that store no style name, as an IDML import leaves cells the file gives no cell style, show the region
    /// style their table style gives them; a header and a body cell together are Mixed, which Break Link applies to.
    #[test]
    fn cells_without_a_style_name_show_their_region_style() {
        use super::{Current, Kind, current};
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let frame = app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "text": ""})).unwrap();
        app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 0})).unwrap();
        let made = app.run("table.insert", json!({"rows": 3, "cols": 2, "headerRows": 1})).unwrap();
        app.run("style.cell.create", json!({"name": "Heading", "vj": "center"})).unwrap();
        app.run("style.cell.create", json!({"name": "Body", "fill": "[Black]"})).unwrap();
        app.run("style.table.create", json!({"name": "Grid", "header": "Heading", "body": "Body"})).unwrap();
        app.run("style.table.apply", json!({"name": "Grid", "table": made["table"]})).unwrap();
        let (sid, tid) = (made["story"].as_u64().unwrap(), made["table"].as_u64().unwrap());
        app.session
            .edit(|d, _| {
                let t = d.story_mut(designcraft_doc::StoryId(sid)).and_then(|st| st.find_table_mut(tid)).unwrap();
                t.cells.iter_mut().for_each(|c| c.style.clear());
                Ok(())
            })
            .unwrap();
        let select = |app: &mut DesignApp, rows: [u64; 2]| {
            app.run("table.select", json!({"story": sid, "table": tid, "rows": rows, "cols": [0, 0]})).unwrap();
        };
        select(&mut app, [0, 0]);
        assert_eq!(current(&mut app, Kind::Cell).map(|(c, _)| c), Some(Current::Style { name: "Heading".into(), from_table: true }));
        select(&mut app, [0, 1]);
        assert_eq!(current(&mut app, Kind::Cell).map(|(c, _)| c), Some(Current::Mixed));
    }
}
