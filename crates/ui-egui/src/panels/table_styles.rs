//! Window › Styles › Table Styles and Cell Styles: the document's table or cell styles as a list. A click applies a
//! style to the target table or cells, a double click opens its options; in the Table Styles panel with no table at
//! the insertion point, a double click makes the style the default for new tables first. Rows, menus and the footer
//! are the `framework` helpers of the Paragraph and Object Styles panels.

use craft_ui_panels::sections::Section;
use craft_ui_widgets::buttons::{Button, ButtonOutput};
use craft_ui_widgets::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing, Trigger};
use craft_ui_widgets::display::{Divider, Picture, Shade, Text};
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::list::ThumbAspect;
use craft_ui_widgets::menu::Menu;
use craft_ui_widgets::primitives::HAlign;
use craft_ui_widgets::style::{TypeRole, Variant};
use craft_ui_widgets::text::TextField;
use designcraft_doc::{CellRange, StoryId};
use serde_json::{Value, json};

use super::styles::framework::{Act, CURRENT, finish, glyph_button, item};
use crate::DesignApp;
use crate::dialogs::table_style_forms;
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

    fn duplicate(self) -> &'static str {
        if self.is_cell() { "style.cell.duplicate" } else { "style.table.duplicate" }
    }

    fn redefine(self) -> &'static str {
        if self.is_cell() { "style.cell.redefine" } else { "style.table.redefine" }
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

    fn menu_label(self) -> &'static str {
        if self.is_cell() { "Cell Styles Menu" } else { "Table Styles Menu" }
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

/// The current style of the target table (Table Styles) or of the target cells' owner cells (Cell Styles); `None`
/// without a target table.
fn current(app: &mut DesignApp, kind: Kind) -> Option<Current> {
    let info = app.session.execute("table.get", &json!({"cells": false})).ok()?;
    let story = StoryId(info["story"].as_u64()?);
    let id = info["table"].as_u64()?;
    let at = |k: &str| info["range"][k].as_u64().map(|v| v as usize);
    let range = CellRange { r0: at("r0")?, c0: at("c0")?, r1: at("r1")?, c1: at("c1")? };
    let st = app.session.active()?;
    let t = st.doc.story(story)?.tables.get(&id)?;
    let table_style = if t.style.is_empty() { designcraft_doc::BASIC_TABLE } else { t.style.as_str() };
    if !kind.is_cell() {
        return Some(Current::Style { name: table_style.to_owned(), from_table: false });
    }
    let owners = t.selected_owners(range);
    let styles: Vec<&str> = owners.iter().filter_map(|&(r, c)| t.cell(r, c)).map(|c| c.style.as_str()).collect();
    let first = *styles.first()?;
    if styles.iter().any(|s| *s != first) {
        return Some(Current::Mixed);
    }
    let regions = st.doc.styles.resolve_table_style(table_style);
    let from_table = !first.is_empty() && owners.iter().all(|&(r, c)| regions.region_styles(t, r, c).last().map(String::as_str) == Some(first));
    let name = if first.is_empty() { designcraft_doc::NO_CELL_STYLE } else { first };
    Some(Current::Style { name: name.to_owned(), from_table })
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
    /// The delete dialog of the named style.
    Delete(String),
    /// Redefine the current style from the target; announced, as the change happens away from the focus.
    Redefine,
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
            Step::Delete(name) => table_style_forms::open_delete(app, kind.is_cell(), &name),
            Step::Redefine => {
                if let Ok(done) = app.run(kind.redefine(), json!({})) {
                    let name = done["name"].as_str().unwrap_or_default();
                    let lang = app.ui.language.clone();
                    let name = crate::i18n::style_name(&lang, name);
                    let text = crate::i18n::tr(&lang, "Redefined {name}").replace("{name}", name);
                    craft_ui::runtime::access::announce(ctx, text, craft_ui::runtime::access::Politeness::Polite);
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
    groups: &'a [String],
}

fn list(app: &mut DesignApp, ui: &mut egui::Ui, kind: Kind) {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    let current = current(app, kind);
    let icon = Tokens::get(ui.ctx()).icon;
    let platform = app.keymap.platform();
    let doc = app.session.active().map(|st| {
        let styles = &st.doc.styles;
        let held: Vec<(String, String)> = if kind.is_cell() {
            styles.cell.iter().map(|s| (s.name.clone(), s.shortcut.clone())).collect()
        } else {
            styles.table.iter().filter(|s| s.name != designcraft_doc::NO_TABLE_STYLE).map(|s| (s.name.clone(), s.shortcut.clone())).collect()
        };
        let default = if styles.default_table.is_empty() { designcraft_doc::BASIC_TABLE.to_owned() } else { styles.default_table.clone() };
        ((st.uid, st.identity_epoch), held, default)
    });
    let has_doc = doc.is_some();
    let (identity, held, default) = doc.unwrap_or_default();
    let names: Vec<String> = held.iter().map(|(n, _)| n.clone()).collect();
    // Each style's shortcut as menus show it and as a screen reader names it, by style name.
    let shortcuts: std::collections::HashMap<String, (String, String)> = held
        .into_iter()
        .filter(|(_, sc)| !sc.is_empty())
        .map(|(n, sc)| {
            let texts = craft_keymap::Chord::parse(&sc).map_or_else(|_| (sc.clone(), sc.clone()), |c| (c.display(platform), c.spoken(platform)));
            (n, texts)
        })
        .collect();
    let groups: Vec<String> = {
        let mut g: Vec<String> = names.iter().filter_map(|n| n.rsplit_once('/').map(|(g, _)| g.to_owned())).collect();
        g.sort();
        g.dedup();
        g
    };
    let target = current.is_some();
    let current_name = current.as_ref().and_then(Current::name).map(str::to_owned);
    // The style Delete acts on: the current one, unless it is a built-in one.
    let deletable = current_name.clone().filter(|n| !kind.built_in(n));
    let editable_current = current_name.clone().filter(|n| kind.editable(n));
    let can_redefine =
        designcraft_engine::cmd::find_command(kind.redefine()).is_some_and(|c| (c.enabled)(&app.session).is_ok()) && current_name.is_some();
    let panel = Panel {
        lang: &lang,
        kind,
        current: current_name.as_deref(),
        target,
        default: (!kind.is_cell()).then_some(default.as_str()),
        groups: &groups,
    };
    let mut steps: Vec<Step> = Vec::new();
    let mut create = None;
    ui.push_id(("framework-table-styles", kind, identity), |ui| {
        Stack::new().id_salt("table_styles").fill_width().show(ui, |ui, _| {
            match &current {
                Some(c) => {
                    Text::new(caption(&lang, c, false)).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
                }
                None if has_doc => {
                    let hint = Text::new(tr("Place the insertion point in a table to apply a style"))
                        .role(TypeRole::Caption)
                        .shade(Shade::Muted)
                        .sizing(Sizing::FillWidth)
                        .show(ui);
                    ui.ctx().accesskit_node_builder(hint.id, |b| b.set_live(egui::accesskit::Live::Polite));
                }
                None => {}
            }
            // Ungrouped styles first, the built-in one leading as the document lists it; then each group.
            for n in names.iter().filter(|n| !n.contains('/')) {
                style_row(ui, &panel, (n.as_str(), shortcuts.get(n)), icon, &mut steps);
            }
            for g in &groups {
                Section::new(g.clone()).id_salt(("table_style_group", kind, g)).show(ui, |ui, _| {
                    for n in names.iter().filter(|n| n.rsplit_once('/').is_some_and(|(x, _)| x == g)) {
                        style_row(ui, &panel, (n.as_str(), shortcuts.get(n)), icon, &mut steps);
                    }
                });
            }
            Row::new().id_salt("table_styles_footer").fill_width().show(ui, |ui, _| {
                let menu_label = tr(kind.menu_label());
                let opener = glyph_button(ui, "table_styles_menu_opener", "menu", &menu_label, has_doc, true);
                let _ = Menu::new(menu_label).id_salt(("table_styles_menu", kind)).opened_by(&opener.response, Trigger::Click).show(ui, |ui, _| {
                    if item(ui, "new", tr(kind.new_label()), true) {
                        steps.push(Step::New);
                    }
                    if item(ui, "duplicate_current", tr("Duplicate Style"), editable_current.is_some())
                        && let Some(n) = &editable_current
                    {
                        steps.push(run(kind.duplicate(), json!({"name": n})));
                    }
                    if item(ui, "delete_current", tr("Delete Style…"), deletable.is_some())
                        && let Some(n) = &deletable
                    {
                        steps.push(Step::Delete(n.clone()));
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
                });
                let new = glyph_button(ui, "table_styles_new", "style-new", &tr("Create New Style"), has_doc, false);
                if new.clicked() {
                    create = Some(new.mods.alt);
                }
                if glyph_button(ui, "table_styles_delete", "trash", &tr("Delete Style"), deletable.is_some(), false).clicked()
                    && let Some(n) = &deletable
                {
                    steps.push(Step::Delete(n.clone()));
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
    let ctx = ui.ctx().clone();
    finish_steps(app, &ctx, kind, steps);
}

/// What a click on a row asks for. The first click of a double click applies the style (with a target), the second
/// opens its options; in Table Styles with no target, the second makes the style the default for new tables first.
fn click_steps(panel: &Panel<'_>, n: &str, out: &ButtonOutput) -> Vec<Step> {
    let editable = panel.kind.editable(n);
    let mut steps = Vec::new();
    if out.clicks >= 2 {
        if !panel.kind.is_cell() && !panel.target {
            steps.push(run("style.table.setDefault", json!({"name": n})));
        }
        if editable {
            steps.push(Step::Options(n.to_owned()));
        }
    } else if out.clicked() && panel.target {
        steps.push(run(panel.kind.apply(), json!({"name": n})));
    }
    steps
}

/// One style: the row button with its shortcut dimmed at the end and, in Table Styles, the default style's mark; its
/// context menu holds edit, apply, duplicate, move to group and delete.
fn style_row(ui: &mut egui::Ui, panel: &Panel<'_>, (n, shortcut): (&str, Option<&(String, String)>), icon: egui::Color32, steps: &mut Vec<Step>) {
    let lang = panel.lang;
    let kind = panel.kind;
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let shown = n.rsplit('/').next().unwrap_or(n);
    let label = if n.contains('/') { shown } else { crate::i18n::style_name(lang, shown) };
    let is_current = panel.current == Some(n);
    let is_default = panel.default == Some(n);
    let editable = kind.editable(n);
    let description: Vec<String> = [
        is_current.then(|| tr("Current style")),
        is_default.then(|| tr("Default style for new tables")),
        shortcut.map(|(_, spoken)| format!("{} {spoken}", tr("Shortcut"))),
    ]
    .into_iter()
    .flatten()
    .collect();
    let line = Row::new().id_salt(("table_style_row_line", kind, n.to_owned())).fill_width().show(ui, |ui, _| {
        let button = Button::new(label.to_owned())
            .id_salt(("table_style_row", kind, n.to_owned()))
            .variant(if is_current { CURRENT } else { Variant::GHOST })
            .selected(is_current)
            .align(HAlign::Start)
            .sizing(Sizing::FillWidth);
        let button = if description.is_empty() { button } else { button.description(description.join(", ")) };
        let out = button.show(ui);
        if let Some((shown, _)) = shortcut {
            Text::new(shown.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        }
        if panel.default.is_some() {
            // The default style for new tables, marked as the Object Styles panel marks its defaults.
            Picture::painter("", ThumbAspect::SQUARE, move |cx, rect| {
                if is_default {
                    let mark = egui::Rect::from_center_size(rect.center(), egui::vec2(11.0, 11.0));
                    cx.painter.rect_stroke(mark, 0.0, egui::Stroke::new(1.0, icon), egui::StrokeKind::Inside);
                }
            })
            .id_salt(("table_style_mark", n.to_owned()))
            .show(ui);
        }
        out
    });
    let Some(out) = line.inner else { return };
    steps.extend(click_steps(panel, n, &out));
    let _ = Menu::context(label.to_owned(), &out.response).id_salt(("table_style_menu", kind, n.to_owned())).show(ui, |ui, _| {
        if editable && item(ui, "edit", tr("Edit \"{name}\"…").replace("{name}", label), true) {
            steps.push(Step::Options(n.to_owned()));
        }
        if item(ui, "apply", format!("{} \"{}\"", tr("Apply"), label), panel.target) {
            steps.push(run(kind.apply(), json!({"name": n})));
        }
        if item(ui, "duplicate", tr("Duplicate Style"), editable) {
            steps.push(run(kind.duplicate(), json!({"name": n})));
        }
        if !kind.built_in(n) {
            group_menu(ui, panel, n, steps);
            Divider::horizontal().show(ui);
            if item(ui, "delete", tr("Delete Style…"), true) {
                steps.push(Step::Delete(n.to_owned()));
            }
        }
    });
}

/// Move to Group ›: out of its group, into another one, or into a new one named in the field.
fn group_menu(ui: &mut egui::Ui, panel: &Panel<'_>, n: &str, steps: &mut Vec<Step>) {
    let kind = panel.kind;
    let tr = |s: &str| crate::i18n::tr(panel.lang, s).to_owned();
    let _ = Menu::submenu_row(ui, tr("Move to Group"), |ui, _| {
        let group = |to: &str| run("style.group", json!({"kind": kind.key(), "names": [n], "group": to}));
        if n.contains('/') && item(ui, "no_group", tr("[No Group]"), true) {
            steps.push(group(""));
        }
        for g in panel.groups {
            if n.rsplit_once('/').map(|(x, _)| x) != Some(g.as_str()) && item(ui, &format!("group:{g}"), g.clone(), true) {
                steps.push(group(g));
            }
        }
        Divider::horizontal().show(ui);
        let id = ui.make_persistent_id(("new_table_style_group", kind));
        let mut name: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        let hint = tr("New group…");
        let out = TextField::new(hint.clone(), Bind::bound(&mut name))
            .id_salt(("new_table_style_group", kind))
            .placeholder(hint)
            .limit(None)
            .submits()
            .show(ui);
        if out.events.committed().is_some() && !name.trim().is_empty() {
            steps.push(group(name.trim()));
            name.clear();
        }
        ui.data_mut(|d| d.insert_temp(id, name));
    });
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
        let at = h.get_by_role_and_label(egui::accesskit::Role::Button, label).rect().center();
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
}
