//! The Ink Manager: every ink of the document (`ink.list`), process inks first, with its plate output toggle, its
//! type and its neutral density, then Convert to Process for the selected spot, All Spots to Process and Reset
//! Density. Edits stay in the dialog's draft; OK runs one `ink.options` with every change (one undo step), and OK
//! with no change runs nothing. Cancel and Escape discard.
//!
//! The draft lives in `app.ui.dialog` like every other dialog's, so the control channel's `ui.dialog.confirm` and
//! `ui.dialog.cancel` work on it: `list` is the `ink.list` result the dialog opened with, `rows` one edit per ink
//! (`print`, `density` as typed, `toProcess`), `allToProcess` and `selected` the draft of the rest.

use egui::Ui;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::DesignApp;
use crate::dialogs::Dialog;

/// The dialog's id.
pub const ID: &str = "inkManager";

/// The neutral density range `ink.options` takes.
const DENSITY_RANGE: std::ops::RangeInclusive<f64> = 0.001..=10.0;

/// How wide, in characters, a density field is.
const DENSITY_CHARS: u16 = 7;

/// How many rows the table shows before it scrolls.
const ROWS_SHOWN: u16 = 12;

/// One ink as `ink.list` lists it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Ink {
    name: String,
    /// `process`, `spot` or `other` (a placed graphic's ink with a setting of its own).
    kind: String,
    #[serde(default = "yes")]
    print: bool,
    /// The typed density, else the default.
    neutral_density: Option<f64>,
    default_neutral_density: Option<f64>,
    /// The ink whose plate it prints on; `None` when it prints as process.
    plate: Option<String>,
    alias: Option<String>,
    to_process: bool,
    duplicates: Vec<Duplicate>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Duplicate {
    name: String,
}

fn yes() -> bool {
    true
}

impl Ink {
    fn spot(&self) -> bool {
        self.kind == "spot"
    }

    /// The density the user typed for this ink, `None` where it uses the default.
    fn typed_density(&self) -> Option<f64> {
        match (self.neutral_density, self.default_neutral_density) {
            (Some(v), Some(d)) if same_density(v, d) => None,
            (v, _) => v,
        }
    }

    /// The row's draft as the dialog opens.
    fn edit(&self) -> Edit {
        Edit { print: self.print, density: self.typed_density().map(density_text).unwrap_or_default(), to_process: self.to_process }
    }
}

/// One row's draft.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Edit {
    print: bool,
    /// The density as typed; empty for the default.
    density: String,
    to_process: bool,
}

/// Two densities are the same when they round to the same thousandth.
fn same_density(a: f64, b: f64) -> bool {
    (a * 1000.0).round() == (b * 1000.0).round()
}

/// `v` kept to three decimals, half away from zero.
fn round_density(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// A density as the dialog writes it: up to three decimals, at least two ("1.70", "0.905").
fn density_text(v: f64) -> String {
    let mut s = format!("{:.3}", round_density(v));
    if s.ends_with('0') {
        s.pop();
    }
    s
}

/// The density a field's text asks for: `Ok(None)` for an empty field (the default), `Err` for text that is no
/// number or a number outside 0.001 to 10 after rounding to three decimals.
fn parse_density(text: &str) -> Result<Option<f64>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let v: f64 = text.replace(',', ".").parse().map_err(|_| ())?;
    let v = round_density(v);
    if v.is_finite() && DENSITY_RANGE.contains(&v) { Ok(Some(v)) } else { Err(()) }
}

/// The dialog's draft, read from and written back to the dialog's fields.
struct State {
    inks: Vec<Ink>,
    /// All Spots to Process as the dialog opened.
    all_before: bool,
    edits: Vec<Edit>,
    all: bool,
    selected: usize,
}

impl State {
    fn of(d: &Dialog) -> Option<State> {
        let list = d.fields.get("list")?;
        let inks: Vec<Ink> = serde_json::from_value(list.get("inks")?.clone()).ok()?;
        let edits: Vec<Edit> = serde_json::from_value(d.fields.get("rows")?.clone()).ok()?;
        if inks.is_empty() || edits.len() != inks.len() {
            return None;
        }
        let all_before = list.get("allToProcess").and_then(Value::as_bool).unwrap_or(false);
        let all = d.fields.get("allToProcess").and_then(Value::as_bool).unwrap_or(all_before);
        let selected = d.fields.get("selected").and_then(Value::as_u64).map_or(0, |n| n as usize).min(inks.len() - 1);
        Some(State { inks, all_before, edits, all, selected })
    }

    fn store(&self, d: &mut Dialog) {
        d.fields.insert("rows".into(), serde_json::to_value(&self.edits).unwrap_or(Value::Null));
        d.fields.insert("allToProcess".into(), json!(self.all));
        d.fields.insert("selected".into(), json!(self.selected));
    }

    /// Every density field holds a usable entry.
    fn valid(&self) -> bool {
        self.edits.iter().all(|e| parse_density(&e.density).is_ok())
    }

    /// The `ink.options` call OK makes: only what differs from how the dialog opened; `None` when nothing does.
    /// `Err` while a density field holds an unusable entry.
    fn params(&self) -> Result<Option<Value>, ()> {
        let mut inks = Vec::new();
        for (ink, edit) in self.inks.iter().zip(&self.edits) {
            let mut entry = Map::new();
            if edit.print != ink.print {
                entry.insert("print".into(), json!(edit.print));
            }
            // A typed density equal to the default is the default.
            let density = parse_density(&edit.density)?.filter(|v| ink.default_neutral_density.is_none_or(|d| !same_density(*v, d)));
            let before = ink.typed_density();
            let changed = match (density, before) {
                (Some(a), Some(b)) => !same_density(a, b),
                (a, b) => a.is_some() != b.is_some(),
            };
            if changed {
                entry.insert("neutralDensity".into(), density.map_or(Value::Null, |v| json!(v)));
            }
            if ink.spot() && edit.to_process != ink.to_process {
                entry.insert("toProcess".into(), json!(edit.to_process));
            }
            if !entry.is_empty() {
                entry.insert("ink".into(), json!(ink.name));
                inks.push(Value::Object(entry));
            }
        }
        let mut params = Map::new();
        if !inks.is_empty() {
            params.insert("inks".into(), Value::Array(inks));
        }
        if self.all != self.all_before {
            params.insert("allToProcess".into(), json!(self.all));
        }
        Ok((!params.is_empty()).then_some(Value::Object(params)))
    }

    /// Where row `at` prints, in the draft: its type cell's text, and whether that text is a note (the spot prints as
    /// process or on another ink's plate).
    fn type_text(&self, lang: &str, at: usize) -> (String, bool) {
        let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
        let ink = &self.inks[at];
        match ink.kind.as_str() {
            "process" => (tr("Process"), false),
            "spot" => {
                let converted = |at: usize| self.all || self.edits.get(at).is_some_and(|e| e.to_process);
                if converted(at) {
                    return (tr("Prints as process"), true);
                }
                let Some(alias) = &ink.alias else { return (tr("Spot"), false) };
                let target = ink.plate.clone().unwrap_or_else(|| alias.clone());
                if self.inks.iter().position(|o| o.name == target).is_some_and(converted) {
                    (tr("Prints as process"), true)
                } else {
                    (tr("Prints on {target}").replace("{target}", &crate::rtl::isolate(&target)), true)
                }
            }
            _ => (tr("Placed"), false),
        }
    }
}

/// Open the Ink Manager on the active document's inks.
pub(crate) fn open(app: &mut DesignApp) -> Result<Value, String> {
    let Some(doc) = app.session.active().map(|d| d.uid) else { return Err("no document open".into()) };
    let list = app.run("ink.list", json!({}))?;
    let inks: Vec<Ink> = serde_json::from_value(list.get("inks").cloned().unwrap_or(Value::Null)).map_err(|e| format!("ink.list: {e}"))?;
    let rows: Vec<Edit> = inks.iter().map(Ink::edit).collect();
    let all = list.get("allToProcess").and_then(Value::as_bool).unwrap_or(false);
    app.ui.dialog = Some(Dialog::new(ID, json!({"doc": doc, "list": list, "rows": rows, "allToProcess": all, "selected": 0})));
    Ok(Value::Null)
}

/// OK: one `ink.options` with every change, or nothing when nothing changed. An unusable density, or a call the
/// engine refuses, keeps the dialog open with its edits and says why.
pub(crate) fn confirm(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    if app.session.active().map(|st| st.uid) != d.fields.get("doc").and_then(Value::as_u64) {
        return Err("the active document changed after the Ink Manager opened".into());
    }
    let Some(state) = State::of(d) else { return Err("the Ink Manager's draft is unreadable".into()) };
    let params = match state.params() {
        Ok(params) => params,
        Err(()) => {
            let lang = app.ui.language.clone();
            let bad = state.inks.iter().zip(&state.edits).find(|(_, e)| parse_density(&e.density).is_err()).map(|(i, _)| i.name.as_str());
            let field = crate::i18n::tr(&lang, "Neutral Density: {ink}").replace("{ink}", bad.unwrap_or_default());
            return keep_open(app, d, format!("{field} {}", crate::i18n::tr(&lang, "0.001 to 10")));
        }
    };
    let Some(params) = params else { return Ok(Value::Null) };
    match app.run("ink.options", params) {
        Ok(v) => Ok(v),
        Err(e) => keep_open(app, d, e),
    }
}

fn keep_open(app: &mut DesignApp, d: &Dialog, why: String) -> Result<Value, String> {
    app.status(why.clone());
    app.ui.dialog = Some(d.clone());
    Err(why)
}

/// Draw the open Ink Manager, then confirm or cancel it as its buttons and keys ask.
pub(crate) fn show(app: &mut DesignApp, ctx: &egui::Context) {
    let Some(mut draft) = app.ui.dialog.clone().filter(|d| d.id == ID) else { return };
    // The area only gives the dialog a parent: the framework mounts its own modal layer.
    let shown = egui::Area::new(egui::Id::unique("ink_manager_host")).order(egui::Order::Foreground).show(ctx, |ui| dialog(app, ui, &mut draft));
    app.ui.dialog = Some(draft);
    let out = shown.inner;
    if out.picked == Some(0) {
        let _ = crate::dialogs::confirm(app);
    } else if out.closed.is_some() {
        crate::dialogs::cancel(app);
    }
}

fn dialog(app: &DesignApp, ui: &mut Ui, draft: &mut Dialog) -> craft_ui_panels::dialog::DialogOutput {
    use craft_ui_panels::dialog::Dialog as FrameworkDialog;
    use craft_ui_panels::sections::{DialogRole, FooterButton};
    use craft_ui_widgets::contract::{Bind, Props as _, ShowContainer as _};
    use craft_ui_widgets::runtime::focus::Initial;
    use craft_ui_widgets::runtime::overlay::Backdrop;

    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).trim().to_owned();
    // OK waits for every density field to hold a usable entry.
    let valid = State::of(draft).is_some_and(|s| s.valid());
    let mut opened = true;
    let dialog = FrameworkDialog::new(tr("Ink Manager"))
        .id_salt("ink_manager")
        // The table comes first: focus opens on its first row.
        .initial_focus(Initial::First)
        .opened(Bind::bound(&mut opened))
        .enabled(ui.is_enabled())
        .backdrop(Backdrop::None)
        .closable(false)
        .outer_gesture(false)
        .close_on_enter(true)
        .buttons([
            FooterButton::new(tr("OK"), DialogRole::Accept).enabled(valid).stays_open(true),
            FooterButton::new(tr("Cancel"), DialogRole::Cancel),
        ]);
    crate::dialogs::framework::in_own_window(dialog, crate::dialogs::framework::own_windows(app), true)
        .show(ui, |ui, _| form(&lang, ui, draft))
        .output
}

/// The dialog's body over the draft: the ink table, then the selected row's Convert to Process, All Spots to Process
/// and Reset Density, in focus order.
fn form(lang: &str, ui: &mut Ui, d: &mut Dialog) {
    use craft_theme::variant::Tone;
    use craft_ui_widgets::buttons::Button;
    use craft_ui_widgets::choice::Checkbox;
    use craft_ui_widgets::contract::{Bind, Gap, Props as _, Show as _, ShowContainer as _};
    use craft_ui_widgets::display::Text;
    use craft_ui_widgets::layout_components::Stack;

    let Some(mut state) = State::of(d) else { return };
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    Stack::new().id_salt("ink_manager_form").fill_width().gap(Gap::Section).show(ui, |ui, _| {
        table(lang, ui, &mut state);
        // Each unusable entry says so under the table too, not only in its field's tooltip.
        for (ink, edit) in state.inks.iter().zip(&state.edits) {
            if parse_density(&edit.density).is_err() {
                Text::new(format!("{}: {}", crate::rtl::isolate(&ink.name), tr("0.001 to 10"))).tone(Tone::Bad).show(ui);
            }
        }
        let at = state.selected;
        let spot = state.inks[at].spot();
        let convert = Checkbox::new(Bind::given(state.edits[at].to_process))
            .id_salt("ink_manager_to_process")
            .label(tr("Convert to Process"))
            .enabled(spot && !state.all)
            .show(ui);
        if let Some(on) = convert.events.committed() {
            state.edits[at].to_process = *on;
        }
        let all = Checkbox::new(Bind::given(state.all)).id_salt("ink_manager_all_to_process").label(tr("All Spots to Process")).show(ui);
        if let Some(on) = all.events.committed() {
            state.all = *on;
        }
        let reset = Button::new(tr("Reset Density")).id_salt("ink_manager_reset").enabled(!state.edits[at].density.trim().is_empty()).show(ui);
        if reset.clicked() {
            state.edits[at].density.clear();
        }
    });
    state.store(d);
}

/// The table's columns.
mod columns {
    use craft_behavior::ColumnKey;

    pub(super) const PRINT: ColumnKey = ColumnKey::new("print");
    pub(super) const TYPE: ColumnKey = ColumnKey::new("type");
    pub(super) const NAME: ColumnKey = ColumnKey::new("name");
    pub(super) const DENSITY: ColumnKey = ColumnKey::new("density");
}

/// The rows as the table's source: named by their inks, the print toggle from the draft.
struct Rows {
    names: Vec<String>,
    prints: Vec<bool>,
}

impl craft_behavior::DisplayOrder<usize> for Rows {
    fn len(&self) -> usize {
        self.names.len()
    }
    fn key(&self, at: usize) -> usize {
        at
    }
    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.names.len()).then_some(*key)
    }
    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        self.names.get(at).map(|name| std::borrow::Cow::Borrowed(name.as_str()))
    }
}

impl craft_behavior::ItemSource<usize> for Rows {
    fn toggled(&self, at: usize, column: &craft_behavior::ColumnKey) -> bool {
        *column == columns::PRINT && self.prints.get(at).copied().unwrap_or(false)
    }
}

/// The ink table: one row per ink, its print toggle, type, name and density field. The arrow keys move between rows;
/// Tab moves into a row's toggle and then its density field.
fn table(lang: &str, ui: &mut Ui, state: &mut State) {
    use columns::{DENSITY, NAME, PRINT, TYPE};
    use craft_behavior::{ColumnWidth, IconId, Selection, SelectionChange};
    use craft_theme::variant::Tone;
    use craft_ui_widgets::contract::{
        Bind, CollectionEvent, ColumnSpec, Props as _, SelectMode, ShowCollection as _, Sizing, ToggleColumn, Validity,
    };
    use craft_ui_widgets::list::{ListRow, ToggleCell, ToggleState};
    use craft_ui_widgets::primitives::IconSpec;
    use craft_ui_widgets::runtime::env::Message;
    use craft_ui_widgets::table::Table;
    use craft_ui_widgets::text::TextField;
    use std::cell::RefCell;

    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let columns = vec![
        ColumnSpec::toggle(PRINT, tr("Print"), ToggleColumn::sweepable()),
        ColumnSpec::new(TYPE, tr("Type"), ColumnWidth::Content),
        ColumnSpec::new(NAME, tr("Name"), ColumnWidth::fill(1.0)),
        ColumnSpec::new(DENSITY, tr("Neutral Density"), ColumnWidth::Content),
    ];
    let rows = Rows { names: state.inks.iter().map(|i| i.name.clone()).collect(), prints: state.edits.iter().map(|e| e.print).collect() };
    let types: Vec<(String, bool)> = (0..state.inks.len()).map(|at| state.type_text(lang, at)).collect();
    let message = tr("0.001 to 10");
    let print_name = tr("Print plate: {row}");
    let density_name = tr("Neutral Density: {ink}");
    let same_as = tr("Same ink as {names}");
    let typed: RefCell<Vec<(usize, String)>> = RefCell::new(Vec::new());
    let (inks, edits) = (&state.inks, &state.edits);
    let out = Table::<usize>::new(tr("Inks"), columns)
        .id_salt("ink_manager_inks")
        .select(SelectMode::Single)
        .min_rows(1)
        .max_rows(ROWS_SHOWN)
        .sizing(Sizing::FillWidth)
        .selection(Bind::given(Selection::single(state.selected)))
        .show_items(ui, &rows, &mut |key, icx| {
            let at = *key;
            let (ink, edit) = (&inks[at], &edits[at]);
            let (kind, note) = types[at].clone();
            // The default shows as the empty field's placeholder; an ink with none shows a dash.
            let placeholder = ink.default_neutral_density.map_or_else(|| "—".to_owned(), density_text);
            let check = |message: &String, text: &String| {
                if parse_density(text).is_ok() { Validity::Ok } else { Validity::Error(Message::new(message.clone())) }
            };
            let field =
                TextField::new(density_name.replace("{ink}", &ink.name), Bind::given(edit.density.clone()).check_with(message.clone(), check))
                    .placeholder(placeholder)
                    .width_chars(DENSITY_CHARS)
                    // Enter commits the field; outside a field it means OK.
                    .submits()
                    .id_salt(("ink_manager_density", at));
            let typed = &typed;
            let mut row = ListRow::new(ink.name.clone())
                .cells(icx.cells())
                .toggle(ToggleCell::check(PRINT, ToggleState::of(edit.print), print_name.clone()))
                .cell(TYPE, kind)
                .cell_field(DENSITY, field, move |out| {
                    if let Some(text) = out.events.committed() {
                        typed.borrow_mut().push((at, text.clone()));
                    }
                });
            if note {
                row = row.cell_muted(TYPE);
            }
            // A spot that prints on its own plate beside another of the same ink; the text says it, not only the tone.
            if !note && !ink.duplicates.is_empty() {
                let names: Vec<String> = ink.duplicates.iter().map(|d| crate::rtl::isolate(&d.name)).collect();
                row = row.icon(IconSpec::svg(IconId::new("warning"))).detail(same_as.replace("{names}", &names.join(", "))).detail_tone(Tone::Warn);
            }
            row
        });
    for (at, text) in typed.into_inner() {
        if let Some(edit) = state.edits.get_mut(at) {
            edit.density = text;
        }
    }
    for event in out.events {
        match event {
            CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => {
                if let Some(at) = keys.last().copied().filter(|at| *at < state.inks.len()) {
                    state.selected = at;
                }
            }
            CollectionEvent::Toggle(edit) => {
                if let Some(cell) = edit.landed().filter(|cell| cell.column == PRINT)
                    && let Some(row) = state.edits.get_mut(cell.key)
                {
                    row.print = cell.on;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ink(name: &str, kind: &str, density: Option<f64>, default: Option<f64>) -> Ink {
        Ink {
            name: name.into(),
            kind: kind.into(),
            print: true,
            neutral_density: density.or(default),
            default_neutral_density: default,
            ..Ink::default()
        }
    }

    /// OK sends only what the user changed: nothing for an untouched dialog, one entry naming the changed ink and
    /// field, nothing for a density typed back to its default, and no call while an entry is unusable.
    #[test]
    fn ok_sends_only_the_changes() {
        let inks = vec![ink("Cyan", "process", None, Some(0.61)), ink("Gold", "spot", Some(0.9), Some(0.3)), ink("Navy", "spot", None, Some(1.2))];
        let edits: Vec<Edit> = inks.iter().map(Ink::edit).collect();
        let mut state = State { inks, all_before: false, edits, all: false, selected: 0 };
        assert_eq!(state.params(), Ok(None), "an untouched dialog sends nothing");

        state.edits[0].density = density_text(0.61);
        state.edits[1].print = false;
        let params = state.params().unwrap().expect("a changed print flag is sent");
        let entries = params["inks"].as_array().unwrap();
        assert_eq!(entries.len(), 1, "only the changed ink is sent: {params}");
        assert_eq!(entries[0]["ink"], "Gold");
        assert!(entries[0].get("print").is_some() && entries[0].get("neutralDensity").is_none(), "only the changed field: {params}");
        assert!(params.get("allToProcess").is_none());

        state.edits[1].print = true;
        state.edits[1].density.clear();
        let params = state.params().unwrap().expect("clearing a typed density is sent");
        assert!(params["inks"][0]["neutralDensity"].is_null(), "a cleared field returns the ink to its default: {params}");

        for bad in ["0", "0.0004", "11", "1e9", "-1", "text"] {
            state.edits[2].density = bad.into();
            assert!(state.params().is_err() && !state.valid(), "`{bad}` is refused");
        }
    }
}
