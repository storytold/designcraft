//! Window › Output › Trap Presets: the document's trap presets under the two built-ins. A double click or Enter opens a
//! preset's options; New Preset and Delete stand at the foot, and the other commands in the panel's menu, on its tab
//! strip. A row dragged onto New Preset is duplicated.
//!
//! The commands act on the rows selected here, which each document keeps for itself (`list_select`).

use craft_behavior::{DisplayOrder, ItemSource};
use craft_ui_widgets::contract::{
    ActivateOn, Bind, CollectionEvent, DropOperation, ListDrag, Props as _, RowHeight, SelectMode, Show as _, ShowCollection as _,
    ShowContainer as _, Sizing,
};
use craft_ui_widgets::display::{Shade, Text};
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::list::{List, ListRow};
use craft_ui_widgets::runtime::drag::{DropMark, DropTarget, DropZone, zone_target};
use craft_ui_widgets::style::TypeRole;
use designcraft_doc::Document;
use designcraft_engine::trapping::{self, DEFAULT, NO_TRAP};
use designcraft_geom::format_measure;
use serde_json::{Value, json};
use std::borrow::Cow;

use super::styles::framework::{before_list, glyph_button, remember_opener};
use crate::DesignApp;
use crate::dialogs::trap_assign_form;
use crate::dialogs::trap_forms::{self, BUILT_IN, NO_OPTIONS, SELECT_TO_DELETE, used_by};
use crate::i18n::tr;
use crate::list_select::DocKey;

/// The panel's id.
pub const PANEL: &str = "trapPresets";
/// The command the rows of the panel's menu fire: `{row}`, a row's English label.
pub const MENU_COMMAND: &str = "window.trapPresetsMenu";

const NEW: &str = "New Preset…";
const DUPLICATE: &str = "Duplicate Preset";
const DELETE: &str = "Delete Presets…";
const LOAD: &str = "Load Trap Presets…";
const ASSIGN: &str = "Assign Trap Preset…";
const SELECT_UNUSED: &str = "Select All Unused";
const SMALL_ROWS: &str = "Small Panel Rows";
const OPTIONS: &str = "Preset Options…";

/// Why a command for one preset does nothing.
const SELECT_ONE: &str = "Select one preset";
const NO_DOCUMENT: &str = "Open a document first";

/// A row of the panel's menu.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuEntry {
    /// The English label: the `row` parameter.
    row: &'static str,
    /// The label in the interface language.
    title: String,
    checked: Option<bool>,
    /// Why the row is disabled, in the interface language.
    refusal: Option<String>,
}

impl MenuEntry {
    fn command(&self) -> craft_keymap::CommandRef {
        craft_keymap::CommandRef::with_params(MENU_COMMAND, json!({ "row": self.row }))
    }
}

fn active(app: &DesignApp) -> Option<(DocKey, std::sync::Arc<Document>)> {
    app.session.active().map(|st| ((st.uid, st.identity_epoch), st.doc.clone()))
}

/// The selected presets of the active document that it still has, in the order the panel lists them.
fn selected(app: &DesignApp) -> Vec<String> {
    let Some((key, doc)) = active(app) else { return Vec::new() };
    let picked = app.ui.lists.trap_presets.keys_of(Some(key));
    trapping::rows_named(&doc, |name| picked.iter().any(|n| n == name)).into_iter().map(|r| r.name).collect()
}

/// Selects the presets `names` of the active document in the panel and scrolls to the last one.
pub(crate) fn select(app: &mut DesignApp, names: Vec<String>) {
    let Some((key, _)) = active(app) else { return };
    app.ui.trap_presets_reveal = names.last().cloned();
    app.ui.lists.trap_presets.of(key).set(names);
}

/// Why `row` can't run on the selection `picked` of a document with `pages` pages (`None`: no document), in English.
fn refusal(row: &str, pages: Option<usize>, picked: &[String]) -> Option<&'static str> {
    if row == SMALL_ROWS {
        return None;
    }
    let Some(pages) = pages else { return Some(NO_DOCUMENT) };
    match (row, picked) {
        (ASSIGN, _) => (pages == 0).then_some(trap_assign_form::NO_PAGES),
        (DUPLICATE, [_]) => None,
        (DUPLICATE | OPTIONS, []) | (DUPLICATE | OPTIONS, [_, _, ..]) => Some(SELECT_ONE),
        (OPTIONS, [name]) => (name == NO_TRAP).then_some(NO_OPTIONS),
        (DELETE, []) => Some(SELECT_TO_DELETE),
        (DELETE, picked) => picked.iter().all(|n| trapping::is_builtin(n)).then_some(BUILT_IN),
        _ => None,
    }
}

fn page_count(app: &DesignApp) -> Option<usize> {
    app.session.active().map(|st| st.doc.page_count())
}

/// The panel's menu for the selection, in its groups.
pub fn menu(app: &DesignApp) -> Vec<Vec<MenuEntry>> {
    let lang = &app.ui.language;
    let (pages, picked) = (page_count(app), selected(app));
    [&[NEW, DUPLICATE, DELETE][..], &[LOAD], &[ASSIGN], &[SELECT_UNUSED, SMALL_ROWS], &[OPTIONS]]
        .into_iter()
        .map(|group| {
            group
                .iter()
                .map(|&row| MenuEntry {
                    row,
                    title: tr(lang, row).to_owned(),
                    checked: (row == SMALL_ROWS).then_some(app.ui.trap_presets_small_rows),
                    refusal: refusal(row, pages, &picked).map(|why| tr(lang, why).to_owned()),
                })
                .collect()
        })
        .collect()
}

/// The rows of `menu` for the dock's menu on the panel's tab strip.
pub fn menu_rows(menu: &[Vec<MenuEntry>]) -> Vec<craft_ui_widgets::menu::PanelRow> {
    use craft_ui_widgets::menu::PanelRow;
    let mut rows = Vec::new();
    for group in menu {
        if !rows.is_empty() {
            rows.push(PanelRow::Separator);
        }
        rows.extend(group.iter().map(|entry| PanelRow::Command(entry.command())));
    }
    rows
}

/// Puts the rows of `menu` on the board's command states: label, check, and whether and why not a row can run.
pub fn set_menu_states(menu: &[Vec<MenuEntry>], states: &mut craft_ui_widgets::runtime::commands::CommandStates) {
    use craft_ui_widgets::runtime::commands::CommandState;
    for entry in menu.iter().flatten() {
        let mut state = CommandState::new().enabled(entry.refusal.is_none()).title(entry.title.as_str());
        if let Some(why) = &entry.refusal {
            state = state.hint(why.as_str());
        }
        if let Some(on) = entry.checked {
            state = state.checked(on);
        }
        states.set(entry.command(), state);
    }
}

/// The board's definition of [`MENU_COMMAND`], labelled in `lang`.
pub fn menu_command_def(lang: &str) -> craft_keymap::CommandDef {
    use craft_keymap::{CommandDef, CommandRef, Dispatch, Scope};
    CommandDef::new(CommandRef::new(MENU_COMMAND), tr(lang, "Trap Presets Panel Menu"), Scope::app()).with_dispatch(Dispatch::App)
}

/// The panel's UI commands; `None` for any other command.
pub(crate) fn command(app: &mut DesignApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    Some(match id {
        "app.trapPresets" => crate::panel_docking::command(app, "window.panel.activate", &json!({"panel": PANEL})).unwrap_or(Ok(Value::Null)),
        "app.trapPresetOptions" => trap_forms::open_options(app, p.get("name").and_then(Value::as_str)),
        "app.trapPresetDelete" => {
            let given = p.get("names").and_then(Value::as_array);
            let names = given.map(|names| names.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_else(|| selected(app));
            trap_forms::open_delete(app, &names)
        }
        "app.trapAssign" => open_assign(app),
        "app.trapPresetsLoad" => trap_forms::pick_file(app, p.get("path").and_then(Value::as_str)),
        "app.trapPresetsSmallRows" => {
            app.ui.trap_presets_small_rows = p.get("on").and_then(Value::as_bool).unwrap_or(!app.ui.trap_presets_small_rows);
            Ok(json!({"on": app.ui.trap_presets_small_rows}))
        }
        MENU_COMMAND => match p.get("row").and_then(Value::as_str) {
            Some(row) => run_row(app, row),
            None => Err("`row` must name a row of the Trap Presets panel menu".into()),
        },
        _ => return None,
    })
}

/// Runs the menu row whose English label is `row` on the selection, or says why it can't.
fn run_row(app: &mut DesignApp, row: &str) -> Result<Value, String> {
    let picked = selected(app);
    if let Some(why) = refusal(row, page_count(app), &picked) {
        let why = tr(&app.ui.language, why).to_owned();
        app.status_announced(why.clone());
        return Err(why);
    }
    match (row, picked.first()) {
        (NEW, _) => trap_forms::open_options(app, None),
        (DUPLICATE, Some(name)) => duplicate(app, name),
        (DELETE, _) => trap_forms::open_delete(app, &picked),
        (LOAD, _) => trap_forms::pick_file(app, None),
        (ASSIGN, _) => open_assign(app),
        (SELECT_UNUSED, _) => {
            let unused = active(app).map(|(_, doc)| trapping::unused(&doc)).unwrap_or_default();
            if unused.is_empty() {
                let none = active(app).is_some_and(|(_, doc)| trapping::rows(&doc).iter().all(|r| r.built_in));
                let said = if none { "The document has no trap presets of its own" } else { "Every preset is used" };
                let said = tr(&app.ui.language, said).to_owned();
                app.status_announced(said);
            }
            let names = json!(unused);
            select(app, unused);
            Ok(names)
        }
        (SMALL_ROWS, _) => app.run("app.trapPresetsSmallRows", json!({})),
        (OPTIONS, Some(name)) => trap_forms::open_options(app, Some(name)),
        _ => Err(format!("the Trap Presets panel menu has no row {row:?}")),
    }
}

/// Assign Trap Preset, with the preset chosen that is selected alone.
fn open_assign(app: &mut DesignApp) -> Result<Value, String> {
    match selected(app).as_slice() {
        [name] => trap_assign_form::open(app, Some(name)),
        _ => trap_assign_form::open(app, None),
    }
}

/// Duplicates preset `name`; the copy is selected.
fn duplicate(app: &mut DesignApp, name: &str) -> Result<Value, String> {
    let done = app.run("trap.presetDuplicate", json!({"name": name}));
    match &done {
        Ok(r) => {
            let copy = r["name"].as_str().unwrap_or_default().to_owned();
            let said = tr(&app.ui.language, "Duplicated {name} as {copy}.").replace("{name}", name).replace("{copy}", &copy);
            select(app, vec![copy]);
            app.status_announced(said);
        }
        Err(e) => app.status_announced(e.clone()),
    }
    done
}

/// A row of the list.
struct Line {
    name: String,
    /// The muted second line: the trap widths, what uses the preset, and for `[Default]` whether the document has
    /// settings of its own for it. A screen reader adds it to the name also when the rows show names alone.
    detail: String,
}

/// The rows, and how many more presets the document holds that this build can't read.
struct Lines(Vec<Line>, usize);

impl DisplayOrder<String> for Lines {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> String {
        self.0[at].name.clone()
    }

    fn index_of(&self, key: &String) -> Option<usize> {
        self.0.iter().position(|line| line.name == *key)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.0.get(at).map(|line| Cow::Borrowed(line.name.as_str()))
    }
}

impl ItemSource<String> for Lines {}

/// The rows of `doc`, with the trap widths in its ruler unit.
fn lines(doc: &Document, lang: &str) -> Lines {
    let usage = trapping::Usage::of(doc);
    let measure = |points: f64| format_measure(points, doc.settings.horizontal_units);
    Lines(
        trapping::rows(doc)
            .into_iter()
            .map(|r| {
                let effect = if r.name == NO_TRAP {
                    tr(lang, "No trapping").to_owned()
                } else {
                    tr(lang, "Trap width {default}, black {black}")
                        .replace("{default}", &measure(r.settings.width_default))
                        .replace("{black}", &measure(r.settings.width_black))
                };
                let pages = usage.pages(&r.name);
                let used = if r.name == DEFAULT && usage.unassigned() > 0 {
                    Some(tr(lang, "Used by all pages without an assignment").to_owned())
                } else {
                    (pages > 0).then(|| used_by(lang, pages))
                };
                let own = if r.unreadable {
                    Some(tr(lang, "Its settings in this document can't be read").to_owned())
                } else {
                    r.overridden.then(|| tr(lang, "Changed in this document").to_owned())
                };
                let detail = std::iter::once(effect).chain(own).chain(used).collect::<Vec<_>>().join(" · ");
                Line { name: r.name, detail }
            })
            .collect(),
        trapping::unreadable(doc),
    )
}

/// A preset dragged from the list.
#[derive(Clone, Debug)]
struct PresetDrag(String);

/// The New Preset button as the place where a dragged preset is duplicated.
struct NewButton(egui::Rect);

impl DropTarget<PresetDrag> for NewButton {
    type Drop = String;

    fn accept(&self, payload: &PresetDrag, _: egui::Pos2, _: DropOperation) -> Option<String> {
        Some(payload.0.clone())
    }

    fn mark(&self, _: &String) -> DropMark {
        DropMark::Into(self.0)
    }
}

/// What a pass of the panel asks for.
enum Step {
    New,
    Options(String),
    Delete(Vec<String>),
    Duplicate(String),
    Say(&'static str),
}

pub fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    let lang = app.ui.language.clone();
    let tr = |s: &str| tr(&lang, s).to_owned();
    let Some((key, doc)) = active(app) else {
        Text::new(tr("Open a document to see its trap presets.")).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
        return;
    };
    let revision = app.session.active().map_or(0, |st| st.revision);
    let lines = trap_forms::kept(ui.ctx(), "trap_presets_lines", (key.0, key.1, revision, &lang), || lines(&doc, &lang));
    let unreadable = match lines.1 {
        0 => None,
        1 => Some(tr("1 more preset in this document can't be read by this version.")),
        n => Some(tr("{n} more presets in this document can't be read by this version.").replace("{n}", &n.to_string())),
    };
    let small = app.ui.trap_presets_small_rows;
    let reveal = app.ui.trap_presets_reveal.take();
    let ctx = ui.ctx().clone();
    let list_id = egui::Id::unique(("trap-presets", key));
    before_list(app, &ctx, list_id);
    let mut steps: Vec<Step> = Vec::new();
    let store = app.ui.lists.trap_presets.of(key);
    ui.push_id(("trap-presets", key), |ui| {
        Stack::new().id_salt("trap_presets").fill().show(ui, |ui, _| {
            trap_forms::engine_note(ui, &lang);
            if let Some(unreadable) = &unreadable {
                Text::new(unreadable.clone()).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
            }
            let mut list = List::<String>::new(tr("Trap Presets"))
                .id(list_id)
                .select(SelectMode::Multi)
                .arrows_select(true)
                .type_ahead(false)
                .activate(ActivateOn::DoubleClick)
                .deletable(true)
                .row_height(if small { RowHeight::Text } else { RowHeight::Control })
                .sizing(Sizing::Fill)
                .drag_payload(|drag: &ListDrag<String>| Some(PresetDrag(drag.grabbed.clone())))
                .selection(Bind::bound(store.bound()));
            if let Some(name) = &reveal {
                list = list.reveal(name.clone());
            }
            let out = list.show_items(ui, &*lines, &mut |_, icx| {
                let Some(line) = lines.0.get(icx.at) else { return ListRow::spacer() };
                let row = ListRow::new(line.name.clone()).description(line.detail.clone()).state(icx.row.clone());
                if small { row } else { row.detail(line.detail.clone()) }
            });
            store.settle(|name| lines.index_of(name).is_some());
            for event in &out.events {
                match event {
                    CollectionEvent::Activate(_) if store.len() > 1 => steps.push(Step::Say(SELECT_ONE)),
                    CollectionEvent::Activate(name) if name == NO_TRAP => steps.push(Step::Say(NO_OPTIONS)),
                    CollectionEvent::Activate(name) => steps.push(Step::Options(name.clone())),
                    CollectionEvent::Delete(names) => steps.push(Step::Delete(names.clone())),
                    _ => {}
                }
            }
            let picked = store.keys_in(lines.0.iter().map(|line| line.name.clone()));
            Row::new().id_salt("trap_presets_footer").fill_width().show(ui, |ui, _| {
                let new = glyph_button(ui, "trap_presets_new", "style-new", &tr("New Preset"), true, false);
                let zone = DropZone::new(ui.layer_id(), new.response.rect);
                if let Some(name) = zone_target::<PresetDrag, _>(ui, list_id.with("new-drop"), zone, &NewButton(new.response.rect)) {
                    steps.push(Step::Duplicate(name));
                } else if new.clicked() {
                    steps.push(Step::New);
                }
                let refusal = refusal(DELETE, Some(doc.page_count()), &picked);
                let label = tr("Delete");
                let button = craft_ui_widgets::buttons::IconButton::new(craft_ui_widgets::primitives::IconSpec::svg(crate::icons::id("trash")))
                    .id_salt("trap_presets_delete")
                    .label(label.clone())
                    .tooltip(refusal.map_or(label, &tr))
                    .enabled(refusal.is_none());
                if button.show(ui).clicked() {
                    steps.push(Step::Delete(picked.clone()));
                }
            });
        });
    });
    remember_opener(&ctx, list_id, steps.iter().any(|s| matches!(s, Step::New | Step::Options(_) | Step::Delete(_))));
    for step in steps {
        match step {
            Step::New => say_error(app, |app| trap_forms::open_options(app, None)),
            Step::Options(name) => say_error(app, |app| trap_forms::open_options(app, Some(&name))),
            // It says why itself when nothing can be deleted.
            Step::Delete(names) => {
                let _ = trap_forms::open_delete(app, &names);
            }
            Step::Duplicate(name) => {
                let _ = duplicate(app, &name);
            }
            Step::Say(why) => app.status_announced(tr(why)),
        }
    }
}

fn say_error(app: &mut DesignApp, run: impl FnOnce(&mut DesignApp) -> Result<Value, String>) {
    if let Err(e) = run(app) {
        app.status_announced(e);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod tests {
    use designcraft_engine::trapping::TrapSettings;
    use designcraft_geom::{Unit, format_measure};
    use egui::accesskit::Role;
    use egui::{Key, Modifiers};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    use serde_json::json;

    use crate::DesignApp;
    use crate::dialogs::table_layout_kit as kit;
    use crate::dialogs::trap_forms;

    /// The panel beside its dialogs, over a document with the presets `names`.
    fn panel(names: &[&str]) -> Harness<'static, DesignApp> {
        panel_over(kit::app(1, false), names)
    }

    fn panel_over(mut app: DesignApp, names: &[&str]) -> Harness<'static, DesignApp> {
        for name in names {
            app.run("trap.presetSave", json!({"name": name})).unwrap();
        }
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(1000.0, 900.0)).build_ui_state(
            move |ui, app: &mut DesignApp| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                let _ = craft_ui_widgets::runtime::inspect::record(ui, egui::Id::NULL.with("trap_presets_test_region"), |ui| super::show(app, ui));
                crate::dialogs::show(app, ui.ctx());
            },
            app,
        );
        h.input_mut().max_texture_side = Some(8192);
        kit::steps(&mut h, 3);
        h
    }

    /// The list row of preset `name`.
    fn row<'a>(h: &'a Harness<'_, DesignApp>, name: &'a str) -> egui_kittest::Node<'a> {
        let lead = format!("{name}, ");
        h.query_all_by(move |n| {
            matches!(n.role(), Role::ListItem | Role::ListBoxOption) && n.label().is_some_and(|l| l == name || l.starts_with(&lead))
        })
        .next()
        .unwrap_or_else(|| panic!("a row named {name}"))
    }

    fn dialog(h: &Harness<'_, DesignApp>) -> Option<String> {
        h.state().ui.dialog.as_ref().map(|d| d.id.clone())
    }

    /// From the list alone: Enter opens the options and Escape gives the row the focus back; Shift+Down takes the next
    /// row in, and Delete asks about both and leaves the focus in the list.
    #[test]
    fn the_keyboard_opens_options_and_deletes_from_the_list() {
        let mut h = panel(&["A", "B", "C"]);
        let at = row(&h, "A").rect().center();
        kit::click_at(&mut h, at);
        kit::key(&mut h, Key::Enter, Modifiers::NONE);
        assert_eq!(dialog(&h).as_deref(), Some(trap_forms::OPTIONS_ID));
        assert_eq!(kit::draft(&h).s("name"), "A");
        kit::key(&mut h, Key::Escape, Modifiers::NONE);
        kit::steps(&mut h, 3);
        assert_eq!(dialog(&h), None);
        assert!(row(&h, "A").is_focused(), "the row has the focus again");

        kit::key(&mut h, Key::ArrowDown, Modifiers::SHIFT);
        assert_eq!(super::selected(h.state()), ["A", "B"]);
        kit::key(&mut h, Key::Delete, Modifiers::NONE);
        assert_eq!(dialog(&h).as_deref(), Some(trap_forms::DELETE_ID));
        crate::dialogs::confirm(h.state_mut()).unwrap();
        kit::steps(&mut h, 4);
        let left = h.state_mut().run("trap.presetUnused", json!({})).unwrap();
        assert_eq!(left, json!(["C"]));
        assert!(row(&h, "C").is_focused(), "the next row has the focus");
    }

    /// The row and the options show the trap widths in the document's ruler unit, and a number typed without a unit is
    /// in it too.
    #[test]
    fn trap_widths_are_in_the_ruler_unit_of_the_document() {
        for (name, unit) in [("points", Unit::Points), ("millimeters", Unit::Millimeters)] {
            let mut app = kit::app(1, false);
            app.run("document.preferences", json!({"horizontalUnits": name, "verticalUnits": name})).unwrap();
            let mut h = panel_over(app, &["Coated"]);
            let row_text = |h: &Harness<'_, DesignApp>| {
                let row = row(h, "Coated");
                let node = row.accesskit_node();
                format!("{} {}", node.label().unwrap_or_default(), node.description().unwrap_or_default())
            };
            let field = |h: &Harness<'_, DesignApp>, label: &str| {
                let node = h.query_all_by_label(label).find(|n| kit::FIELD.contains(&n.accesskit_node().role()));
                node.unwrap_or_else(|| panic!("no field named {label}")).accesskit_node().value().unwrap_or_default()
            };
            let built_in = TrapSettings::default();
            let (default, black) = (format_measure(built_in.width_default, unit), format_measure(built_in.width_black, unit));
            let shown = row_text(&h);
            assert!(shown.contains(&default) && shown.contains(&black), "{name}: {shown}");

            trap_forms::open_options(h.state_mut(), Some("Coated")).unwrap();
            kit::steps(&mut h, 3);
            assert_eq!((field(&h, "Default:"), field(&h, "Black:")), (default, black), "{name}");
            kit::type_and_commit(&mut h, "Default:", 0, "1.2");
            crate::dialogs::confirm(h.state_mut()).unwrap();
            kit::steps(&mut h, 3);
            let saved = h.state_mut().run("preset.get", json!({"kind": "trap", "name": "Coated", "source": "document"})).unwrap();
            let width = saved["settings"]["widthDefault"].as_f64().unwrap();
            // Presets keep widths to a thousandth of a point.
            assert!((width - unit.to_pt(1.2)).abs() < 0.001, "{name}: {width}");
            let shown = row_text(&h);
            assert!(shown.contains(&format_measure(width, unit)), "{name}: {shown}");
        }
    }
}
