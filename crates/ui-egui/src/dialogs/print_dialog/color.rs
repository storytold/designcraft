//! The Print dialog's colour settings: the Color and Text As Black rows of Output, and the Color
//! Management section.
//!
//! The dialog's fields: `colorMode`, `textAsBlack`, `colorHandling` (`app` or `printer`),
//! `printerProfile` (the profile Composite CMYK prints into; empty: the document's), `preserveRgb`
//! and `preserveCmyk`. A profile stays in its field while the chosen mode has no use for it, and
//! comes back with the mode; the job's parameters carry it only where it applies.

use craft_ui::patterns::form_dialogs::{Param, ParamKind};
use craft_ui::runtime::env::Label;
use designcraft_color::cms::{self, ProfileKind};
use designcraft_engine::cmd::{
    DOCUMENT_CMYK, PRINT_DOUBLE_CONVERSION, PdfStandard, PrintPageColors, PrintPictures, PrintSentColors, check_print_colors, print_sent_colors,
};
use serde_json::{Map, Value, json};

use super::host::choice;
use super::{SectionSpec, print_choice, separations};
use crate::DesignApp;
use crate::dialogs::Dialog;
use crate::i18n::tr;

pub(super) const SECTION: SectionSpec =
    SectionSpec { keys: &["colorManagement"], seed, params, check, announcement, ..SectionSpec::new("colorManagement", "Color Management", rows) };

const MODES: [(&str, &str); 5] = [
    ("unchanged", "Composite Leave Unchanged"),
    ("gray", "Composite Gray"),
    ("rgb", "Composite RGB"),
    ("cmyk", "Composite CMYK"),
    ("separations", "Separations"),
];
const HANDLING: [(&str, &str); 2] = [("app", "Let DesignCraft Determine Colors"), ("printer", "Let Printer Determine Colors")];

/// Why the printer can't determine the colours while the PDF standard or the stored output settings convert them.
const SETTINGS_CONVERT: &str =
    "These PDF settings convert the colors, so the printer can't determine them. Pick Composite RGB or Composite CMYK instead.";

fn line(lang: &str, key: &str, text: &str) -> Param {
    Param::content_line(key, tr(lang, text).to_owned())
}

/// The field `key` of a choice, `default` when it is unset or no text.
fn chosen(d: &Dialog, key: &str, default: &'static str) -> String {
    d.fields.get(key).and_then(Value::as_str).filter(|v| !v.is_empty()).unwrap_or(default).to_owned()
}

fn mode(d: &Dialog) -> String {
    chosen(d, "colorMode", "unchanged")
}

/// Turns the older `grayscale`, which the control channel may give, into the color mode, so the Color row shows it and
/// can change it: true is Composite Gray, and false only takes gray away.
pub(super) fn adopt_grayscale(d: &mut Dialog) {
    let mode = match d.fields.remove("grayscale").and_then(|given| given.as_bool()) {
        Some(true) => "gray",
        Some(false) if mode(d) == "gray" => "unchanged",
        _ => return,
    };
    d.fields.insert("colorMode".into(), json!(mode));
}

/// The mode the PDF standard rules out, with the reason as the pane says it.
fn ruled_out(d: &Dialog) -> Option<(&'static str, &'static str)> {
    match PdfStandard::parse(&d.s("standard"))? {
        PdfStandard::PdfA2b => Some(("cmyk", "Composite CMYK is unavailable: PDF/A files are RGB.")),
        PdfStandard::PdfX4 | PdfStandard::PdfX1a => Some(("rgb", "Composite RGB is unavailable: PDF/X files are CMYK.")),
        PdfStandard::None => None,
    }
}

/// The colour rows of the Output section.
pub(super) fn output_rows(app: &DesignApp, d: &Dialog) -> Vec<Param> {
    let lang = &app.ui.language;
    let mut color = Param::new("colorMode", tr(lang, "Color:").to_owned(), choice(lang, &MODES, ParamKind::choice));
    let ruled_out = ruled_out(d);
    if let Some((id, why)) = ruled_out {
        color = color.disabled_option(id, tr(lang, why).to_owned());
    }
    let black = Param::new("textAsBlack", tr(lang, "Text As Black").to_owned(), ParamKind::bool(false)).beside_previous();
    let mut rows = vec![color, black];
    if let Some((_, why)) = ruled_out.filter(|(_, why)| !super::refused_for(d, why)) {
        rows.push(line(lang, "colorModeNote", why));
    }
    let sent = sent(d);
    if sent.rules_printer_out() && sent.pictures.is_none() {
        let profile = match &sent.pages {
            PrintPageColors::Cmyk(name) if name != DOCUMENT_CMYK => name.as_str(),
            PrintPageColors::Cmyk(_) => tr(lang, "the document's CMYK"),
            _ => cms::SRGB,
        };
        let said = tr(lang, "With these PDF settings, the colors are written in {profile}.").replace("{profile}", profile);
        rows.push(Param::content_line("outputNote", said));
    }
    rows
}

/// The colour fields of the Output section from stored `params`. Settings stored with the older
/// `grayscale` open as Composite Gray.
pub(super) fn output_seed(d: &mut Dialog, params: &Value) {
    let old_gray = params.get("grayscale").and_then(Value::as_bool) == Some(true);
    if let Some(mode) = params.get("colorMode").and_then(Value::as_str).or(old_gray.then_some("gray")) {
        d.fields.insert("colorMode".into(), json!(mode));
    }
    if let Some(on) = params.get("textAsBlack").and_then(Value::as_bool) {
        d.fields.insert("textAsBlack".into(), json!(on));
    }
}

pub(super) fn output_params(d: &Dialog, params: &mut Value) {
    params["colorMode"] = print_choice(d, "colorMode", json!("unchanged"));
    params["textAsBlack"] = json!(d.b("textAsBlack"));
    // A conversion stored with the document gives way to a mode that converts: they are one choice. One into
    // RGB also gives way to pages made from plates, which need the document's inks.
    let to_rgb = params["output"]["destination"].as_str().is_some_and(|name| name.trim() == cms::SRGB);
    if (converts(d) || (to_rgb && separations::from_plates(d)))
        && let Some(output) = params.get_mut("output").and_then(Value::as_object_mut)
    {
        output.remove("conversion");
        output.remove("destination");
        if output.is_empty()
            && let Some(params) = params.as_object_mut()
        {
            params.remove("output");
        }
    }
}

/// Why the mode can't print with the chosen standard.
pub(super) fn output_check(d: &Dialog) -> Option<String> {
    let mode = mode(d);
    ruled_out(d).filter(|(id, _)| *id == mode).map(|(_, why)| why.to_owned())
}

/// What the job's file holds, with the settings stored with the document that have no control here.
fn sent(d: &Dialog) -> PrintSentColors {
    print_sent_colors(&super::print_params(d))
}

/// Whether the mode writes every colour as RGB or as CMYK.
fn converts(d: &Dialog) -> bool {
    matches!(mode(d).as_str(), "rgb" | "cmyk")
}

/// Whether the printer profile is a choice: DesignCraft converts, into CMYK.
fn takes_profile(d: &Dialog) -> bool {
    chosen(d, "colorHandling", "app") == "app" && mode(d) == "cmyk"
}

/// What the note says when the printer handles the colours: what the pages it gets are written as.
fn printer_note(sent: &PrintSentColors) -> &'static str {
    match (sent.pictures, &sent.pages) {
        (Some(PrintPictures::Gray | PrintPictures::Plates), _) => "DesignCraft sends the pages as gray pictures. The printer handles the rest.",
        (Some(PrintPictures::Rgb | PrintPictures::Proof), _) => "DesignCraft sends the pages as RGB pictures. The printer handles the rest.",
        (Some(PrintPictures::Cmyk), _) => "DesignCraft sends the pages as CMYK pictures. The printer handles the rest.",
        (None, PrintPageColors::Srgb) => "DesignCraft writes the pages in sRGB. The printer handles the rest.",
        (None, PrintPageColors::Cmyk(_)) => "DesignCraft writes the pages in the document's CMYK. The printer handles the rest.",
        (None, PrintPageColors::Document) => "The printer converts the colors; DesignCraft sends them unchanged.",
    }
}

/// What the pages are printed into. Composite RGB writes sRGB and nothing else. The other modes list the document's CMYK,
/// whose profile is `own`, and the CMYK profiles the colour settings know; a chosen one that isn't among them stays listed,
/// so the row shows what the job is refused for.
fn profile_row(lang: &str, d: &Dialog, own: Option<&str>) -> Param {
    let label = tr(lang, "Printer Profile:").to_owned();
    if mode(d) == "rgb" {
        let row = Param::read_only_text("printerProfileRgb", label, cms::SRGB.to_owned());
        return if chosen(d, "colorHandling", "app") == "app" { row } else { row.disabled() };
    }
    let document = tr(lang, DOCUMENT_CMYK);
    let document = own.map_or_else(|| document.to_owned(), |own| format!("{document} - {own}"));
    let known = cms::profiles();
    let picked = chosen(d, "printerProfile", "");
    // The control channel may give it by its name.
    let by_default = if picked == DOCUMENT_CMYK { picked.clone() } else { String::new() };
    let mut options = vec![(by_default, Label::from(document))];
    options.extend(known.iter().filter(|p| p.kind == ProfileKind::Cmyk).map(|p| (p.name.clone(), Label::from(p.name.clone()))));
    if !options.iter().any(|(name, _)| *name == picked) {
        let loaded = known.iter().any(|p| p.name == picked);
        let shown = if loaded { picked.clone() } else { tr(lang, "{name} (not loaded)").replace("{name}", &picked) };
        options.push((picked, Label::from(shown)));
    }
    let row = Param::new("printerProfile", label, ParamKind::choice(options, Some(String::new())));
    if takes_profile(d) { row } else { row.disabled() }
}

fn rows(app: &mut DesignApp, d: &Dialog) -> Vec<Param> {
    let lang = &app.ui.language;
    let (mode, by_app) = (mode(d), chosen(d, "colorHandling", "app") == "app");
    let own = super::document(app, d).map(|st| cms::for_document(&st.doc.color_profiles).settings().cmyk.clone());
    let sent = sent(d);
    let mut handling = Param::new("colorHandling", tr(lang, "Color Handling:").to_owned(), choice(lang, &HANDLING, ParamKind::choice));
    if sent.rules_printer_out() {
        handling = handling.disabled_option("printer", tr(lang, SETTINGS_CONVERT).to_owned());
    }
    let source = Param::read_only_text("printSource", tr(lang, "Print:").to_owned(), tr(lang, "Document").to_owned());
    let mut rows = vec![source, handling, profile_row(lang, d, own.as_deref())];
    if let Some(why) = unavailable(&mode, by_app) {
        rows.push(line(lang, "printerProfileNote", why));
    }
    for (key, label, of) in [("preserveRgb", "Preserve RGB Numbers", "rgb"), ("preserveCmyk", "Preserve CMYK Numbers", "cmyk")] {
        let row = Param::new(key, tr(lang, label).to_owned(), ParamKind::bool(false));
        rows.push(if by_app && mode == of { row } else { row.disabled() });
    }
    if by_app && matches!(mode.as_str(), "rgb" | "cmyk") {
        let why = if mode == "rgb" { "Preserve CMYK Numbers applies to Composite CMYK." } else { "Preserve RGB Numbers applies to Composite RGB." };
        rows.push(line(lang, "preserveNote", why));
    }
    if !by_app {
        let note = if sent.rules_printer_out() { SETTINGS_CONVERT } else { printer_note(&sent) };
        rows.extend((!super::refused_for(d, note)).then(|| line(lang, "colorNote", note)));
    } else if sent.converted() {
        rows.push(line(lang, "colorNote", PRINT_DOUBLE_CONVERSION));
    }
    rows
}

/// Why the printer profile and both preserve choices are disabled.
fn unavailable(mode: &str, by_app: bool) -> Option<&'static str> {
    if !by_app {
        Some("The printer determines the colors, so a printer profile and preserved numbers don't apply.")
    } else if !matches!(mode, "rgb" | "cmyk") {
        Some("Pick Composite RGB or Composite CMYK to use a printer profile.")
    } else {
        None
    }
}

/// What to say through the polite live region when an edit turned `before` into `after`: that the
/// printer profile became available or stopped being so, away from the control that changed.
fn announcement(lang: &str, before: &Dialog, after: &Dialog) -> Option<String> {
    let state = |d: &Dialog| (mode(d), chosen(d, "colorHandling", "app") == "app");
    let (old, new) = (state(before), state(after));
    if unavailable(&old.0, old.1) == unavailable(&new.0, new.1) {
        return None;
    }
    let Some(why) = unavailable(&new.0, new.1) else { return Some(tr(lang, "Printer Profile available").to_owned()) };
    if new.1 {
        let label = MODES.iter().find(|(id, _)| *id == new.0).map_or(new.0.as_str(), |(_, label)| tr(lang, label));
        return Some(tr(lang, "Printer Profile unavailable: color is {mode}").replace("{mode}", label));
    }
    Some(tr(lang, why).to_owned())
}

fn seed(d: &mut Dialog, params: &Value) {
    let Some(management) = params.get("colorManagement").and_then(Value::as_object) else { return };
    // The object says it all: a member it leaves out is at its default.
    for (key, field, default) in [
        ("handling", "colorHandling", json!("app")),
        ("profile", "printerProfile", json!("")),
        ("preserveRgb", "preserveRgb", json!(false)),
        ("preserveCmyk", "preserveCmyk", json!(false)),
    ] {
        let value = management.get(key).filter(|v| !v.is_null()).cloned().unwrap_or(default);
        // The mode's default, left blank or by its name.
        let by_default = |name: &str| name.trim().is_empty() || name == DOCUMENT_CMYK || name == cms::SRGB;
        let value = if key == "profile" && value.as_str().is_some_and(by_default) { json!("") } else { value };
        d.fields.insert(field.into(), value);
    }
}

/// The handling, and what applies with it: a profile only for the mode that prints into one of several.
fn params(d: &Dialog, params: &mut Value) {
    let handling = print_choice(d, "colorHandling", json!("app"));
    let mut management = Map::new();
    if handling == "app" {
        let profile = print_choice(d, "printerProfile", Value::Null);
        if takes_profile(d) && !profile.is_null() && profile != DOCUMENT_CMYK {
            management.insert("profile".into(), profile);
        }
        for key in ["preserveRgb", "preserveCmyk"] {
            if d.b(key) {
                management.insert(key.into(), json!(true));
            }
        }
    }
    management.insert("handling".into(), handling);
    params["colorManagement"] = Value::Object(management);
}

/// The engine's refusal of the job's colours, with the settings it carries without a control. Output's check comes first
/// and says what the standard rules out.
fn check(d: &Dialog) -> Option<String> {
    if sent(d).rules_printer_out() && chosen(d, "colorHandling", "app") != "app" {
        return Some(SETTINGS_CONVERT.to_owned());
    }
    check_print_colors(&super::print_params(d)).err().map(|e| e.to_string())
}
