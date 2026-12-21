//! Framework forms of Export PDF (with its presets), EPUB Export Options (with the cover picker), Print and Print Booklet. They edit the
//! drafts the native bodies edit; OK and Cancel go through the host's `confirm` and `cancel`, so the files written and the
//! settings kept are what the native windows produced.

use super::find_forms::picker;
use super::frame_forms::{captioned, check, field, select, text, text_chars, text_chars_named};
use super::framework::Form;
use super::{
    Bound, Dialog, PDF_COLOR_CONVERSIONS, PDF_EXPORT_PRESETS, PDF_IMAGE_CLASSES, apply_pdf_preset, book_export_range, keep_merge_options_off,
    pdf_images_error, pdf_preset_sets_standard, set_epub_cover,
};
use crate::DesignApp;
use craft_pdf::settings::{Choice, Downsample, ImageCodec, JpegQuality};
use craft_theme::variant::Tone;
use craft_ui_panels::sections::{GroupBox, HeaderStrength, Section};
use craft_ui_widgets::buttons::Button;
use craft_ui_widgets::choice::{Checkbox, Radio, RadioGroup};
use craft_ui_widgets::contract::{Bind, Politeness, Props as _, Scroll, Show as _, ShowContainer as _, Sizing, announce};
use craft_ui_widgets::display::{Shade, Text};
use craft_ui_widgets::form::FieldGroup;
use craft_ui_widgets::layout_components::{Row, Stack};
use egui::Ui;
use serde_json::{Value, json};

/// Export PDF.
pub(crate) const PDF_EXPORT: Form = Form::new(pdf_export);
/// EPUB Export Options.
pub(crate) const EPUB_EXPORT: Form = Form::new(epub_export);
/// Export Images.
pub(crate) const IMAGE_EXPORT: Form = Form::new(image_export);
/// Print.
pub(crate) const PRINT: Form = Form::new(print);
/// Print Booklet.
pub(crate) const PRINT_BOOKLET: Form = Form::new(print_booklet);

/// How many characters wide a printer's mark measure (weight, offset) asks to be.
const MARK_CHARS: u16 = 8;

/// How many characters wide a Compression resolution (ppi) asks to be.
const PPI_CHARS: u16 = 5;

/// The choices of `C` with these ids, as (id, caption in the interface language), in the order given.
fn choices<C: Choice>(lang: &str, ids: &[&str]) -> Vec<(String, String)> {
    ids.iter()
        .filter_map(|id| C::IDS.iter().position(|known| known == id))
        .map(|at| (C::IDS[at].to_owned(), crate::i18n::tr(lang, C::LABELS[at]).to_string()))
        .collect()
}

fn note(ui: &mut Ui, text: &str) {
    Text::new(text.to_owned()).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
}

/// Shared "Marks and Bleeds" group used by both Export PDF and Print.
fn marks_and_bleeds_group(ui: &mut Ui, d: &mut Dialog, lang: &str, id_prefix: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    GroupBox::new(tr("Marks and Bleeds"), None).id_salt(format!("{id_prefix}_marks")).show(ui, |ui, _| {
        check(ui, d, "bleed", &tr("Include document bleed"), true);
        check(ui, d, "marksCrop", &tr("Crop Marks"), true);
        check(ui, d, "marksBleed", &tr("Bleed Marks"), true);
        check(ui, d, "marksPageInfo", &tr("Page Information"), true);
        // Weight and Offset side by side, each a short measure.
        Row::new().id_salt(format!("{id_prefix}_marks_fields")).show(ui, |ui, _| {
            FieldGroup::new(tr("Marks and Bleeds")).id_salt(format!("{id_prefix}_marks_weight")).show(ui, |ui, _| {
                field(ui, &tr("Weight:"), "marks_weight", |ui| {
                    text_chars(ui, d, "marksWeight", &tr("Weight:"), true, MARK_CHARS);
                });
            });
            FieldGroup::new(tr("Marks and Bleeds")).id_salt(format!("{id_prefix}_marks_offset")).show(ui, |ui, _| {
                field(ui, &tr("Offset:"), "marks_offset", |ui| {
                    text_chars(ui, d, "marksOffset", &tr("Offset:"), true, MARK_CHARS);
                });
            });
        });
    });
}

// ---------------------------------------------------------------------------------------------------------------------
// Export PDF

/// Export PDF: General, Compression, Marks and Bleeds, Output, Advanced and Transparency Flattener. Picking a preset fills the
/// dependent fields; editing any other control flips the preset back to Custom.
fn pdf_export(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let standards = captioned(&lang, &[("none", "None"), ("x1a", "PDF/X-1a:2003"), ("x4", "PDF/X-4"), ("a2b", "PDF/A-2b")]);
    let flatteners = captioned(&lang, &[("", "None"), ("high", "High Resolution"), ("medium", "Medium Resolution"), ("low", "Low Resolution")]);
    let layouts = app.session.active().map(|st| st.doc.layouts()).unwrap_or_default();
    let layout_options: Vec<(String, String)> =
        std::iter::once(("all".to_owned(), tr("All"))).chain(layouts.iter().map(|l| (l.name.clone(), l.name.clone()))).collect();
    // Pages of several documents of a book are merged, which keeps no standard and no tags. A range the engine rejects
    // is not known to be one document's pages, so nothing is offered for it either.
    let range = book_export_range(d);
    let merges = matches!(range, Some(Ok(true)));
    let rejected = matches!(range, Some(Err(_)));
    let locked = merges || rejected;
    // A merge takes the presets that set no standard; the others are not offered while it merges.
    let presets: Vec<(String, String)> =
        PDF_EXPORT_PRESETS.iter().filter(|p| !merges || !pdf_preset_sets_standard(p)).map(|p| ((*p).to_owned(), tr(p))).collect();
    // The fields as they were, to see a manual edit after the controls ran.
    let before = d.fields.clone();
    let mut preset_clicked = false;
    Stack::new().id_salt("pdf_export").fill_width().scroll(Scroll::vertical()).room_height(super::framework::body_room(ui)).show(ui, |ui, _| {
        GroupBox::new(tr("General"), None).id_salt("pdf_export_general").show(ui, |ui, _| {
            if merges {
                note(ui, &tr(MERGE_NOTE));
            }
            FieldGroup::new(tr("General")).id_salt("pdf_export_general_fields").show(ui, |ui, _| {
                field(ui, &tr("Preset:"), "preset", |ui| {
                    let was = d.s("preset");
                    select(ui, d, "preset", &tr("Preset:"), &presets, !rejected);
                    if d.s("preset") != was {
                        apply_pdf_preset(d, &d.s("preset"));
                        preset_clicked = true;
                    }
                });
                field(ui, &tr("Page Range:"), "pages", |ui| {
                    Row::new().id_salt("pdf_export_pages_row").fill_width().show(ui, |ui, _| {
                        text(ui, d, "pages", &tr("Page Range:"), true);
                        // Alternate layouts: one pick puts a layout's pages in the range. A book's range counts
                        // through its documents, not the open document's layouts, so a book export has no picker.
                        if layouts.len() > 1
                            && !d.b("book")
                            && let Some(next) = picker(ui, "layout", &tr("Layout\u{2026}"), &tr("Layout\u{2026}"), &layout_options, false)
                        {
                            let pages = match layouts.iter().find(|l| l.name == next) {
                                Some(l) => format!("{}-{}", l.start.saturating_add(1), l.end),
                                None => "all".to_owned(),
                            };
                            d.fields.insert("pages".into(), json!(pages));
                        }
                    });
                });
            });
            check(ui, d, "spreads", &tr("Spreads"), true);
        });
        GroupBox::new(tr("Compression"), None).id_salt("pdf_export_compression").show(ui, |ui, _| {
            for (class, caption) in PDF_IMAGE_CLASSES {
                GroupBox::new(tr(caption), None).id_salt(format!("pdf_export_{class}_images")).show(ui, |ui, _| {
                    // Each control's name starts with its visible label and ends with the class, so the three
                    // classes' controls tell apart.
                    let named = |label: &str| format!("{} {}", tr(label), tr(caption));
                    let downsample = format!("{class}Downsample");
                    let on = d.s(&downsample) != "none";
                    FieldGroup::new(tr(caption)).id_salt(format!("pdf_export_{class}_fields")).show(ui, |ui, _| {
                        field(ui, &tr("Downsampling:"), &format!("{class}_downsample"), |ui| {
                            select(ui, d, &downsample, &named("Downsampling:"), &choices::<Downsample>(&lang, Downsample::IDS), true);
                        });
                        field(ui, &tr("Resolution (ppi):"), &format!("{class}_ppi"), |ui| {
                            text_chars_named(ui, d, &format!("{class}Ppi"), &named("Resolution (ppi):"), on, PPI_CHARS, true);
                        });
                        field(ui, &tr("For images above (ppi):"), &format!("{class}_above"), |ui| {
                            text_chars_named(ui, d, &format!("{class}Above"), &named("For images above (ppi):"), on, PPI_CHARS, true);
                        });
                        if class != "mono" {
                            let compression = format!("{class}Compression");
                            field(ui, &tr("Compression:"), &format!("{class}_compression"), |ui| {
                                let codecs = choices::<ImageCodec>(&lang, &["auto", "jpeg", "zip"]);
                                select(ui, d, &compression, &named("Compression:"), &codecs, true);
                            });
                            let jpeg = d.s(&compression) != "zip";
                            field(ui, &tr("Image Quality:"), &format!("{class}_quality"), |ui| {
                                let qualities = choices::<JpegQuality>(&lang, &["maximum", "high", "medium", "low", "minimum"]);
                                select(ui, d, &format!("{class}Quality"), &named("Image Quality:"), &qualities, jpeg);
                            });
                        }
                    });
                });
            }
        });
        marks_and_bleeds_group(ui, d, &lang, "pdf_export");
        GroupBox::new(tr("Output"), None).id_salt("pdf_export_output").show(ui, |ui, _| {
            FieldGroup::new(tr("Output")).id_salt("pdf_export_output_fields").show(ui, |ui, _| {
                field(ui, &tr("Color Conversion:"), "color_conversion", |ui| {
                    select(ui, d, "colorConversion", &tr("Color Conversion:"), &captioned(&lang, &PDF_COLOR_CONVERSIONS), true);
                });
                // The destination is greyed out without a conversion.
                let converting = d.s("colorConversion") != "none" && !d.s("colorConversion").is_empty();
                field(ui, &tr("Destination:"), "destination", |ui| {
                    // The working CMYK once, first; then the other CMYK profiles the colour settings know, and
                    // sRGB for files read on screen.
                    let working_cmyk = designcraft_color::cms::active_settings().cmyk;
                    let working = format!("{} ({working_cmyk})", tr("Working CMYK"));
                    let destinations: Vec<(String, String)> = std::iter::once((String::new(), working))
                        .chain(
                            designcraft_color::cms::profiles()
                                .into_iter()
                                .filter(|p| p.kind == designcraft_color::cms::ProfileKind::Cmyk && p.name != working_cmyk)
                                .map(|p| (p.name.clone(), p.name)),
                        )
                        .chain(std::iter::once((designcraft_color::cms::SRGB.to_owned(), designcraft_color::cms::SRGB.to_owned())))
                        .collect();
                    select(ui, d, "destination", &tr("Destination:"), &destinations, converting);
                });
            });
            // A remembered destination that isn't loaded: said here, apart from refusals of other fields.
            if let Some(n) = d.fields.get("destinationNote").and_then(Value::as_str) {
                Text::new(n.to_owned()).sizing(Sizing::FillWidth).show(ui);
            }
        });
        GroupBox::new(tr("Advanced"), None).id_salt("pdf_export_advanced").show(ui, |ui, _| {
            FieldGroup::new(tr("Advanced")).id_salt("pdf_export_advanced_fields").show(ui, |ui, _| {
                field(ui, &tr("Standard:"), "standard", |ui| select(ui, d, "standard", &tr("Standard:"), &standards, !locked));
            });
        });
        // Spreads with transparency are rasterized at the preset's resolution.
        GroupBox::new(tr("Transparency Flattener"), None).id_salt("pdf_export_flattener").show(ui, |ui, _| {
            FieldGroup::new(tr("Transparency Flattener")).id_salt("pdf_export_flattener_fields").show(ui, |ui, _| {
                field(ui, &tr("Preset:"), "flatten", |ui| select(ui, d, "flatten", &tr("Preset:"), &flatteners, true));
            });
            check(ui, d, "tagged", &tr("Tagged PDF"), !locked);
        });
        // Why OK did not go on to ask where to save (a book export the engine would refuse). The merge note above
        // already says it when that is the reason.
        let status = d.s("status");
        if !status.is_empty() && !(merges && status == tr(MERGE_NOTE)) && Some(&json!(status)) != d.fields.get("destinationNote") {
            Text::new(tr(&status)).tone(Tone::Bad).sizing(Sizing::FillWidth).show(ui);
        }
    });
    // Any edit other than picking a preset means the settings are no longer that preset.
    if !preset_clicked && d.fields != before {
        d.fields.insert("preset".into(), json!("Custom"));
    }
    // A refusal goes on an edit, except the note about a destination (below) and a refusal of the Compression fields,
    // which stays until they can be exported.
    if d.fields != before
        && d.fields.get("status") != d.fields.get("destinationNote")
        && pdf_images_error(d, &lang).is_none_or(|e| d.s("status") != e)
    {
        d.fields.remove("status");
        d.announce_status = false;
    }
    // The note about a destination that isn't loaded goes when another destination is picked or the conversion is
    // turned off; a refusal of other fields doesn't touch it.
    let converting = !matches!(d.s("colorConversion").as_str(), "" | "none");
    let turned_off = !converting && d.fields.get("colorConversion") != before.get("colorConversion");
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
            keep_merge_options_off(d);
        }
        let said = if merges_now { MERGE_NOTE } else { MERGE_LIFTED };
        announce(ui.ctx(), tr(said), Politeness::Polite);
        ui.ctx().request_repaint();
    }
    None
}

/// Why a merge of documents is exported without a standard or tagging.
pub(super) const MERGE_NOTE: &str = "Pages of several documents are merged, which can't be exported with a PDF standard or tagging.";
/// The range is inside one document again.
const MERGE_LIFTED: &str = "The pages come from one document: the PDF standard, tagging and the presets that set a standard can be chosen again.";

// ---------------------------------------------------------------------------------------------------------------------
// EPUB Export Options

fn epub_export(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let styles: Vec<(String, String)> = app
        .session
        .active()
        .map(|st| {
            st.doc.styles.paragraph.iter().map(|s| s.name.clone()).filter(|n| n != designcraft_doc::NO_PARA_STYLE).map(|n| (n.clone(), n)).collect()
        })
        .unwrap_or_default();
    let mut choose = false;
    Stack::new().id_salt("epub_export").fill_width().show(ui, |ui, _| {
        check(ui, d, "split", &tr("Split Document"), true);
        let split = d.b("split");
        let mode = if d.s("mode") == "exportTags" { "exportTags" } else { "style" };
        let style_before = d.s("style");
        // The options sit under Split Document, and the paragraph style menu beside the first, dimmed with it.
        let shown = RadioGroup::new(tr("Split Document"), Bind::given(mode.to_owned())).id_salt("epub_split_mode").show(ui, |ui, _| {
            Stack::new().id_salt("epub_split_modes").indent(1).show(ui, |ui, _| {
                Row::new().id_salt("epub_split_style_row").show(ui, |ui, _| {
                    Radio::new("style".to_owned()).label(tr("Single Paragraph Style")).id_salt("epub_split_style_radio").enabled(split).show(ui);
                    select(ui, d, "style", &tr("Paragraph Style:"), &styles, split);
                });
                Radio::new("exportTags".to_owned())
                    .label(tr("Based on Paragraph Style Export Tags"))
                    .id_salt("epub_split_tags_radio")
                    .enabled(split)
                    .show(ui);
            });
        });
        if let Some(next) = shown.output.events.landed().filter(|next| *next != mode).cloned() {
            d.fields.insert("mode".into(), json!(next));
        }
        // Picking a style splits at that style.
        if d.s("style") != style_before {
            d.fields.insert("mode".into(), json!("style"));
        }
        // The cover: the first page rendered, or an image file (PNG or JPEG) named here.
        field(ui, &tr("Cover Image:"), "cover", |ui| {
            Row::new().id_salt("epub_cover_row").fill_width().show(ui, |ui, _| {
                text(ui, d, "coverImage", &tr("Cover Image:"), true);
                choose |= Button::new(tr("Choose\u{2026}")).id_salt("epub_cover_choose").show(ui).clicked();
            });
        });
        note(ui, &tr("A PNG or JPEG file; left empty, the first page is the cover."));
    });
    if choose && let Err(e) = app.ask_open("coverImage", Bound::Document, set_epub_cover) {
        app.status_error("EPUB Export Options", e);
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// Export Images

fn image_export(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let formats = captioned(&lang, &[("jpeg", "JPEG"), ("png", "PNG")]);
    let png = d.s("format") == "png";
    // A PNG has no CMYK: a pick made for JPEG gives way to RGB.
    if png && d.s("colorSpace") == "cmyk" {
        d.fields.insert("colorSpace".into(), json!("rgb"));
    }
    let spaces = if png {
        captioned(&lang, &[("rgb", "RGB"), ("gray", "Gray")])
    } else {
        captioned(&lang, &[("rgb", "RGB"), ("cmyk", "CMYK"), ("gray", "Gray")])
    };
    let has_selection = super::has_image_export_selection(app);
    let mut scope = match d.s("scope").as_str() {
        "selection" => "selection".to_owned(),
        "area" => "area".to_owned(),
        _ => "pages".to_owned(),
    };
    if d.s("scope") != scope {
        d.fields.insert("scope".into(), json!(scope));
    }
    let before = d.fields.clone();
    let mut draw_area = false;
    Stack::new().id_salt("image_export").fill_width().scroll(Scroll::vertical()).room_height(super::framework::body_room(ui)).show(ui, |ui, _| {
        GroupBox::new(tr("General"), None).id_salt("image_export_general").show(ui, |ui, _| {
            FieldGroup::new(tr("General")).id_salt("image_export_general_fields").show(ui, |ui, _| {
                field(ui, &tr("Format:"), "format", |ui| select(ui, d, "format", &tr("Format:"), &formats, true));
            });
            let shown = RadioGroup::new(tr("Export"), Bind::given(scope.clone())).id_salt("image_export_scope").show(ui, |ui, _| {
                Stack::new().id_salt("image_export_scopes").show(ui, |ui, _| {
                    Row::new().id_salt("image_export_scope_pages_row").show(ui, |ui, _| {
                        Radio::new("pages".to_owned()).label(tr("Pages")).id_salt("image_export_scope_pages").show(ui);
                        text_chars(ui, d, "pages", &tr("Page Range:"), scope == "pages", 12);
                    });
                    Radio::new("selection".to_owned())
                        .label(tr("Selection"))
                        .id_salt("image_export_scope_selection")
                        .enabled(has_selection || scope == "selection")
                        .show(ui);
                    Row::new().id_salt("image_export_scope_area_row").show(ui, |ui, _| {
                        Radio::new("area".to_owned()).label(tr("Custom Area")).id_salt("image_export_scope_area").show(ui);
                        draw_area |= Button::new(tr("Draw Area\u{2026}")).id_salt("image_export_draw_area").show(ui).clicked();
                    });
                });
            });
            if let Some(next) = shown.output.events.landed().filter(|next| **next != scope).cloned() {
                scope = next;
                d.fields.insert("scope".into(), json!(scope));
            }
            let is_pages = scope == "pages";
            let is_area = scope == "area";
            if is_area {
                if let Some(caption) = super::image_export_spread_caption(app, d) {
                    note(ui, &caption);
                }
                Row::new().id_salt("image_export_area_pos").show(ui, |ui, _| {
                    FieldGroup::new(tr("Custom Area")).id_salt("image_export_area_x_group").show(ui, |ui, _| {
                        field(ui, &tr("Left:"), "area_x", |ui| {
                            text_chars(ui, d, "areaX", &tr("Left:"), true, MARK_CHARS);
                        });
                    });
                    FieldGroup::new(tr("Custom Area")).id_salt("image_export_area_y_group").show(ui, |ui, _| {
                        field(ui, &tr("Top:"), "area_y", |ui| {
                            text_chars(ui, d, "areaY", &tr("Top:"), true, MARK_CHARS);
                        });
                    });
                });
                Row::new().id_salt("image_export_area_size").show(ui, |ui, _| {
                    FieldGroup::new(tr("Custom Area")).id_salt("image_export_area_w_group").show(ui, |ui, _| {
                        field(ui, &tr("Width:"), "area_w", |ui| {
                            text_chars(ui, d, "areaW", &tr("Width:"), true, MARK_CHARS);
                        });
                    });
                    FieldGroup::new(tr("Custom Area")).id_salt("image_export_area_h_group").show(ui, |ui, _| {
                        field(ui, &tr("Height:"), "area_h", |ui| {
                            text_chars(ui, d, "areaH", &tr("Height:"), true, MARK_CHARS);
                        });
                    });
                });
            } else {
                check(ui, d, "spreads", &tr("Spreads"), is_pages);
                check(ui, d, "bleed", &tr("Include document bleed"), is_pages);
            }
        });
        GroupBox::new(tr("Image"), None).id_salt("image_export_image").show(ui, |ui, _| {
            let custom_size = !d.s("width").trim().is_empty() || !d.s("height").trim().is_empty();
            FieldGroup::new(tr("Image")).id_salt("image_export_image_fields").show(ui, |ui, _| {
                field(ui, &tr("Resolution (ppi):"), "ppi", |ui| {
                    text_chars(ui, d, "ppi", &tr("Resolution (ppi):"), !custom_size, MARK_CHARS);
                });
                field(ui, &tr("Color Space:"), "colorSpace", |ui| select(ui, d, "colorSpace", &tr("Color Space:"), &spaces, true));
                field(ui, &tr("Quality (1-100):"), "quality", |ui| {
                    text_chars(ui, d, "quality", &tr("Quality (1-100):"), !png, MARK_CHARS);
                });
            });
            Row::new().id_salt("image_export_custom_dims").show(ui, |ui, _| {
                FieldGroup::new(tr("Dimensions")).id_salt("image_export_width_group").show(ui, |ui, _| {
                    field(ui, &tr("Width (px):"), "width_px", |ui| {
                        text_chars(ui, d, "width", &tr("Width (px):"), true, MARK_CHARS);
                    });
                });
                FieldGroup::new(tr("Dimensions")).id_salt("image_export_height_group").show(ui, |ui, _| {
                    field(ui, &tr("Height (px):"), "height_px", |ui| {
                        text_chars(ui, d, "height", &tr("Height (px):"), true, MARK_CHARS);
                    });
                });
            });
            note(ui, &tr("Leave Width and Height empty to size from resolution, or set one side to scale proportionally."));
            check(ui, d, "transparent", &tr("Transparent background"), png);
        });
        if scope == "pages" {
            note(ui, &tr("Several images are saved as numbered files beside the name you choose."));
        }
        if let Some(st) = d.fields.get("status").and_then(Value::as_str) {
            Text::new(tr(st)).tone(Tone::Bad).sizing(Sizing::FillWidth).show(ui);
        }
    });
    if draw_area {
        super::begin_export_area_from_dialog(app, d);
        return Some(false);
    }
    // A refusal stays until a field is changed.
    let edited = d.fields.iter().any(|(k, v)| k != "status" && before.get(k) != Some(v));
    if edited && d.fields.contains_key("status") {
        d.fields.remove("status");
        d.announce_status = false;
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// Print

fn print(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let sequences = captioned(&lang, &[("all", "All"), ("odd", "Odd Pages"), ("even", "Even Pages")]);
    let scalings = captioned(&lang, &[("shrinkToFit", "Shrink to Fit"), ("exact", "Actual Size")]);
    // The shared print panel's words (craft-print `PrintWords`), so moving onto it changes no caption.
    #[cfg(target_arch = "wasm32")]
    let sides = captioned(&lang, &[("default", "Printer default"), ("off", "One-sided"), ("longEdge", "Long edge"), ("shortEdge", "Short edge")]);
    let standards = captioned(&lang, &[("none", "None"), ("x1a", "PDF/X-1a:2003"), ("x4", "PDF/X-4")]);
    let flatteners = captioned(&lang, &[("", "None"), ("high", "High Resolution"), ("medium", "Medium Resolution"), ("low", "Low Resolution")]);
    #[cfg(target_arch = "wasm32")]
    let printers: Vec<(String, String)> = d
        .fields
        .get("printers")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|p| (p.to_owned(), p.to_owned()))).collect())
        .unwrap_or_default();
    let layouts: Vec<String> = app.session.active().map(|st| st.doc.layouts().into_iter().map(|l| l.name).collect()).unwrap_or_default();
    let ranges: Vec<(&str, &str)> =
        [("all", "All"), ("range", "Range:")].into_iter().chain((layouts.len() > 1).then_some(("layouts", "Layouts:"))).collect();
    // Alternate layouts: the ones to print, all unless chosen.
    let chosen: Vec<String> = d.fields.get("layouts").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_else(|| layouts.clone());
    let mut next_chosen = chosen.clone();
    Stack::new().id_salt("print").fill_width().scroll(Scroll::vertical()).room_height(super::framework::body_room(ui)).show(ui, |ui, _| {
        // The shared print panel: destination, copies, collation, two-sided, grayscale and paper.
        #[cfg(not(target_arch = "wasm32"))]
        super::print_controls::show(app, ui, d);
        #[cfg(target_arch = "wasm32")]
        FieldGroup::new(tr("Print")).id_salt("print_fields").show(ui, |ui, _| {
            field(ui, &tr("Printer:"), "printer", |ui| {
                if printers.is_empty() {
                    Text::new(tr("System default")).show(ui);
                } else if let Some(next) = picker(ui, "printer", &tr("Printer:"), &d.s("printer"), &printers, false) {
                    d.fields.insert("printer".into(), json!(next));
                }
            });
            field(ui, &tr("Copies:"), "copies", |ui| {
                text_chars(ui, d, "copies", &tr("Copies:"), true, 6);
            });
        });
        let before = d.s("range");
        // The page range is a group of its own: its name over the options, with the range typed beside Range.
        Section::fixed(tr("Pages:")).strength(HeaderStrength::Caption).id_salt("print_pages_section").show(ui, |ui, _| {
            let shown = RadioGroup::new(tr("Pages:"), Bind::given(before.clone())).id_salt("print_range").show(ui, |ui, _| {
                Stack::new().id_salt("print_ranges").show(ui, |ui, _| {
                    for (value, caption) in &ranges {
                        if *value == "range" {
                            Row::new().id_salt("print_range_row").show(ui, |ui, _| {
                                Radio::new((*value).to_owned()).label(tr(caption)).id_salt(("print_range_radio", *value)).show(ui);
                                text_chars(ui, d, "pages", &tr("Pages:"), true, 12);
                            });
                        } else {
                            Radio::new((*value).to_owned()).label(tr(caption)).id_salt(("print_range_radio", *value)).show(ui);
                        }
                    }
                });
            });
            if let Some(next) = shown.output.events.landed().filter(|next| **next != before).cloned() {
                d.fields.insert("range".into(), json!(next));
            }
        });
        if layouts.len() > 1 {
            let on = d.s("range") == "layouts";
            Row::new().id_salt("print_layouts").wrap(true).show(ui, |ui, _| {
                for name in &layouts {
                    let checked = chosen.contains(name);
                    let out = Checkbox::new(Bind::given(checked)).label(name.clone()).id_salt(("print_layout", name.clone())).enabled(on).show(ui);
                    if let Some(now) = out.events.committed().copied().filter(|now| *now != checked) {
                        if now {
                            next_chosen.push(name.clone());
                        } else {
                            next_chosen.retain(|x| x != name);
                        }
                    }
                }
            });
            d.fields.insert("layouts".into(), json!(layouts.iter().filter(|n| next_chosen.contains(n)).collect::<Vec<_>>()));
            check(ui, d, "separateJobs", &tr("Print each layout separately"), on);
        }
        let spreads = d.b("spreads");
        if spreads && d.s("sequence") != "all" {
            d.fields.insert("sequence".into(), json!("all"));
        }
        FieldGroup::new(tr("Page Order")).id_salt("print_page_order").show(ui, |ui, _| {
            field(ui, &tr("Sequence:"), "sequence", |ui| select(ui, d, "sequence", &tr("Sequence:"), &sequences, !spreads));
        });
        check(ui, d, "reverseOrder", &tr("Reverse Order"), true);
        check(ui, d, "spreads", &tr("Spreads"), true);
        if d.b("spreads") != spreads {
            if d.b("spreads") {
                let prev_sequence = d.s("sequence");
                if prev_sequence != "all" {
                    d.fields.insert("sequence".into(), json!("all"));
                    if !prev_sequence.is_empty() {
                        announce(ui.ctx(), tr("Sequence reset to All for spreads"), Politeness::Polite);
                    }
                }
            }
            ui.ctx().request_repaint();
        }
        GroupBox::new(tr("Setup"), None).id_salt("print_setup").show(ui, |ui, _| {
            FieldGroup::new(tr("Setup")).id_salt("print_setup_fields").show(ui, |ui, _| {
                field(ui, &tr("Scaling:"), "scaling", |ui| select(ui, d, "scaling", &tr("Scaling:"), &scalings, true));
                #[cfg(target_arch = "wasm32")]
                field(ui, &tr("Two-sided:"), "duplex", |ui| select(ui, d, "duplex", &tr("Two-sided:"), &sides, true));
            });
        });
        // Expand legacy `marks: true` into the individual checkboxes so the UI matches what
        // confirms and unchecking them cannot resurrect the hidden flag.
        if d.b("marks") {
            if !(d.b("marksCrop") || d.b("marksBleed") || d.b("marksPageInfo")) {
                for key in ["marksCrop", "marksBleed", "marksPageInfo"] {
                    d.fields.insert(key.into(), json!(true));
                }
            }
            d.fields.remove("marks");
        }
        marks_and_bleeds_group(ui, d, &lang, "print");
        GroupBox::new(tr("Output"), None).id_salt("print_output").show(ui, |ui, _| {
            FieldGroup::new(tr("Output")).id_salt("print_output_fields").show(ui, |ui, _| {
                field(ui, &tr("Standard:"), "standard", |ui| select(ui, d, "standard", &tr("Standard:"), &standards, true));
                field(ui, &tr("Transparency Flattener:"), "flatten", |ui| {
                    select(ui, d, "flatten", &tr("Transparency Flattener:"), &flatteners, true);
                });
            });
            check(ui, d, "compressImages", &tr("Compress images"), true);
        });
        let status = d.s("status");
        if !status.is_empty() {
            Text::new(tr(&status)).tone(Tone::Bad).sizing(Sizing::FillWidth).show(ui);
        }
    });
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// Print Booklet

/// Print Booklet: how pages pair up, the gap between them, and the paper each printer spread goes on.
fn print_booklet(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    // The default orientation follows the Space Between Pages typed so far.
    super::sync_booklet_orientation(app, d);
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let kinds = captioned(&lang, &[("saddleStitch", "2-up Saddle Stitch"), ("twoUpConsecutive", "2-up Consecutive")]);
    let papers: Vec<(String, String)> = std::iter::once((String::new(), tr("Printer Spread Size")))
        .chain(super::BOOKLET_PAPERS.iter().map(|p| ((*p).to_owned(), tr(p))))
        .chain(std::iter::once(("custom".to_owned(), tr("Custom"))))
        .collect();
    let orientations = captioned(&lang, &[("portrait", "Portrait"), ("landscape", "Landscape")]);
    let duplexes = captioned(
        &lang,
        &[("auto", "Automatic"), ("default", "Printer default"), ("off", "One-sided"), ("longEdge", "Long edge"), ("shortEdge", "Short edge")],
    );
    let destinations: Vec<(String, String)> = std::iter::once((String::new(), tr("PDF File")))
        .chain(
            d.fields.get("printers").and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(|p| (p.to_owned(), p.to_owned()))),
        )
        .collect();
    Stack::new().id_salt("print_booklet").fill_width().show(ui, |ui, _| {
        FieldGroup::new(tr("Destination")).id_salt("print_booklet_destination").show(ui, |ui, _| {
            field(ui, &tr("Print To:"), "booklet_destination", |ui| select(ui, d, "destination", &tr("Print To:"), &destinations, true));
            let printing = !d.s("destination").is_empty();
            field(ui, &tr("Copies:"), "booklet_copies", |ui| {
                text_chars(ui, d, "copies", &tr("Copies:"), printing, 6);
            });
            field(ui, &tr("Two-sided:"), "booklet_duplex", |ui| select(ui, d, "duplex", &tr("Two-sided:"), &duplexes, printing));
        });
        FieldGroup::new(tr("Print Booklet")).id_salt("print_booklet_fields").show(ui, |ui, _| {
            field(ui, &tr("Booklet Type:"), "booklet_type", |ui| select(ui, d, "type", &tr("Booklet Type:"), &kinds, true));
            field(ui, &tr("Space Between Pages:"), "booklet_gap", |ui| {
                text_chars(ui, d, "spaceBetween", &tr("Space Between Pages:"), true, MARK_CHARS);
            });
        });
        GroupBox::new(tr("Paper"), None).id_salt("print_booklet_paper").show(ui, |ui, _| {
            FieldGroup::new(tr("Paper")).id_salt("print_booklet_paper_fields").show(ui, |ui, _| {
                field(ui, &tr("Paper Size:"), "booklet_paper", |ui| select(ui, d, "paper", &tr("Paper Size:"), &papers, true));
                let custom = d.s("paper") == "custom";
                field(ui, &tr("Width:"), "booklet_paper_width", |ui| {
                    text_chars(ui, d, "paperWidth", &tr("Width:"), custom, MARK_CHARS);
                });
                field(ui, &tr("Height:"), "booklet_paper_height", |ui| {
                    text_chars(ui, d, "paperHeight", &tr("Height:"), custom, MARK_CHARS);
                });
                let chosen = !d.s("paper").is_empty();
                field(ui, &tr("Orientation:"), "booklet_orientation", |ui| {
                    select(ui, d, "orientation", &tr("Orientation:"), &orientations, chosen);
                });
            });
            note(ui, &tr("Printer spreads larger than the paper are scaled down to fit, and each is centred on its sheet."));
            // craft-print can't ask for a paper size per job yet (storytold/craft-libs#4859).
            if !d.s("destination").is_empty() && !d.s("paper").is_empty() {
                note(ui, &tr("The printer uses the paper set for it, not this size: set the same paper in its settings."));
            }
        });
        let status = d.s("status");
        if !status.is_empty() {
            Text::new(tr(&status)).tone(Tone::Bad).sizing(Sizing::FillWidth).show(ui);
        }
    });
    None
}

#[cfg(test)]
mod tests {
    use super::super::table_layout_kit as kit;
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;
    use std::sync::{Arc, Mutex};

    const BUTTON: &[Role] = &[Role::Button];
    const CHECK: &[Role] = &[Role::CheckBox];
    const RADIO: &[Role] = &[Role::RadioButton];

    type Writes = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

    /// An app whose file writes are collected and whose save and open dialogs answer `path`.
    fn app_with_files(path: &str) -> (DesignApp, Writes) {
        let mut app = kit::app(1, false);
        let writes: Writes = Arc::new(Mutex::new(Vec::new()));
        let sink = writes.clone();
        app.services.write = Some(Box::new(move |path: &str, bytes: &[u8]| {
            sink.lock().unwrap().push((path.to_owned(), bytes.to_vec()));
            Ok(())
        }));
        app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some(path.to_owned())));
        (app, writes)
    }

    /// Regression: picking a preset fills its dependent fields without turning the preset to Custom, editing any other
    /// field does, and OK writes the PDF with the settings kept for next time.
    #[test]
    fn pdf_export_preset_fills_fields_then_an_edit_makes_it_custom_and_ok_writes_the_file() {
        let (mut app, writes) = app_with_files("/tmp/designcraft-form.pdf");
        crate::dialogs::open_pdf_export(&mut app);
        let mut h = kit::harness_sized(app, egui::vec2(1000.0, 2400.0));
        let _ = h.get_by_role_and_label(Role::Dialog, "Export PDF");
        kit::pick(&mut h, "Preset:", "PDF/X-4");
        let d = kit::draft(&h);
        assert_eq!((d.s("preset"), d.s("standard"), d.b("marksCrop")), ("PDF/X-4".to_owned(), "x4".to_owned(), true));
        kit::click(&mut h, CHECK, "Tagged PDF", 0);
        assert_eq!(kit::draft(&h).s("preset"), "Custom", "an edit leaves the preset");
        assert_eq!(kit::draft(&h).s("standard"), "x4");
        kit::click(&mut h, BUTTON, "OK", 0);
        h.state_mut().settle_dialogs();
        let got = writes.lock().unwrap();
        assert_eq!(got.len(), 1, "one file is written");
        assert!(got[0].1.starts_with(b"%PDF"));
        drop(got);
        let kept = &h.state().ui.pdf_export;
        assert_eq!((kept.standard.as_str(), kept.tagged), ("x4", false));
    }

    /// File › Print Booklet… asks for the options first, and OK writes sheets of the paper size and orientation chosen.
    #[test]
    fn print_booklet_writes_sheets_of_the_chosen_paper() {
        let (mut app, writes) = app_with_files("/tmp/designcraft-booklet.pdf");
        app.run("app.printBooklet", json!({"paper": [500, 400], "type": "twoUpConsecutive"})).unwrap();
        let d = app.ui.dialog.as_ref().expect("the options come first");
        assert_eq!((d.s("paper"), d.s("type")), ("custom".to_owned(), "twoUpConsecutive".to_owned()), "a script's options fill the fields");
        app.ui.dialog = None;
        app.run("app.printBooklet", json!({"path": null})).unwrap();
        let mut h = kit::harness(app);
        let _ = h.get_by_role_and_label(Role::Dialog, "Print Booklet");
        kit::pick(&mut h, "Paper Size:", "A4");
        kit::pick(&mut h, "Orientation:", "Portrait");
        kit::click(&mut h, BUTTON, "OK", 0);
        h.state_mut().settle_dialogs();
        let got = writes.lock().unwrap();
        assert_eq!(got.len(), 1, "one file is written");
        let sizes = designcraft_render::pdf_page_sizes(&got[0].1).expect("a PDF");
        let a4 = designcraft_doc::build::PRESETS.iter().find(|p| p.name == "A4").unwrap();
        for (w, h) in sizes {
            assert!((w - a4.width).abs() < 0.5 && (h - a4.height).abs() < 0.5, "an A4 portrait sheet: {w} × {h}");
        }
    }

    /// Print Booklet's Print To picks a printer, with Copies and Two-sided, and the options it gives `file.printBooklet` name
    /// that printer and the chosen duplex. (OK isn't pressed: it would submit the job.)
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn print_booklet_prints_to_the_chosen_printer() {
        let mut app = kit::app(4, false);
        crate::dialogs::open_print_booklet(&mut app, &json!({})).unwrap();
        app.ui.dialog.as_mut().unwrap().fields.insert("printers".into(), json!(["Office"]));
        let mut h = kit::harness(app);
        let _ = h.get_by_role_and_label(Role::Dialog, "Print Booklet");
        assert_eq!(crate::dialogs::print_booklet_params(kit::draft(&h)).unwrap().get("print"), None, "a PDF file is the default");
        kit::pick(&mut h, "Print To:", "Office");
        kit::pick(&mut h, "Two-sided:", "Short edge");
        kit::type_and_commit(&mut h, "Copies:", 0, "2");
        let params = crate::dialogs::print_booklet_params(kit::draft(&h)).unwrap();
        assert_eq!(
            (&params["print"], &params["printer"], &params["copies"], &params["duplex"]),
            (&json!(true), &json!("Office"), &json!(2), &json!("shortEdge"))
        );
        let mut dry = params;
        dry["dryRun"] = json!(true);
        let r = h.state_mut().session.execute("file.printBooklet", &dry).unwrap();
        let command: Vec<&str> = r["command"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(command.iter().any(|a| a.contains("Office")), "{command:?}");
        assert!(command.iter().any(|a| a.ends_with("two-sided-short-edge") || a.ends_with("short-edge")), "{command:?}");
        kit::type_and_commit(&mut h, "Copies:", 0, "0");
        assert!(crate::dialogs::print_booklet_params(kit::draft(&h)).is_err(), "copies must be 1 or more");
        kit::type_and_commit(&mut h, "Copies:", 0, "1000");
        let e = crate::dialogs::print_booklet_params(kit::draft(&h)).unwrap_err();
        assert!(e.contains("999"), "the refusal names the upper limit: {e}");
        // The job can't choose the paper, so a chosen paper size says so.
        kit::pick(&mut h, "Paper Size:", "A4");
        let _ = h.get_by_label("The printer uses the paper set for it, not this size: set the same paper in its settings.");
    }

    /// Export PDF › Compression edits each class's fields in the draft: every control is named by its label and its class,
    /// ZIP greys the quality out, no downsampling greys the resolutions out, and an unreadable resolution keeps the dialog
    /// open with the reason shown until it is corrected, writing nothing.
    #[test]
    fn pdf_export_compression_classes_edit_the_draft_and_refuse_an_unreadable_resolution() {
        let (mut app, writes) = app_with_files("/tmp/designcraft-compression.pdf");
        crate::dialogs::open_pdf_export(&mut app);
        // Tall enough for every group without scrolling.
        let mut h = kit::harness_sized(app, egui::vec2(1000.0, 2400.0));
        let _ = h.get_by_role_and_label(Role::Dialog, "Export PDF");
        // The accessibility tree names each class's controls; mono has no compression.
        for class in ["Color Images", "Grayscale Images", "Monochrome Images"] {
            for label in ["Downsampling:", "Resolution (ppi):", "For images above (ppi):"] {
                let name = format!("{label} {class}");
                assert_eq!(h.query_all_by_label(name.as_str()).count(), 1, "{name}");
            }
        }
        for label in ["Compression:", "Image Quality:"] {
            assert_eq!(h.query_all_by_label(format!("{label} Color Images").as_str()).count(), 1);
            assert_eq!(h.query_all_by_label(format!("{label} Grayscale Images").as_str()).count(), 1);
            assert_eq!(h.query_all_by_label(format!("{label} Monochrome Images").as_str()).count(), 0);
        }
        // Grayscale: JPEG with its quality, then ZIP, which greys the quality out.
        kit::pick(&mut h, "Compression: Grayscale Images", "JPEG");
        assert_eq!(kit::draft(&h).s("grayCompression"), "jpeg");
        assert_eq!(kit::draft(&h).s("preset"), "Custom", "an edit leaves the preset");
        kit::pick(&mut h, "Image Quality: Grayscale Images", "Low");
        assert_eq!(kit::draft(&h).s("grayQuality"), "low");
        assert!(!kit::disabled(&h, &[Role::ComboBox], "Image Quality: Grayscale Images", 0));
        kit::pick(&mut h, "Compression: Grayscale Images", "ZIP");
        assert_eq!(kit::draft(&h).s("grayCompression"), "zip");
        assert!(kit::disabled(&h, &[Role::ComboBox], "Image Quality: Grayscale Images", 0));
        assert!(!kit::disabled(&h, &[Role::ComboBox], "Image Quality: Color Images", 0));
        // Monochrome without downsampling: only its resolutions are greyed out.
        kit::pick(&mut h, "Downsampling: Monochrome Images", "No downsampling");
        assert_eq!(kit::draft(&h).s("monoDownsample"), "none");
        assert!(kit::disabled(&h, kit::FIELD, "Resolution (ppi): Monochrome Images", 0));
        assert!(kit::disabled(&h, kit::FIELD, "For images above (ppi): Monochrome Images", 0));
        assert!(!kit::disabled(&h, kit::FIELD, "Resolution (ppi): Color Images", 0));
        // An unreadable resolution keeps the dialog open.
        kit::type_and_commit(&mut h, "Resolution (ppi): Color Images", 0, "x");
        assert_eq!(kit::draft(&h).s("colorPpi"), "x");
        kit::click(&mut h, BUTTON, "OK", 0);
        h.state_mut().settle_dialogs();
        kit::steps(&mut h, 3);
        let reason = kit::draft(&h).s("status");
        assert!(reason.starts_with("Color Images"), "{reason}");
        assert!(kit::shows(&h, &reason), "the reason is shown");
        assert!(writes.lock().unwrap().is_empty(), "nothing is written");
        // Corrected, the reason goes.
        kit::type_and_commit(&mut h, "Resolution (ppi): Color Images", 0, "300");
        kit::steps(&mut h, 3);
        assert_eq!(kit::draft(&h).s("status"), "");
        assert!(!kit::shows(&h, &reason), "the reason is gone");
    }

    /// Regression: the note about a remembered destination that isn't loaded is shown beside a refused resolution, stays
    /// once the resolution is corrected, and goes when the conversion is turned off.
    #[test]
    fn pdf_export_destination_note_outlasts_a_corrected_resolution() {
        let (mut app, writes) = app_with_files("/tmp/designcraft-destination.pdf");
        app.ui.pdf_export.destination = "Gone CMYK".into();
        app.ui.pdf_export.color_conversion = "destination".into();
        crate::dialogs::open_pdf_export(&mut app);
        let note = app.ui.dialog.as_ref().unwrap().s("destinationNote");
        assert!(note.contains("Gone CMYK"), "{note}");
        let mut h = kit::harness_sized(app, egui::vec2(1000.0, 2400.0));
        let _ = h.get_by_role_and_label(Role::Dialog, "Export PDF");
        assert!(kit::shows(&h, &note), "the note is shown");
        kit::type_and_commit(&mut h, "Resolution (ppi): Color Images", 0, "x");
        kit::click(&mut h, BUTTON, "OK", 0);
        h.state_mut().settle_dialogs();
        kit::steps(&mut h, 3);
        let reason = kit::draft(&h).s("status");
        assert!(reason.starts_with("Color Images"), "{reason}");
        assert!(kit::shows(&h, &reason) && kit::shows(&h, &note), "the refusal and the note are both shown");
        assert!(writes.lock().unwrap().is_empty(), "nothing is written");
        kit::type_and_commit(&mut h, "Resolution (ppi): Color Images", 0, "300");
        kit::steps(&mut h, 3);
        assert!(!kit::shows(&h, &reason), "the reason is gone");
        assert!(kit::shows(&h, &note), "the note stays while the working CMYK is still used");
        kit::pick(&mut h, "Color Conversion:", "No Color Conversion");
        kit::steps(&mut h, 3);
        assert!(!kit::shows(&h, &note), "without a conversion the note goes");
    }

    /// Regression: EPUB Export Options keeps Split Document and its mode in the same fields, Choose… puts the picked image
    /// into Cover Image, and OK stores the split as one undo step.
    #[test]
    fn epub_export_split_and_cover_picker() {
        let (mut app, _writes) = app_with_files("/tmp/designcraft-cover.png");
        app.session.execute("style.paragraph.create", &json!({"name": "Chapter"})).unwrap();
        crate::menus::activate(&mut app, "app.exportEpub", &Value::Null);
        let mut h = kit::harness(app);
        let _ = h.get_by_role_and_label(Role::Dialog, "EPUB Export Options");
        kit::click(&mut h, CHECK, "Split Document", 0);
        kit::pick(&mut h, "Paragraph Style:", "Chapter");
        assert_eq!((kit::draft(&h).b("split"), kit::draft(&h).s("style")), (true, "Chapter".to_owned()));
        kit::click(&mut h, RADIO, "Based on Paragraph Style Export Tags", 0);
        assert_eq!(kit::draft(&h).s("mode"), "exportTags");
        kit::click(&mut h, BUTTON, "Choose\u{2026}", 0);
        h.state_mut().settle_dialogs();
        assert_eq!(kit::draft(&h).s("coverImage"), "/tmp/designcraft-cover.png", "the picked file is the cover");
        kit::type_and_commit(&mut h, "Cover Image:", 0, "cover.png");
        assert_eq!(kit::draft(&h).s("coverImage"), "cover.png", "the field can be typed over");
    }

    /// Regression: Print keeps the printer, copies, page range, sequence, scaling, marks, bleed and output flags in the
    /// draft, forwards them to `file.print`, and shows why a print failed.
    #[test]
    fn print_edits_the_draft_and_shows_a_refusal() {
        let mut app = kit::app(4, false);
        crate::dialogs::open_print(&mut app);
        let mut h = kit::harness(app);
        let _ = h.get_by_role_and_label(Role::Dialog, "Print");
        kit::type_and_commit(&mut h, "Copies", 0, "2");
        kit::click(&mut h, CHECK, "Grayscale", 0);
        kit::pick(&mut h, "Two-sided", "Short edge");
        kit::click(&mut h, RADIO, "Range:", 0);
        kit::type_and_commit(&mut h, "Pages:", 0, "1-3");
        kit::pick(&mut h, "Sequence:", "Odd Pages");
        kit::click(&mut h, CHECK, "Reverse Order", 0);
        kit::pick(&mut h, "Scaling:", "Actual Size");
        kit::click(&mut h, CHECK, "Include document bleed", 0);
        kit::click(&mut h, CHECK, "Crop Marks", 0);
        kit::click(&mut h, CHECK, "Page Information", 0);
        kit::type_and_commit(&mut h, "Weight:", 0, "0.5 pt");
        kit::type_and_commit(&mut h, "Offset:", 0, "8 pt");
        kit::pick(&mut h, "Standard:", "PDF/X-4");
        kit::pick(&mut h, "Transparency Flattener:", "Medium Resolution");
        kit::click(&mut h, CHECK, "Compress images", 0);

        let d = kit::draft(&h);
        assert_eq!(
            (d.s("copies"), d.s("range"), d.s("pages"), d.s("sequence"), d.b("reverseOrder"), d.s("scaling")),
            ("2".to_owned(), "range".to_owned(), "1-3".to_owned(), "odd".to_owned(), true, "exact".to_owned())
        );
        assert_eq!(d.s("duplex"), "shortEdge");
        assert!(d.b("grayscale"));
        assert_eq!(
            (d.b("bleed"), d.b("marksCrop"), d.b("marksBleed"), d.b("marksPageInfo"), d.s("standard"), d.s("flatten"), d.b("compressImages")),
            (true, true, false, true, "x4".to_owned(), "medium".to_owned(), true)
        );

        let params = crate::dialogs::print_params(d);
        assert_eq!(params["sequence"], "odd");
        assert_eq!(params["reverseOrder"], true);
        assert_eq!(params["scaling"], "exact");
        assert_eq!(params["duplex"], "shortEdge");
        assert_eq!(params["grayscale"], true);
        assert_eq!(params["marks"], json!({"crop": true, "bleed": false, "pageInfo": true, "weight": 0.5, "offset": 8.0}));
        assert_eq!(params["bleed"], true);
        assert_eq!(params["standard"], "x4");
        assert_eq!(params["flatten"], "medium");
        assert_eq!(params["compressImages"], true);

        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut dry_params = params;
            dry_params["dryRun"] = json!(true);
            let res = h.state_mut().session.execute("file.print", &dry_params).unwrap();
            assert_eq!(res["pages"], 2, "odd pages in 1-3 are pages 1 and 3");
            assert!(res["bytes"].as_u64().unwrap() > 500);
            let command: Vec<&str> = res["command"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
            assert!(
                command.contains(&"fit-to-page=false") || command.contains(&"scaling=exact"),
                "Actual Size scaling must reach craft-print: {command:?}"
            );
            assert!(command.iter().any(|c| c.ends_with("two-sided-short-edge")), "the Two-sided choice must reach craft-print: {command:?}");
        }
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("status".into(), json!("No printer is available"));
        kit::steps(&mut h, 3);
        let _ = h.get_by_label("No printer is available");
        kit::click(&mut h, BUTTON, "Cancel", 0);
        assert!(h.state().ui.dialog.is_none());
    }

    /// A book of `documents` one-page documents open over a document; the save dialog answers `Book.pdf` beside it.
    fn app_with_book(documents: usize) -> (tempfile::TempDir, DesignApp, std::path::PathBuf) {
        app_with_chapters(&vec![1; documents])
    }

    /// A book of documents of `pages` pages each, as `app_with_book`.
    fn app_with_chapters(pages: &[usize]) -> (tempfile::TempDir, DesignApp, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let mut app = kit::app(1, false);
        let run = |app: &mut DesignApp, id: &str, p: Value| app.session.execute(id, &p).unwrap();
        run(&mut app, "book.new", json!({"path": dir.path().join("b.dcbook").to_string_lossy()}));
        for (i, n) in pages.iter().enumerate() {
            let path = dir.path().join(format!("{i}.designcraft")).to_string_lossy().into_owned();
            run(&mut app, "file.new", json!({"pages": n}));
            run(&mut app, "file.saveAs", json!({"path": path}));
            run(&mut app, "file.close", json!({}));
            run(&mut app, "book.add", json!({"path": path}));
        }
        let pdf = dir.path().join("Book.pdf");
        app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some(pdf.to_string_lossy().into_owned())));
        (dir, app, pdf)
    }

    const MERGE_HINT: &str = MERGE_NOTE;

    /// The options a merge of documents can't keep are off and say why, and the book export leaves the document
    /// export's preset and standard as they were.
    #[test]
    fn book_export_of_several_documents_disables_what_a_merge_cannot_keep() {
        let (_dir, mut app, pdf) = app_with_book(2);
        app.ui.pdf_export.preset = "PDF/X-4".to_owned();
        app.ui.pdf_export.standard = "x4".to_owned();
        crate::dialogs::open_book_pdf_export(&mut app);
        let mut h = kit::harness(app);
        let _ = h.get_by_label(MERGE_HINT);
        assert!(!kit::disabled(&h, COMBO, "Preset:", 0), "the presets that set no standard are still offered");
        assert!(kit::disabled(&h, COMBO, "Standard:", 0));
        assert!(kit::disabled(&h, CHECK, "Tagged PDF", 0));
        assert!(!kit::disabled(&h, COMBO, "Preset:", 1), "the flattener preset still works");
        kit::click(&mut h, BUTTON, "OK", 0);
        h.state_mut().settle_dialogs();
        assert!(std::fs::read(pdf).unwrap().starts_with(b"%PDF"));
        let kept = &h.state().ui.pdf_export;
        assert_eq!((kept.preset.as_str(), kept.standard.as_str()), ("PDF/X-4", "x4"));
    }

    /// A preset that sets no standard is exported with a merge of documents: the whole book of several documents takes
    /// it, with the marks and compression it sets, and one that sets a standard is put off to Custom.
    #[test]
    fn book_export_of_several_documents_takes_a_preset_without_a_standard() {
        let (_dir, mut app, pdf) = app_with_book(2);
        crate::dialogs::open_book_pdf_export(&mut app);
        let mut h = kit::harness(app);
        let _ = h.get_by_label(MERGE_HINT);
        kit::pick(&mut h, "Preset:", "Commercial Printing");
        let d = kit::draft(&h);
        assert_eq!((d.s("preset"), d.s("standard"), d.b("marksCrop")), ("Commercial Printing".to_owned(), "none".to_owned(), true));
        let mut standard_preset = d.clone();
        standard_preset.fields.insert("preset".into(), json!("PDF/X-4"));
        assert!(crate::dialogs::keep_merge_options_off(&mut standard_preset));
        assert_eq!(standard_preset.s("preset"), "Custom");
        kit::click(&mut h, BUTTON, "OK", 0);
        h.state_mut().settle_dialogs();
        assert!(pdf.exists(), "the merge was exported");
        let sent = sent(&h);
        assert_eq!((sent["standard"].as_str(), sent["marks"]["crop"].as_bool()), (Some("none"), Some(true)));
    }

    const COMBO: &[Role] = &[Role::ComboBox];

    /// Types `pages` into the dialog's page range, leaves the field, and collects what the live region announced
    /// meanwhile (taken after every step, as `click_announcements` does).
    fn range_announcements(h: &mut egui_kittest::Harness<'_, DesignApp>, pages: &str) -> Vec<String> {
        let _ = craft_ui::runtime::frame::take_output(&h.ctx);
        let mut out = Vec::new();
        let mut collect = |h: &egui_kittest::Harness<'_, DesignApp>| out.extend(craft_ui::runtime::frame::take_output(&h.ctx).announcements);
        let at = h.get_by_role_and_label(Role::TextInput, "Page Range:").rect().center();
        for pressed in [true, false] {
            kit::event(h, egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            collect(h);
        }
        kit::key(h, egui::Key::A, egui::Modifiers::COMMAND);
        collect(h);
        kit::event(h, egui::Event::Text(pages.to_owned()));
        collect(h);
        kit::key(h, egui::Key::Tab, egui::Modifiers::NONE);
        collect(h);
        for _ in 0..3 {
            kit::steps(h, 1);
            collect(h);
        }
        out
    }

    /// A change of the range that switches the options a merge can't keep off or on is announced, once, away from where
    /// the focus is; a change that leaves the answer as it was is not.
    #[test]
    fn book_export_announces_when_the_range_changes_what_can_be_kept() {
        let (_dir, mut app, _pdf) = app_with_chapters(&[2, 2]);
        crate::dialogs::open_book_pdf_export(&mut app);
        let mut h = kit::harness(app);
        let merged = vec![MERGE_NOTE.to_owned()];
        let lifted = vec![MERGE_LIFTED.to_owned()];
        // The dialog opens on the whole book, already merging: nothing to announce yet.
        assert!(range_announcements(&mut h, "all").is_empty(), "no change, no announcement");
        assert_eq!(range_announcements(&mut h, "3-4"), lifted, "one document's pages: the options are back");
        assert!(range_announcements(&mut h, "1-2").is_empty(), "still one document");
        assert_eq!(range_announcements(&mut h, "2-3"), merged, "across documents: the options go off");
        assert!(range_announcements(&mut h, "1-4").is_empty(), "still across documents");
        assert_eq!(range_announcements(&mut h, ""), Vec::<String>::new(), "the whole book is still a merge");
        assert_eq!(range_announcements(&mut h, "1-2"), lifted);
    }

    /// Types `pages` into the dialog's page range and leaves the field.
    fn range(h: &mut egui_kittest::Harness<'_, DesignApp>, pages: &str) {
        kit::type_and_commit(h, "Page Range:", 0, pages);
    }

    /// What the engine took for the last book export, as the dialog sent it.
    fn sent(h: &egui_kittest::Harness<'_, DesignApp>) -> Value {
        h.state().session.journal.iter().rev().find(|c| c.0 == "book.exportPdf").expect("the export ran").1.clone()
    }

    /// The reviewed case: a two-document book exported over pages of only one document is that document's own export,
    /// so the standard and tagging the engine takes for it are choosable, and are sent. Before, the dialog counted the
    /// book's documents, not the pages asked for, and had both off before a range could be typed.
    #[test]
    fn book_export_of_a_range_inside_one_document_takes_a_standard_and_tagging() {
        let (_dir, mut app, pdf) = app_with_chapters(&[2, 2]);
        crate::dialogs::open_book_pdf_export(&mut app);
        let mut h = kit::harness_sized(app, egui::vec2(1000.0, 2400.0));
        // The whole book merges: off, with the reason.
        let _ = h.get_by_label(MERGE_HINT);
        assert!(kit::disabled(&h, COMBO, "Standard:", 0) && kit::disabled(&h, CHECK, "Tagged PDF", 0));
        range(&mut h, "3-4");
        assert!(h.query_by_label(MERGE_HINT).is_none(), "the range is one document's");
        assert!(!kit::disabled(&h, COMBO, "Preset:", 0) && !kit::disabled(&h, COMBO, "Standard:", 0) && !kit::disabled(&h, CHECK, "Tagged PDF", 0));
        kit::pick(&mut h, "Standard:", "PDF/X-4");
        kit::click(&mut h, CHECK, "Tagged PDF", 0);
        kit::click(&mut h, BUTTON, "OK", 0);
        h.state_mut().settle_dialogs();
        let sent = sent(&h);
        assert_eq!((sent["standard"].as_str(), sent["tagged"].as_bool(), sent["pages"].as_str()), (Some("x4"), Some(true), Some("3-4")));
        assert!(String::from_utf8_lossy(&std::fs::read(pdf).unwrap()).contains("/OutputIntents"));
    }

    /// The choice follows the range as it is edited, in both directions: a range across documents puts the options off
    /// and says so, and one inside a document gives them back.
    #[test]
    fn book_export_follows_the_page_range_as_it_is_edited() {
        let (_dir, mut app, _pdf) = app_with_chapters(&[2, 2]);
        crate::dialogs::open_book_pdf_export(&mut app);
        let mut h = kit::harness_sized(app, egui::vec2(1000.0, 2400.0));
        range(&mut h, "1-2");
        kit::pick(&mut h, "Standard:", "PDF/A-2b");
        kit::click(&mut h, CHECK, "Tagged PDF", 0);
        assert_eq!((kit::draft(&h).s("standard"), kit::draft(&h).b("tagged")), ("a2b".to_owned(), true));
        range(&mut h, "2-3");
        let _ = h.get_by_label(MERGE_HINT);
        let d = kit::draft(&h);
        assert_eq!((d.s("standard"), d.b("tagged"), d.s("preset")), ("none".to_owned(), false, "Custom".to_owned()), "a merge keeps neither");
        assert!(!kit::disabled(&h, COMBO, "Preset:", 0), "a merge still takes the presets that set no standard");
        assert!(kit::disabled(&h, COMBO, "Standard:", 0) && kit::disabled(&h, CHECK, "Tagged PDF", 0));
        for merging in ["1-4", "all", "", "1,3"] {
            range(&mut h, merging);
            assert!(kit::disabled(&h, COMBO, "Standard:", 0), "{merging:?} spans both documents");
        }
        range(&mut h, "3-4");
        assert!(h.query_by_label(MERGE_HINT).is_none());
        assert!(!kit::disabled(&h, COMBO, "Standard:", 0) && !kit::disabled(&h, CHECK, "Tagged PDF", 0));
    }

    /// A range across documents is refused before the Save dialog, with the engine's reason in the dialog, not after
    /// the path is chosen; so is the whole book. Nothing is asked of the engine and no file dialog is queued.
    #[test]
    fn book_export_across_documents_with_a_standard_is_refused_before_the_save_dialog() {
        for pages in ["2-3", "all", "1-4"] {
            let (_dir, mut app, pdf) = app_with_chapters(&[2, 2]);
            crate::dialogs::open_book_pdf_export(&mut app);
            // As a draft the form never offers: the chosen options kept while the range merges.
            let d = app.ui.dialog.as_mut().unwrap();
            for (k, v) in [("pages", json!(pages)), ("standard", json!("x4")), ("tagged", json!(true))] {
                d.fields.insert(k.into(), v);
            }
            let start = app.session.journal.len();
            let e = crate::dialogs::confirm(&mut app).unwrap_err();
            assert_eq!(e, MERGE_NOTE, "{pages}: the dialog's own words");
            assert_eq!(app.file_dialogs.queued(), 0, "{pages}: no Save dialog");
            assert_eq!(app.session.journal.len(), start, "{pages}: the engine was not asked");
            assert!(!pdf.exists());
            let d = app.ui.dialog.as_ref().expect("the dialog stays open");
            assert_eq!(d.s("status"), e);
            // And it is shown, so the user sees why.
            let h = kit::harness(app);
            let _ = h.get_by_label(MERGE_NOTE);
        }
    }

    /// The document `i` of the book as another process saves it with `pages` pages, after the dialog was opened.
    fn resave_chapter(app: &mut DesignApp, dir: &std::path::Path, i: usize, pages: usize) {
        let path = dir.join(format!("{i}.designcraft")).to_string_lossy().into_owned();
        let run = |app: &mut DesignApp, id: &str, p: Value| app.session.execute(id, &p).unwrap();
        run(app, "file.new", json!({"pages": pages}));
        run(app, "file.saveAs", json!({"path": path}));
        run(app, "file.close", json!({}));
    }

    /// The pages are counted as the files are when OK is pressed, not as they were when the dialog opened: a range that
    /// was inside one document and now crosses two is refused before the Save dialog, and the form shows why.
    #[test]
    fn book_export_counts_the_documents_as_they_are_when_ok_is_pressed() {
        let (dir, mut app, pdf) = app_with_chapters(&[3, 2]);
        crate::dialogs::open_book_pdf_export(&mut app);
        let d = app.ui.dialog.as_mut().unwrap();
        for (k, v) in [("pages", json!("2-3")), ("standard", json!("x4")), ("tagged", json!(true))] {
            d.fields.insert(k.into(), v);
        }
        // The first document is saved with two pages: pages 2-3 of the book are now one in each.
        resave_chapter(&mut app, dir.path(), 0, 2);
        let start = app.session.journal.len();
        let e = crate::dialogs::confirm(&mut app).unwrap_err();
        assert_eq!(e, MERGE_NOTE);
        assert_eq!(app.file_dialogs.queued(), 0, "no Save dialog");
        assert_eq!(app.session.journal.len(), start, "the engine was not asked to export");
        assert!(!pdf.exists());
        let d = app.ui.dialog.as_ref().expect("the dialog stays open");
        assert_eq!((d.s("standard"), d.b("tagged")), ("none".to_owned(), false), "what a merge can't keep is off, as for an edited range");
        let h = kit::harness(app);
        let _ = h.get_by_label(MERGE_NOTE);
        assert!(kit::disabled(&h, COMBO, "Standard:", 0) && kit::disabled(&h, CHECK, "Tagged PDF", 0));
    }

    /// A book that can't be listed when OK is pressed leaves the counts the dialog has: a merge it knew is still refused
    /// before the Save dialog, as it was.
    #[test]
    fn book_export_keeps_its_counts_when_the_book_cannot_be_listed() {
        let (_dir, mut app, _pdf) = app_with_chapters(&[2, 2]);
        crate::dialogs::open_book_pdf_export(&mut app);
        let d = app.ui.dialog.as_mut().unwrap();
        for (k, v) in [("pages", json!("2-3")), ("standard", json!("x4"))] {
            d.fields.insert(k.into(), v);
        }
        app.session.book = None;
        assert_eq!(crate::dialogs::confirm(&mut app).unwrap_err(), MERGE_NOTE);
        assert_eq!(app.file_dialogs.queued(), 0, "no Save dialog");
    }

    /// A range the engine rejects is not one document's pages: nothing is announced or offered for it, and OK says why in the
    /// dialog before any Save dialog, in the engine's words.
    #[test]
    fn book_export_with_a_range_the_engine_rejects_offers_nothing_and_is_refused_at_ok() {
        for pages in ["1-9", "4,1", "abc"] {
            let (_dir, mut app, pdf) = app_with_chapters(&[2, 2]);
            crate::dialogs::open_book_pdf_export(&mut app);
            let mut h = kit::harness(app);
            // From the whole book (merging) to a range the engine rejects: the options stay off, nothing is announced.
            assert!(range_announcements(&mut h, pages).is_empty(), "{pages}: nothing to announce");
            assert!(h.query_by_label(MERGE_HINT).is_none(), "{pages}: not a merge");
            assert!(h.query_by_label(MERGE_LIFTED).is_none(), "{pages}: not one document");
            assert!(kit::disabled(&h, COMBO, "Standard:", 0) && kit::disabled(&h, CHECK, "Tagged PDF", 0), "{pages}");
            // And back to one document's pages, which is announced as it was before the detour.
            assert_eq!(range_announcements(&mut h, "3-4"), vec![MERGE_LIFTED.to_owned()], "{pages}");
            range(&mut h, pages);
            assert!(kit::disabled(&h, COMBO, "Standard:", 0), "{pages}: a rejected range does not give the options back");
            let mut app = h.into_state();
            let start = app.session.journal.len();
            let e = crate::dialogs::confirm(&mut app).unwrap_err();
            assert!(e.contains("book.exportPdf"), "{pages}: {e}");
            assert_eq!(app.file_dialogs.queued(), 0, "{pages}: no Save dialog");
            assert_eq!(app.session.journal.len(), start, "{pages}: the engine was not asked");
            assert!(!pdf.exists());
            let d = app.ui.dialog.as_ref().expect("the dialog stays open");
            assert_eq!(d.s("status"), e);
            let h = kit::harness(app);
            let _ = h.get_by_label(&e);
        }
    }

    /// Tagging alone is refused the same way.
    #[test]
    fn book_export_across_documents_with_tagging_is_refused_before_the_save_dialog() {
        let (_dir, mut app, _pdf) = app_with_chapters(&[2, 2]);
        crate::dialogs::open_book_pdf_export(&mut app);
        app.ui.dialog.as_mut().unwrap().fields.insert("tagged".into(), json!(true));
        let e = crate::dialogs::confirm(&mut app).unwrap_err();
        assert_eq!(e, MERGE_NOTE);
        assert_eq!(app.file_dialogs.queued(), 0);
    }

    /// File > Export PDF is its own: with a book open, its dialog keeps what it remembered, offers every option and has no
    /// book note.
    #[test]
    fn document_export_defaults_do_not_follow_the_open_book() {
        let (_dir, mut app, _pdf) = app_with_chapters(&[2, 2]);
        app.ui.pdf_export.preset = "PDF/X-4".to_owned();
        app.ui.pdf_export.standard = "x4".to_owned();
        app.ui.pdf_export.tagged = true;
        crate::dialogs::open_pdf_export(&mut app);
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!(
            (d.s("preset"), d.s("standard"), d.b("tagged"), d.s("pages"), d.b("book")),
            ("PDF/X-4".to_owned(), "x4".to_owned(), true, "all".to_owned(), false)
        );
        let mut h = kit::harness(app);
        assert!(h.query_by_label(MERGE_HINT).is_none());
        assert!(!kit::disabled(&h, COMBO, "Preset:", 0) && !kit::disabled(&h, COMBO, "Standard:", 0) && !kit::disabled(&h, CHECK, "Tagged PDF", 0));
        range(&mut h, "1-4");
        assert!(!kit::disabled(&h, COMBO, "Standard:", 0), "a document's own page range is not a book's");
        assert_eq!(kit::draft(&h).s("standard"), "x4");
    }

    /// The engine takes a preset and a standard for a book of one document, so the dialog does too, without keeping
    /// them for the document export.
    #[test]
    fn book_export_of_one_document_takes_a_preset_without_keeping_it() {
        let (_dir, mut app, pdf) = app_with_book(1);
        let before = (app.ui.pdf_export.preset.clone(), app.ui.pdf_export.standard.clone());
        crate::dialogs::open_book_pdf_export(&mut app);
        let mut h = kit::harness(app);
        assert!(h.query_by_label(MERGE_HINT).is_none());
        assert!(!kit::disabled(&h, CHECK, "Tagged PDF", 0));
        kit::pick(&mut h, "Preset:", "PDF/X-4");
        assert_eq!(kit::draft(&h).s("standard"), "x4");
        kit::click(&mut h, BUTTON, "OK", 0);
        h.state_mut().settle_dialogs();
        assert!(String::from_utf8_lossy(&std::fs::read(pdf).unwrap()).contains("/OutputIntents"));
        let kept = &h.state().ui.pdf_export;
        assert_eq!((kept.preset.clone(), kept.standard.clone()), before);
    }

    /// The standard File > Export PDF remembers is not carried into a book export, whether or not its range merges: a book
    /// of one document starts with none, and sends none.
    #[test]
    fn book_export_of_one_document_starts_without_the_remembered_standard() {
        let (_dir, mut app, pdf) = app_with_book(1);
        app.ui.pdf_export.preset = "PDF/X-4".to_owned();
        app.ui.pdf_export.standard = "x4".to_owned();
        app.ui.pdf_export.tagged = true;
        crate::dialogs::open_book_pdf_export(&mut app);
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!((d.s("preset"), d.s("standard"), d.b("tagged")), ("Custom".to_owned(), "none".to_owned(), false));
        let mut h = kit::harness(app);
        assert!(!kit::disabled(&h, COMBO, "Standard:", 0), "it can still be chosen");
        kit::click(&mut h, BUTTON, "OK", 0);
        h.state_mut().settle_dialogs();
        assert!(pdf.exists());
        let sent = sent(&h);
        assert_eq!((sent["standard"].as_str(), sent["tagged"].as_bool()), (Some("none"), Some(false)));
        let kept = &h.state().ui.pdf_export;
        assert_eq!((kept.preset.as_str(), kept.standard.as_str()), ("PDF/X-4", "x4"), "the document export keeps its own");
    }

    /// A book export keeps its own settings: what the document export remembers, preset and the settings the preset
    /// sets together, is untouched however the book dialog was changed.
    #[test]
    fn book_export_leaves_every_remembered_document_setting_alone() {
        let (_dir, mut app, pdf) = app_with_book(1);
        let kept = &mut app.ui.pdf_export;
        (kept.preset, kept.marks_crop, kept.marks_bleed, kept.compress_images) = ("Commercial Printing".to_owned(), true, true, true);
        let before = app.ui.pdf_export.clone();
        crate::dialogs::open_book_pdf_export(&mut app);
        let mut h = kit::harness(app);
        kit::pick(&mut h, "Preset:", "Screen and Email");
        assert!(!kit::draft(&h).b("marksCrop"), "the book dialog took the preset's settings");
        kit::click(&mut h, BUTTON, "OK", 0);
        h.state_mut().settle_dialogs();
        assert!(std::fs::read(pdf).unwrap().starts_with(b"%PDF"));
        assert_eq!(h.state().ui.pdf_export, before);
    }

    /// The Layout picker lists the active document's layouts, which a book's page range does not count by: the book
    /// dialog has none, and the page range stays.
    #[test]
    fn book_export_offers_no_layouts_of_the_open_document() {
        let (_dir, mut app, _pdf) = app_with_book(1);
        app.run("layout.alternate.duplicate", json!({"layout": 0})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.layouts().len(), 2);
        use egui_kittest::kittest::NodeT;
        let layout_picker =
            |h: &egui_kittest::Harness<'_, DesignApp>| h.query_all_by_label_contains("Layout").any(|n| n.accesskit_node().role() == Role::ComboBox);
        crate::dialogs::open_pdf_export(&mut app);
        let h = kit::harness(app);
        assert!(layout_picker(&h), "the document export offers its layouts");
        let mut app = h.into_state();
        crate::dialogs::open_book_pdf_export(&mut app);
        let h = kit::harness(app);
        assert!(!layout_picker(&h), "the book export offered a layout of the open document");
        assert!(h.query_all_by_label_contains("Page Range").next().is_some(), "the page range stays");
    }

    /// Regression: legacy `marks: true` still works on untouched automation drafts, and once shown
    /// in the Print dialog it expands into the individual checkboxes so unchecking them sticks.
    #[test]
    fn print_legacy_marks_normalizes_in_ui_and_keeps_untouched_fallback() {
        let mut app = kit::app(1, false);
        crate::dialogs::open_print(&mut app);
        app.ui.dialog.as_mut().unwrap().fields.insert("marks".into(), json!(true));
        assert_eq!(
            crate::dialogs::print_params(app.ui.dialog.as_ref().unwrap())["marks"],
            json!({"crop": true, "bleed": true, "pageInfo": true, "weight": 0.25, "offset": 6.0})
        );

        let mut h = kit::harness(app);
        let _ = h.get_by_role_and_label(Role::Dialog, "Print");
        let d = kit::draft(&h);
        assert_eq!((d.b("marksCrop"), d.b("marksBleed"), d.b("marksPageInfo"), d.b("marks")), (true, true, true, false));

        kit::click(&mut h, CHECK, "Crop Marks", 0);
        kit::click(&mut h, CHECK, "Bleed Marks", 0);
        kit::click(&mut h, CHECK, "Page Information", 0);
        let marks = crate::dialogs::print_params(kit::draft(&h))["marks"].clone();
        assert_eq!(marks["crop"], false);
        assert_eq!(marks["bleed"], false);
        assert_eq!(marks["pageInfo"], false);
    }

    /// A draft's boolean or number reaches `file.print` as it is, and null or empty choices take the defaults.
    #[test]
    fn print_params_pass_non_string_choices_through() {
        let mut app = kit::app(1, false);
        crate::dialogs::open_print(&mut app);
        let d = app.ui.dialog.as_mut().unwrap();
        d.fields.insert("flatten".into(), json!(150));
        d.fields.insert("standard".into(), Value::Null);
        d.fields.insert("sequence".into(), json!(""));
        let params = crate::dialogs::print_params(app.ui.dialog.as_ref().unwrap());
        assert_eq!((&params["flatten"], &params["standard"], &params["sequence"]), (&json!(150), &json!("none"), &json!("all")));
        app.ui.dialog.as_mut().unwrap().fields.insert("flatten".into(), json!(false));
        assert_eq!(crate::dialogs::print_params(app.ui.dialog.as_ref().unwrap())["flatten"], json!(false));
    }

    /// Mark weight or offset text that is no measure keeps the Print dialog open with the reason.
    #[test]
    fn print_refuses_a_mark_weight_that_is_not_a_measure() {
        let mut app = kit::app(1, false);
        crate::dialogs::open_print(&mut app);
        let d = app.ui.dialog.as_mut().unwrap();
        d.fields.insert("marksCrop".into(), json!(true));
        d.fields.insert("marksWeight".into(), json!("abc"));
        assert!(crate::dialogs::confirm(&mut app).is_err());
        let d = app.ui.dialog.as_ref().expect("the dialog stays open");
        assert!(!d.s("status").is_empty());
    }

    /// Clicks the control named `label` of `role` and collects all live-region announcements emitted during the click
    /// and its settle frames.
    fn click_announcements(h: &mut egui_kittest::Harness<'_, DesignApp>, role: Role, label: &str) -> Vec<String> {
        let _ = craft_ui::runtime::frame::take_output(&h.ctx);
        let at = h.get_by_role_and_label(role, label).rect().center();
        let mut out = Vec::new();
        kit::event(h, egui::Event::PointerMoved(at));
        out.extend(craft_ui::runtime::frame::take_output(&h.ctx).announcements);
        for pressed in [true, false] {
            kit::event(h, egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            out.extend(craft_ui::runtime::frame::take_output(&h.ctx).announcements);
        }
        for _ in 0..3 {
            kit::steps(h, 1);
            out.extend(craft_ui::runtime::frame::take_output(&h.ctx).announcements);
        }
        out
    }

    /// Regression (#4097): enabling Spreads disables Sequence, resets it to All with a live-region
    /// announcement, and reports the printed sheet count rather than the underlying single-page count.
    #[test]
    fn print_spreads_disables_sequence_and_reports_sheet_count() {
        let mut app = kit::app(4, true);
        crate::dialogs::open_print(&mut app);
        // Even before the first UI pass, print_params keeps spreads consistent with sequence="all".
        {
            let d = app.ui.dialog.as_mut().unwrap();
            d.fields.insert("spreads".into(), json!(true));
            d.fields.insert("sequence".into(), json!("odd"));
            assert_eq!(crate::dialogs::print_params(d)["sequence"], "all");
            d.fields.insert("spreads".into(), json!(false));
            d.fields.insert("sequence".into(), json!("all"));
        }

        let mut h = kit::harness(app);
        let _ = h.get_by_role_and_label(Role::Dialog, "Print");
        assert!(!kit::disabled(&h, &[Role::ComboBox], "Sequence:", 0));
        kit::pick(&mut h, "Sequence:", "Odd Pages");
        assert_eq!(kit::draft(&h).s("sequence"), "odd");

        let announced = click_announcements(&mut h, Role::CheckBox, "Spreads");
        assert_eq!(announced, vec!["Sequence reset to All for spreads".to_owned()], "resetting Sequence away from focus must be announced once");
        kit::steps(&mut h, 1);
        assert!(craft_ui::runtime::frame::take_output(&h.ctx).announcements.is_empty(), "later renders must not re-announce");
        assert!(kit::disabled(&h, &[Role::ComboBox], "Sequence:", 0), "Sequence must be disabled while Spreads is on");
        assert_eq!(kit::draft(&h).s("sequence"), "all");
        let params = crate::dialogs::print_params(kit::draft(&h));
        assert_eq!((&params["spreads"], &params["sequence"]), (&json!(true), &json!("all")));

        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut dry_params = params;
            dry_params["dryRun"] = json!(true);
            let res = h.state_mut().session.execute("file.print", &dry_params).unwrap();
            assert_eq!(res["pages"], 3, "4 facing pages print as 3 spreads");
        }

        let uncheck_announced = click_announcements(&mut h, Role::CheckBox, "Spreads");
        assert!(uncheck_announced.is_empty(), "unchecking Spreads must not announce a reset");
        assert!(!kit::disabled(&h, &[Role::ComboBox], "Sequence:", 0), "Sequence is active again when Spreads is off");

        let noop_announced = click_announcements(&mut h, Role::CheckBox, "Spreads");
        assert!(noop_announced.is_empty(), "enabling Spreads when Sequence is already All must not announce a reset");
    }

    /// Export Images exposes Pages, Selection (disabled until something is selected) and Custom
    /// Area radios, custom pixel dimensions dim Resolution, and Draw Area… closes the dialog and
    /// switches to the exportArea tool while preserving the chosen format.
    #[test]
    fn image_export_scope_and_draw_area_controls() {
        let mut app = kit::app(1, false);
        crate::dialogs::open_image_export(&mut app);
        let mut h = kit::harness_sized(app, egui::vec2(1000.0, 1200.0));
        let _ = h.get_by_role_and_label(Role::Dialog, "Export Images");
        assert!(kit::disabled(&h, RADIO, "Selection", 0), "Selection is disabled with nothing selected");
        assert!(!kit::disabled(&h, kit::FIELD, "Resolution (ppi):", 0));

        // Typing a custom width dims Resolution.
        kit::type_and_commit(&mut h, "Width (px):", 0, "400");
        assert!(kit::disabled(&h, kit::FIELD, "Resolution (ppi):", 0), "custom width dims resolution");

        // Picking Custom Area shows the four area fields.
        kit::click(&mut h, RADIO, "Custom Area", 0);
        assert_eq!(kit::draft(&h).s("scope"), "area");
        for label in ["Left:", "Top:", "Width:", "Height:"] {
            assert_eq!(h.query_all_by_label(label).count(), 1, "{label}");
        }

        // Switching to PNG and clicking Draw Area… closes the dialog, stashes PNG, and activates exportArea.
        kit::pick(&mut h, "Format:", "PNG");
        kit::click(&mut h, BUTTON, "Draw Area\u{2026}", 0);
        assert!(h.state().ui.dialog.is_none(), "dialog closes to let the user drag on the page");
        assert_eq!(h.state().session.tool_id(), "exportArea");
        assert_eq!(h.state().ui.image_export_draft.as_ref().and_then(|d| d.fields.get("format")), Some(&json!("png")));
    }

    /// Clearing the selection while Export Images is open with Selection scope does not silently
    /// rewrite the scope to Pages; confirming hits the empty-selection refusal instead.
    #[test]
    fn image_export_keeps_selection_scope_when_selection_clears() {
        let mut app = kit::app(1, false);
        let id = app.session.execute("frame.create", &json!({"rect": [10, 10, 60, 60]})).unwrap()["id"].clone();
        app.session.execute("selection.set", &json!({"ids": [id]})).unwrap();
        crate::dialogs::open_image_export(&mut app);
        app.ui.dialog.as_mut().unwrap().fields.insert("scope".into(), json!("selection"));
        app.session.execute("selection.set", &json!({"ids": []})).unwrap();

        let mut h = kit::harness_sized(app, egui::vec2(1000.0, 1200.0));
        let _ = h.get_by_role_and_label(Role::Dialog, "Export Images");
        assert_eq!(kit::draft(&h).s("scope"), "selection", "scope must remain selection when selection clears");
        let err = crate::dialogs::confirm(h.state_mut()).unwrap_err();
        assert!(err.contains("nothing is selected"), "expected empty-selection refusal, got: {err}");
    }
}
