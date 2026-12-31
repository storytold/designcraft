//! Print › Setup: the paper and how the pages go on it, and two-sided printing.
//!
//! The dialog's fields: `paperSize` (empty: the printer's default; `paper:` and the id of a named size; `printer:` and one of
//! the queue's own keys; `custom`, with `paperWidth`, `paperHeight`, `paperOffset`, `paperGap` and `paperTransverse`),
//! `orientation`, `position`, `scaling` with `scaleWidth`, `scaleHeight` and `constrain`, `tile` with `overlap`, `tileX` and
//! `tileY`, and `thumbnails` with `perSheet`. Scale To Fit, tiles and thumbnails exclude each other: choosing one turns the
//! others off, and the dialog says so.

use craft_ui::patterns::form_dialogs::{DialogFields, Param, ParamKind};
use craft_ui::runtime::env::Label;
use craft_ui_widgets::choice::Segmented;
use craft_ui_widgets::contract::{Bind, Entry, Props as _, Show as _};
use craft_ui_widgets::primitives::IconSpec;
use designcraft_doc::SpreadRef;
use designcraft_engine::cmd::{
    PRINT_SCALE_PERCENT, PRINT_THUMBNAILS_PER_SHEET, check_print_paper, print_paper_size, print_paper_sizes, print_tile_zero_point,
};
use designcraft_geom::format_measure;
use serde_json::{Value, json};

use super::host::choice;
use super::{SectionSpec, print_choice, print_params, seed_field};
use crate::DesignApp;
use crate::dialogs::Dialog;
use crate::i18n::tr;

pub(super) const SECTION: SectionSpec = SectionSpec {
    keys: &["media", "paper", "orientation", "position", "scaling", "scale", "tile", "tileZeroPoint", "thumbnails", "duplex"],
    seed,
    params,
    check,
    action,
    announcement,
    ..SectionSpec::new(ID, "Setup", rows)
};

/// The row button's action: asks for the paper sizes again.
#[cfg(unix)]
const RETRY: &str = "retryPapers";

pub(super) const ID: &str = "setup";

/// The draft's notes of the last layout: `file.printLayout`'s `fitPercent` and its number of sheets. The preview writes them.
pub(super) const FIT: &str = "_fitPercent";
pub(super) const SHEETS: &str = "_sheets";

/// The check box and the menu that stand for the draft's `tile`: whether pages are tiled, and how once they are. [`settle`]
/// sets them from it.
const TILED: &str = "tiled";
const TILE_MODE: &str = "tileMode";
pub(super) const TILE_ROWS: [&str; 2] = [TILED, TILE_MODE];

const CUSTOM: &str = "custom";
/// What stands before the id of a named size, and before a key of the queue's own, in `paperSize`.
const NAMED: &str = "paper:";
const PRINTERS: &str = "printer:";

/// The orientations with the icons of their buttons; Auto, which turns the paper to the page, has its name instead.
const ORIENTATIONS: [(&str, &str, Option<&str>); 5] = [
    ("auto", "Auto", None),
    ("portrait", "Portrait", Some("orient-portrait")),
    ("landscape", "Landscape", Some("orient-landscape")),
    ("reversePortrait", "Reverse Portrait", Some("orient-portrait-reverse")),
    ("reverseLandscape", "Reverse Landscape", Some("orient-landscape-reverse")),
];
const POSITIONS: [(&str, &str); 4] =
    [("center", "Centered"), ("topLeft", "Upper Left"), ("centerHorizontally", "Centered Horizontally"), ("centerVertically", "Centered Vertically")];
const TILES: [(&str, &str); 3] = [("auto", "Auto"), ("autoJustified", "Auto Justified"), ("manual", "Manual")];
const SIDES: [(&str, &str); 4] = [("default", "Printer default"), ("off", "One-sided"), ("longEdge", "Long edge"), ("shortEdge", "Short edge")];

/// How many characters wide a measure asks to be.
const MEASURE_CHARS: u16 = 8;

/// What Paper Size names.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::dialogs) enum PaperChoice {
    /// The printer's default paper.
    Printer,
    /// A paper of the queue's own, by its key.
    Media(String),
    /// A named size, by its id.
    Named(String),
    Custom,
}

pub(in crate::dialogs) fn paper_choice(d: &Dialog) -> PaperChoice {
    let text = |key: &str| d.fields.get(key).and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_owned);
    // The control channel may name the queue's paper itself, before the dialog has shown it.
    if let Some(media) = text("media") {
        return PaperChoice::Media(media);
    }
    let Some(size) = text("paperSize") else { return PaperChoice::Printer };
    if size == CUSTOM {
        PaperChoice::Custom
    } else if let Some(key) = size.strip_prefix(PRINTERS) {
        PaperChoice::Media(key.to_owned())
    } else {
        PaperChoice::Named(size.strip_prefix(NAMED).unwrap_or(&size).to_owned())
    }
}

/// Drops the paper that belongs to the printer the draft leaves.
pub(super) fn forget_media(d: &mut Dialog) {
    if matches!(paper_choice(d), PaperChoice::Media(_)) {
        d.fields.remove("media");
        d.fields.insert("paperSize".into(), json!(""));
    }
}

/// Moves what the control channel set to the fields the rows show, and settles settings that exclude each other.
pub(super) fn settle(d: &mut Dialog) {
    if let PaperChoice::Media(key) = paper_choice(d) {
        d.fields.insert("paperSize".into(), json!(format!("{PRINTERS}{key}")));
    }
    d.fields.remove("media");
    // The control channel may give what isn't set as false or as no text.
    for (key, off) in [("tile", "off"), ("orientation", "auto")] {
        if d.fields.get(key).is_some_and(|value| *value == json!(false) || *value == json!("")) {
            d.fields.insert(key.into(), json!(off));
        }
    }
    if d.b("thumbnails") {
        d.fields.insert("tile".into(), json!("off"));
        d.fields.insert("scaling".into(), json!("shrinkToFit"));
    } else if tiled(d) && d.s("scaling") == "shrinkToFit" {
        d.fields.insert("scaling".into(), json!("exact"));
    }
    let tile = d.s("tile");
    let on = !matches!(tile.as_str(), "" | "off");
    d.fields.insert(TILED.into(), json!(on));
    if on {
        d.fields.insert(TILE_MODE.into(), json!(tile));
    } else if d.s(TILE_MODE).is_empty() {
        d.fields.insert(TILE_MODE.into(), json!("auto"));
    }
}

/// Drops a paper of the queue's own once the queue has answered that it doesn't have it, and returns it.
#[cfg(unix)]
pub(super) fn settle_media(d: &mut Dialog) -> Option<String> {
    let PaperChoice::Media(key) = paper_choice(d) else { return None };
    if !d.print_queue.lacks_paper(&key) {
        return None;
    }
    forget_media(d);
    Some(key)
}

fn tiled(d: &Dialog) -> bool {
    matches!(d.s("tile").as_str(), "auto" | "autoJustified" | "manual")
}

/// The paper sizes of the chosen queue as (key, label); none while it hasn't answered, and off CUPS.
#[cfg(unix)]
pub(super) fn papers(d: &Dialog) -> &[(String, String)] {
    d.print_queue.papers()
}

#[cfg(not(unix))]
pub(super) fn papers(_: &Dialog) -> &[(String, String)] {
    &[]
}

fn on(fields: &DialogFields, key: &str) -> bool {
    fields.bool(key) == Some(true)
}

/// Tiles need a scale and leave no room for thumbnails.
fn tile_changed(fields: &mut DialogFields) {
    let mode = fields.text(TILE_MODE).unwrap_or("auto").to_owned();
    fields.set("tile", if on(fields, TILED) { mode } else { "off".to_owned() });
    if fields.text("tile").is_some_and(|mode| mode != "off") {
        fields.set("scaling", "exact");
        fields.set("thumbnails", false);
    }
}

fn thumbnails_changed(fields: &mut DialogFields) {
    if on(fields, "thumbnails") {
        fields.set("scaling", "shrinkToFit");
        fields.set("tile", "off");
    }
}

fn scaling_changed(fields: &mut DialogFields) {
    if fields.text("scaling") == Some("exact") {
        fields.set("thumbnails", false);
    } else {
        fields.set("tile", "off");
    }
}

fn width_changed(fields: &mut DialogFields) {
    if on(fields, "constrain")
        && let Some(width) = fields.number("scaleWidth")
    {
        fields.set("scaleHeight", width);
    }
}

fn height_changed(fields: &mut DialogFields) {
    if on(fields, "constrain")
        && let Some(height) = fields.number("scaleHeight")
    {
        fields.set("scaleWidth", height);
    }
}

/// The paper and how the sheet stands. The rows of a custom paper are always there; those of a named one show its size.
fn paper_rows(d: &Dialog, lang: &str) -> Vec<Param> {
    let text = |s: &str| tr(lang, s).to_owned();
    let mut options: Vec<(String, Label)> = vec![(String::new(), text("Printer default").into())];
    options.extend(print_paper_sizes().into_iter().map(|(id, name)| (format!("{NAMED}{id}"), text(name).into())));
    let own = options.len();
    let of_printer = |label: &str| text("Printer: {paper}").replace("{paper}", label);
    options.extend(papers(d).iter().map(|(key, label)| (format!("{PRINTERS}{key}"), of_printer(label).into())));
    // The chosen one shows also before the queue has said what it offers.
    if let PaperChoice::Media(key) = paper_choice(d)
        && !papers(d).iter().any(|(offered, _)| *offered == key)
    {
        options.push((format!("{PRINTERS}{key}"), of_printer(&key).into()));
    }
    let last = options.len();
    options.push((CUSTOM.to_owned(), text("Custom").into()));
    let mut rows = vec![Param::new("paperSize", text("Paper Size:"), ParamKind::choice(options, None)).separated_at(own).separated_at(last)];
    #[cfg(unix)]
    if d.print_queue.papers_failed() {
        rows.push(Param::content_line("papersFailed", text(crate::dialogs::print_controls::PAPERS_FAILED)).action(RETRY, text("Retry")));
    }
    let choice_now = paper_choice(d);
    let custom = choice_now == PaperChoice::Custom;
    let size = match &choice_now {
        PaperChoice::Named(id) => print_paper_size(id).map(|(_, width, height)| (width, height)),
        _ => None,
    };
    let side = |key: &str, label: &str, points: Option<f64>| {
        let row = Param::new(key, text(label), ParamKind::text("")).field_chars(MEASURE_CHARS);
        if custom {
            return row.hint(text("Auto"));
        }
        // What was typed for a custom paper stays with it.
        row.disabled().disabled_value(points.map(|points| format_measure(points, d.unit)).unwrap_or_default())
    };
    rows.push(side("paperWidth", "Width:", size.map(|(width, _)| width)));
    rows.push(side("paperHeight", "Height:", size.map(|(_, height)| height)));
    if custom {
        rows.push(Param::content_line("paperNote", text("Larger than the page, bleed, slug and marks")));
    }
    rows.push(orientation_row(lang));
    let measure = |key: &str, label: &str| Param::new(key, text(label), ParamKind::text("0 pt")).field_chars(MEASURE_CHARS);
    let feed =
        [measure("paperOffset", "Offset:"), measure("paperGap", "Gap:"), Param::new("paperTransverse", text("Transverse"), ParamKind::bool(false))];
    rows.extend(feed.map(|row| if custom { row } else { row.disabled() }));
    rows
}

/// The orientation as buttons, one of them picked.
fn orientation_row(lang: &str) -> Param {
    let label = tr(lang, "Orientation:").to_owned();
    let name = label.trim_end_matches(':').to_owned();
    let names = ORIENTATIONS.map(|(id, name, icon)| (id, tr(lang, name).to_owned(), icon));
    Param::custom("orientation", label, move |ui, fields, _| {
        let entries = names.clone().map(|(id, name, icon)| {
            let entry = Entry::new(id.to_owned(), name);
            if let Some(icon) = icon { entry.icon(IconSpec::svg(crate::icons::id(icon))) } else { entry }
        });
        let shown = fields.text("orientation").unwrap_or("auto").to_owned();
        let picked = Segmented::new(name.clone(), Bind::given(shown), &entries).id_salt("print_orientation").show(ui);
        if let Some(picked) = picked.events.committed() {
            fields.set("orientation", picked.clone());
        }
        picked.response
    })
    .opens_with("auto")
}

/// "Scale To Fit", with the percentage the pages come out at once it is known.
fn fit_label(d: &Dialog, lang: &str) -> String {
    let label = tr(lang, "Scale To Fit");
    let fit = d.fields.get(FIT).and_then(Value::as_array).filter(|_| d.s("scaling") != "exact");
    let Some([least, most]) = fit.map(Vec::as_slice) else { return label.to_owned() };
    let percent = |v: &Value| v.as_f64().unwrap_or_default().round().to_string();
    let (least, most) = (percent(least), percent(most));
    if least == most {
        return format!("{label} ({least}%)");
    }
    let varies = tr(lang, "varies {least}% to {most}%").replace("{least}", &least).replace("{most}", &most);
    format!("{label} ({varies})")
}

fn scale_rows(d: &Dialog, lang: &str) -> Vec<Param> {
    let text = |s: &str| tr(lang, s).to_owned();
    let scalings: Vec<(String, Label)> = vec![("exact".into(), text("Scale:").into()), ("shrinkToFit".into(), fit_label(d, lang).into())];
    let percent = |key: &str, label: &str| {
        let kind = ParamKind::number(Some(*PRINT_SCALE_PERCENT.start()), Some(*PRINT_SCALE_PERCENT.end()), 100.0, 1.0, 2);
        Param::new(key, text(label), kind).unit_label("%").under_option("exact").enabled_when("scaling", "exact")
    };
    vec![
        Param::new("scaling", text("Scaling:"), ParamKind::radio(scalings, Some("shrinkToFit".to_owned()))).on_change(scaling_changed),
        percent("scaleWidth", "Width:").on_change(width_changed),
        percent("scaleHeight", "Height:").on_change(height_changed),
        Param::new("constrain", text("Constrain Proportions"), ParamKind::bool(true))
            .under_option("exact")
            .enabled_when("scaling", "exact")
            .on_change(width_changed),
    ]
}

/// Why Page Position has no effect.
fn position_note(d: &Dialog) -> Option<&'static str> {
    if d.b("thumbnails") {
        Some("Thumbnails are placed in rows, so Page Position doesn't apply.")
    } else if tiled(d) {
        Some("Tiles start at the corner of the paper, so Page Position doesn't apply.")
    } else {
        (d.s("scaling") != "exact").then_some("Scale To Fit centers the pages, so Page Position doesn't apply.")
    }
}

fn tile_rows(app: &DesignApp, d: &Dialog, lang: &str) -> Vec<Param> {
    let text = |s: &str| tr(lang, s).to_owned();
    let mut rows = vec![
        Param::new(TILED, text("Tile"), ParamKind::bool(false)).on_change(tile_changed),
        Param::new(TILE_MODE, text("Tile:"), choice(lang, &TILES, ParamKind::choice))
            .hide_caption()
            .beside_previous()
            .enabled_when(TILED, true)
            .on_change(tile_changed),
    ];
    if d.s("tile") == "manual" {
        let zero = zero_point(app, d).map(|points| format_measure(points, d.unit));
        let [x, y] = zero.map(ParamKind::text);
        rows.extend([
            Param::new("tileX", text("Zero point X:"), x).field_chars(MEASURE_CHARS),
            Param::new("tileY", text("Zero point Y:"), y).field_chars(MEASURE_CHARS),
            Param::content_line("tileNote", text("Move the ruler's zero point on the page, or type the values here.")),
        ]);
    } else {
        let overlap = Param::new("overlap", text("Overlap:"), ParamKind::text("0 pt")).field_chars(MEASURE_CHARS);
        rows.push(overlap.enabled_when(TILED, true));
    }
    rows
}

/// Where the rulers have their zero on the page shown in the window, or on its spread when spreads print.
fn zero_point(app: &DesignApp, d: &Dialog) -> [f64; 2] {
    let Some(st) = super::document(app, d) else { return [0.0; 2] };
    // A parent page doesn't print: the first spread stands for it.
    let (spread, page) = match crate::canvas::current_spread_page(app) {
        Some((SpreadRef::Doc(spread), page)) => (spread, page),
        _ => (0, 0),
    };
    let on = st.doc.spreads.get(spread);
    let trim = on.and_then(|on| if d.b("spreads") { Some(on.bounds()) } else { on.pages.get(page).map(|page| page.bounds()) });
    trim.map_or([0.0; 2], |trim| print_tile_zero_point(&st.doc, spread, trim))
}

fn rows(app: &mut DesignApp, d: &Dialog) -> Vec<Param> {
    let lang = app.ui.language.as_str();
    let text = |s: &str| tr(lang, s).to_owned();
    let mut rows = paper_rows(d, lang);
    rows.extend(scale_rows(d, lang));
    let position = Param::new("position", text("Page Position:"), choice(lang, &POSITIONS, ParamKind::choice));
    match position_note(d) {
        Some(why) => rows.extend([position.disabled(), Param::content_line("positionNote", text(why))]),
        None => rows.push(position),
    }
    let counts = PRINT_THUMBNAILS_PER_SHEET.map(|count| (count.to_string(), Label::from(count.to_string())));
    let thumbnails = Param::new("thumbnails", text("Thumbnails"), ParamKind::bool(false)).on_change(thumbnails_changed);
    // Ticked before the color mode was chosen, they can still be turned off.
    let plates = d.s("colorMode") == "separations" && d.s("separationsOutput") != "proof";
    if plates && !d.b("thumbnails") {
        rows.extend([
            thumbnails.disabled(),
            Param::content_line("thumbnailsNote", text("Thumbnails can't be printed as separations: each plate needs a sheet of its own.")),
        ]);
    } else {
        rows.push(thumbnails);
    }
    rows.extend([Param::new("perSheet", text("Per Page:"), ParamKind::choice(counts.into(), Some("4".to_owned())))
        .beside_previous()
        .enabled_when("thumbnails", true)]);
    rows.extend(tile_rows(app, d, lang));
    if let Some(count) = d.fields.get(SHEETS).and_then(Value::as_u64) {
        rows.push(Param::content_line("sheetCount", sheet_count(lang, count)));
    }
    rows.push(Param::new("duplex", text("Two-sided:"), choice(lang, &SIDES, ParamKind::choice)));
    rows
}

fn sheet_count(lang: &str, count: u64) -> String {
    tr(lang, if count == 1 { "1 sheet" } else { "{count} sheets" }).replace("{count}", &count.to_string())
}

/// The draft's notes of the layout, to compare with later ones.
pub(super) fn layout_notes(d: &Dialog) -> [Option<Value>; 2] {
    [FIT, SHEETS].map(|key| d.fields.get(key).filter(|v| !v.is_null()).cloned())
}

/// What to say through the polite live region when the notes of the layout changed from `before` to those of `d`, while this
/// section shows them.
pub(super) fn layout_news(lang: &str, before: &[Option<Value>; 2], d: &Dialog) -> Option<String> {
    let [fit, sheets] = layout_notes(d);
    // Without a count there was no layout before, or there is none now.
    if d.s("section") != ID || before[1].is_none() || sheets.is_none() {
        return None;
    }
    let mut said = Vec::new();
    if fit != before[0] && fit.is_some() && d.s("scaling") != "exact" {
        said.push(fit_label(d, lang));
    }
    if sheets != before[1]
        && let Some(count) = d.fields.get(SHEETS).and_then(Value::as_u64)
    {
        said.push(sheet_count(lang, count));
    }
    (!said.is_empty()).then(|| said.join(". "))
}

/// Puts `points` into the measure field `key`, or its default when there are none.
fn seed_measure(d: &mut Dialog, key: &str, points: Option<f64>, default: &str) {
    match points {
        Some(points) => {
            d.set_measure(key, points);
        }
        None => {
            d.fields.insert(key.into(), json!(default));
        }
    }
}

#[cfg(unix)]
fn action(_: &mut DesignApp, d: &mut Dialog, id: &str) {
    if id == RETRY {
        d.print_queue.ask_papers_again();
    }
}

#[cfg(not(unix))]
fn action(_: &mut DesignApp, _: &mut Dialog, _: &str) {}

fn seed(d: &mut Dialog, p: &Value) {
    for key in ["orientation", "position", "scaling", "duplex"] {
        seed_field(d, p, key);
    }
    if let Some(paper) = p.get("paper").and_then(Value::as_object) {
        let size = match paper.get("size").and_then(Value::as_str) {
            None | Some("default") => String::new(),
            Some(CUSTOM) => CUSTOM.to_owned(),
            Some(id) => format!("{NAMED}{id}"),
        };
        d.fields.insert("paperSize".into(), json!(size));
        for (field, member, default) in
            [("paperWidth", "width", ""), ("paperHeight", "height", ""), ("paperOffset", "offset", "0 pt"), ("paperGap", "gap", "0 pt")]
        {
            seed_measure(d, field, paper.get(member).and_then(Value::as_f64), default);
        }
        d.fields.insert("paperTransverse".into(), json!(paper.get("transverse") == Some(&json!(true))));
    }
    let side = |name: &str| p.get("scale").and_then(|scale| scale.get(name)).filter(|v| v.is_number()).cloned().unwrap_or(json!(100));
    if p.get("scale").is_some_and(Value::is_object) || p.get("scaling").is_some_and(|v| v == "exact") {
        let (width, height) = (side("width"), side("height"));
        d.fields.insert("scaling".into(), json!("exact"));
        d.fields.insert("constrain".into(), json!(width.as_f64() == height.as_f64()));
        d.fields.insert("scaleWidth".into(), width);
        d.fields.insert("scaleHeight".into(), height);
    }
    if let Some(tile) = p.get("tile").and_then(Value::as_object) {
        d.fields.insert("tile".into(), tile.get("mode").filter(|v| v.is_string()).cloned().unwrap_or(json!("off")));
        seed_measure(d, "overlap", tile.get("overlap").and_then(Value::as_f64), "0 pt");
    }
    if let Some(count) = p.get("thumbnails").and_then(|thumbnails| thumbnails.get("perSheet")).and_then(Value::as_u64) {
        d.fields.insert("thumbnails".into(), json!(true));
        d.fields.insert("perSheet".into(), json!(count.to_string()));
    }
}

/// The measure `key` in points: nothing when it is left empty or says Auto, zero when it can't be read, which [`check`] says.
fn measure(d: &Dialog, key: &str) -> Option<f64> {
    (!automatic(d, key)).then(|| d.m(key).unwrap_or_default())
}

fn automatic(d: &Dialog, key: &str) -> bool {
    let text = d.fields.get(key).and_then(Value::as_str).map(str::trim);
    d.fields.get(key).is_none_or(Value::is_null) || text.is_some_and(|text| text.is_empty() || text.eq_ignore_ascii_case("auto"))
}

fn paper_params(d: &Dialog, p: &mut Value) {
    p["media"] = Value::Null;
    match paper_choice(d) {
        PaperChoice::Printer => {}
        PaperChoice::Media(key) => p["media"] = json!(key),
        PaperChoice::Named(id) => p["paper"] = json!({"size": id}),
        PaperChoice::Custom => {
            let mut paper = json!({"size": CUSTOM});
            for (member, field) in [("width", "paperWidth"), ("height", "paperHeight")] {
                if let Some(points) = measure(d, field) {
                    paper[member] = json!(points);
                }
            }
            for (member, field) in [("offset", "paperOffset"), ("gap", "paperGap")] {
                if let Some(points) = measure(d, field).filter(|points| *points != 0.0) {
                    paper[member] = json!(points);
                }
            }
            if d.b("paperTransverse") {
                paper["transverse"] = json!(true);
            }
            p["paper"] = paper;
        }
    }
}

fn params(d: &Dialog, p: &mut Value) {
    paper_params(d, p);
    p["duplex"] = print_choice(d, "duplex", json!("default"));
    for (key, default) in [("orientation", "auto"), ("position", "center")] {
        let chosen = print_choice(d, key, json!(default));
        if chosen != default {
            p[key] = chosen;
        }
    }
    if d.b("thumbnails") {
        p["scaling"] = json!("shrinkToFit");
        p["thumbnails"] = json!({"perSheet": d.n("perSheet").unwrap_or(4.0) as u64});
        return;
    }
    let tiled = tiled(d);
    let scaling = print_choice(d, "scaling", json!("shrinkToFit"));
    let (width, height) = (print_choice(d, "scaleWidth", json!(100)), print_choice(d, "scaleHeight", json!(100)));
    let full = |side: &Value| side.as_f64() == Some(100.0);
    if !tiled && scaling != "exact" {
        p["scaling"] = scaling;
    } else if full(&width) && full(&height) {
        p["scaling"] = json!("exact");
    } else {
        p["scale"] = json!({"width": width, "height": height});
    }
    let mode = print_choice(d, "tile", json!("off"));
    if mode == "manual" {
        p["tile"] = json!({"mode": mode});
        // Without the fields, the engine takes the rulers' zero of each page.
        if !automatic(d, "tileX") || !automatic(d, "tileY") {
            p["tileZeroPoint"] = json!([measure(d, "tileX").unwrap_or_default(), measure(d, "tileY").unwrap_or_default()]);
        }
    } else if mode != "off" {
        p["tile"] = json!({"mode": mode, "overlap": measure(d, "overlap").unwrap_or_default()});
    }
}

/// Why the paper, scale and tiles can't print: a measure that can't be read, or the engine's own refusal.
fn check(d: &Dialog) -> Option<String> {
    let unreadable = |key: &str| !automatic(d, key) && d.m(key).is_none();
    let (custom, mode) = (paper_choice(d) == PaperChoice::Custom, d.s("tile"));
    let used = [
        (custom, "paperWidth", "Enter the paper width as a measure, or leave it empty for Auto."),
        (custom, "paperHeight", "Enter the paper height as a measure, or leave it empty for Auto."),
        (custom, "paperOffset", "Enter the paper offset as a measure."),
        (custom, "paperGap", "Enter the paper gap as a measure."),
        (tiled(d) && mode != "manual", "overlap", "Enter the tile overlap as a measure."),
        (mode == "manual", "tileX", "Enter the zero point as measures."),
        (mode == "manual", "tileY", "Enter the zero point as measures."),
    ];
    if let Some((.., why)) = used.into_iter().find(|(used, key, _)| *used && unreadable(key)) {
        return Some(why.to_owned());
    }
    check_print_paper(&print_params(d)).err().map(|e| e.to_string())
}

/// What to say through the polite live region when an edit turned `before` into `after`: which choice turned another off.
fn announcement(lang: &str, before: &Dialog, after: &Dialog) -> Option<String> {
    let fitted = |d: &Dialog| d.s("scaling") != "exact";
    let said = if !before.b("thumbnails") && after.b("thumbnails") {
        if tiled(before) { "Tile turned off for thumbnails" } else { return None }
    } else if !tiled(before) && tiled(after) {
        match (before.b("thumbnails"), fitted(before)) {
            (true, _) => "Thumbnails turned off for tiling",
            (false, true) => "Scale To Fit turned off for tiling",
            (false, false) => return None,
        }
    } else if tiled(before) && !fitted(before) && fitted(after) {
        "Tile turned off for Scale To Fit"
    } else if before.b("thumbnails") && !after.b("thumbnails") && !fitted(after) {
        "Thumbnails turned off for Scale"
    } else {
        return None;
    };
    Some(tr(lang, said).to_owned())
}
