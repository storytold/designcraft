//! File › Export PDF…: the Export PDF dialog. A preset and standard bar over a section list
//! (General, Compression, Marks and Bleeds, Output, Advanced, Summary), as InDesign arranges it.
//!
//! The dialog's fields are [`PdfExportSettings`]' fields by their camelCase names, plus the
//! per-job `pagesMode`, `pages` and `title` and the shown `section`. A preset (built-in or
//! saved) sets every setting at once; editing any setting turns the preset into "Custom".
//! [`export_params`] turns the settings into `file.exportPdf` parameters.

use designcraft_geom::{Unit, format_measure, units::parse_measure};
use serde_json::{Value, json};

use super::Dialog;
use super::find_forms::picker;
use super::frame_forms::{captioned, check, field, select, text_chars};
use crate::app::file_dialogs::{Bound, with_path};
use crate::state::{PdfExportPreset, PdfExportSettings};
use crate::{DesignApp, i18n};
use craft_behavior::Mixed;
use craft_theme::variant::Tone;
use craft_ui_panels::sections::GroupBox;
use craft_ui_widgets::buttons::Button;
use craft_ui_widgets::choice::{Checkbox, Radio, RadioGroup};
use craft_ui_widgets::contract::{Bind, Gap, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui_widgets::display::{Divider, Shade, Text};
use craft_ui_widgets::form::{Field, FieldGroup, Help};
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::style::TypeRole;
use craft_ui_widgets::text::TextField;
use egui::Ui;

/// The built-in presets, in display order. The stored value is the English name; the caption
/// is translated.
pub(crate) const BUILTIN_PRESETS: &[&str] = &["Desktop Printing", "Commercial Printing", "Screen and Email", "PDF/X-1a:2003", "PDF/X-4", "PDF/A-2b"];

/// What a preset is for (the General section's description). Our own words.
pub(crate) fn description(name: &str) -> &'static str {
    match name {
        "Desktop Printing" => "For office and home printers and for proofs: images at 300 ppi, colours as they were defined, no printer's marks.",
        "Commercial Printing" => {
            "For a print shop that takes plain PDF: images at 300 ppi in high quality, crop and bleed marks with the bleed, colours as defined."
        }
        "Screen and Email" => {
            "For reading on screen and sending by email: images reduced to 100 ppi in medium quality, colours converted to sRGB, transparency kept live."
        }
        "PDF/X-1a:2003" => {
            "For printers that ask for PDF/X-1a: CMYK and spot colours only, no transparency (flattened at high resolution), the CMYK destination as the output intent."
        }
        "PDF/X-4" => {
            "For printers that ask for PDF/X-4: live transparency and layers kept, RGB converted to the CMYK destination, which is the output intent."
        }
        "PDF/A-2b" => "For archiving: a self-contained file whose appearance is preserved for long-term storage. Colours are RGB.",
        _ => "Settings saved as a preset, or edited from one.",
    }
}

/// A built-in preset's settings, or `None` for another name. Every one keeps transparency live
/// except PDF/X-1a, which flattens at high resolution.
pub(crate) fn builtin(name: &str) -> Option<PdfExportSettings> {
    let base = PdfExportSettings { preset: name.to_string(), ..PdfExportSettings::default() };
    let print_marks = |s: PdfExportSettings| PdfExportSettings { marks_crop: true, marks_bleed: true, bleed: true, ..s };
    let quality = |s: PdfExportSettings, q: &str| PdfExportSettings { color_quality: q.into(), gray_quality: q.into(), ..s };
    Some(match name {
        "Desktop Printing" => base,
        "Commercial Printing" => print_marks(quality(base, "maximum")),
        "Screen and Email" => PdfExportSettings {
            color_ppi: "100".into(),
            color_above: "150".into(),
            gray_ppi: "100".into(),
            gray_above: "150".into(),
            mono_ppi: "300".into(),
            mono_above: "450".into(),
            color_compression: "jpeg".into(),
            gray_compression: "jpeg".into(),
            conversion: "destination".into(),
            destination: designcraft_color::cms::SRGB.into(),
            include_profile: true,
            bleed: false,
            ..quality(base, "medium")
        },
        "PDF/X-1a:2003" => PdfExportSettings {
            standard: "x1a".into(),
            conversion: "preserveNumbers".into(),
            include_profile: true,
            flatten: "high".into(),
            tagged: false,
            ..print_marks(quality(base, "maximum"))
        },
        "PDF/X-4" => PdfExportSettings {
            standard: "x4".into(),
            conversion: "preserveNumbers".into(),
            include_profile: true,
            tagged: false,
            ..print_marks(quality(base, "maximum"))
        },
        "PDF/A-2b" => PdfExportSettings { standard: "a2b".into(), color_compression: "zip".into(), gray_compression: "zip".into(), ..base },
        _ => return None,
    })
}

/// The settings the dialog's fields describe (anything missing or mistyped is the default).
pub(crate) fn settings_from(d: &Dialog) -> PdfExportSettings {
    let defaults = serde_json::to_value(PdfExportSettings::default()).unwrap_or(Value::Null);
    let mut merged = serde_json::Map::new();
    if let Value::Object(def) = defaults {
        for (k, v) in def {
            // A value of the wrong type (a hand-edited ui.json) falls back to the default.
            let field = d.fields.get(&k).filter(|f| std::mem::discriminant(*f) == std::mem::discriminant(&v)).cloned();
            merged.insert(k, field.unwrap_or(v));
        }
    }
    serde_json::from_value(Value::Object(merged)).unwrap_or_default()
}

/// Put `s` into the dialog's fields (the per-job fields and the shown section stay).
fn set_fields(d: &mut Dialog, s: &PdfExportSettings) {
    if let Ok(Value::Object(m)) = serde_json::to_value(s) {
        for (k, v) in m {
            d.fields.insert(k, v);
        }
    }
}

/// Select preset `name`: a built-in or one of `saved`. "Custom" and unknown names change
/// nothing.
pub(crate) fn apply_preset(saved: &[PdfExportPreset], d: &mut Dialog, name: &str) {
    let Some(s) = preset_settings(saved, name) else { return };
    set_fields(d, &s);
}

/// Save the dialog's settings as preset `name` (replacing a saved one of that name). Built-in
/// names and "Custom" are refused.
pub(crate) fn save_preset(app: &mut DesignApp, d: &mut Dialog, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name == "Custom" || BUILTIN_PRESETS.contains(&name) {
        return Err(i18n::tr(&app.ui.language, "Choose a name that isn't a built-in preset").to_string());
    }
    let settings = PdfExportSettings { preset: name.to_string(), ..settings_from(d) };
    let presets = &mut app.ui.pdf_export_presets;
    match presets.iter_mut().find(|p| p.name == name) {
        Some(p) => p.settings = settings,
        None => presets.push(PdfExportPreset { name: name.to_string(), settings }),
    }
    d.fields.insert("preset".into(), json!(name));
    Ok(())
}

/// The resolutions `file.exportPdf` accepts (its `ImageSampling::PPI_RANGE`).
const PPI_RANGE: std::ops::RangeInclusive<f64> = 9.0..=2400.0;

/// A resolution field: pixels per inch within the exporter's range.
fn ppi(label: &str, v: &str) -> Result<f64, String> {
    let n: f64 = v.trim().parse().map_err(|_| format!("{label}: `{v}` isn't a resolution"))?;
    if !PPI_RANGE.contains(&n) {
        return Err(format!("{label}: {n} ppi is outside {}–{} ppi", PPI_RANGE.start(), PPI_RANGE.end()));
    }
    Ok(n)
}

/// A measurement field in points; a bare number is in `unit`.
fn measure(label: &str, v: &str, unit: Unit) -> Result<f64, String> {
    let n = parse_measure(v, unit).map_err(|_| format!("{label}: `{v}` isn't a measurement"))?;
    if !n.is_finite() || !(0.0..=1000.0).contains(&n) {
        return Err(format!("{label}: {v} is outside 0–1000 pt"));
    }
    Ok(n)
}

/// The `file.exportPdf` parameters for `s` (without pages, title or path). Bleed values are in
/// `unit` when they have none of their own. An invalid number is an error naming the field.
pub(crate) fn export_params(s: &PdfExportSettings, unit: Unit) -> Result<Value, String> {
    let class = |prefix: &str, down: &str, target: &str, above: &str, compression: &str, quality: &str| -> Result<Value, String> {
        // Without downsampling the fields are disabled: a stale value in them doesn't block.
        let resample = down != "none";
        let target = if resample { ppi(&format!("{prefix} resolution"), target)? } else { 300.0 };
        let above = if resample { ppi(&format!("{prefix} threshold"), above)? } else { 450.0 };
        Ok(json!({"downsample": down, "ppi": target, "above": above.max(target), "compression": compression, "quality": quality}))
    };
    let images = json!({
        "color": class("Color images", &s.color_downsample, &s.color_ppi, &s.color_above, &s.color_compression, &s.color_quality)?,
        "gray": class("Grayscale images", &s.gray_downsample, &s.gray_ppi, &s.gray_above, &s.gray_compression, &s.gray_quality)?,
        "mono": class("Monochrome images", &s.mono_downsample, &s.mono_ppi, &s.mono_above, "zip", "maximum")?,
        "cropToFrames": s.crop_to_frames,
    });
    let pt = |label: &str, v: &str| measure(label, v, Unit::Points);
    let mut p = json!({
        "standard": s.standard,
        "spreads": s.spreads,
        "bleed": s.bleed,
        "slug": s.slug,
        "tagged": s.tagged,
        "media": s.media,
        "compressText": s.compress_text,
        "images": images,
        "marks": {
            "crop": s.marks_crop,
            "bleed": s.marks_bleed,
            "registration": s.marks_registration,
            "colorBars": s.marks_color_bars,
            "pageInfo": s.marks_page_info,
            "weight": pt("Mark weight", &s.marks_weight)?.max(0.05),
            "offset": pt("Mark offset", &s.marks_offset)?,
        },
        "output": {
            "conversion": s.conversion,
            "includeProfile": s.include_profile,
        },
    });
    if !s.destination.is_empty() {
        p["output"]["destination"] = json!(s.destination);
    }
    if !s.intent.is_empty() {
        p["output"]["intent"] = json!(s.intent);
    }
    if s.bleed && !s.use_doc_bleed {
        p["bleedValues"] = json!([
            measure("Bleed top", &s.bleed_top, unit)?,
            measure("Bleed bottom", &s.bleed_bottom, unit)?,
            measure("Bleed inside", &s.bleed_inside, unit)?,
            measure("Bleed outside", &s.bleed_outside, unit)?,
        ]);
    }
    // No flattening is said outright, so the export doesn't fall back to the global flattener.
    p["flatten"] = if s.flatten.is_empty() || s.flatten == "none" { json!(false) } else { json!(s.flatten) };
    if s.view != "default" && !s.view.is_empty() {
        p["view"] = json!(s.view);
    }
    if s.layout != "default" && !s.layout.is_empty() {
        p["pageLayout"] = json!(s.layout);
    }
    if s.full_screen {
        p["fullScreen"] = json!(true);
    }
    if s.bookmarks_panel {
        p["bookmarksPanel"] = json!(true);
    }
    Ok(p)
}

/// The settings preset `name` stands for: a built-in, or one of `saved`. `None` for an unknown
/// name.
pub(crate) fn preset_settings(saved: &[PdfExportPreset], name: &str) -> Option<PdfExportSettings> {
    builtin(name).or_else(|| saved.iter().find(|p| p.name == name).map(|p| PdfExportSettings { preset: name.to_string(), ..p.settings.clone() }))
}

/// The `file.exportPdf` parameters of preset `name` (built-in or saved), for other places that
/// make a PDF with a preset, such as a package's PDF (File › Package's PDF Preset).
/// `None` for an unknown name.
pub(crate) fn preset_params(saved: &[PdfExportPreset], name: &str, unit: Unit) -> Option<Result<Value, String>> {
    preset_settings(saved, name).map(|s| export_params(&s, unit))
}

/// Problems with the settings worth knowing before exporting (the Summary's warnings).
pub(crate) fn warnings(s: &PdfExportSettings, cmyk_working: &str) -> Vec<&'static str> {
    let mut w = Vec::new();
    let profiles = designcraft_color::cms::profiles();
    let kind = |name: &str| profiles.iter().find(|p| p.name == name).map(|p| p.kind);
    let rgb_dest = !s.destination.is_empty() && kind(&s.destination) == Some(designcraft_color::cms::ProfileKind::Rgb);
    let pdfx = s.standard == "x4" || s.standard == "x1a";
    if pdfx && s.conversion != "none" && rgb_dest {
        w.push("PDF/X needs a CMYK destination: colours will not be converted to the RGB profile chosen.");
    }
    if s.standard == "a2b" && s.conversion != "none" && !rgb_dest {
        w.push("PDF/A output is RGB: conversion to a CMYK destination is left out.");
    }
    if s.standard == "x1a" && s.conversion == "none" {
        w.push("PDF/X-1a allows only CMYK and spot colours: RGB in the document will fail its check. Choose a Color Conversion.");
    }
    if pdfx && !s.bleed {
        w.push("Most printers need the bleed in a PDF/X file.");
    }
    if s.color_compression == "jpeg" && s.color_quality == "minimum" {
        w.push("Minimum JPEG quality shows visible artefacts in print.");
    }
    if s.conversion == "destination" && !s.destination.is_empty() && s.destination != cmyk_working && !rgb_dest {
        w.push("CMYK colours are re-separated for the destination; their numbers change. Preserve Numbers keeps them.");
    }
    w
}

/// The Summary: every setting in a line, then the warnings.
pub(crate) fn summary(lang: &str, s: &PdfExportSettings) -> Vec<String> {
    let tr = |t: &str| i18n::tr(lang, t).to_string();
    let onoff = |b: bool| tr(if b { "On" } else { "Off" });
    let down = |d: &str| {
        tr(match d {
            "average" => "Average Downsampling",
            "subsample" => "Subsampling",
            "bicubic" => "Bicubic Downsampling",
            _ => "Do Not Downsample",
        })
    };
    let compression = |c: &str| {
        tr(match c {
            "jpeg" => "JPEG",
            "zip" => "ZIP",
            _ => "Automatic (JPEG)",
        })
    };
    let quality = |q: &str| {
        tr(match q {
            "minimum" => "Minimum",
            "low" => "Low",
            "medium" => "Medium",
            "high" => "High",
            _ => "Maximum",
        })
    };
    let images = |d: &str, p: &str, a: &str, c: &str, q: &str| {
        let encoding = if c == "zip" { compression(c) } else { format!("{}, {}", compression(c), quality(q)) };
        if d == "none" { format!("{}, {encoding}", down(d)) } else { format!("{} {p} ppi (> {a} ppi), {encoding}", down(d)) }
    };
    let conversion = tr(match s.conversion.as_str() {
        "destination" => "Convert to Destination",
        "preserveNumbers" => "Convert to Destination (Preserve Numbers)",
        _ => "No Color Conversion",
    });
    let dest = if s.destination.is_empty() { tr("Working space") } else { s.destination.clone() };
    let mut marks: Vec<String> = Vec::new();
    for (on, name) in [
        (s.marks_crop, "Crop Marks"),
        (s.marks_bleed, "Bleed Marks"),
        (s.marks_registration, "Registration Marks"),
        (s.marks_color_bars, "Color Bars"),
        (s.marks_page_info, "Page Information"),
    ] {
        if on {
            marks.push(tr(name));
        }
    }
    let mut lines = vec![
        format!("{}: {}", tr("Preset"), tr(&s.preset)),
        format!("{}: {}", tr("Standard"), standard_label(&s.standard)),
        format!("{}: {}", tr("Export As"), tr(if s.spreads { "Spreads" } else { "Pages" })),
        format!("{}: {}", tr("Color Images"), images(&s.color_downsample, &s.color_ppi, &s.color_above, &s.color_compression, &s.color_quality)),
        format!("{}: {}", tr("Grayscale Images"), images(&s.gray_downsample, &s.gray_ppi, &s.gray_above, &s.gray_compression, &s.gray_quality)),
        format!("{}: {}", tr("Monochrome Images"), images(&s.mono_downsample, &s.mono_ppi, &s.mono_above, "zip", "maximum")),
        format!("{}: {}", tr("Crop Image Data to Frames"), onoff(s.crop_to_frames)),
        format!("{}: {}", tr("Compress Text and Line Art"), onoff(s.compress_text)),
        format!("{}: {}", tr("Marks"), if marks.is_empty() { tr("None") } else { marks.join(", ") }),
        format!(
            "{}: {}",
            tr("Bleed"),
            if !s.bleed {
                tr("None")
            } else if s.use_doc_bleed {
                tr("Document Bleed Settings")
            } else {
                format!("{} / {} / {} / {}", s.bleed_top, s.bleed_bottom, s.bleed_inside, s.bleed_outside)
            }
        ),
        format!("{}: {}", tr("Include Slug Area"), onoff(s.slug)),
        format!("{}: {}", tr("Color Conversion"), conversion),
    ];
    if s.conversion != "none" || s.include_profile {
        lines.push(format!("{}: {}", tr("Destination"), dest));
    }
    if s.conversion != "none" {
        let intent = tr(match s.intent.as_str() {
            "perceptual" => "Perceptual",
            "relative" => "Relative Colorimetric",
            "saturation" => "Saturation",
            "absolute" => "Absolute Colorimetric",
            _ => "Use Color Settings",
        });
        lines.push(format!("{}: {}", tr("Rendering Intent"), intent));
    }
    lines.push(format!(
        "{}: {}",
        tr("Profile Inclusion Policy"),
        tr(if s.include_profile { "Include Destination Profile" } else { "Don't Include Profiles" })
    ));
    lines.push(format!("{}: {}", tr("Create Tagged PDF"), onoff(s.tagged)));
    let flatten = tr(match s.flatten.as_str() {
        "high" => "High Resolution",
        "medium" => "Medium Resolution",
        "low" => "Low Resolution",
        _ => "None",
    });
    lines.push(format!("{}: {}", tr("Transparency Flattener"), flatten));
    lines
}

fn standard_label(s: &str) -> &'static str {
    match s {
        "x1a" => "PDF/X-1a:2003",
        "x4" => "PDF/X-4",
        "a2b" => "PDF/A-2b",
        _ => "None",
    }
}

/// The PDF version a standard writes (the Compatibility InDesign lets you pick follows from the
/// standard here).
fn compatibility(standard: &str) -> &'static str {
    match standard {
        "x1a" => "PDF 1.4",
        "x4" => "PDF 1.6",
        _ => "PDF 1.7",
    }
}

/// The dialog's preferred width (the host narrows it on a small screen).
pub(crate) const WIDTH: f32 = 780.0;

const SECTIONS: &[(&str, &str)] = &[
    ("general", "General"),
    ("compression", "Compression"),
    ("marks", "Marks and Bleeds"),
    ("output", "Output"),
    ("advanced", "Advanced"),
    ("summary", "Summary"),
];

const DOWNSAMPLE: &[(&str, &str)] =
    &[("none", "Do Not Downsample"), ("average", "Average Downsampling to"), ("subsample", "Subsampling to"), ("bicubic", "Bicubic Downsampling to")];

const COMPRESSION: &[(&str, &str)] = &[("auto", "Automatic (JPEG)"), ("jpeg", "JPEG"), ("zip", "ZIP")];

const QUALITY: &[(&str, &str)] = &[("minimum", "Minimum"), ("low", "Low"), ("medium", "Medium"), ("high", "High"), ("maximum", "Maximum")];

/// Seed the dialog the first time it draws: the section, the page range mode, and the bleed
/// fields from the document while they follow it.
fn seed(app: &DesignApp, d: &mut Dialog) {
    if d.fields.contains_key("section") {
        return;
    }
    d.fields.insert("section".into(), json!("general"));
    let pages = d.s("pages");
    let mode = if pages.trim().is_empty() || pages == "all" { "all" } else { "range" };
    d.fields.insert("pagesMode".into(), json!(mode));
    if let Some(st) = app.session.active() {
        d.unit = st.doc.settings.horizontal_units;
        if d.b("useDocBleed") {
            let b = st.doc.settings.bleed;
            for (k, v) in ["bleedTop", "bleedBottom", "bleedInside", "bleedOutside"].iter().zip(b) {
                d.fields.insert((*k).into(), json!(format_measure(v, d.unit)));
            }
        }
    }
}

/// A bold heading over a page.
fn heading(ui: &mut Ui, text: String) {
    Text::new(text).role(TypeRole::BodyStrong).show(ui);
}

/// A muted note that wraps.
fn note(ui: &mut Ui, text: String) {
    Text::new(text).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
}

/// `body` under the side label `label`, with `help` shown for it.
fn helped(ui: &mut Ui, label: &str, salt: &str, help: &str, body: impl FnOnce(&mut Ui)) {
    let mut body = Some(body);
    Field::new(label.to_owned()).id_salt(("pdf_export_field", salt.to_owned())).help(Help::Text(help.to_owned().into())).show(ui, |ui, _| {
        if let Some(body) = body.take() {
            body(ui);
        }
    });
}

/// A text field that can't be edited, showing `value`.
fn shown(ui: &mut Ui, label: &str, salt: &str, value: String) {
    TextField::new(label.to_owned(), Bind::given(value)).id_salt(("pdf_export_shown", salt.to_owned())).width_chars(30).enabled(false).show(ui);
}

/// The least height of the pages, so OK and Cancel stay where they are from page to page.
const PAGE_HEIGHT: f32 = 470.0;

/// The whole dialog body: preset and standard on top, the sections beside the page shown.
pub(crate) fn body(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    seed(app, d);
    let lang = app.ui.language.clone();
    let tr = |s: &str| i18n::tr(&lang, s).to_string();
    let before = settings_from(d);
    let mut preset_clicked = false;
    Stack::new().id_salt("pdf_export").fill_width().show(ui, |ui, _| {
        // Why the last OK didn't export (a field that doesn't parse, a refused option, a failed write): the dialog stays
        // open with the settings as they were.
        let status = d.s("status");
        if !status.is_empty() {
            Text::new(status).tone(Tone::Bad).sizing(Sizing::FillWidth).show(ui);
        }
        FieldGroup::new(tr("Export PDF")).id_salt("pdf_export_top").show(ui, |ui, _| {
            let presets: Vec<(String, String)> = BUILTIN_PRESETS
                .iter()
                .map(|p| ((*p).to_owned(), format!("[{}]", tr(p))))
                .chain(app.ui.pdf_export_presets.iter().map(|p| (p.name.clone(), format!("[{}]", p.name))))
                .chain(std::iter::once(("Custom".to_owned(), tr("Custom"))))
                .collect();
            field(ui, &tr("Preset:"), "pdf_preset", |ui| {
                if let Some(next) = picker(ui, "pdf_preset", &tr("Preset:"), &d.s("preset"), &presets, false) {
                    d.fields.insert("preset".into(), json!(next));
                    preset_clicked = true;
                }
            });
            let standards = captioned(&lang, &[("none", "None"), ("x1a", "PDF/X-1a:2003"), ("x4", "PDF/X-4"), ("a2b", "PDF/A-2b")]);
            field(ui, &tr("Standard:"), "pdf_standard", |ui| {
                Row::new().id_salt("pdf_export_standard_row").show(ui, |ui, _| {
                    select(ui, d, "standard", &tr("Standard:"), &standards, true);
                    note(ui, format!("{} {}", tr("Compatibility:"), compatibility(&d.s("standard"))));
                });
            });
        });
        if preset_clicked {
            let p = d.s("preset");
            apply_preset(&app.ui.pdf_export_presets, d, &p);
        }
        let sections: Vec<(&str, String)> = SECTIONS.iter().map(|(id, caption)| (*id, tr(caption))).collect();
        Row::new().id_salt("pdf_export_layout").fill_width().gap(Gap::Section).least_height(PAGE_HEIGHT).show(ui, |ui, _| {
            Stack::new().id_salt("pdf_export_sections").show(ui, |ui, _| {
                if let Some(next) = super::framework::section_list(ui, "pdf_export_sections", tr("Export PDF"), &sections, &d.s("section")) {
                    d.fields.insert("section".into(), json!(next));
                }
            });
            Divider::vertical().show(ui);
            Stack::new().id_salt("pdf_export_page").fill_width().show(ui, |ui, _| match d.s("section").as_str() {
                "compression" => compression(&lang, ui, d),
                "marks" => marks(app, &lang, ui, d),
                "output" => output(app, &lang, ui, d),
                "advanced" => advanced(&lang, ui, d),
                "summary" => summary_section(app, &lang, ui, d),
                _ => general(app, &lang, ui, d),
            });
        });
    });
    // Any setting edited by hand: the settings are no longer that preset.
    if !preset_clicked {
        let after = PdfExportSettings { preset: String::new(), ..settings_from(d) };
        let before = PdfExportSettings { preset: String::new(), ..before };
        if after != before {
            d.fields.insert("preset".into(), json!("Custom"));
        }
    }
}

/// A pick from the General section's layout list: `layout`'s pages as the range, or all pages.
pub(crate) fn pick_layout(d: &mut Dialog, layout: Option<&designcraft_doc::LayoutRange>) {
    match layout {
        Some(l) => {
            d.fields.insert("pagesMode".into(), json!("range"));
            d.fields.insert("pages".into(), json!(format!("{}-{}", l.start.saturating_add(1), l.end)));
        }
        None => {
            d.fields.insert("pagesMode".into(), json!("all"));
        }
    }
}

fn general(app: &DesignApp, lang: &str, ui: &mut Ui, d: &mut Dialog) {
    let tr = |s: &str| i18n::tr(lang, s).to_string();
    heading(ui, tr("General"));
    TextField::new(tr("Description:"), Bind::given(tr(description(&d.s("preset")))))
        .lines(3)
        .limit(None::<usize>)
        .sizing(Sizing::FillWidth)
        .id_salt("pdf_export_description")
        .enabled(false)
        .show(ui);
    GroupBox::new(tr("Pages"), None).id_salt("pdf_export_pages").show(ui, |ui, _| {
        let before = d.s("pages");
        let mode = if d.s("pagesMode") == "range" { "range" } else { "all" };
        let picked = RadioGroup::new(tr("Pages"), Bind::given(mode.to_owned())).id_salt("pdf_export_pages_mode").show(ui, |ui, _| {
            Row::new().id_salt("pdf_export_pages_row").show(ui, |ui, _| {
                Radio::new("all".to_owned()).label(tr("All")).id_salt("pdf_export_pages_all").show(ui);
                Radio::new("range".to_owned()).label(tr("Range:")).id_salt("pdf_export_pages_range").show(ui);
                text_chars(ui, d, "pages", &tr("Range:"), true, 12);
            });
        });
        if let Some(next) = picked.output.events.landed().filter(|next| *next != mode).cloned() {
            d.fields.insert("pagesMode".into(), json!(next));
        }
        // Typing a range picks Range.
        if d.s("pages") != before {
            d.fields.insert("pagesMode".into(), json!("range"));
        }
        // Alternate layouts: one pick puts a layout's pages in the range.
        let layouts = app.session.active().map(|st| st.doc.layouts()).unwrap_or_default();
        if layouts.len() > 1 {
            let choices: Vec<(String, String)> =
                std::iter::once(("all".to_owned(), tr("All"))).chain(layouts.iter().map(|l| (l.name.clone(), l.name.clone()))).collect();
            if let Some(next) = picker(ui, "pdf_layout", &tr("Layout\u{2026}"), &tr("Layout\u{2026}"), &choices, false) {
                pick_layout(d, layouts.iter().find(|l| l.name == next));
            }
        }
        let spreads = if d.b("spreads") { "spreads" } else { "pages" };
        let export_as = RadioGroup::new(tr("Export As"), Bind::given(spreads.to_owned())).id_salt("pdf_export_as").show(ui, |ui, _| {
            Row::new().id_salt("pdf_export_as_row").show(ui, |ui, _| {
                Radio::new("pages".to_owned()).label(tr("Pages")).id_salt("pdf_export_as_pages").show(ui);
                Radio::new("spreads".to_owned()).label(tr("Spreads")).id_salt("pdf_export_as_spreads").show(ui);
            });
        });
        if let Some(next) = export_as.output.events.landed().filter(|next| *next != spreads).cloned() {
            d.fields.insert("spreads".into(), json!(next == "spreads"));
        }
    });
    GroupBox::new(tr("Viewing"), None).id_salt("pdf_export_viewing").show(ui, |ui, _| {
        FieldGroup::new(tr("Viewing")).id_salt("pdf_export_viewing_fields").show(ui, |ui, _| {
            let views = captioned(lang, &[("default", "Default"), ("fitPage", "Fit Page"), ("fitWidth", "Fit Width"), ("actual", "Actual Size")]);
            field(ui, &tr("View:"), "pdf_view", |ui| select(ui, d, "view", &tr("View:"), &views, true));
            let layouts = captioned(
                lang,
                &[
                    ("default", "Default"),
                    ("single", "Single Page"),
                    ("continuous", "Single Page Continuous"),
                    ("twoUp", "Two-Up (Facing)"),
                    ("twoUpCover", "Two-Up (Cover Page)"),
                    ("twoUpContinuous", "Two-Up Continuous (Cover Page)"),
                ],
            );
            field(ui, &tr("Layout:"), "pdf_view_layout", |ui| select(ui, d, "layout", &tr("Layout:"), &layouts, true));
        });
        check(ui, d, "fullScreen", &tr("Open in Full Screen Mode"), true);
    });
    GroupBox::new(tr("Options"), None).id_salt("pdf_export_options").show(ui, |ui, _| {
        check(ui, d, "tagged", &tr("Create Tagged PDF"), true);
        check(ui, d, "bookmarksPanel", &tr("Show Bookmarks Panel"), true);
        check(ui, d, "media", &tr("Include Video and Sound"), true);
    });
}

/// One image class's group in Compression.
fn image_class(lang: &str, ui: &mut Ui, d: &mut Dialog, title: &str, prefix: &str, mono: bool) {
    let tr = |s: &str| i18n::tr(lang, s).to_string();
    let key = |k: &str| format!("{prefix}{k}");
    GroupBox::new(tr(title), None).id_salt(("pdf_export_class", prefix.to_owned())).show(ui, |ui, _| {
        FieldGroup::new(tr(title)).id_salt(("pdf_export_class_fields", prefix.to_owned())).show(ui, |ui, _| {
            let resample = d.s(&key("Downsample")) != "none";
            let downsample = captioned(lang, DOWNSAMPLE);
            field(ui, &tr("Downsampling:"), &key("Downsample"), |ui| {
                Row::new().id_salt(("pdf_export_downsample_row", prefix.to_owned())).show(ui, |ui, _| {
                    select(ui, d, &key("Downsample"), &tr("Downsampling:"), &downsample, true);
                    text_chars(ui, d, &key("Ppi"), &tr("pixels per inch"), resample, 6);
                    note(ui, tr("pixels per inch"));
                });
            });
            field(ui, &tr("for images above:"), &key("Above"), |ui| {
                Row::new().id_salt(("pdf_export_above_row", prefix.to_owned())).show(ui, |ui, _| {
                    text_chars(ui, d, &key("Above"), &tr("for images above:"), resample, 6);
                    note(ui, tr("pixels per inch"));
                });
            });
            field(ui, &tr("Compression:"), &key("Compression"), |ui| {
                if mono {
                    note(ui, tr("ZIP"));
                } else {
                    let compression = captioned(lang, COMPRESSION);
                    select(ui, d, &key("Compression"), &tr("Compression:"), &compression, true);
                }
            });
            if !mono {
                let lossy = d.s(&key("Compression")) != "zip";
                let quality = captioned(lang, QUALITY);
                field(ui, &tr("Image Quality:"), &key("Quality"), |ui| select(ui, d, &key("Quality"), &tr("Image Quality:"), &quality, lossy));
            }
        });
    });
}

fn compression(lang: &str, ui: &mut Ui, d: &mut Dialog) {
    let tr = |s: &str| i18n::tr(lang, s).to_string();
    heading(ui, tr("Compression"));
    image_class(lang, ui, d, "Color Images", "color", false);
    image_class(lang, ui, d, "Grayscale Images", "gray", false);
    image_class(lang, ui, d, "Monochrome Images", "mono", true);
    check(ui, d, "compressText", &tr("Compress Text and Line Art"), true);
    check(ui, d, "cropToFrames", &tr("Crop Image Data to Frames"), true);
    note(ui, tr("Resolution is measured at the size each image is placed. Black-and-white images stay lossless."));
}

const MARK_KEYS: [(&str, &str); 5] = [
    ("marksCrop", "Crop Marks"),
    ("marksBleed", "Bleed Marks"),
    ("marksRegistration", "Registration Marks"),
    ("marksColorBars", "Color Bars"),
    ("marksPageInfo", "Page Information"),
];

fn marks(app: &DesignApp, lang: &str, ui: &mut Ui, d: &mut Dialog) {
    let tr = |s: &str| i18n::tr(lang, s).to_string();
    heading(ui, tr("Marks and Bleeds"));
    GroupBox::new(tr("Marks"), None).id_salt("pdf_export_marks").show(ui, |ui, _| {
        // All Printer's Marks: on when every mark is, mixed when some are.
        let on = MARK_KEYS.iter().filter(|(k, _)| d.b(k)).count();
        let all = if on == 0 {
            Mixed::Same(false)
        } else if on == MARK_KEYS.len() {
            Mixed::Same(true)
        } else {
            Mixed::Mixed
        };
        let out = Checkbox::new(Bind::given(all)).label(tr("All Printer's Marks")).id_salt("pdf_export_all_marks").show(ui);
        if let Some(next) = out.events.committed().copied() {
            for (k, _) in MARK_KEYS {
                d.fields.insert(k.into(), json!(next));
            }
        }
        Stack::new().id_salt("pdf_export_mark_list").indent(1).show(ui, |ui, _| {
            for (k, label) in MARK_KEYS {
                check(ui, d, k, &tr(label), true);
            }
        });
        FieldGroup::new(tr("Marks")).id_salt("pdf_export_mark_sizes").show(ui, |ui, _| {
            let weights: Vec<(String, String)> = ["0.125", "0.25", "0.5"].iter().map(|w| ((*w).to_owned(), format!("{w} pt"))).collect();
            field(ui, &tr("Weight:"), "pdf_mark_weight", |ui| select(ui, d, "marksWeight", &tr("Weight:"), &weights, true));
            // A bare number is in points; "2 mm" works too.
            field(ui, &tr("Offset:"), "pdf_mark_offset", |ui| {
                text_chars(ui, d, "marksOffset", &tr("Offset:"), true, 8);
            });
        });
    });
    GroupBox::new(tr("Bleed and Slug"), None).id_salt("pdf_export_bleed").show(ui, |ui, _| {
        check(ui, d, "bleed", &tr("Include Bleed"), true);
        let bleed = d.b("bleed");
        let was = d.b("useDocBleed");
        check(ui, d, "useDocBleed", &tr("Use Document Bleed Settings"), bleed);
        // Back to the document's: show its values again.
        if d.b("useDocBleed")
            && !was
            && let Some(st) = app.session.active()
        {
            for (k, v) in ["bleedTop", "bleedBottom", "bleedInside", "bleedOutside"].iter().zip(st.doc.settings.bleed) {
                d.fields.insert((*k).into(), json!(format_measure(v, d.unit)));
            }
        }
        let custom = bleed && !d.b("useDocBleed");
        FieldGroup::new(tr("Bleed and Slug")).id_salt("pdf_export_bleed_fields").show(ui, |ui, _| {
            for (caption, key) in [("Top:", "bleedTop"), ("Bottom:", "bleedBottom"), ("Inside:", "bleedInside"), ("Outside:", "bleedOutside")] {
                field(ui, &tr(caption), key, |ui| {
                    text_chars(ui, d, key, &tr(caption), custom, 8);
                });
            }
        });
        check(ui, d, "slug", &tr("Include Slug Area"), true);
    });
}

/// Output's hover help: what the control under the pointer does (our own words).
fn output_help(key: &str) -> &'static str {
    match key {
        "conversion" => {
            "No Color Conversion writes colours as they were defined. Convert to Destination converts every colour to the destination profile. Preserve Numbers converts only colours of the other model (RGB for a CMYK destination) and keeps the numbers of the rest."
        }
        "destination" => "The profile of the press or device the PDF is made for. Converted colours and the output intent use it.",
        "include" => {
            "Include Destination Profile writes the destination as the PDF's output intent, so a RIP or viewer knows the printing condition. PDF/X always includes it."
        }
        "inks" => "The Ink Manager sets which spot inks print as process colours and which are aliased to another ink.",
        "intent" => {
            "How colours outside the destination's gamut are brought in. Perceptual keeps the relations between colours, Relative Colorimetric keeps in-gamut colours exact, Saturation keeps colours vivid, Absolute Colorimetric also simulates the paper white."
        }
        "load" => {
            "Load a CMYK ICC profile (.icc or .icm) from disk, such as an uncoated or newspaper press condition, and use it as the destination."
        }
        "pdfx" => "The printing condition a PDF/X file names: the destination profile and its registered characterisation.",
        _ => "Position the pointer over a heading to view a description.",
    }
}

fn output(app: &mut DesignApp, lang: &str, ui: &mut Ui, d: &mut Dialog) {
    use designcraft_color::cms::{ProfileKind, SRGB};
    let tr = |s: &str| i18n::tr(lang, s).to_string();
    heading(ui, tr("Output"));
    let profiles = designcraft_color::cms::profiles();
    let pdfx = matches!(d.s("standard").as_str(), "x4" | "x1a");
    GroupBox::new(tr("Color"), None).id_salt("pdf_export_color").show(ui, |ui, _| {
        FieldGroup::new(tr("Color")).id_salt("pdf_export_color_fields").show(ui, |ui, _| {
            let conversions = captioned(
                lang,
                &[
                    ("none", "No Color Conversion"),
                    ("destination", "Convert to Destination"),
                    ("preserveNumbers", "Convert to Destination (Preserve Numbers)"),
                ],
            );
            helped(ui, &tr("Color Conversion:"), "conversion", &tr(output_help("conversion")), |ui| {
                select(ui, d, "conversion", &tr("Color Conversion:"), &conversions, true);
            });
            // PDF/X takes only a CMYK destination; an RGB destination is sRGB (vector colours can't carry another RGB
            // profile).
            let destinations: Vec<(String, String)> = std::iter::once((String::new(), tr("Working CMYK space")))
                .chain(
                    profiles
                        .iter()
                        .filter(|p| p.kind == ProfileKind::Cmyk || (!pdfx && p.kind == ProfileKind::Rgb && p.name == SRGB))
                        .map(|p| (p.name.clone(), crate::rtl::isolate(&p.name))),
                )
                .collect();
            let needs_dest = d.s("conversion") != "none" || d.b("includeProfile") || pdfx;
            helped(ui, &tr("Destination:"), "destination", &tr(output_help("destination")), |ui| {
                select(ui, d, "destination", &tr("Destination:"), &destinations, needs_dest);
            });
            let intents = captioned(
                lang,
                &[
                    ("", "Use Color Settings"),
                    ("perceptual", "Perceptual"),
                    ("relative", "Relative Colorimetric"),
                    ("saturation", "Saturation"),
                    ("absolute", "Absolute Colorimetric"),
                ],
            );
            let converting = d.s("conversion") != "none";
            helped(ui, &tr("Rendering Intent:"), "intent", &tr(output_help("intent")), |ui| {
                select(ui, d, "intent", &tr("Rendering Intent:"), &intents, converting);
            });
            // PDF/X always includes the destination.
            if pdfx && !d.b("includeProfile") {
                d.fields.insert("includeProfile".into(), json!(true));
            }
            let inclusion = captioned(lang, &[("false", "Don't Include Profiles"), ("true", "Include Destination Profile")]);
            let shown_inclusion = if d.b("includeProfile") { "true" } else { "false" };
            helped(ui, &tr("Profile Inclusion Policy:"), "include", &tr(output_help("include")), |ui| {
                if let Some(next) = picker(ui, "pdf_include", &tr("Profile Inclusion Policy:"), shown_inclusion, &inclusion, false)
                    && !pdfx
                {
                    d.fields.insert("includeProfile".into(), json!(next == "true"));
                }
            });
        });
        // A press profile that isn't built in (an uncoated or newspaper condition, say). The open dialog answers later;
        // `load_profile` then updates this dialog.
        if Button::new(tr("Load Profile\u{2026}")).id_salt("pdf_export_load_profile").show(ui).clicked()
            && let Err(e) = app.ask_open("icc", Bound::App, load_profile)
        {
            app.status_error("Export PDF", e);
        }
        note(ui, tr(output_help("load")));
    });
    GroupBox::new(tr("Ink Manager"), None).id_salt("pdf_export_inks").show(ui, |ui, _| {
        note(ui, tr(output_help("inks")));
        ink_manager(app, lang, ui);
    });
    GroupBox::new("PDF/X".to_owned(), None).id_salt("pdf_export_pdfx").show(ui, |ui, _| {
        note(ui, tr(output_help("pdfx")));
        let working = designcraft_color::cms::active_settings().cmyk;
        let dest = d.s("destination");
        let dest = if dest.is_empty() { working } else { dest };
        let (name, condition, id, registry) = if pdfx {
            let registered = dest == designcraft_color::cms::COATED_FOGRA39;
            (
                dest.clone(),
                dest.clone(),
                if registered { "FOGRA39".to_owned() } else { "Custom".to_owned() },
                if registered { "http://www.color.org".to_owned() } else { String::new() },
            )
        } else {
            ("N/A".to_owned(), "N/A".to_owned(), "N/A".to_owned(), "N/A".to_owned())
        };
        FieldGroup::new("PDF/X".to_owned()).id_salt("pdf_export_pdfx_fields").show(ui, |ui, _| {
            for (label, salt, value) in [
                ("Output Intent Profile Name:", "pdfx_profile", &name),
                ("Output Condition Name:", "pdfx_condition", &condition),
                ("Output Condition Identifier:", "pdfx_identifier", &id),
                ("Registry Name:", "pdfx_registry", &registry),
            ] {
                field(ui, &tr(label), salt, |ui| shown(ui, &tr(label), salt, value.clone()));
            }
        });
    });
}

/// Load Profile…: the chosen ICC profile is loaded (and again at the next start, as Color
/// Settings' Load Profile does); a CMYK one becomes the open Export PDF dialog's destination.
pub(crate) fn load_profile(app: &mut DesignApp, path: String) -> Result<Value, String> {
    let info = match app.session.execute("color.loadProfile", &json!({"path": path})) {
        Ok(info) => info,
        Err(e) => {
            app.status_error("Export PDF", e);
            return Ok(Value::Null);
        }
    };
    app.ui.color_profiles.retain(|p| p != &path);
    app.ui.color_profiles.push(path);
    let lang = app.ui.language.clone();
    let Some(d) = app.ui.dialog.as_mut().filter(|d| d.id == "pdfExport") else { return Ok(Value::Null) };
    match (info["name"].as_str(), info["kind"].as_str()) {
        (Some(name), Some("cmyk")) => {
            d.fields.insert("destination".into(), json!(name));
        }
        // Loaded for Color Settings and proofing, but not a PDF destination.
        (Some(name), _) => {
            let msg = i18n::tr(&lang, "{name} is loaded; the PDF destination is a CMYK profile or sRGB").replace("{name}", name);
            d.fields.insert("status".into(), json!(msg));
        }
        _ => {}
    }
    Ok(Value::Null)
}

/// The Ink Manager's spot inks, as in the Swatches panel menu.
fn ink_manager(app: &mut DesignApp, lang: &str, ui: &mut Ui) {
    let tr = |s: &str| i18n::tr(lang, s).to_string();
    let Ok(l) = app.session.execute("ink.list", &json!({})) else {
        note(ui, tr("No spot inks"));
        return;
    };
    let all = l["allToProcess"].as_bool().unwrap_or(false);
    let out = Checkbox::new(Bind::given(all)).label(tr("All Spots to Process")).id_salt("pdf_export_all_spots").show(ui);
    if let Some(next) = out.events.committed().copied().filter(|next| *next != all) {
        let _ = app.run("ink.options", json!({"allToProcess": next}));
    }
    let inks = l["inks"].as_array().cloned().unwrap_or_default();
    if inks.is_empty() {
        note(ui, tr("No spot inks"));
    }
    for ink in inks {
        let name = ink["name"].as_str().unwrap_or("").to_owned();
        let process = ink["process"].as_bool().unwrap_or(false);
        let out = Checkbox::new(Bind::given(process))
            .label(format!("{name} \u{2192} {}", tr("process")))
            .id_salt(("pdf_export_ink", name.clone()))
            .enabled(!all)
            .show(ui);
        if let Some(next) = out.events.committed().copied().filter(|next| *next != process) {
            let _ = app.run("ink.options", json!({"ink": name, "toProcess": next}));
        }
    }
}

fn advanced(lang: &str, ui: &mut Ui, d: &mut Dialog) {
    let tr = |s: &str| i18n::tr(lang, s).to_string();
    heading(ui, tr("Advanced"));
    GroupBox::new(tr("Transparency Flattener"), None).id_salt("pdf_export_flattener").show(ui, |ui, _| {
        FieldGroup::new(tr("Transparency Flattener")).id_salt("pdf_export_flattener_fields").show(ui, |ui, _| {
            // "" is No Flattening once chosen; an unchosen "" follows Edit › Transparency Flattener Presets (seeded when
            // the dialog opens). "none" is the same choice from older settings.
            let flatteners =
                captioned(lang, &[("", "None"), ("high", "High Resolution"), ("medium", "Medium Resolution"), ("low", "Low Resolution")]);
            if d.s("flatten") == "none" {
                d.fields.insert("flatten".into(), json!(""));
            }
            field(ui, &tr("Preset:"), "pdf_flatten", |ui| select(ui, d, "flatten", &tr("Preset:"), &flatteners, true));
        });
        note(ui, tr("Spreads with transparency are flattened at the preset's resolution. PDF/X-1a always flattens."));
    });
    GroupBox::new(tr("Document"), None).id_salt("pdf_export_document").show(ui, |ui, _| {
        FieldGroup::new(tr("Document")).id_salt("pdf_export_document_fields").show(ui, |ui, _| {
            field(ui, &tr("Title:"), "pdf_title", |ui| {
                let out = TextField::new(tr("Title:"), Bind::given(d.s("title")))
                    .placeholder(tr("From File Info"))
                    .width_chars(30)
                    .limit(None::<usize>)
                    .id_salt("pdf_export_title")
                    .show(ui);
                if let Some(next) = out.events.landed().filter(|next| **next != d.s("title")).cloned() {
                    d.fields.insert("title".into(), json!(next));
                }
            });
        });
    });
}

fn summary_section(app: &DesignApp, lang: &str, ui: &mut Ui, d: &mut Dialog) {
    let tr = |s: &str| i18n::tr(lang, s).to_string();
    heading(ui, tr("Summary"));
    let s = settings_from(d);
    GroupBox::new(tr("Summary"), None).id_salt("pdf_export_summary").show(ui, |ui, _| {
        for line in summary(lang, &s) {
            Text::new(line).sizing(Sizing::FillWidth).show(ui);
        }
    });
    let unit = app.session.active().map_or(Unit::Points, |st| st.doc.settings.horizontal_units);
    let mut problems: Vec<String> = warnings(&s, &designcraft_color::cms::active_settings().cmyk).iter().map(|w| tr(w)).collect();
    if let Err(e) = export_params(&s, unit) {
        problems.insert(0, e);
    }
    GroupBox::new(tr("Warnings"), None).id_salt("pdf_export_warnings").show(ui, |ui, _| {
        if problems.is_empty() {
            note(ui, tr("None"));
        }
        for p in &problems {
            Text::new(p.clone()).tone(Tone::Bad).sizing(Sizing::FillWidth).show(ui);
        }
    });
}

/// The footer, before OK and Cancel: a name and Save Preset, and Delete Preset while a saved preset is selected.
pub(crate) fn footer(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let lang = app.ui.language.clone();
    let tr = |s: &str| i18n::tr(&lang, s).to_string();
    Row::new().id_salt("pdf_export_footer").show(ui, |ui, _| {
        let out = TextField::new(tr("Save Preset As:"), Bind::given(d.s("_presetName")))
            .placeholder(tr("My Print Settings"))
            .width_chars(18)
            .id_salt("pdf_export_preset_name")
            .show(ui);
        if let Some(next) = out.events.landed().filter(|next| **next != d.s("_presetName")).cloned() {
            d.fields.insert("_presetName".into(), json!(next));
        }
        if Button::new(tr("Save Preset")).id_salt("pdf_export_save_preset").show(ui).clicked() {
            let name = d.s("_presetName");
            if let Err(e) = save_preset(app, d, &name) {
                app.status(e);
            }
        }
        // A saved preset can be deleted while it is selected.
        let cur = d.s("preset");
        if app.ui.pdf_export_presets.iter().any(|p| p.name == cur)
            && Button::new(tr("Delete Preset")).id_salt("pdf_export_delete_preset").show(ui).clicked()
        {
            app.ui.pdf_export_presets.retain(|p| p.name != cur);
            d.fields.insert("preset".into(), json!("Custom"));
        }
    });
}

/// OK: remember the settings, then pick where to save and export.
pub(crate) fn confirm(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    let settings = settings_from(d);
    let unit = app.session.active().map_or(Unit::Points, |st| st.doc.settings.horizontal_units);
    let mut params = export_params(&settings, unit)?;
    // The flattener is now the dialog's own choice, not the global one's.
    app.ui.pdf_export = PdfExportSettings { flatten_chosen: true, ..settings };
    let pages = d.s("pages");
    if d.s("pagesMode") == "range" && !pages.trim().is_empty() && pages != "all" {
        params["pages"] = json!(pages);
    } else if d.s("pagesMode").is_empty() && !pages.trim().is_empty() && pages != "all" {
        // A dialog that never drew (scripts, tests): a given range applies.
        params["pages"] = json!(pages);
    }
    let title = d.s("title");
    // Without a title the file is named after the document, or after the name it was last
    // exported under (#2712), and the PDF's title comes from File Info.
    let doc_name = app.session.active().map(|st| st.doc.title.clone()).unwrap_or_default();
    if !title.is_empty() {
        params["title"] = json!(title);
    }
    let remembered = app.pdf_export_stem().map(str::to_owned);
    let stem = if !title.is_empty() { title } else { remembered.unwrap_or(doc_name) };
    let name = if stem.is_empty() { "Export.pdf".to_string() } else { format!("{stem}.pdf") };
    // The save dialog answers later; the export runs then, in the document it was asked for.
    app.ask_save(&name, Bound::Document, move |app, path| crate::menus::export_pdf(app, &with_path(&params, "path", path)))
}
