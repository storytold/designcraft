//! The Print dialog's rows for separations and film, in Output under the Color row: plates or a proof of
//! them, their resolution and screens, the inks, Flip and Negative, and Simulate Overprint.
//!
//! The dialog's fields have the names of the `file.print` keys. `inks` holds the job's own settings, its
//! `frequency` and `angle` as typed; the document's come from `file.printInks`, kept in `_inkList`. The
//! Screening menu (`screening`) stands for the frequencies and the resolution together and is no key of
//! its own. A setting stays in its field while the color mode has no use for it. The job's parameters
//! carry `inks`, `flip`, `negative` and `simulateOverprint` only where they apply, and `plateResolution` and
//! `separationsOutput` always; Save keeps the inks also where the job leaves them out ([`stored`]).

use craft_ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamKind};
use craft_ui::runtime::env::Label;
use designcraft_engine::cmd::{
    DEFAULT_PRINT_PLATE_RESOLUTION, PRINT_PLATE_RESOLUTIONS, PRINT_SCREEN_FREQUENCIES, PRINT_SCREEN_PRESETS, check_print_separations,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::host::{PRINT_NOW, choice};
use super::{print_choice, seed_field};
use crate::DesignApp;
use crate::dialogs::Dialog;
use crate::i18n::tr;

/// The `file.print` keys these rows write.
pub(super) const KEYS: [&str; 7] = ["inks", "allSpotsToProcess", "flip", "negative", "plateResolution", "separationsOutput", "simulateOverprint"];

/// The action of the Ink Manager… button.
const INK_MANAGER: &str = "inkManager";

/// `file.printInks`'s list for the job.
const LIST: &str = "_inkList";
/// The document's All Spots to Process, as last seen.
const DOCUMENT_ALL: &str = "_documentAllSpots";
/// Whether All Spots to Process was stored with the document, so it stays the job's own.
const OWN_ALL: &str = "_ownAllSpots";
/// The Screening menu's choice the inks were last read as.
const SCREENING_SHOWN: &str = "_screening";

/// The draft's note that a proof of the plates was asked for, so the choice stays once it is changed.
const ASKED_FOR_PROOF: &str = "_askedForProof";

const OUTPUTS: [(&str, &str); 2] = [("plates", "Plates"), ("proof", "Proof of the plates")];
const FLIPS: [(&str, &str); 4] = [("none", "None"), ("horizontal", "Horizontal"), ("vertical", "Vertical"), ("both", "Horizontal & Vertical")];

/// How many inks the list shows before it scrolls.
const ROWS_SHOWN: u16 = 8;
/// How wide, in characters, the number fields of the list are.
const NUMBER_CHARS: u16 = 7;

/// An ink with a plate, as `file.printInks` lists it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Ink {
    name: String,
    /// `process`, `spot` or `other`.
    kind: String,
    print: bool,
    plate: Option<String>,
    frequency: Option<f64>,
    angle: f64,
}

/// What the job sets for one ink; the numbers as typed, empty for the document's.
#[derive(Clone, Debug, Default, PartialEq)]
struct Entry {
    ink: String,
    print: Option<bool>,
    frequency: String,
    angle: String,
}

impl Entry {
    fn read(value: &Value) -> Self {
        let text = |key: &str| match value.get(key) {
            Some(Value::String(typed)) => typed.clone(),
            Some(Value::Number(n)) => n.to_string().trim_end_matches(".0").to_owned(),
            _ => String::new(),
        };
        Self {
            ink: value["ink"].as_str().unwrap_or_default().to_owned(),
            print: value["print"].as_bool(),
            frequency: text("frequency"),
            angle: text("angle"),
        }
    }

    /// The entry of `file.print`'s `inks`; `None` when it sets nothing. A text that is no number goes along
    /// as it is, for the command to refuse.
    fn json(&self) -> Option<Value> {
        let mut out = Map::new();
        if let Some(print) = self.print {
            out.insert("print".into(), json!(print));
        }
        for (key, typed) in [("frequency", &self.frequency), ("angle", &self.angle)] {
            if !typed.trim().is_empty() {
                let whole = |n: f64| n.fract() == 0.0 && n.abs() < 1.0e9;
                let value = number(typed).map_or_else(|| json!(typed), |n| if whole(n) { json!(n as i64) } else { json!(n) });
                out.insert(key.into(), value);
            }
        }
        if out.is_empty() {
            return None;
        }
        out.insert("ink".into(), json!(self.ink));
        Some(Value::Object(out))
    }

    /// Without the numbers `file.print` refuses.
    fn usable(mut self) -> Self {
        if !frequency_fits(&self.frequency) {
            self.frequency.clear();
        }
        if !angle_fits(&self.angle) {
            self.angle.clear();
        }
        self
    }

    /// Whether it is about `ink` of `list`: by name, or a process ink in any case unless a spot has that name.
    fn is_for(&self, ink: &Ink, list: &[Ink]) -> bool {
        self.ink == ink.name
            || (ink.kind == "process" && self.ink.eq_ignore_ascii_case(&ink.name) && !list.iter().any(|other| other.name == self.ink))
    }
}

/// `typed` as a finite number, with a decimal point or comma.
fn number(typed: &str) -> Option<f64> {
    typed.trim().replace(',', ".").parse().ok().filter(|n: &f64| n.is_finite())
}

fn entries(inks: Option<&Value>) -> Vec<Entry> {
    inks.and_then(Value::as_array).into_iter().flatten().map(Entry::read).collect()
}

fn to_json(entries: &[Entry]) -> Value {
    entries.iter().filter_map(Entry::json).collect()
}

/// What the job sets for `ink` of `list`, added when it sets nothing yet.
fn entry_for<'a>(entries: &'a mut Vec<Entry>, ink: &Ink, list: &[Ink]) -> &'a mut Entry {
    let at = entries.iter().position(|entry| entry.is_for(ink, list)).unwrap_or_else(|| {
        entries.push(Entry { ink: ink.name.clone(), ..Entry::default() });
        entries.len() - 1
    });
    &mut entries[at]
}

/// What `entries` set for `ink` of `list`, as its row shows it.
fn shown_for<'a>(entries: &'a [Entry], ink: &Ink, list: &[Ink]) -> Option<&'a Entry> {
    entries.iter().find(|entry| entry.is_for(ink, list))
}

/// The inks with a plate of their own.
fn list(d: &Dialog) -> Vec<Ink> {
    let inks: Vec<Ink> = d.fields.get(LIST).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    inks.into_iter().filter(|ink| ink.plate.as_deref() == Some(ink.name.as_str())).collect()
}

fn mode(d: &Dialog) -> String {
    d.fields.get("colorMode").and_then(Value::as_str).filter(|mode| !mode.is_empty()).unwrap_or("unchanged").to_owned()
}

fn proof(d: &Dialog) -> bool {
    d.s("separationsOutput") == "proof"
}

/// Whether Flip and Negative apply: to grey pages and plates.
fn takes_film(d: &Dialog) -> bool {
    match mode(d).as_str() {
        "gray" => true,
        "separations" => !proof(d),
        _ => false,
    }
}

fn takes_overprint(d: &Dialog) -> bool {
    matches!(mode(d).as_str(), "gray" | "rgb" | "cmyk")
}

/// Whether every spot ink prints as process color whatever the job says: Composite CMYK has no plates of their own.
fn converts_all(d: &Dialog) -> bool {
    mode(d) == "cmyk" && !from_plates(d)
}

fn resolution(d: &Dialog) -> f64 {
    d.n("plateResolution").unwrap_or(DEFAULT_PRINT_PLATE_RESOLUTION)
}

/// Whether the pages are made from plates.
pub(super) fn from_plates(d: &Dialog) -> bool {
    mode(d) == "separations" || (takes_overprint(d) && d.b("simulateOverprint"))
}

/// The id of a preset in the Screening menu.
fn preset_id((lpi, dpi): (f64, f64)) -> String {
    format!("{lpi}/{dpi}")
}

/// The Screening menu's choice that the job's `entries` for `list` and its resolution amount to.
fn screening(entries: &[Entry], list: &[Ink], dpi: f64) -> String {
    let of = |ink: &Ink| entries.iter().find(|entry| entry.is_for(ink, list));
    let blank = |typed: &str| typed.trim().is_empty();
    if !list.iter().all(|ink| of(ink).is_none_or(|entry| blank(&entry.angle))) {
        return "custom".into();
    }
    if list.iter().all(|ink| of(ink).is_none_or(|entry| blank(&entry.frequency))) {
        return "default".into();
    }
    let every = |lpi: f64| list.iter().all(|ink| of(ink).and_then(|entry| number(&entry.frequency)) == Some(lpi));
    PRINT_SCREEN_PRESETS.into_iter().find(|&(lpi, preset_dpi)| preset_dpi == dpi && every(lpi)).map_or_else(|| "custom".into(), preset_id)
}

/// Sets the screens of every ink of `list` to the Screening menu's `picked`: a preset's frequency at the
/// inks' own angles, or the device's screens. Returns the preset's resolution.
fn pick_screening(entries: &mut Vec<Entry>, list: &[Ink], picked: &str) -> Option<f64> {
    let preset = PRINT_SCREEN_PRESETS.into_iter().find(|preset| preset_id(*preset) == picked);
    if preset.is_none() && picked != "default" {
        return None;
    }
    for ink in list {
        let entry = entry_for(entries, ink, list);
        entry.angle.clear();
        entry.frequency = preset.map(|(lpi, _)| lpi.to_string()).unwrap_or_default();
    }
    preset.map(|(_, dpi)| dpi)
}

/// Whether `picked` is a choice of the Screening menu; empty for none.
fn is_screening(picked: &str) -> bool {
    matches!(picked, "" | "default" | "custom") || PRINT_SCREEN_PRESETS.into_iter().any(|preset| preset_id(preset) == picked)
}

/// Makes the draft consistent before its rows or its parameters are made: reads the inks where the list
/// shows or a Screening choice waits for them, and gives them that choice. Returns what to say through
/// the polite live region.
pub(super) fn settle(app: &mut DesignApp, d: &mut Dialog) -> Option<String> {
    let separations = mode(d) == "separations";
    if proof(d) {
        d.fields.insert(ASKED_FOR_PROOF.into(), json!(true));
    }
    let document_all = super::document(app, d)?.doc.inks.all_to_process;
    // The document's setting shows until the job has one of its own.
    let own = d.fields.get("allSpotsToProcess").and_then(Value::as_bool).filter(|_| own_all(d));
    d.fields.insert(DOCUMENT_ALL.into(), json!(document_all));
    d.fields.insert("allSpotsToProcess".into(), json!(own.unwrap_or(document_all)));
    let picked = d.s("screening");
    if !separations || !is_screening(&picked) {
        return None;
    }
    // The first time, any choice but the default was made for the draft.
    let waits = d.fields.get(SCREENING_SHOWN).map_or(!matches!(picked.as_str(), "" | "default"), |shown| *shown != json!(picked));
    if !waits && d.s("section") != super::output::SECTION.id {
        return None;
    }
    let listed = app.session.execute("file.printInks", &json!({"allSpotsToProcess": d.b("allSpotsToProcess")})).ok()?;
    let before = d.fields.contains_key(LIST).then(|| list(d));
    d.fields.insert(LIST.into(), listed["inks"].clone());
    let (now, mut own) = (list(d), entries(d.fields.get("inks")));
    if waits && picked != screening(&own, &now, resolution(d)) {
        if let Some(dpi) = pick_screening(&mut own, &now, &picked) {
            d.fields.insert("plateResolution".into(), json!(dpi));
        }
        d.fields.insert("inks".into(), to_json(&own));
    }
    let shown = screening(&own, &now, resolution(d));
    d.fields.insert("screening".into(), json!(shown));
    d.fields.insert(SCREENING_SHOWN.into(), json!(shown));
    let names = |list: &[Ink]| list.iter().map(|ink| ink.name.clone()).collect::<Vec<_>>();
    if before.is_none_or(|before| names(&before) == names(&now)) {
        return None;
    }
    let print = now.iter().filter(|ink| own.iter().find(|entry| entry.is_for(ink, &now)).and_then(|entry| entry.print).unwrap_or(ink.print)).count();
    Some(tr(&app.ui.language, "Ink list updated: {count} inks print").replace("{count}", &print.to_string()))
}

pub(super) fn rows(lang: &str, d: &Dialog) -> Vec<Param> {
    let text = |s: &str| tr(lang, s).to_owned();
    let (least, most) = (*PRINT_PLATE_RESOLUTIONS.start(), *PRINT_PLATE_RESOLUTIONS.end());
    let resolution =
        Param::new("plateResolution", text("Resolution (dpi):"), ParamKind::number(Some(least), Some(most), DEFAULT_PRINT_PLATE_RESOLUTION, 1.0, 0));
    // Every control is always listed, dimmed where the color mode has no use for it. Only the ink list isn't: reading it reads
    // the placed PDFs.
    let plates = mode(d) == "separations";
    let mut rows = Vec::new();
    // Only a script or the document's settings ask for a proof: the choice is there to go back to plates.
    if plates && d.b(ASKED_FOR_PROOF) {
        rows.push(Param::new("separationsOutput", text("Output:"), choice(lang, &OUTPUTS, ParamKind::radio)));
    }
    rows.push(if plates {
        resolution
    } else if takes_overprint(d) {
        resolution.enabled_when("simulateOverprint", true)
    } else {
        resolution.disabled()
    });
    rows.push(screening_row(lang, d));
    if plates {
        rows.push(inks_row(lang, d));
    }
    let all = Param::new("allSpotsToProcess", text("Convert All Spots to Process"), ParamKind::bool(false));
    rows.push(if converts_all(d) { all.disabled() } else { all });
    rows.push(Param::content_line("inkManager", text("The Ink Manager changes the document's inks.")).action(INK_MANAGER, text("Ink Manager…")));
    let film = [
        Param::new("flip", text("Flip:"), choice(lang, &FLIPS, ParamKind::choice)),
        Param::new("negative", text("Negative"), ParamKind::bool(false)),
    ];
    if takes_film(d) {
        rows.extend(film);
        rows.push(Param::content_line("film", film_line(lang, d)));
    } else {
        rows.extend(film.map(Param::disabled));
        if plates {
            rows.push(Param::content_line("filmNote", text("Flip and Negative apply to plates, not to a proof.")));
        }
    }
    let overprint = Param::new("simulateOverprint", text("Simulate Overprint"), ParamKind::bool(false));
    if takes_overprint(d) {
        rows.push(overprint);
    } else {
        rows.push(overprint.disabled());
        if !plates {
            rows.push(Param::content_line("overprintNote", text("Choose a composite color first to simulate overprint.")));
        }
    }
    rows
}

/// How the film reads, in one line.
fn film_line(lang: &str, d: &Dialog) -> String {
    let reading = match d.s("flip").as_str() {
        "horizontal" => "wrong reading (mirrored)",
        "vertical" => "upside down",
        "both" => "right reading with the emulsion facing away",
        _ => "right reading with the emulsion facing you",
    };
    let polarity = if d.b("negative") { "negative" } else { "positive" };
    tr(lang, "Film: {reading}, {polarity}").replace("{reading}", tr(lang, reading)).replace("{polarity}", tr(lang, polarity))
}

fn screening_row(lang: &str, d: &Dialog) -> Param {
    let mut options = vec![("default".to_owned(), Label::from(tr(lang, "Default").to_owned()))];
    for preset in PRINT_SCREEN_PRESETS {
        let label = tr(lang, "{lpi} lpi / {dpi} dpi").replace("{lpi}", &preset.0.to_string()).replace("{dpi}", &preset.1.to_string());
        options.push((preset_id(preset), label.into()));
    }
    // Listed only while it says what the inks have: picking it would change nothing.
    if d.s("screening") == "custom" {
        options.push(("custom".to_owned(), tr(lang, "Custom").to_owned().into()));
    }
    let row = Param::new("screening", tr(lang, "Screening:").to_owned(), ParamKind::choice(options, Some("default".to_owned())));
    if mode(d) != "separations" || proof(d) { row.disabled() } else { row }
}

/// The list's columns.
mod columns {
    use craft_behavior::ColumnKey;

    pub(super) const PRINT: ColumnKey = ColumnKey::new("print");
    pub(super) const NAME: ColumnKey = ColumnKey::new("name");
    pub(super) const FREQUENCY: ColumnKey = ColumnKey::new("frequency");
    pub(super) const ANGLE: ColumnKey = ColumnKey::new("angle");
}

/// The list as the table's source: rows named by their inks, with the job's print toggles.
struct Rows(Vec<(String, bool)>);

impl craft_behavior::DisplayOrder<usize> for Rows {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn key(&self, at: usize) -> usize {
        at
    }
    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }
    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        self.0.get(at).map(|(name, _)| std::borrow::Cow::Borrowed(name.as_str()))
    }
}

impl craft_behavior::ItemSource<usize> for Rows {
    fn toggled(&self, at: usize, column: &craft_behavior::ColumnKey) -> bool {
        *column == columns::PRINT && self.0.get(at).is_some_and(|(_, print)| *print)
    }
}

/// The key of the list's row.
pub(super) const INKS: &str = "inks";

/// The draft field with the selected row of the list.
const SELECTED: &str = "inkSelected";

fn inks_row(lang: &str, d: &Dialog) -> Param {
    let (lang, list, proof) = (lang.to_owned(), list(d), proof(d));
    Param::custom(INKS, tr(&lang, "Inks").to_owned(), move |ui, fields, context| {
        let mut own = match fields.get("inks") {
            Some(FieldValue::Json(inks)) => entries(Some(inks)),
            _ => Vec::new(),
        };
        let before = own.clone();
        let (response, entered) = ink_table(&lang, ui, fields, &list, &mut own, proof);
        // Only a number that a row shows: nothing would say why another one turns Print off.
        let mut rows = list.iter().filter_map(|ink| shown_for(&own, ink, &list));
        let unparsed = !proof && rows.any(|entry| !frequency_fits(&entry.frequency) || !angle_fits(&entry.angle));
        context.unparsed(unparsed);
        if entered && !unparsed {
            context.request_action(PRINT_NOW);
        }
        if own != before {
            fields.set("inks", FieldValue::Json(to_json(&own)));
        }
        response
    })
    .companions([SELECTED])
    .full_width()
}

fn frequency_fits(typed: &str) -> bool {
    typed.trim().is_empty() || number(typed).is_some_and(|lpi| PRINT_SCREEN_FREQUENCIES.contains(&lpi))
}

fn angle_fits(typed: &str) -> bool {
    typed.trim().is_empty() || number(typed).is_some()
}

/// The ink list: a print toggle, the name, and the screen's frequency and angle, whose fields
/// show the document's values until something is typed. The table is one Tab stop: Up and Down move
/// between inks, Space flips the selected one's toggle, Right moves into its fields, and Enter on a row, the
/// second value, means Print as elsewhere in the dialog.
fn ink_table(lang: &str, ui: &mut egui::Ui, fields: &mut DialogFields, list: &[Ink], own: &mut Vec<Entry>, proof: bool) -> (egui::Response, bool) {
    use columns::{ANGLE, FREQUENCY, NAME, PRINT};
    use craft_behavior::{ColumnWidth, Selection, SelectionChange};
    use craft_ui_widgets::contract::{
        Bind, CollectionEvent, ColumnKind, ColumnSpec, Props as _, SelectMode, ShowCollection as _, Sizing, SpaceAction, ToggleColumn, Validity,
    };
    use craft_ui_widgets::list::{ListRow, ToggleCell, ToggleState};
    use craft_ui_widgets::runtime::env::Message;
    use craft_ui_widgets::table::Table;
    use craft_ui_widgets::text::TextField;
    use std::cell::RefCell;

    fn verdict(fits: bool, message: &str) -> Validity<String> {
        if fits { Validity::Ok } else { Validity::Error(Message::new(message.to_owned())) }
    }

    let text = |s: &str| tr(lang, s).to_owned();
    let columns = vec![
        // The toggle cells are no focus stops, so Space on the row is their keyboard path.
        ColumnSpec::new(PRINT, text("Print"), ColumnWidth::Content).kind(ColumnKind::Toggle(ToggleColumn::sweepable())),
        ColumnSpec::new(NAME, text("Name"), ColumnWidth::fill(1.0)),
        ColumnSpec::new(FREQUENCY, text("Frequency (lpi)"), ColumnWidth::Content),
        ColumnSpec::new(ANGLE, text("Angle (°)"), ColumnWidth::Content),
    ];
    // Each ink with what the job sets for it.
    let shown: Vec<(&Ink, Entry)> = list.iter().map(|ink| (ink, shown_for(own, ink, list).cloned().unwrap_or_default())).collect();
    let rows = Rows(shown.iter().map(|(ink, entry)| (ink.name.clone(), entry.print.unwrap_or(ink.print))).collect());
    let selected = fields.int(SELECTED).and_then(|at| usize::try_from(at).ok()).unwrap_or(0).min(list.len().saturating_sub(1));
    let (print_name, frequency_name, angle_name) = (text("Print plate: {row}"), text("Frequency: {ink}"), text("Angle: {ink}"));
    let (range, no_number) = (text("10 to 400"), text("Enter a number of degrees"));
    // (ink, its angle rather than its frequency, the text)
    let typed: RefCell<Vec<(usize, bool, String)>> = RefCell::new(Vec::new());
    let field = |at: usize, name: &str, value: &str, placeholder: String, message: &str, check: fn(&String, &String) -> Validity<String>| {
        TextField::new(name.replace("{ink}", &list[at].name), Bind::given(value.to_owned()).check_with(message.to_owned(), check))
            .placeholder(placeholder)
            .width_chars(NUMBER_CHARS)
            .enabled(!proof)
            // Enter commits the field; outside a field it means Print.
            .submits()
    };
    let out = Table::<usize>::new(text("Inks"), columns)
        .id_salt("print_inks")
        .select(SelectMode::Single)
        // As a key of the Print column, Space would also be taken from the row's fields.
        .space(SpaceAction::ToggleCell)
        .min_rows(1)
        .max_rows(ROWS_SHOWN)
        .sizing(Sizing::FillWidth)
        .selection(Bind::given(Selection::single(selected)))
        .show_items(ui, &rows, &mut |key, icx| {
            let at = *key;
            let (ink, entry) = &shown[at];
            let default = ink.frequency.map_or_else(|| "—".to_owned(), |lpi| lpi.to_string());
            let frequency = field(at, &frequency_name, &entry.frequency, default, &range, |message, typed| verdict(frequency_fits(typed), message))
                .id_salt(("print_ink_frequency", at));
            let angle = field(at, &angle_name, &entry.angle, ink.angle.to_string(), &no_number, |message, typed| verdict(angle_fits(typed), message))
                .id_salt(("print_ink_angle", at));
            let note = |before: String, is_angle: bool| {
                let typed = &typed;
                move |events: &craft_behavior::EditEvents<String>| {
                    let mut text = before.clone();
                    for event in events {
                        event.apply(&mut text);
                    }
                    if text != before {
                        typed.borrow_mut().push((at, is_angle, text));
                    }
                }
            };
            let (typed_frequency, typed_angle) = (note(entry.frequency.clone(), false), note(entry.angle.clone(), true));
            ListRow::new(ink.name.clone())
                .cells(icx.cells())
                .toggle(ToggleCell::check(PRINT, ToggleState::of(entry.print.unwrap_or(ink.print)), print_name.clone()))
                .cell_field(FREQUENCY, frequency, move |out| typed_frequency(&out.events))
                .cell_field(ANGLE, angle, move |out| typed_angle(&out.events))
        });
    for (at, is_angle, text) in typed.into_inner() {
        let entry = entry_for(own, &list[at], list);
        *(if is_angle { &mut entry.angle } else { &mut entry.frequency }) = text;
    }
    let mut entered = false;
    for event in out.events {
        match event {
            CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => {
                if let Some(at) = keys.last().copied().filter(|at| *at < list.len()) {
                    fields.set(SELECTED, FieldValue::Int(at as i64));
                }
            }
            CollectionEvent::Toggle(edit) => {
                if let Some(cell) = edit.landed().filter(|cell| cell.column == PRINT)
                    && let Some(ink) = list.get(cell.key)
                {
                    // The document's own setting needs no entry.
                    entry_for(own, ink, list).print = (cell.on != ink.print).then_some(cell.on);
                }
            }
            CollectionEvent::Activate(_) if out.activation_clicks == 0 => entered = true,
            _ => {}
        }
    }
    (out.response, entered)
}

pub(super) fn seed(d: &mut Dialog, p: &Value) {
    for key in KEYS {
        seed_field(d, p, key);
    }
    if p.get("allSpotsToProcess").is_some_and(Value::is_boolean) {
        d.fields.insert(OWN_ALL.into(), json!(true));
    }
}

/// Whether All Spots to Process is the job's own choice, not the document's.
fn own_all(d: &Dialog) -> bool {
    d.b(OWN_ALL) || d.fields.get("allSpotsToProcess") != d.fields.get(DOCUMENT_ALL)
}

/// The draft's entries, without those its list hides: the row of an ink shows the first of several.
fn shown_entries(d: &Dialog, list: &[Ink]) -> Vec<Entry> {
    let own = entries(d.fields.get("inks"));
    let hidden = |entry: &Entry| {
        let shown = list.iter().find(|ink| entry.is_for(ink, list)).and_then(|ink| shown_for(&own, ink, list));
        shown.is_some_and(|shown| !std::ptr::eq(shown, entry))
    };
    own.iter().filter(|entry| !hidden(entry)).cloned().collect()
}

/// What the job sets for its inks: nothing where no plates are made, and no screens for a proof, which
/// has none. An unusable number for an ink that isn't in the list is left out: no field shows it.
fn job_inks(d: &Dialog) -> Value {
    if mode(d) != "separations" {
        return json!([]);
    }
    let (list, listed) = (list(d), d.fields.contains_key(LIST));
    let own = shown_entries(d, &list).into_iter().map(|entry| {
        if proof(d) {
            Entry { frequency: String::new(), angle: String::new(), ..entry }
        } else if listed && !list.iter().any(|ink| entry.is_for(ink, &list)) {
            entry.usable()
        } else {
            entry
        }
    });
    to_json(&own.collect::<Vec<_>>())
}

/// Adds to `settings`, which are to be stored with the document, what the job leaves out because it has
/// no use for it now: what is set for its inks.
pub(super) fn stored(d: &Dialog, settings: &mut Value) {
    let own: Vec<Entry> = shown_entries(d, &list(d)).into_iter().map(Entry::usable).collect();
    let own = to_json(&own);
    if own.as_array().is_some_and(|own| !own.is_empty()) {
        settings["inks"] = own;
    }
}

pub(super) fn params(d: &Dialog, p: &mut Value) {
    p["plateResolution"] = print_choice(d, "plateResolution", json!(DEFAULT_PRINT_PLATE_RESOLUTION));
    p["separationsOutput"] = print_choice(d, "separationsOutput", json!("plates"));
    let inks = job_inks(d);
    if inks.as_array().is_some_and(|inks| !inks.is_empty()) {
        p["inks"] = inks;
    }
    if let Some(all) = d.fields.get("allSpotsToProcess").filter(|all| all.is_boolean() && own_all(d)) {
        p["allSpotsToProcess"] = all.clone();
    }
    if takes_film(d) {
        p["flip"] = print_choice(d, "flip", json!("none"));
        p["negative"] = json!(d.b("negative"));
    }
    if takes_overprint(d) {
        p["simulateOverprint"] = json!(d.b("simulateOverprint"));
    }
}

/// Why these settings can't print, with the color mode and Print as Bitmap.
pub(super) fn check(d: &Dialog) -> Option<String> {
    if mode(d) == "separations" && !is_screening(&d.s("screening")) {
        return Some("Choose one of the Screening menu's settings.".to_owned());
    }
    let mut job = json!({"colorMode": mode(d), "asBitmap": d.b("asBitmap")});
    params(d, &mut job);
    check_print_separations(&job).err().map(|e| e.to_string())
}

/// What to say through the polite live region when an edit turned `before` into `after`: which rows came
/// or stopped applying away from the control edited.
pub(super) fn announcement(lang: &str, before: &Dialog, after: &Dialog) -> Option<String> {
    let said = match (mode(before) == mode(after), proof(before), proof(after)) {
        (false, ..) if mode(after) == "separations" => "Separations settings available",
        (true, false, true) if mode(after) == "separations" => "Screening, Flip and Negative unavailable: a proof shows the plates together",
        (true, true, false) if mode(after) == "separations" => "Screening, Flip and Negative available",
        _ => return None,
    };
    Some(tr(lang, said).to_owned())
}

/// The Ink Manager… button: the Ink Manager takes this dialog's place and gives it back when it closes.
pub(super) fn action(app: &mut DesignApp, d: &mut Dialog, id: &str) {
    if id != INK_MANAGER {
        return;
    }
    match crate::ink_manager::open(app) {
        Ok(_) => {
            if let Some(manager) = app.ui.dialog.as_mut() {
                manager.held = Some(Box::new(d.clone()));
            }
        }
        Err(why) => super::say(d, why),
    }
}
