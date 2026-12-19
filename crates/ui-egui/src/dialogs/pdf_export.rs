//! The Export PDF dialog: the preset and the standard over a list of sections (General, Compression, Marks and Bleeds,
//! Output, Advanced, Summary) beside the section shown, and the presets the user saved. The form edits the draft's fields;
//! OK goes through the host's `confirm`, which reads them with [`settings_from`] and the parameter builders of the parent
//! module, so a script's draft and the window give the same `file.exportPdf` options.

use super::export_forms::{MERGE_LIFTED, MERGE_NOTE, choices, marks_fields, note};
use super::find_forms::picker;
use super::frame_forms::{captioned, check, field, measure, select, text, text_chars_named};
use super::framework::Form;
use super::{
    Bound, Dialog, PDF_COLOR_CONVERSIONS, PDF_EXPORT_PRESETS, PDF_IMAGE_CLASSES, apply_pdf_preset, book_export_range, keep_merge_options_off,
    pdf_images_error, pdf_preset_sets_standard,
};
use crate::state::PdfExportPreset;
use crate::{DesignApp, PdfExportSettings};
use craft_pdf::settings::{Choice, Downsample, ImageCodec, JpegQuality};
use craft_theme::variant::Tone;
use craft_ui_panels::sections::GroupBox;
use craft_ui_widgets::buttons::Button;
use craft_ui_widgets::contract::{Bind, Gap, LeastHeight, Politeness, Props as _, Show as _, ShowContainer as _, Sizing, announce};
use craft_ui_widgets::display::{Divider, Text};
use craft_ui_widgets::form::FieldGroup;
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::popover::Popover;
use craft_ui_widgets::text::TextField;
use designcraft_color::cms::{self, Intent, ProfileKind};
use designcraft_geom::{Unit, format_measure};
use egui::Ui;
use serde_json::{Map, Value, json};

/// Export PDF.
pub(crate) const PDF_EXPORT: Form = Form::new(form).width(760.0).footer(footer);

/// The sections, in the order of the list: id and caption.
const SECTIONS: [(&str, &str); 6] = [
    ("general", "General"),
    ("compression", "Compression"),
    ("marks", "Marks and Bleeds"),
    ("output", "Output"),
    ("advanced", "Advanced"),
    ("summary", "Summary"),
];

/// The least height of the section shown, so OK and Cancel stay where they are from section to section.
const SECTION_HEIGHT: f32 = 430.0;

/// How many characters wide a Compression resolution (ppi) asks to be.
const PPI_CHARS: u16 = 5;

/// The export's own bleed: the draft's fields in the order `file.exportPdf` takes them, and their captions with and
/// without facing pages.
const BLEED: [(&str, &str, &str); 4] = [
    ("bleedTop", "Top:", "Top:"),
    ("bleedBottom", "Bottom:", "Bottom:"),
    ("bleedInside", "Inside:", "Left:"),
    ("bleedOutside", "Outside:", "Right:"),
];

/// The widest bleed `file.exportPdf` takes, in points.
const MAX_BLEED: f64 = 1000.0;

/// Fields that are the window's own and not settings: changing them leaves the preset as it is.
const VIEW_FIELDS: [&str; 3] = ["section", PRESET_NAME, PRESET_POPOVER];
const PRESET_NAME: &str = "_presetName";
const PRESET_POPOVER: &str = "_presetPopover";

// ---------------------------------------------------------------------------------------------------------------------
// The draft

/// The draft's fields for `settings`, measures shown in `unit`.
pub(super) fn fields_of(settings: &PdfExportSettings, unit: Unit) -> Map<String, Value> {
    let mut d = Dialog { fields: Map::new(), ..Dialog::new("pdfExport", json!({})) };
    if let Ok(Value::Object(m)) = serde_json::to_value(settings) {
        d.fields = m;
    }
    d.fields.remove("bleedValues");
    for ((key, ..), v) in BLEED.iter().zip(settings.bleed_values) {
        d.set_measure_in(key, v, unit);
    }
    d.fields
}

/// The settings the draft stands for, as they are remembered and saved in a preset (pages and title are per job).
pub(super) fn settings_from(d: &Dialog) -> PdfExportSettings {
    PdfExportSettings {
        preset: d.s("preset"),
        standard: d.s("standard"),
        compress_images: false,
        color_downsample: d.s("colorDownsample"),
        color_ppi: d.s("colorPpi"),
        color_above: d.s("colorAbove"),
        color_compression: d.s("colorCompression"),
        color_quality: d.s("colorQuality"),
        gray_downsample: d.s("grayDownsample"),
        gray_ppi: d.s("grayPpi"),
        gray_above: d.s("grayAbove"),
        gray_compression: d.s("grayCompression"),
        gray_quality: d.s("grayQuality"),
        mono_downsample: d.s("monoDownsample"),
        mono_ppi: d.s("monoPpi"),
        mono_above: d.s("monoAbove"),
        color_conversion: d.s("colorConversion"),
        destination: d.s("destination"),
        rendering_intent: d.s("renderingIntent"),
        flatten: d.s("flatten"),
        flatten_chosen: true,
        spreads: d.b("spreads"),
        bleed: d.b("bleed"),
        // The document's bleed is the document's: only an own bleed is kept.
        bleed_values: if d.b("bleed") { [0.0; 4] } else { own_bleed(d) },
        slug: d.b("slug"),
        marks_crop: d.b("marksCrop"),
        marks_bleed: d.b("marksBleed"),
        marks_page_info: d.b("marksPageInfo"),
        marks_registration: d.b("marksRegistration"),
        marks_color_bars: d.b("marksColorBars"),
        marks_weight: d.s("marksWeight"),
        marks_offset: d.s("marksOffset"),
        tagged: d.b("tagged"),
    }
}

/// The export's own bleed in points; a field that is missing, empty or unreadable is none ([`bleed_error`] refuses an
/// unreadable one before an export).
fn own_bleed(d: &Dialog) -> [f64; 4] {
    BLEED.map(|(key, ..)| d.m(key).filter(|v| (0.0..=MAX_BLEED).contains(v)).unwrap_or(0.0))
}

/// The `bleed` option: true for the document's, the own amounts, or false when they are all nothing.
pub(super) fn bleed_param(d: &Dialog) -> Value {
    let own = own_bleed(d);
    if d.b("bleed") {
        json!(true)
    } else if own.iter().any(|v| *v > 0.0) {
        json!(own)
    } else {
        json!(false)
    }
}

/// Whether the bleed's sides are Inside and Outside: the document has facing pages, or the export is a book's, whose
/// documents may differ.
fn facing(app: &DesignApp, d: &Dialog) -> bool {
    d.b("book") || app.session.active().is_none_or(|st| st.doc.settings.facing_pages)
}

/// Why the own bleed can't be exported as it is.
fn bleed_error(app: &DesignApp, d: &Dialog) -> Option<String> {
    let lang = app.ui.language.as_str();
    let unreadable = |key: &str| {
        let empty = d.fields.get(key).is_none_or(|v| v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty()));
        !empty && !d.m(key).is_some_and(|v| (0.0..=MAX_BLEED).contains(&v))
    };
    let (_, inside, left) = BLEED.iter().find(|(key, ..)| !d.b("bleed") && unreadable(key))?;
    let caption = crate::i18n::tr(lang, if facing(app, d) { inside } else { left });
    let said = crate::i18n::tr(lang, "Enter the bleed as a measure from 0 to {most}.").replace("{most}", &format_measure(MAX_BLEED, d.unit));
    Some(format!("{} {said}", caption))
}

/// Why the draft can't be exported as it is, before a file is asked for.
pub(super) fn error(app: &DesignApp, d: &Dialog) -> Option<String> {
    let lang = app.ui.language.as_str();
    pdf_images_error(d, lang).or_else(|| bleed_error(app, d)).or_else(|| super::marks_error(d).map(|e| crate::i18n::tr(lang, &e).to_string()))
}

/// Whether an export with these settings uses a rendering intent: it converts into a CMYK destination, or it is PDF/X-1a,
/// whose RGB colours always become CMYK. PDF/A stays RGB.
pub(super) fn takes_intent(standard: &str, conversion: &str, destination: &str) -> bool {
    match standard {
        "x1a" => true,
        "a2b" => false,
        _ => !matches!(conversion, "" | "none") && destination.trim() != cms::SRGB,
    }
}

/// [`takes_intent`] of the draft.
fn uses_intent(d: &Dialog) -> bool {
    takes_intent(&d.s("standard"), &d.s("colorConversion"), &d.s("destination"))
}

/// Whether the draft converts colours into a CMYK destination.
fn to_cmyk(d: &Dialog) -> bool {
    converting(d) && d.s("destination").trim() != cms::SRGB
}

fn converting(d: &Dialog) -> bool {
    !matches!(d.s("colorConversion").as_str(), "" | "none")
}

// ---------------------------------------------------------------------------------------------------------------------
// Presets

/// Fills the draft from preset `name`: one the user saved, or a built-in one.
fn apply_preset(saved: &[PdfExportPreset], d: &mut Dialog, name: &str) {
    match saved.iter().find(|p| p.name == name) {
        Some(p) => {
            d.fields.extend(fields_of(&p.settings, d.unit));
            d.fields.insert("preset".into(), json!(name));
        }
        None => apply_pdf_preset(d, name),
    }
}

/// Whether `name` is Custom, a built-in preset or one of `saved`.
pub(super) fn known_preset(saved: &[PdfExportPreset], name: &str) -> bool {
    PDF_EXPORT_PRESETS.contains(&name) || saved.iter().any(|p| p.name == name)
}

/// Whether picking `preset` sets a PDF standard, which a merged book export can't keep.
pub(super) fn sets_standard(saved: &[PdfExportPreset], preset: &str) -> bool {
    match saved.iter().find(|p| p.name == preset) {
        Some(p) => !matches!(p.settings.standard.as_str(), "" | "none"),
        None => pdf_preset_sets_standard(preset),
    }
}

/// Every preset an export can be made with, the built-in ones first: name and caption.
pub(crate) fn presets(app: &DesignApp) -> Vec<(String, String)> {
    let builtin = PDF_EXPORT_PRESETS.iter().filter(|p| **p != "Custom").map(|p| ((*p).to_owned(), crate::i18n::tr(&app.ui.language, p).to_string()));
    builtin.chain(app.ui.pdf_export_presets.iter().map(|p| (p.name.clone(), p.name.clone()))).collect()
}

/// The `file.exportPdf` options of preset `name`, as the dialog sets them.
pub(crate) fn preset_params(app: &DesignApp, name: &str) -> Value {
    let mut d = Dialog::new("pdfExport", json!({}));
    apply_preset(&app.ui.pdf_export_presets, &mut d, name);
    super::pdf_export_params(&d)
}

/// Saves the draft's settings as preset `name`, in place of a saved one of that name. A name a built-in preset has, an
/// empty one, and settings that can't be exported are refused.
fn save_preset(app: &mut DesignApp, d: &mut Dialog, name: &str) -> Result<(), String> {
    let lang = app.ui.language.clone();
    let name = name.trim();
    if name.is_empty() {
        return Err(crate::i18n::tr(&lang, "Enter a name for the preset.").to_string());
    }
    if PDF_EXPORT_PRESETS.iter().any(|p| p.eq_ignore_ascii_case(name) || crate::i18n::tr(&lang, p).eq_ignore_ascii_case(name)) {
        return Err(crate::i18n::tr(&lang, "A built-in preset has that name.").to_string());
    }
    if let Some(e) = error(app, d) {
        return Err(e);
    }
    d.fields.insert("preset".into(), json!(name));
    let preset = PdfExportPreset { name: name.to_owned(), settings: settings_from(d) };
    match app.ui.pdf_export_presets.iter_mut().find(|p| p.name == name) {
        Some(p) => *p = preset,
        None => app.ui.pdf_export_presets.push(preset),
    }
    Ok(())
}

/// Save Preset… with the popover that asks for its name, and Delete Preset for a saved one.
fn footer(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    Row::new().id_salt("pdf_export_footer").show(ui, |ui, _| {
        let button = Button::new(tr("Save Preset\u{2026}")).id_salt("pdf_export_save_preset").show(ui);
        let was_open = d.b(PRESET_POPOVER);
        let mut open = was_open != button.clicked();
        let mut save = false;
        Popover::new(tr("Save Preset\u{2026}"), Bind::bound(&mut open)).opened_by(&button.response).show(ui, |ui, _| {
            let mut name = d.s(PRESET_NAME);
            let out = TextField::new(tr("Preset Name"), Bind::given(name.clone()))
                .id_salt("pdf_export_preset_name")
                .limit(None::<usize>)
                .submits()
                .show(ui);
            save = out.submitted;
            for event in out.events {
                event.apply(&mut name);
            }
            if name != d.s(PRESET_NAME) {
                d.fields.insert(PRESET_NAME.into(), json!(name));
            }
            save |= Button::new(tr("Save Preset")).id_salt("pdf_export_save_preset_go").show(ui).clicked();
        });
        if save {
            let name = d.s(PRESET_NAME);
            match save_preset(app, d, &name) {
                Ok(()) => {
                    open = false;
                    d.fields.remove(PRESET_NAME);
                    d.fields.remove("status");
                }
                // Refused: the popover stays open for another name.
                Err(e) => refuse(d, e),
            }
        }
        if open != was_open {
            d.fields.insert(PRESET_POPOVER.into(), json!(open));
        }
        let current = d.s("preset");
        let saved = app.ui.pdf_export_presets.iter().any(|p| p.name == current);
        if Button::new(tr("Delete Preset")).id_salt("pdf_export_delete_preset").enabled(saved).show(ui).clicked() {
            app.ui.pdf_export_presets.retain(|p| p.name != current);
            d.fields.insert("preset".into(), json!("Custom"));
        }
    });
}

/// Shows `reason` in the dialog and says it to a screen reader.
pub(super) fn refuse(d: &mut Dialog, reason: String) {
    d.fields.insert("status".into(), json!(reason));
    d.announce_status = true;
}

// ---------------------------------------------------------------------------------------------------------------------
// The form

/// The preset and the standard, the list of sections and the section shown. Picking a preset fills the dependent fields;
/// editing any other setting flips the preset back to Custom.
fn form(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let standards = captioned(&lang, &[("none", "None"), ("x1a", "PDF/X-1a:2003"), ("x4", "PDF/X-4"), ("a2b", "PDF/A-2b")]);
    // Pages of several documents of a book are merged, which keeps no standard and no tags. A range the engine rejects
    // is not known to be one document's pages, so nothing is offered for it either.
    let range = book_export_range(d);
    let merges = matches!(range, Some(Ok(true)));
    let rejected = matches!(range, Some(Err(_)));
    let locked = merges || rejected;
    // A merge takes the presets that set no standard; the others are not offered while it merges.
    let offered: Vec<(String, String)> = presets(app)
        .into_iter()
        .chain(std::iter::once(("Custom".to_owned(), tr("Custom"))))
        .filter(|(name, _)| !merges || !sets_standard(&app.ui.pdf_export_presets, name))
        .collect();
    show_document_bleed(app, d);
    // The settings as they were, to see a manual edit after the controls ran.
    let before = d.fields.clone();
    let mut preset_clicked = false;
    let mut load_profile = false;
    Stack::new().id_salt("pdf_export").fill_width().show(ui, |ui, _| {
        FieldGroup::new(tr("Export PDF")).id_salt("pdf_export_top").show(ui, |ui, _| {
            field(ui, &tr("Preset:"), "preset", |ui| {
                let was = d.s("preset");
                select(ui, d, "preset", &tr("Preset:"), &offered, !rejected);
                let picked = d.s("preset");
                if picked != was {
                    apply_preset(&app.ui.pdf_export_presets, d, &picked);
                    // A saved preset brings its tagging, which a merge can't keep.
                    if merges {
                        keep_merge_options_off(&app.ui.pdf_export_presets, d);
                    }
                    preset_clicked = true;
                }
            });
            field(ui, &tr("Standard:"), "standard", |ui| select(ui, d, "standard", &tr("Standard:"), &standards, !locked));
        });
        let sections: Vec<(&str, String)> = SECTIONS.iter().map(|(id, caption)| (*id, tr(caption))).collect();
        Row::new().id_salt("pdf_export_layout").fill_width().gap(Gap::Section).least_height(LeastHeight::Points(SECTION_HEIGHT)).show(ui, |ui, _| {
            Stack::new().id_salt("pdf_export_sections").show(ui, |ui, _| {
                if let Some(next) = super::framework::section_list(ui, "pdf_export_sections", tr("Export PDF"), &sections, &d.s("section")) {
                    d.fields.insert("section".into(), json!(next));
                }
            });
            Divider::vertical().show(ui);
            Stack::new().id_salt("pdf_export_section").fill_width().show(ui, |ui, _| match d.s("section").as_str() {
                "compression" => compression(ui, d, &lang),
                "marks" => marks_and_bleeds(app, ui, d, &lang),
                "output" => load_profile = output(ui, d, &lang),
                "advanced" => advanced(ui, d, &lang),
                "summary" => summary_section(app, ui, d, &lang),
                _ => general(app, ui, d, &lang, merges, locked),
            });
        });
        // Why OK did not go on to ask where to save. The merge note already says it when that is the reason.
        // A remembered destination that isn't loaded: said in every section, apart from refusals.
        if let Some(n) = d.fields.get("destinationNote").and_then(Value::as_str) {
            Text::new(n.to_owned()).sizing(Sizing::FillWidth).show(ui);
        }
        let status = d.s("status");
        if !status.is_empty() && !(merges && status == tr(MERGE_NOTE)) && Some(&json!(status)) != d.fields.get("destinationNote") {
            Text::new(tr(&status)).tone(Tone::Bad).sizing(Sizing::FillWidth).show(ui);
        }
    });
    if load_profile && let Err(e) = app.ask_open("icc", Bound::App, load_destination) {
        refuse(d, e);
    }
    after_edits(app, ui, d, &before, preset_clicked);
    None
}

/// What follows from the edits of this pass: the preset becomes Custom, notes and refusals that no longer hold go, and a
/// book's range that now merges puts off what a merge can't keep.
fn after_edits(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, before: &Map<String, Value>, preset_clicked: bool) {
    let lang = app.ui.language.as_str();
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    // Any edit other than picking a preset means the settings are no longer that preset.
    let setting = |f: &Map<String, Value>| {
        f.iter().filter(|(k, _)| !VIEW_FIELDS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect::<Map<_, _>>()
    };
    let edited = setting(&d.fields) != setting(before);
    if !preset_clicked && edited {
        d.fields.insert("preset".into(), json!("Custom"));
    }
    // A refusal goes on an edit, except the note about a destination (below) and a refusal of the fields, which stays until
    // they can be exported.
    if edited && d.fields.get("status") != d.fields.get("destinationNote") && error(app, d).is_none_or(|e| d.s("status") != e) {
        d.fields.remove("status");
        d.announce_status = false;
    }
    // The note about a destination that isn't loaded goes when another destination is picked or the conversion is
    // turned off; a refusal of other fields doesn't touch it.
    let turned_off = !converting(d) && d.fields.get("colorConversion") != before.get("colorConversion");
    if (turned_off || d.fields.get("destination") != before.get("destination"))
        && let Some(note) = d.fields.remove("destinationNote")
        && d.fields.get("status") == Some(&note)
    {
        d.fields.remove("status");
        d.announce_status = false;
    }
    // The page range may have changed what the export can keep. Say so to a screen reader too, as the change is away
    // from where the focus is; the controls are drawn again to match.
    // A range the engine rejects changes nothing and is said at OK; the answer for the last range it accepted stands.
    if let Some(Ok(merges_now)) = book_export_range(d)
        && merges_now != d.b("merging")
    {
        d.fields.insert("merging".into(), json!(merges_now));
        if merges_now {
            keep_merge_options_off(&app.ui.pdf_export_presets, d);
        }
        let said = if merges_now { MERGE_NOTE } else { MERGE_LIFTED };
        announce(ui.ctx(), tr(said), Politeness::Polite);
        ui.ctx().request_repaint();
    }
}

/// General: the pages and what the file holds beside them.
fn general(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, lang: &str, merges: bool, locked: bool) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let layouts = app.session.active().map(|st| st.doc.layouts()).unwrap_or_default();
    GroupBox::new(tr("Pages"), None).id_salt("pdf_export_general").show(ui, |ui, _| {
        if merges {
            note(ui, &tr(MERGE_NOTE));
        }
        FieldGroup::new(tr("Pages")).id_salt("pdf_export_general_fields").show(ui, |ui, _| {
            field(ui, &tr("Page Range:"), "pages", |ui| {
                Row::new().id_salt("pdf_export_pages_row").fill_width().show(ui, |ui, _| {
                    text(ui, d, "pages", &tr("Page Range:"), true);
                    // Alternate layouts: one pick puts a layout's pages in the range. A book's range counts
                    // through its documents, not the open document's layouts, so a book export has no picker.
                    if layouts.len() > 1 && !d.b("book") {
                        let options: Vec<(String, String)> =
                            std::iter::once(("all".to_owned(), tr("All"))).chain(layouts.iter().map(|l| (l.name.clone(), l.name.clone()))).collect();
                        if let Some(next) = picker(ui, "layout", &tr("Layout\u{2026}"), &tr("Layout\u{2026}"), &options, false) {
                            let pages = match layouts.iter().find(|l| l.name == next) {
                                Some(l) => format!("{}-{}", l.start.saturating_add(1), l.end),
                                None => "all".to_owned(),
                            };
                            d.fields.insert("pages".into(), json!(pages));
                        }
                    }
                });
            });
        });
        check(ui, d, "spreads", &tr("Spreads"), true);
    });
    GroupBox::new(tr("Options"), None).id_salt("pdf_export_options").show(ui, |ui, _| {
        check(ui, d, "tagged", &tr("Tagged PDF"), !locked);
    });
}

/// Compression: for each image class its downsampling on the left and its encoding on the right.
fn compression(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    for (class, caption) in PDF_IMAGE_CLASSES {
        GroupBox::new(tr(caption), None).id_salt(format!("pdf_export_{class}_images")).show(ui, |ui, _| {
            // Each control's name starts with its visible label and ends with the class, so the three classes' controls
            // tell apart.
            let named = |label: &str| format!("{} {}", tr(label), tr(caption));
            let downsample = format!("{class}Downsample");
            let on = d.s(&downsample) != "none";
            Row::new().id_salt(format!("pdf_export_{class}_columns")).fill_width().show(ui, |ui, _| {
                FieldGroup::new(tr(caption)).id_salt(format!("pdf_export_{class}_fields")).show(ui, |ui, _| {
                    field(ui, &tr("Downsampling:"), &format!("{class}_downsample"), |ui| {
                        select(ui, d, &downsample, &named("Downsampling:"), &choices::<Downsample>(lang, Downsample::IDS), true);
                    });
                    field(ui, &tr("Resolution (ppi):"), &format!("{class}_ppi"), |ui| {
                        text_chars_named(ui, d, &format!("{class}Ppi"), &named("Resolution (ppi):"), on, PPI_CHARS, true);
                    });
                    field(ui, &tr("For images above (ppi):"), &format!("{class}_above"), |ui| {
                        text_chars_named(ui, d, &format!("{class}Above"), &named("For images above (ppi):"), on, PPI_CHARS, true);
                    });
                });
                if class == "mono" {
                    return;
                }
                FieldGroup::new(tr(caption)).id_salt(format!("pdf_export_{class}_encoding")).show(ui, |ui, _| {
                    let compression = format!("{class}Compression");
                    field(ui, &tr("Compression:"), &format!("{class}_compression"), |ui| {
                        select(ui, d, &compression, &named("Compression:"), &choices::<ImageCodec>(lang, &["auto", "jpeg", "zip"]), true);
                    });
                    let jpeg = d.s(&compression) != "zip";
                    field(ui, &tr("Image Quality:"), &format!("{class}_quality"), |ui| {
                        let qualities = choices::<JpegQuality>(lang, &["maximum", "high", "medium", "low", "minimum"]);
                        select(ui, d, &format!("{class}Quality"), &named("Image Quality:"), &qualities, jpeg);
                    });
                });
            });
        });
    }
}

/// While the document's bleed is used, the greyed fields show it, so turning it off starts from its amounts. Each document
/// of a book uses its own, so a book export shows none.
fn show_document_bleed(app: &DesignApp, d: &mut Dialog) {
    if !d.b("bleed") {
        return;
    }
    if d.b("book") {
        for (key, ..) in BLEED {
            d.fields.insert(key.into(), json!(""));
        }
        return;
    }
    let Some(st) = app.session.active() else { return };
    for ((key, ..), v) in BLEED.iter().zip(st.doc.settings.bleed) {
        d.set_measure_in(key, v, d.unit);
    }
}

/// Marks and Bleeds: the printer's marks, then the bleed and the slug area.
fn marks_and_bleeds(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    GroupBox::new(tr("Marks"), None).id_salt("pdf_export_marks").show(ui, |ui, _| marks_fields(ui, d, lang, "pdf_export"));
    GroupBox::new(tr("Bleed and Slug"), None).id_salt("pdf_export_bleed").show(ui, |ui, _| {
        check(ui, d, "bleed", &tr("Use Document Bleed Settings"), true);
        let own = !d.b("bleed");
        let facing = facing(app, d);
        let (vertical, horizontal) = BLEED.split_at(2);
        Row::new().id_salt("pdf_export_bleed_columns").show(ui, |ui, _| {
            for (salt, edges) in [("vertical", vertical), ("horizontal", horizontal)] {
                FieldGroup::new(tr("Bleed and Slug")).id_salt(("pdf_export_bleed_fields", salt)).show(ui, |ui, _| {
                    for (key, inside, left) in edges {
                        let caption = tr(if facing { inside } else { left });
                        field(ui, &caption, key, |ui| {
                            measure(ui, d, key, &caption, own);
                        });
                    }
                });
            }
        });
        check(ui, d, "slug", &tr("Include Slug Area"), true);
    });
}

/// Output: the colour conversion, its destination profile and rendering intent. Whether Load Profile… was clicked.
fn output(ui: &mut Ui, d: &mut Dialog, lang: &str) -> bool {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let mut load = false;
    let working_cmyk = cms::active_settings().cmyk;
    GroupBox::new(tr("Color"), None).id_salt("pdf_export_output").show(ui, |ui, _| {
        FieldGroup::new(tr("Color")).id_salt("pdf_export_output_fields").show(ui, |ui, _| {
            field(ui, &tr("Color Conversion:"), "color_conversion", |ui| {
                select(ui, d, "colorConversion", &tr("Color Conversion:"), &captioned(lang, &PDF_COLOR_CONVERSIONS), true);
            });
            // The destination is greyed out without a conversion.
            let on = converting(d);
            field(ui, &tr("Destination:"), "destination", |ui| {
                // The working CMYK once, first; then the other CMYK profiles the colour settings know, and sRGB for files
                // read on screen.
                let working = format!("{} ({working_cmyk})", tr("Working CMYK"));
                let destinations: Vec<(String, String)> = std::iter::once((String::new(), working))
                    .chain(
                        cms::profiles()
                            .into_iter()
                            .filter(|p| p.kind == ProfileKind::Cmyk && p.name != working_cmyk)
                            .map(|p| (p.name.clone(), p.name)),
                    )
                    .chain(std::iter::once((cms::SRGB.to_owned(), cms::SRGB.to_owned())))
                    .collect();
                Row::new().id_salt("pdf_export_destination_row").show(ui, |ui, _| {
                    select(ui, d, "destination", &tr("Destination:"), &destinations, on);
                    // The web build has no files to load a profile from.
                    if !cfg!(target_arch = "wasm32") {
                        load = Button::new(tr("Load Profile\u{2026}")).id_salt("pdf_export_load_profile").enabled(on).show(ui).clicked();
                    }
                });
            });
            let intents: Vec<(String, String)> = std::iter::once((String::new(), tr("Use Color Settings")))
                .chain(Intent::ALL.iter().map(|i| (i.id().to_owned(), tr(i.label()))))
                .collect();
            field(ui, &tr("Rendering Intent:"), "rendering_intent", |ui| {
                select(ui, d, "renderingIntent", &tr("Rendering Intent:"), &intents, uses_intent(d));
            });
        });
    });
    if let Some(profile) = output_intent(d, &working_cmyk) {
        GroupBox::new(tr("PDF/X"), None).id_salt("pdf_export_pdfx").show(ui, |ui, _| {
            note(ui, &format!("{} {profile}", tr("Output Intent Profile:")));
        });
    }
    load
}

/// The profile a PDF/X file names as its output intent: the CMYK destination, or the working CMYK.
fn output_intent(d: &Dialog, working_cmyk: &str) -> Option<String> {
    let destination = d.s("destination");
    let destination = destination.trim();
    matches!(d.s("standard").as_str(), "x1a" | "x4")
        .then(|| if to_cmyk(d) && !destination.is_empty() { destination.to_owned() } else { working_cmyk.to_owned() })
}

/// Output › Load Profile…: the CMYK profile in the file picked becomes the destination of the dialog, if it is still open,
/// and is loaded again when the app starts, as Color Settings' are. A file that is no CMYK profile is refused in the dialog.
fn load_destination(app: &mut DesignApp, path: String) -> Result<Value, String> {
    let loaded = app.session.execute("color.loadProfile", &json!({"path": path, "kind": "cmyk"}));
    if loaded.is_ok() {
        // Replayed in load order at start-up, so the latest load of a path comes last.
        app.ui.color_profiles.retain(|p| p != &path);
        app.ui.color_profiles.push(path);
    }
    match (loaded, app.ui.dialog.as_mut().filter(|d| d.id == "pdfExport")) {
        (Ok(info), Some(d)) => {
            // The menu lists the working CMYK once, as the empty choice.
            let working = info["name"].as_str() == Some(cms::active_settings().cmyk.as_str());
            d.fields.insert("destination".into(), if working { json!("") } else { info["name"].clone() });
            d.fields.insert("preset".into(), json!("Custom"));
            d.fields.remove("destinationNote");
            d.fields.remove("status");
        }
        (Err(e), Some(d)) => refuse(d, e.to_string()),
        (Err(e), None) => app.status_error("Export PDF", e),
        (Ok(_), None) => {}
    }
    Ok(Value::Null)
}

/// Advanced: the transparency flattener. Spreads with transparency are rasterized at the preset's resolution.
fn advanced(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    GroupBox::new(tr("Transparency Flattener"), None).id_salt("pdf_export_flattener").show(ui, |ui, _| {
        FieldGroup::new(tr("Transparency Flattener")).id_salt("pdf_export_flattener_fields").show(ui, |ui, _| {
            let label = tr("Transparency Flattener:");
            field(ui, &label, "flatten", |ui| select(ui, d, "flatten", &label, &captioned(lang, &FLATTENERS), true));
        });
    });
}

const FLATTENERS: [(&str, &str); 4] = [("", "None"), ("high", "High Resolution"), ("medium", "Medium Resolution"), ("low", "Low Resolution")];

// ---------------------------------------------------------------------------------------------------------------------
// Summary

fn summary_section(app: &DesignApp, ui: &mut Ui, d: &Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    GroupBox::new(tr("Options"), None).id_salt("pdf_export_summary").show(ui, |ui, _| {
        for line in summary(d, lang) {
            Text::new(line).sizing(Sizing::FillWidth).show(ui);
        }
    });
    let warnings = warnings(app, d, lang);
    if !warnings.is_empty() {
        GroupBox::new(tr("Warnings"), None).id_salt("pdf_export_warnings").show(ui, |ui, _| {
            for w in &warnings {
                Text::new(w.clone()).tone(Tone::Bad).sizing(Sizing::FillWidth).show(ui);
            }
        });
    }
}

/// The settings, a line each, in the order of the sections.
fn summary(d: &Dialog, lang: &str) -> Vec<String> {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let chosen = |options: Vec<(String, String)>, key: &str| options.into_iter().find(|(id, _)| *id == d.s(key)).map_or_else(|| d.s(key), |(_, c)| c);
    let on = |key: &str| tr(if d.b(key) { "On" } else { "Off" });
    let mut lines = vec![
        format!("{} {}", tr("Page Range:"), d.s("pages")),
        format!("{}: {}", tr("Spreads"), on("spreads")),
        format!("{}: {}", tr("Tagged PDF"), on("tagged")),
    ];
    for (class, caption) in PDF_IMAGE_CLASSES {
        let mut parts = vec![chosen(choices::<Downsample>(lang, Downsample::IDS), &format!("{class}Downsample"))];
        if d.s(&format!("{class}Downsample")) != "none" {
            parts.push(format!("{} ppi (> {} ppi)", d.s(&format!("{class}Ppi")), above(d, class)));
        }
        if class == "mono" {
            parts.push("ZIP".into());
        } else {
            let codec = format!("{class}Compression");
            parts.push(chosen(choices::<ImageCodec>(lang, &["auto", "jpeg", "zip"]), &codec));
            if d.s(&codec) != "zip" {
                parts.push(chosen(choices::<JpegQuality>(lang, JpegQuality::IDS), &format!("{class}Quality")));
            }
        }
        lines.push(format!("{}: {}", tr(caption), parts.join(", ")));
    }
    let marks: Vec<String> = super::MARKS.iter().filter(|(key, _)| d.b(key)).map(|(_, caption)| tr(caption)).collect();
    lines.push(format!("{}: {}", tr("Marks"), if marks.is_empty() { tr("None") } else { marks.join(", ") }));
    let whose = if d.b("bleed") { tr("Use Document Bleed Settings") } else { tr("Bleed") };
    // A book's documents each have their own.
    let bleed = if d.b("bleed") && d.b("book") { tr("On") } else { own_bleed(d).map(|v| format_measure(v, d.unit)).join(" / ") };
    lines.push(format!("{whose}: {bleed}"));
    lines.push(format!("{}: {}", tr("Include Slug Area"), on("slug")));
    lines.push(format!("{} {}", tr("Color Conversion:"), chosen(captioned(lang, &PDF_COLOR_CONVERSIONS), "colorConversion")));
    if converting(d) {
        let destination = d.s("destination");
        let shown = if destination.trim().is_empty() { cms::active_settings().cmyk } else { destination };
        lines.push(format!("{} {shown}", tr("Destination:")));
    }
    if uses_intent(d) {
        let intent = Intent::parse(&d.s("renderingIntent")).unwrap_or(cms::active_settings().intent);
        lines.push(format!("{} {}", tr("Rendering Intent:"), tr(intent.label())));
    }
    lines.push(format!("{} {}", tr("Transparency Flattener:"), chosen(captioned(lang, &FLATTENERS), "flatten")));
    lines
}

/// The resolution above which `class` is downsampled; an empty field is the command's 1.5 × the target.
fn above(d: &Dialog, class: &str) -> String {
    let above = d.s(&format!("{class}Above"));
    match d.n(&format!("{class}Ppi")) {
        Some(ppi) if above.trim().is_empty() => format!("{}", ppi * 1.5),
        _ => above,
    }
}

/// What the export would leave out or refuse with these settings.
fn warnings(app: &DesignApp, d: &Dialog, lang: &str) -> Vec<String> {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let mut out: Vec<String> = error(app, d).into_iter().collect();
    let pdfx = matches!(d.s("standard").as_str(), "x1a" | "x4");
    if pdfx && converting(d) && !to_cmyk(d) {
        out.push(tr("PDF/X files are CMYK: the conversion to sRGB is left out."));
    }
    if d.s("standard") == "a2b" && to_cmyk(d) {
        out.push(tr("PDF/A files are RGB: the conversion to the CMYK destination is left out."));
    }
    let bleed = if d.b("bleed") { app.session.active().map(|st| st.doc.settings.bleed).unwrap_or_default() } else { own_bleed(d) };
    let unknown = d.b("bleed") && d.b("book");
    if !unknown && bleed.iter().all(|v| *v <= 0.0) && (pdfx || d.b("marksBleed")) {
        out.push(tr("The file has no bleed: art that runs off the page may show a white edge when it is trimmed."));
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------------
// Separations Preview

/// The Output settings the preview separates with: the remembered conversion, with the working CMYK for a destination that
/// isn't loaded, as the dialog opens with, and its rendering intent.
pub(crate) fn preview_output(s: &PdfExportSettings) -> (craft_pdf::settings::OutputSettings, Option<Intent>) {
    let intent = Intent::parse(&s.rendering_intent).filter(|_| takes_intent(&s.standard, &s.color_conversion, &s.destination));
    let conversion = serde_json::from_value::<craft_pdf::settings::ColorConversion>(json!(s.color_conversion)).unwrap_or_default();
    if conversion == craft_pdf::settings::ColorConversion::None {
        return (Default::default(), intent);
    }
    let name = s.destination.trim();
    let known = name == cms::SRGB || cms::profiles().iter().any(|p| p.kind == ProfileKind::Cmyk && p.name == name);
    let destination = if known { name.to_owned() } else { String::new() };
    (craft_pdf::settings::OutputSettings { conversion, destination, ..Default::default() }, intent)
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::table_layout_kit as kit;
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable as _;
    use std::sync::{Arc, Mutex};

    const BUTTON: &[Role] = &[Role::Button];
    const CHECK: &[Role] = &[Role::CheckBox];

    type Writes = Arc<Mutex<Vec<Vec<u8>>>>;

    /// Picks `name` in the list of sections.
    pub(crate) fn section(h: &mut Harness<'_, DesignApp>, name: &str) {
        kit::click(h, &[Role::ListItem, Role::ListBoxOption, Role::Row], name, 0);
        kit::steps(h, 3);
    }

    /// Export PDF open over a one-page document with a 9 pt bleed; its file dialogs answer `path`, and writes are kept.
    fn opened(path: &str, change: impl FnOnce(&mut DesignApp)) -> (Harness<'static, DesignApp>, Writes) {
        let mut app = kit::app(1, false);
        app.session.execute("layout.documentSetup", &json!({"bleed": 9})).unwrap();
        let writes: Writes = Arc::default();
        let sink = writes.clone();
        app.services.write = Some(Box::new(move |_: &str, bytes: &[u8]| {
            sink.lock().unwrap().push(bytes.to_vec());
            Ok(())
        }));
        app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some(path.to_owned())));
        change(&mut app);
        crate::dialogs::open_pdf_export(&mut app);
        let h = kit::harness_sized(app, egui::vec2(1100.0, 900.0));
        let _ = h.get_by_role_and_label(Role::Dialog, "Export PDF");
        (h, writes)
    }

    fn ok(h: &mut Harness<'_, DesignApp>) {
        kit::click(h, BUTTON, "OK", 0);
        h.state_mut().settle_dialogs();
        kit::steps(h, 3);
    }

    fn params(h: &Harness<'_, DesignApp>) -> Value {
        crate::dialogs::pdf_export_params(kit::draft(h))
    }

    /// The document's bleed shows greyed while it is used; turned off, its amounts are where the own bleed starts, also
    /// after a preset was picked. OK writes the own bleed and it is there the next time.
    #[test]
    fn own_bleed_starts_from_the_documents_and_is_remembered() {
        let (mut h, writes) = opened("/tmp/designcraft-bleed.pdf", |_| {});
        kit::pick(&mut h, "Preset:", "PDF/X-4");
        section(&mut h, "Marks and Bleeds");
        assert!(kit::disabled(&h, kit::FIELD, "Top:", 0));
        assert_eq!(params(&h)["bleed"], json!(true));
        kit::click(&mut h, CHECK, "Use Document Bleed Settings", 0);
        assert!(!kit::disabled(&h, kit::FIELD, "Top:", 0));
        assert_eq!(params(&h)["bleed"], json!([9.0, 9.0, 9.0, 9.0]));
        kit::type_and_commit(&mut h, "Top:", 0, "20pt");
        assert_eq!(params(&h)["bleed"], json!([20.0, 9.0, 9.0, 9.0]));
        assert_eq!(kit::draft(&h).s("preset"), "Custom");
        ok(&mut h);
        let got = writes.lock().unwrap();
        let [(w, tall)] = designcraft_render::pdf_page_sizes(&got[0]).expect("a PDF")[..] else { panic!("one page") };
        assert!(w > 612.0 && tall > 792.0, "{w} × {tall}");
        drop(got);
        let app = h.state_mut();
        assert_eq!((app.ui.pdf_export.bleed, app.ui.pdf_export.bleed_values), (false, [20.0, 9.0, 9.0, 9.0]));
        crate::dialogs::open_pdf_export(app);
        assert_eq!(params(&h)["bleed"], json!([20.0, 9.0, 9.0, 9.0]));
    }

    /// A bleed that is no measure, and a page the document doesn't have, keep the dialog open with the reason and ask for no
    /// file; an export that fails after that brings the dialog back with its settings.
    #[test]
    fn a_refused_or_failed_export_keeps_the_dialog() {
        let (mut h, writes) = opened("/tmp/designcraft-refused.pdf", |app| app.ui.pdf_export.bleed = false);
        section(&mut h, "Marks and Bleeds");
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("bleedTop".into(), json!("wide"));
        ok(&mut h);
        assert!(kit::draft(&h).s("status").starts_with("Top:"), "{}", kit::draft(&h).s("status"));
        h.state_mut().ui.dialog.as_mut().unwrap().fields.extend([("bleedTop".into(), json!("0")), ("pages".into(), json!("7"))]);
        ok(&mut h);
        assert!(kit::shows(&h, &kit::draft(&h).s("status")) && kit::draft(&h).s("status").contains('7'));
        assert!(writes.lock().unwrap().is_empty());
        assert_eq!(h.state().ui.pdf_export.preset, "Desktop Printing", "a refused export is not remembered");

        h.state_mut().services.write = Some(Box::new(|_: &str, _: &[u8]| Err("the disk is full".into())));
        h.state_mut().ui.dialog.as_mut().unwrap().fields.extend([("pages".into(), json!("1")), ("marksBleed".into(), json!(true))]);
        ok(&mut h);
        let d = kit::draft(&h);
        assert!(d.s("status").contains("the disk is full"), "{}", d.s("status"));
        assert!(d.b("marksBleed"), "the settings are as they were");
    }

    /// Save Preset… keeps every setting, the own bleed included, under a name; picking it brings them back, File › Package
    /// offers it, a built-in name is refused and Delete Preset removes it.
    #[test]
    fn saved_presets_bring_their_settings_back() {
        let (mut h, _) = opened("/tmp/designcraft-presets.pdf", |_| {});
        h.state_mut().ui.dialog.as_mut().unwrap().fields.extend([
            ("standard".into(), json!("x4")),
            ("bleed".into(), json!(false)),
            ("bleedTop".into(), json!("12 pt")),
            ("marksColorBars".into(), json!(true)),
            ("colorPpi".into(), json!("250")),
        ]);
        let saved = params(&h);
        let save_as = |h: &mut Harness<'_, DesignApp>, name: &str| {
            kit::click(h, BUTTON, "Save Preset\u{2026}", 0);
            kit::steps(h, 3);
            kit::type_and_commit(h, "Preset Name", 0, name);
            kit::click(h, BUTTON, "Save Preset", 0);
            kit::steps(h, 3);
        };
        save_as(&mut h, "PDF/X-4");
        assert!(h.state().ui.pdf_export_presets.is_empty(), "a built-in name is refused");
        assert!(!kit::draft(&h).s("status").is_empty());
        kit::type_and_commit(&mut h, "Preset Name", 0, "Press");
        kit::click(&mut h, BUTTON, "Save Preset", 0);
        kit::steps(&mut h, 3);
        assert_eq!(kit::draft(&h).s("preset"), "Press");
        assert!(presets(h.state()).iter().any(|(name, _)| name == "Press"));
        assert_eq!(preset_params(h.state(), "Press"), saved, "File › Package exports with the same options");
        kit::pick(&mut h, "Preset:", "Desktop Printing");
        assert_ne!(params(&h), saved);
        kit::pick(&mut h, "Preset:", "Press");
        assert_eq!(params(&h), saved);
        kit::click(&mut h, BUTTON, "Delete Preset", 0);
        assert!(h.state().ui.pdf_export_presets.is_empty());
        assert_eq!((kit::draft(&h).s("preset"), params(&h)), ("Custom".to_owned(), saved));
    }

    /// Load Profile… refuses a profile that is not CMYK without loading it, and a CMYK one becomes the destination and is
    /// remembered for the next start.
    #[cfg(target_os = "macos")]
    #[test]
    fn load_profile_takes_cmyk_profiles_only() {
        let system = |name: &str| format!("/System/Library/ColorSync/Profiles/{name}.icc");
        let (rgb, cmyk) = (system("Generic RGB Profile"), system("Generic CMYK Profile"));
        if !std::path::Path::new(&rgb).exists() || !std::path::Path::new(&cmyk).exists() {
            return;
        }
        let (mut h, _) = opened(&rgb, |app| app.ui.pdf_export.color_conversion = "destination".into());
        section(&mut h, "Output");
        kit::click(&mut h, BUTTON, "Load Profile\u{2026}", 0);
        h.state_mut().settle_dialogs();
        assert!(kit::draft(&h).s("status").contains("not a CMYK profile"), "{}", kit::draft(&h).s("status"));
        assert!(h.state().ui.color_profiles.is_empty());
        h.state_mut().answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some(cmyk.clone())));
        kit::click(&mut h, BUTTON, "Load Profile\u{2026}", 0);
        h.state_mut().settle_dialogs();
        kit::pick(&mut h, "Rendering Intent:", "Perceptual");
        let output = params(&h)["output"].clone();
        assert_eq!((&output["conversion"], &output["intent"]), (&json!("destination"), &json!("perceptual")));
        assert!(output["destination"].as_str().is_some_and(|name| name.contains("CMYK")), "{output}");
        assert_eq!(h.state().ui.color_profiles, [cmyk]);
        ok(&mut h);
        let (previewed, intent) = preview_output(&h.state().ui.pdf_export);
        assert_eq!((json!(previewed.destination), intent), (output["destination"].clone(), Some(Intent::Perceptual)), "Separations Preview follows");
    }

    /// The bleed is shown and read in the document's unit: a bare number typed in a millimetre document is millimetres, and
    /// a saved preset keeps its size.
    #[test]
    fn bleed_fields_are_in_the_documents_unit() {
        let (mut h, _) = opened("/tmp/designcraft-unit.pdf", |app| {
            app.session
                .edit(|d, _| {
                    d.settings.horizontal_units = Unit::Millimeters;
                    Ok(())
                })
                .unwrap();
            let settings = PdfExportSettings { bleed: false, bleed_values: [12.0; 4], ..Default::default() };
            app.ui.pdf_export_presets.push(PdfExportPreset { name: "Press".into(), settings });
        });
        let mm = |v: f64| v * 72.0 / 25.4;
        section(&mut h, "Marks and Bleeds");
        assert_eq!(kit::draft(&h).s("bleedTop"), format_measure(9.0, Unit::Millimeters));
        kit::click(&mut h, CHECK, "Use Document Bleed Settings", 0);
        kit::type_and_commit(&mut h, "Top:", 0, "5");
        let top = params(&h)["bleed"][0].as_f64().unwrap();
        assert!((top - mm(5.0)).abs() < 0.01, "{top}");
        kit::pick(&mut h, "Preset:", "Press");
        assert_eq!(kit::draft(&h).s("bleedTop"), format_measure(12.0, Unit::Millimeters));
        assert_eq!(params(&h)["bleed"], json!([12.0, 12.0, 12.0, 12.0]));
    }

    /// A refusal names the bleed field as the dialog shows it: Left without facing pages.
    #[test]
    fn a_refused_bleed_names_the_field_shown() {
        let (mut h, _) = opened("/tmp/designcraft-left.pdf", |app| {
            app.session.execute("layout.documentSetup", &json!({"facingPages": false})).unwrap();
            app.ui.pdf_export.bleed = false;
        });
        section(&mut h, "Marks and Bleeds");
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("bleedInside".into(), json!("wide"));
        ok(&mut h);
        assert!(kit::shows(&h, "Left:") && kit::draft(&h).s("status").starts_with("Left:"), "{}", kit::draft(&h).s("status"));
    }

    /// In a merged book export a saved preset gives up its tagging, so OK writes the book, and a remembered one that sets a
    /// standard becomes Custom. The open document's bleed is not shown for the book's documents.
    #[test]
    fn saved_presets_in_a_merged_book_export() {
        let (_dir, mut app, pdf) = crate::dialogs::export_forms::tests::app_with_chapters(&[1, 1]);
        app.session.execute("layout.documentSetup", &json!({"bleed": 9})).unwrap();
        let press = PdfExportSettings { tagged: true, marks_crop: true, ..Default::default() };
        let x4 = PdfExportSettings { standard: "x4".into(), ..Default::default() };
        app.ui.pdf_export_presets =
            vec![PdfExportPreset { name: "Press".into(), settings: press }, PdfExportPreset { name: "My X-4".into(), settings: x4.clone() }];
        app.ui.pdf_export = PdfExportSettings { preset: "My X-4".into(), ..x4 };
        crate::dialogs::open_book_pdf_export(&mut app);
        let mut h = kit::harness_sized(app, egui::vec2(1100.0, 900.0));
        assert_eq!(kit::draft(&h).s("preset"), "Custom");
        section(&mut h, "Marks and Bleeds");
        assert_eq!(kit::draft(&h).s("bleedTop"), "");
        kit::pick(&mut h, "Preset:", "Press");
        assert_eq!((kit::draft(&h).s("preset"), kit::draft(&h).b("tagged")), ("Press".to_owned(), false));
        ok(&mut h);
        assert!(std::fs::read(pdf).is_ok_and(|bytes| bytes.starts_with(b"%PDF")), "{:?}", h.state().ui.dialog.as_ref().map(|d| d.s("status")));
    }

    /// A preset deleted before Cancel is not the remembered one at the next export, whose settings are kept.
    #[test]
    fn a_deleted_preset_is_not_remembered() {
        let settings = PdfExportSettings { preset: "Press".into(), standard: "x4".into(), ..Default::default() };
        let (mut h, _) = opened("/tmp/designcraft-deleted.pdf", |app| {
            app.ui.pdf_export_presets.push(PdfExportPreset { name: "Press".into(), settings: settings.clone() });
            app.ui.pdf_export = settings;
        });
        assert_eq!(kit::draft(&h).s("preset"), "Press");
        kit::click(&mut h, BUTTON, "Delete Preset", 0);
        kit::click(&mut h, BUTTON, "Cancel", 0);
        crate::dialogs::open_pdf_export(h.state_mut());
        assert_eq!((kit::draft(&h).s("preset"), kit::draft(&h).s("standard")), ("Custom".to_owned(), "x4".to_owned()));
    }

    /// PDF/X-1a turns RGB into CMYK without a conversion too, so its rendering intent can be chosen and is exported; other
    /// files without a conversion have none.
    #[test]
    fn pdfx1a_takes_a_rendering_intent_without_a_conversion() {
        let (mut h, _) = opened("/tmp/designcraft-intent.pdf", |_| {});
        section(&mut h, "Output");
        assert!(kit::disabled(&h, &[Role::ComboBox], "Rendering Intent:", 0));
        kit::pick(&mut h, "Standard:", "PDF/X-1a:2003");
        kit::pick(&mut h, "Rendering Intent:", "Perceptual");
        assert_eq!(params(&h)["output"], json!({"intent": "perceptual"}));
        assert_eq!(preview_output(&settings_from(kit::draft(&h))).1, Some(Intent::Perceptual));
        kit::pick(&mut h, "Standard:", "PDF/X-4");
        assert!(params(&h).get("output").is_none());
    }

    /// The Summary names the settings and what the export would leave out.
    #[test]
    fn the_summary_lists_the_settings_and_warns() {
        let (mut h, _) = opened("/tmp/designcraft-summary.pdf", |_| {});
        h.state_mut().ui.dialog.as_mut().unwrap().fields.extend([
            ("standard".into(), json!("a2b")),
            ("colorConversion".into(), json!("destination")),
            ("marksBleed".into(), json!(true)),
            ("bleed".into(), json!(false)),
        ]);
        for key in ["bleedTop", "bleedBottom", "bleedInside", "bleedOutside"] {
            h.state_mut().ui.dialog.as_mut().unwrap().fields.insert(key.into(), json!("0"));
        }
        section(&mut h, "Summary");
        for part in ["Color Images: Bicubic", "300 ppi", "Bleed Marks", "CMYK destination is left out", "has no bleed"] {
            assert!(h.query_all_by_label_contains(part).next().is_some(), "{part}");
        }
    }
}
