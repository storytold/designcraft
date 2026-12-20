//! Framework forms of Color Settings, Document Setup (with Adjust Layout, which accepts at once) and File Info. They edit
//! the drafts the native bodies edit; OK and Cancel go through the host's `confirm` and `cancel`, so the colour settings,
//! the document and its undo steps are what the native windows made.

use super::find_forms::picker;
use super::frame_forms::{captioned, check, field, message, select, text, text_chars};
use super::framework::Form;
use super::{Bound, Dialog, FILE_INFO_FIELDS, SETUP_EDGES, load_color_profile};
use crate::DesignApp;
use craft_behavior::ColumnWidth;
use craft_ui_panels::sections::{GroupBox, Section};
use craft_ui_widgets::buttons::Button;
use craft_ui_widgets::choice::Segmented;
use craft_ui_widgets::contract::{Bind, Entry, Pad, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui_widgets::display::{Icon, Shade, Text};
use craft_ui_widgets::form::FieldGroup;
use craft_ui_widgets::layout::{GridFit, empty_cell};
use craft_ui_widgets::layout_components::{Grid, Row, Stack};
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::popover::Popover;
use craft_ui_widgets::primitives::IconSpec;
use craft_ui_widgets::style::SurfaceKind;
use craft_ui_widgets::text::{TextField, link_toggle};
use designcraft_color::cms::{ColorSettings, Intent, Policy};
use designcraft_engine::presets;
use designcraft_geom::format_measure;
use egui::Ui;
use serde_json::{Value, json};

/// Color Settings.
pub(crate) const COLOR_SETTINGS: Form = Form::new(color_settings);
/// Document Setup.
pub(crate) const DOCUMENT_SETUP: Form = Form::new(document_setup);
/// Adjust Layout.
pub(crate) const ADJUST_LAYOUT: Form = Form::new(adjust_layout);
/// File Info.
pub(crate) const FILE_INFO: Form = Form::new(file_info);

// ---------------------------------------------------------------------------------------------------------------------
// Color Settings

/// The one column the three pickers of Color Settings stand in, so RGB, CMYK and Intent are as wide as each other whatever
/// their entries' names are.
const PICKER_COLUMN: &[ColumnWidth] = &[ColumnWidth::Fixed(250.0)];

/// A picker over the draft string of `key` that fills the width of its cell: `select`, but sized by the cell, not by its
/// widest entry.
fn cell_select(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str, options: &[(String, String)]) {
    let current = d.s(key);
    let entries: Vec<Entry<String>> = options.iter().map(|(value, caption)| Entry::new(value.clone(), caption.clone())).collect();
    let mut picker = Select::new(label.to_owned(), Bind::given(current.clone()), &entries)
        .keeps_name(true)
        .sizing(Sizing::FillWidth)
        .id_salt(("frame_form_select", key));
    if !options.iter().any(|(value, _)| *value == current) {
        picker = picker.placeholder(current.clone());
    }
    if let Some(next) = picker.show(ui).events.committed().cloned().filter(|next| *next != current) {
        d.fields.insert(key.into(), json!(next));
    }
}

/// `body` as the one cell of a fixed-width column.
fn in_column(ui: &mut Ui, salt: &str, mut body: impl FnMut(&mut Ui)) {
    Grid::new(PICKER_COLUMN).id_salt(("color_settings_column", salt.to_owned())).fit(GridFit::Fixed).show(ui, |ui, _| body(ui));
}

/// Dialog fields of the Save Preset… popover: whether it is open, and the name typed.
const PRESET_POPOVER: &str = "_presetPopover";
const PRESET_NAME: &str = "_presetName";

/// The settings the Color Settings draft holds. A field the draft lacks keeps its default.
fn drafted_settings(d: &Dialog) -> ColorSettings {
    let mut st = ColorSettings { rgb: d.s("rgb"), cmyk: d.s("cmyk"), bpc: d.b("bpc"), enabled: d.b("enabled"), ..ColorSettings::default() };
    if let Some(intent) = Intent::parse(&d.s("intent")) {
        st.intent = intent;
    }
    if let Some(policy) = Policy::parse(&d.s("rgbPolicy")) {
        st.rgb_policy = policy;
    }
    if let Some(policy) = Policy::parse(&d.s("cmykPolicy")) {
        st.cmyk_policy = policy;
    }
    st.ask_open_mismatch = d.b("askOpenMismatch");
    st.ask_paste_mismatch = d.b("askPasteMismatch");
    st.ask_open_missing = d.b("askOpenMissing");
    st
}

/// Puts the settings of a picked preset into the draft; nothing applies before OK.
fn fill_draft(d: &mut Dialog, st: &ColorSettings) {
    let fields = [
        ("rgb", json!(st.rgb)),
        ("cmyk", json!(st.cmyk)),
        ("intent", json!(st.intent.id())),
        ("bpc", json!(st.bpc)),
        ("enabled", json!(st.enabled)),
        ("rgbPolicy", json!(st.rgb_policy.id())),
        ("cmykPolicy", json!(st.cmyk_policy.id())),
        ("askOpenMismatch", json!(st.ask_open_mismatch)),
        ("askPasteMismatch", json!(st.ask_paste_mismatch)),
        ("askOpenMissing", json!(st.ask_open_missing)),
    ];
    for (key, value) in fields {
        d.fields.insert(key.into(), value);
    }
}

/// The Settings picker (built-ins, then user presets; "Custom" while the draft equals none) and Save Preset…, whose
/// popover takes the name. Returns the name to save the draft under when Save Preset was pressed.
fn preset_row(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, tr: &dyn Fn(&str) -> String) -> Option<String> {
    let draft = drafted_settings(d);
    let names: Vec<String> = presets::names::<ColorSettings>(&app.session).into_iter().map(|l| l.name).collect();
    let current = names.iter().find(|name| presets::matches(&app.session, name, &draft)).cloned().unwrap_or_default();
    let entries: Vec<Entry<String>> = names.iter().map(|name| Entry::new(name.clone(), name.clone())).collect();
    let label = tr("Settings:");
    let mut save = None;
    Row::new().id_salt("color_settings_preset_row").show(ui, |ui, _| {
        field(ui, &label, "preset", |ui| {
            in_column(ui, "preset", |ui| {
                let picked = Select::new(label.clone(), Bind::given(current.clone()), &entries)
                    .keeps_name(true)
                    .unlisted_label(tr("Custom"))
                    .sizing(Sizing::FillWidth)
                    .id_salt("color_settings_preset")
                    .show(ui)
                    .events
                    .committed()
                    .cloned()
                    .filter(|picked| *picked != current);
                if let Some(st) = picked.and_then(|name| presets::get::<ColorSettings>(&app.session, &name)) {
                    fill_draft(d, &st);
                }
            });
        });
        let button = Button::new(tr("Save Preset\u{2026}")).id_salt("color_settings_save_preset").show(ui);
        let was_open = d.b(PRESET_POPOVER);
        let mut open = was_open != button.clicked();
        let title = tr("Save Color Settings Preset As:");
        Popover::new(title.clone(), Bind::bound(&mut open)).opened_by(&button.response).show(ui, |ui, _| {
            Text::new(title.clone()).show(ui);
            let mut name = d.s(PRESET_NAME);
            let out = TextField::new(tr("Preset Name"), Bind::given(name.clone()))
                .id_salt("color_settings_preset_name")
                .limit(None::<usize>)
                .submits()
                .show(ui);
            let submitted = out.submitted;
            for event in out.events {
                event.apply(&mut name);
            }
            if name != d.s(PRESET_NAME) {
                d.fields.insert(PRESET_NAME.into(), json!(name));
            }
            let named = !name.trim().is_empty();
            let pressed = Button::new(tr("Save Preset")).id_salt("color_settings_save_preset_go").enabled(named).show(ui).clicked();
            if named && (pressed || submitted) {
                save = Some(name.trim().to_owned());
            }
        });
        if open != was_open {
            d.fields.insert(PRESET_POPOVER.into(), json!(open));
        }
    });
    save
}

/// Saves the draft as Color Settings preset `name` (the store's `preset.save`, replacing a user preset of that name);
/// the popover closes when it is saved and stays open, with the reason in the status line, when it is refused.
fn save_preset(app: &mut DesignApp, ui: &Ui, d: &mut Dialog, name: &str) {
    let settings = serde_json::to_value(drafted_settings(d)).unwrap_or_default();
    match app.run("preset.save", json!({"kind": "colorSettings", "name": name, "settings": settings})) {
        Ok(_) => {
            d.fields.insert(PRESET_POPOVER.into(), json!(false));
            d.fields.insert(PRESET_NAME.into(), json!(""));
            let saved = crate::i18n::tr(&app.ui.language, "Preset saved.").to_string();
            craft_ui_widgets::contract::announce(ui.ctx(), saved, craft_ui_widgets::contract::Politeness::Polite);
        }
        Err(e) => app.status_error("Color Settings", e),
    }
}

fn color_settings(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let profiles = d.fields.get("profiles").and_then(Value::as_array).cloned().unwrap_or_default();
    let named = |kind: &str| -> Vec<(String, String)> {
        profiles.iter().filter(|p| p["kind"] == kind).filter_map(|p| p["name"].as_str()).map(|name| (name.to_owned(), name.to_owned())).collect()
    };
    let (rgb, cmyk) = (named("rgb"), named("cmyk"));
    let intents: Vec<(String, String)> = Intent::ALL.iter().map(|i| (i.id().to_owned(), tr(i.label()))).collect();
    let policies = |rgb: bool| -> Vec<(String, String)> {
        Policy::ALL
            .iter()
            .filter(|p| !rgb || **p != Policy::PreserveNumbers)
            .map(|p| (p.id().to_owned(), tr(p.label())))
            .collect()
    };
    let (rgb_policies, cmyk_policies) = (policies(true), policies(false));
    let off_line = tr("Colours use uncalibrated formulas; profiles are ignored.");
    let mut load = false;
    let mut save = None;
    Stack::new().id_salt("color_settings").fill_width().show(ui, |ui, _| {
        save = preset_row(app, ui, d, &tr);
        let was_on = d.b("enabled");
        check(ui, d, "enabled", &tr("Enable Color Management"), true);
        if !d.b("enabled") {
            message(ui, &off_line);
            // The line appears under the switch the user just turned off: say it, as a sighted user reads it.
            if was_on {
                craft_ui_widgets::contract::announce(ui.ctx(), off_line.clone(), craft_ui_widgets::contract::Politeness::Polite);
            }
        }
        // With the switch off the rest stays editable: it applies when colour management is on again.
        FieldGroup::new(tr("Working Spaces")).id_salt("color_settings_fields").show(ui, |ui, _| {
            field(ui, &tr("RGB:"), "rgb", |ui| in_column(ui, "rgb", |ui| cell_select(ui, d, "rgb", &tr("RGB:"), &rgb)));
            field(ui, &tr("CMYK:"), "cmyk", |ui| in_column(ui, "cmyk", |ui| cell_select(ui, d, "cmyk", &tr("CMYK:"), &cmyk)));
        });
        FieldGroup::new(tr("Color Management Policies")).id_salt("color_settings_policies").show(ui, |ui, _| {
            let label = tr("RGB Policy:");
            field(ui, &label, "rgbPolicy", |ui| in_column(ui, "rgbPolicy", |ui| cell_select(ui, d, "rgbPolicy", &label, &rgb_policies)));
            let label = tr("CMYK Policy:");
            field(ui, &label, "cmykPolicy", |ui| in_column(ui, "cmykPolicy", |ui| cell_select(ui, d, "cmykPolicy", &label, &cmyk_policies)));
        });
        GroupBox::new(tr("Profile Mismatches"), None).id_salt("color_settings_mismatches").show(ui, |ui, _| {
            check(ui, d, "askOpenMismatch", &tr("Ask When Opening"), true);
            check(ui, d, "askPasteMismatch", &tr("Ask When Pasting"), true);
        });
        GroupBox::new(tr("Missing Profiles"), None).id_salt("color_settings_missing").show(ui, |ui, _| {
            check(ui, d, "askOpenMissing", &tr("Ask When Opening"), true);
        });
        GroupBox::new(tr("Conversion Options"), None).id_salt("color_settings_conversion").show(ui, |ui, _| {
            Text::new(format!("{} craft-cms", tr("Engine:"))).show(ui);
            FieldGroup::new(tr("Intent")).id_salt("color_settings_intent").show(ui, |ui, _| {
                field(ui, &tr("Intent:"), "intent", |ui| in_column(ui, "intent", |ui| cell_select(ui, d, "intent", &tr("Intent:"), &intents)));
            });
            check(ui, d, "bpc", &tr("Use Black Point Compensation"), true);
        });
        load |= Button::new(tr("Load Profile\u{2026}")).id_salt("color_settings_load").show(ui).clicked();
    });
    if let Some(name) = save {
        save_preset(app, ui, d, &name);
    }
    if load && let Err(e) = app.ask_open("icc", Bound::App, load_color_profile) {
        app.status_error("Color Settings", e);
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// Document Setup

/// An edge field of a group: a linked group's other edges follow the one typed.
fn edge(ui: &mut Ui, d: &mut Dialog, group: &str, side: &str, label: &str) {
    let key = format!("{group}{side}");
    let before = d.s(&key);
    text(ui, d, &key, label, true);
    if d.s(&key) != before && d.b(&format!("{group}Linked")) {
        let value = d.fields.get(&key).cloned().unwrap_or_default();
        for e in SETUP_EDGES {
            d.fields.insert(format!("{group}{e}"), value.clone());
        }
    }
}

/// The link beside a group's four edges: keeps them equal; linking makes them the first's.
fn link(ui: &mut Ui, d: &mut Dialog, lang: &str, group: &str) {
    let key = format!("{group}Linked");
    let linked = d.b(&key);
    let out = link_toggle(crate::i18n::tr(lang, "Make all settings the same").to_string(), Bind::given(linked))
        .id_salt(("document_setup_link", group.to_owned()))
        .show(ui);
    if let Some(next) = out.events.committed().copied().filter(|next| *next != linked) {
        d.fields.insert(key, json!(next));
        if next && let Some(top) = d.fields.get(&format!("{group}Top")).cloned() {
            for e in SETUP_EDGES {
                d.fields.insert(format!("{group}{e}"), top.clone());
            }
        }
    }
}

/// The Portrait / Landscape segmented entries, with their standard orientation icons.
pub(super) fn orientation_entries(lang: &str) -> [Entry<String>; 2] {
    [
        Entry::new("portrait".to_owned(), crate::i18n::tr(lang, "Portrait").to_owned()).icon(IconSpec::svg(crate::icons::id("orient-portrait"))),
        Entry::new("landscape".to_owned(), crate::i18n::tr(lang, "Landscape").to_owned()).icon(IconSpec::svg(crate::icons::id("orient-landscape"))),
    ]
}

/// Bleed and Slug as InDesign lays them out: the row's name, the four edges and the link between them.
const BLEED_COLUMNS: &[ColumnWidth] = &[
    ColumnWidth::Content,
    ColumnWidth::Fixed(84.0),
    ColumnWidth::Fixed(84.0),
    ColumnWidth::Fixed(84.0),
    ColumnWidth::Fixed(84.0),
    ColumnWidth::Content,
];

/// File › Document Setup: intent, pages, start page, binding and the facing pages and primary text frame flags, then Page
/// Size, Margins, Bleed and Slug and Adjust Layout. Adjust Layout accepts the dialog at once with `adjustLayout` set, so the
/// objects follow the new size.
fn document_setup(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let units = super::setup_units(d);
    let intents = captioned(&lang, &[("print", "Print"), ("web", "Web"), ("mobile", "Mobile")]);
    let show_binding = crate::show_rtl_control(app, app.session.active().is_some_and(|s| s.doc.settings.right_to_left_binding));
    let (width, height) = (super::setup_measure(d, "width").unwrap_or(612.0), super::setup_measure(d, "height").unwrap_or(792.0));
    let presets: Vec<(String, String)> = designcraft_doc::build::PRESETS.iter().map(|p| (p.name.to_owned(), tr(p.name))).collect();
    let current_preset = designcraft_doc::build::PRESETS
        .iter()
        .find(|p| {
            ((p.width - width).abs() < 0.5 && (p.height - height).abs() < 0.5) || ((p.width - height).abs() < 0.5 && (p.height - width).abs() < 0.5)
        })
        .map_or_else(|| tr("Custom"), |p| p.name.to_owned());
    let portrait = height >= width;
    let orientations = [
        Entry::new("portrait".to_owned(), tr("Portrait")).icon(IconSpec::svg(crate::icons::id("orient-portrait"))),
        Entry::new("landscape".to_owned(), tr("Landscape")).icon(IconSpec::svg(crate::icons::id("orient-landscape"))),
    ];
    let facing = d.b("facingPages");
    let (inside, outside) = if facing { ("Inside:", "Outside:") } else { ("Left:", "Right:") };
    let mut adjust = false;
    Stack::new().id_salt("document_setup").fill_width().show(ui, |ui, _| {
        FieldGroup::new(tr("Document Setup")).id_salt("document_setup_fields").show(ui, |ui, _| {
            field(ui, &tr("Intent:"), "intent", |ui| select(ui, d, "intent", &tr("Intent:"), &intents, true));
            field(ui, &tr("Number of Pages:"), "pages", |ui| {
                text(ui, d, "pages", &tr("Number of Pages:"), true);
            });
            field(ui, &tr("Start Page #:"), "start_page", |ui| {
                text(ui, d, "startPage", &tr("Start Page #:"), true);
            });
            if show_binding {
                field(ui, &tr("Binding:"), "binding", |ui| {
                    let right_to_left = d.s("binding") == "rightToLeft";
                    let entries = [Entry::new(false, tr("Left to Right")), Entry::new(true, tr("Right to Left"))];
                    let out = Segmented::new(tr("Binding:"), Bind::given(right_to_left), &entries).id_salt("document_setup_binding").show(ui);
                    if let Some(next) = out.events.committed().filter(|next| **next != right_to_left) {
                        d.fields.insert("binding".into(), json!(if *next { "rightToLeft" } else { "leftToRight" }));
                    }
                });
            }
            // A check box named by its own label sits straight in the group, in the control column: inside a `Field` the
            // field's label names it and its own text is not drawn.
            check(ui, d, "facingPages", &tr("Facing Pages"), true);
            // Set when the document is made (New Document); shown here, as InDesign does.
            check(ui, d, "primaryTextFrame", &tr("Primary Text Frame"), false);
        });
        Stack::new().id_salt("document_setup_size_box").fill_width().surface(SurfaceKind::Frame).pad(Pad::Regular).show(ui, |ui, _| {
            FieldGroup::new(tr("Page Size:")).id_salt("document_setup_size").show(ui, |ui, _| {
                field(ui, &tr("Page Size:"), "preset", |ui| {
                    if let Some(next) = picker(ui, "preset", &tr("Page Size:"), &current_preset, &presets, false)
                        && let Some(p) = designcraft_doc::build::PRESETS.iter().find(|p| p.name == next)
                    {
                        // Keep the orientation; the preset's size in the document's units.
                        let (pw, ph) = if width > height { (p.width.max(p.height), p.width.min(p.height)) } else { (p.width, p.height) };
                        d.fields.insert("width".into(), json!(format_measure(pw, units)));
                        d.fields.insert("height".into(), json!(format_measure(ph, units)));
                    }
                });
                field(ui, &tr("Width:"), "width", |ui| {
                    text(ui, d, "width", &tr("Width:"), true);
                });
                field(ui, &tr("Height:"), "height", |ui| {
                    text(ui, d, "height", &tr("Height:"), true);
                });
                field(ui, &tr("Orientation:"), "orientation", |ui| {
                    let now = if portrait { "portrait" } else { "landscape" };
                    let out =
                        Segmented::new(tr("Orientation:"), Bind::given(now.to_owned()), &orientations).id_salt("document_setup_orientation").show(ui);
                    if out.events.committed().is_some_and(|next| next != now) {
                        let (w, h) = (d.s("width"), d.s("height"));
                        d.fields.insert("width".into(), json!(h));
                        d.fields.insert("height".into(), json!(w));
                    }
                });
            });
        });
        GroupBox::new(tr("Margins"), None).id_salt("document_setup_margins_box").show(ui, |ui, _| {
            // Two columns with the link between them: Top and Bottom, then Inside and Outside (Left and Right).
            Row::new().id_salt("document_setup_margins").fill_width().show(ui, |ui, _| {
                FieldGroup::new(tr("Margins")).id_salt("document_setup_margins_vertical").show(ui, |ui, _| {
                    for (caption, e) in [("Top:", "Top"), ("Bottom:", "Bottom")] {
                        field(ui, &tr(caption), &format!("margin{e}"), |ui| edge(ui, d, "margin", e, &tr(caption)));
                    }
                });
                link(ui, d, &lang, "margin");
                FieldGroup::new(tr("Margins")).id_salt("document_setup_margins_horizontal").show(ui, |ui, _| {
                    for (caption, e) in [(inside, "Inside"), (outside, "Outside")] {
                        field(ui, &tr(caption), &format!("margin{e}"), |ui| edge(ui, d, "margin", e, &tr(caption)));
                    }
                });
            });
        });
        Section::new(tr("Bleed and Slug")).id_salt("document_setup_bleed").show(ui, |ui, _| {
            Grid::new(BLEED_COLUMNS).id_salt("document_setup_bleed_grid").show(ui, |ui, _| {
                empty_cell(ui);
                for e in SETUP_EDGES {
                    Text::new(tr(e)).shade(Shade::Muted).show(ui);
                }
                empty_cell(ui);
                for (group, caption) in [("bleed", "Bleed:"), ("slug", "Slug:")] {
                    Text::new(tr(caption)).show(ui);
                    for e in SETUP_EDGES {
                        edge(ui, d, group, e, &format!("{} {}", tr(caption), tr(e)));
                    }
                    link(ui, d, &lang, group);
                }
            });
        });
        // Adjust Layout sets `adjustLayout` and accepts at once.
        Row::new().id_salt("document_setup_adjust").fill_width().show(ui, |ui, _| {
            Icon::new(IconSpec::svg(crate::icons::id("info"))).id_salt("document_setup_info").show(ui);
            message(ui, &tr("Adjust page elements to document changes"));
            adjust |= Button::new(tr("Adjust Layout")).id_salt("document_setup_adjust_button").show(ui).clicked();
        });
    });
    if adjust {
        d.fields.insert("adjustLayout".into(), json!(true));
        return Some(true);
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// Adjust Layout

/// A font size limit field. Every edit is written to the draft as it is typed, so OK always sees
/// what is on screen.
fn font_limit_field(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str, enabled: bool) {
    let shown = d.fields.get(key).and_then(|v| v.as_str().map(str::to_owned).or_else(|| v.as_f64().map(|n| format!("{n}")))).unwrap_or_default();
    let out = TextField::new(label.to_owned(), Bind::given(shown.clone()))
        .keeps_name(true)
        .enabled(enabled)
        .width_chars(8)
        .id_salt(("adjust_layout_font_limit", key))
        .show(ui);
    if let Some(next) = out.events.landed().filter(|next| **next != shown) {
        d.fields.insert(key.into(), Value::String(next.clone()));
    }
}

/// File › Adjust Layout…: Page Size, Margins (with auto-adjust), Bleed, and Options (Font Size
/// scaling with min/max limits and locked content).
fn adjust_layout(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let (width, height) = (super::setup_measure(d, "width").unwrap_or(612.0), super::setup_measure(d, "height").unwrap_or(792.0));
    let presets: Vec<(String, String)> = designcraft_doc::build::PRESETS.iter().map(|p| (p.name.to_owned(), tr(p.name))).collect();
    let current_preset = designcraft_doc::build::PRESETS
        .iter()
        .find(|p| {
            ((p.width - width).abs() < 0.5 && (p.height - height).abs() < 0.5) || ((p.width - height).abs() < 0.5 && (p.height - width).abs() < 0.5)
        })
        .map_or_else(|| tr("Custom"), |p| p.name.to_owned());
    let portrait = height >= width;
    let orientations = [
        Entry::new("portrait".to_owned(), tr("Portrait")).icon(IconSpec::svg(crate::icons::id("orient-portrait"))),
        Entry::new("landscape".to_owned(), tr("Landscape")).icon(IconSpec::svg(crate::icons::id("orient-landscape"))),
    ];
    let facing =
        d.fields.get("facingPages").and_then(Value::as_bool).or_else(|| app.session.active().map(|s| s.doc.settings.facing_pages)).unwrap_or(false);
    let (inside, outside) = if facing { ("Inside:", "Outside:") } else { ("Left:", "Right:") };
    let bleed_headers = if facing { ["Top", "Bottom", "Inside", "Outside"] } else { ["Top", "Bottom", "Left", "Right"] };
    let mut size_changed = false;
    let before = d.fields.clone();
    Stack::new().id_salt("adjust_layout").fill_width().show(ui, |ui, _| {
        Stack::new().id_salt("adjust_layout_size_box").fill_width().surface(SurfaceKind::Frame).pad(Pad::Regular).show(ui, |ui, _| {
            FieldGroup::new(tr("Page Size:")).id_salt("adjust_layout_size").show(ui, |ui, _| {
                field(ui, &tr("Page Size:"), "preset", |ui| {
                    if let Some(next) = picker(ui, "al_preset", &tr("Page Size:"), &current_preset, &presets, false)
                        && let Some(p) = designcraft_doc::build::PRESETS.iter().find(|p| p.name == next)
                    {
                        let (pw, ph) = if width > height { (p.width.max(p.height), p.width.min(p.height)) } else { (p.width, p.height) };
                        super::set_exact_measure(d, "width", pw);
                        super::set_exact_measure(d, "height", ph);
                        size_changed = true;
                    }
                });
                field(ui, &tr("Width:"), "width", |ui| {
                    let before = d.s("width");
                    text(ui, d, "width", &tr("Width:"), true);
                    size_changed |= d.s("width") != before;
                });
                field(ui, &tr("Height:"), "height", |ui| {
                    let before = d.s("height");
                    text(ui, d, "height", &tr("Height:"), true);
                    size_changed |= d.s("height") != before;
                });
                field(ui, &tr("Orientation:"), "orientation", |ui| {
                    let now = if portrait { "portrait" } else { "landscape" };
                    let out =
                        Segmented::new(tr("Orientation:"), Bind::given(now.to_owned()), &orientations).id_salt("adjust_layout_orientation").show(ui);
                    if out.events.committed().is_some_and(|next| next != now) {
                        if let (Some(w), Some(h)) = (super::exact_measure(d, "width"), super::exact_measure(d, "height")) {
                            super::set_exact_measure(d, "width", h);
                            super::set_exact_measure(d, "height", w);
                        } else {
                            let (w, h) = (d.s("width"), d.s("height"));
                            d.fields.insert("width".into(), json!(h));
                            d.fields.insert("height".into(), json!(w));
                        }
                        size_changed = true;
                    }
                });
            });
        });
        if size_changed && d.b("autoAdjustMargins") {
            super::sync_adjust_margins(d);
        }
        GroupBox::new(tr("Margins"), None).id_salt("adjust_layout_margins_box").show(ui, |ui, _| {
            let was_auto = d.b("autoAdjustMargins");
            check(ui, d, "autoAdjustMargins", &tr("Scale margins with the page size"), true);
            let now_auto = d.b("autoAdjustMargins");
            if now_auto != was_auto {
                if now_auto {
                    d.fields.insert(
                        "marginsBeforeAuto".into(),
                        json!(SETUP_EDGES.map(|e| d.fields.get(&format!("margin{e}")).cloned().unwrap_or_default())),
                    );
                    d.fields.insert("marginLinkedBeforeAuto".into(), Value::Bool(d.b("marginLinked")));
                    super::sync_adjust_margins(d);
                } else {
                    if let Some(prev) = d.fields.get("marginsBeforeAuto").and_then(Value::as_array).cloned()
                        && prev.len() == SETUP_EDGES.len()
                    {
                        for (e, v) in SETUP_EDGES.iter().zip(prev) {
                            d.fields.insert(format!("margin{e}"), v);
                        }
                    }
                    if let Some(linked) = d.fields.get("marginLinkedBeforeAuto").and_then(Value::as_bool) {
                        d.fields.insert("marginLinked".into(), Value::Bool(linked));
                    }
                    d.fields.remove("marginsBeforeAuto");
                    d.fields.remove("marginLinkedBeforeAuto");
                }
            }
            let before_margins: [String; 4] = SETUP_EDGES.map(|e| d.s(&format!("margin{e}")));
            Row::new().id_salt("adjust_layout_margins").fill_width().show(ui, |ui, _| {
                FieldGroup::new(tr("Margins")).id_salt("adjust_layout_margins_vertical").show(ui, |ui, _| {
                    for (caption, e) in [("Top:", "Top"), ("Bottom:", "Bottom")] {
                        field(ui, &tr(caption), &format!("margin{e}"), |ui| edge(ui, d, "margin", e, &tr(caption)));
                    }
                });
                link(ui, d, &lang, "margin");
                FieldGroup::new(tr("Margins")).id_salt("adjust_layout_margins_horizontal").show(ui, |ui, _| {
                    for (caption, e) in [(inside, "Inside"), (outside, "Outside")] {
                        field(ui, &tr(caption), &format!("margin{e}"), |ui| edge(ui, d, "margin", e, &tr(caption)));
                    }
                });
            });
            let after_margins: [String; 4] = SETUP_EDGES.map(|e| d.s(&format!("margin{e}")));
            if after_margins != before_margins {
                d.fields.insert("autoAdjustMargins".into(), Value::Bool(false));
                d.fields.remove("marginsBeforeAuto");
                d.fields.remove("marginLinkedBeforeAuto");
            }
        });
        Section::new(tr("Bleed")).id_salt("adjust_layout_bleed").show(ui, |ui, _| {
            Grid::new(BLEED_COLUMNS).id_salt("adjust_layout_bleed_grid").show(ui, |ui, _| {
                empty_cell(ui);
                for h in bleed_headers {
                    Text::new(tr(h)).shade(Shade::Muted).show(ui);
                }
                empty_cell(ui);
                Text::new(tr("Bleed:")).show(ui);
                for (e, h) in SETUP_EDGES.iter().zip(bleed_headers) {
                    edge(ui, d, "bleed", e, &format!("{} {}", tr("Bleed:"), tr(h)));
                }
                link(ui, d, &lang, "bleed");
            });
        });
        GroupBox::new(tr("Options"), None).id_salt("adjust_layout_options").show(ui, |ui, _| {
            check(ui, d, "adjustFontSize", &tr("Scale text with the page size"), true);
            let adj_font = d.b("adjustFontSize");
            check(ui, d, "fontSizeLimits", &tr("Limit scaled text sizes"), adj_font);
            let limits_on = adj_font && d.b("fontSizeLimits");
            FieldGroup::new(tr("Limit scaled text sizes")).id_salt("adjust_layout_font_limits").show(ui, |ui, _| {
                field(ui, &tr("Min:"), "minFontSize", |ui| font_limit_field(ui, d, "minFontSize", &tr("Min:"), limits_on));
                field(ui, &tr("Max:"), "maxFontSize", |ui| font_limit_field(ui, d, "maxFontSize", &tr("Max:"), limits_on));
            });
            check(ui, d, "adjustLockedContent", &tr("Include locked objects and guides"), true);
        });
        // An error belongs to the input it was raised for: editing anything withdraws it.
        if d.fields.iter().any(|(k, v)| k != "error" && before.get(k) != Some(v)) {
            d.fields.remove("error");
        }
        let err = d.s("error");
        if !err.is_empty() {
            message(ui, &err);
        }
    });
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// File Info

/// How many characters wide File Info's fields ask to be: a title, a URL or a notice fits without scrolling.
const FILE_INFO_CHARS: u16 = 40;

fn file_info(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    FieldGroup::new(crate::i18n::tr(&lang, "File Info").to_string()).id_salt("file_info").show(ui, |ui, _| {
        for (key, caption) in FILE_INFO_FIELDS {
            let label = crate::i18n::tr(&lang, caption).to_string();
            field(ui, &label, key, |ui| {
                if key == "description" {
                    let out = TextField::new(label.clone(), Bind::given(d.s(key)))
                        .lines(3)
                        .width_chars(FILE_INFO_CHARS)
                        .limit(None::<usize>)
                        .id_salt(("file_info_text", key))
                        .show(ui);
                    if let Some(next) = out.events.landed().filter(|next| **next != d.s(key)).cloned() {
                        d.fields.insert(key.into(), Value::String(next));
                    }
                } else {
                    text_chars(ui, d, key, &label, true, FILE_INFO_CHARS);
                }
            });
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

    const BUTTON: &[Role] = &[Role::Button];
    const CHECK: &[Role] = &[Role::CheckBox];
    const RADIO: &[Role] = &[Role::RadioButton];

    /// Regression: Color Settings sends the intent and black point choice, and the profile pickers list what the dialog
    /// holds.
    #[test]
    fn color_settings_pick_intent_and_black_point_and_ok_runs_the_command() {
        // OK runs `color.settings`, which changes the process-wide colour settings every test thread reads (the Color
        // Picker's inks among them): hold the shared lock, which puts the settings back when the test ends, even by a
        // panic.
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let mut app = kit::app(1, false);
        kit::open(&mut app, "app.colorSettings");
        let mut h = kit::harness(app);
        // Opening the dialog read the settings through the same command: count only what the dialog sends.
        let opened = kit::journal(&h, "color.settings").len();
        let _ = h.get_by_role_and_label(Role::Dialog, "Color Settings");
        let intent = designcraft_color::cms::Intent::ALL[1];
        kit::pick(&mut h, "Intent:", crate::i18n::tr("en", intent.label()));
        assert_eq!(kit::draft(&h).s("intent"), intent.id());
        let bpc = kit::draft(&h).b("bpc");
        kit::click(&mut h, CHECK, "Use Black Point Compensation", 0);
        assert_eq!(kit::draft(&h).b("bpc"), !bpc);
        kit::click(&mut h, BUTTON, "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let sent = kit::journal(&h, "color.settings").split_off(opened);
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!((sent[0].1["intent"].as_str(), sent[0].1["bpc"].as_bool()), (Some(intent.id()), Some(!bpc)));
    }

    /// The Settings picker names the preset the draft equals and shows Custom once a field is edited away from every
    /// preset; picking fills the draft and applies nothing before OK.
    #[test]
    fn color_settings_preset_picker_shows_custom_after_a_field_edit() {
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let mut app = kit::app(1, false);
        kit::open(&mut app, "app.colorSettings");
        let mut h = kit::harness(app);
        let opened = kit::journal(&h, "color.settings").len();
        kit::pick(&mut h, "Settings:", "Prepress");
        kit::steps(&mut h, 2);
        assert!(kit::picker_shows(&h, "Settings:", "Prepress"), "the draft equals the preset just picked");
        kit::click(&mut h, CHECK, "Ask When Pasting", 0);
        kit::steps(&mut h, 2);
        assert!(kit::picker_shows(&h, "Settings:", "Custom"), "an edited draft equals no preset");
        assert_eq!(kit::journal(&h, "color.settings").len(), opened, "nothing applies before OK");
    }

    /// Regression: Document Setup takes a page size preset in the document's units, swaps the sides with the
    /// orientation, keeps linked margins equal, and OK sends one `layout.documentSetup` with the margins because they were
    /// edited.
    #[test]
    fn document_setup_preset_orientation_linked_margins_and_ok() {
        let mut app = kit::app(2, false);
        crate::dialogs::open_document_setup(&mut app);
        let mut h = kit::harness(app);
        // Opening the dialog read the setup through the same command: count only what the dialog sends.
        let opened = kit::journal(&h, "layout.documentSetup").len();
        let _ = h.get_by_role_and_label(Role::Dialog, "Document Setup");
        kit::pick(&mut h, "Page Size:", "A4");
        let (w, hh) = (kit::draft(&h).m("width").unwrap(), kit::draft(&h).m("height").unwrap());
        assert!((w - 595.28).abs() < 0.5 && (hh - 841.89).abs() < 0.5, "{w} x {hh}");
        kit::click(&mut h, RADIO, "Landscape", 0);
        assert!(kit::draft(&h).m("width").unwrap() > kit::draft(&h).m("height").unwrap(), "the sides swapped");
        assert!(kit::draft(&h).b("marginLinked"), "the page's margins start equal, so linked");
        kit::type_and_commit(&mut h, "Top:", 0, "10 pt");
        for side in SETUP_EDGES {
            assert_eq!(kit::draft(&h).m(&format!("margin{side}")), Some(10.0), "margin{side} follows the linked edge");
        }
        kit::click(&mut h, BUTTON, "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let sent = kit::journal(&h, "layout.documentSetup").split_off(opened);
        assert_eq!(sent.len(), 1, "{sent:?}");
        let p = &sent[0].1;
        assert_eq!(p["margins"]["top"], 10.0);
        assert_eq!(p["adjustLayout"], false);
        assert!(p["width"].as_f64().unwrap() > p["height"].as_f64().unwrap());
    }

    /// Regression: Adjust Layout accepts Document Setup at once, with the objects following the change.
    #[test]
    fn document_setup_adjust_layout_accepts_at_once() {
        let mut app = kit::app(1, false);
        crate::dialogs::open_document_setup(&mut app);
        let mut h = kit::harness(app);
        let opened = kit::journal(&h, "layout.documentSetup").len();
        kit::type_and_commit(&mut h, "Number of Pages:", 0, "3");
        kit::click(&mut h, BUTTON, "Adjust Layout", 0);
        assert!(h.state().ui.dialog.is_none(), "Adjust Layout closes the dialog");
        let sent = kit::journal(&h, "layout.documentSetup").split_off(opened);
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!((sent[0].1["adjustLayout"].as_bool(), sent[0].1["pages"].as_u64()), (Some(true), Some(3)));
    }

    /// Regression: Document Setup's flags are check boxes with their own names (Primary Text Frame is dimmed), and the Bleed
    /// and Slug grid edits the bleed and the slug apart.
    #[test]
    fn document_setup_flags_and_the_bleed_and_slug_grid() {
        let mut app = kit::app(1, false);
        crate::dialogs::open_document_setup(&mut app);
        let mut h = kit::harness(app);
        assert!(kit::disabled(&h, CHECK, "Primary Text Frame", 0), "set when the document is made");
        let facing = kit::draft(&h).b("facingPages");
        kit::click(&mut h, CHECK, "Facing Pages", 0);
        assert_eq!(kit::draft(&h).b("facingPages"), !facing);
        kit::type_and_commit(&mut h, "Bleed: Top", 0, "9 pt");
        kit::type_and_commit(&mut h, "Slug: Top", 0, "4 pt");
        let draft = kit::draft(&h);
        assert_eq!((draft.m("bleedTop"), draft.m("slugTop")), (Some(9.0), Some(4.0)));
    }

    /// Regression: File Info sends the typed fields, and the keywords as a list only when they were edited.
    #[test]
    fn file_info_ok_sends_the_fields_and_parsed_keywords() {
        let mut app = kit::app(1, false);
        crate::dialogs::open_file_info(&mut app);
        let mut h = kit::harness(app);
        let _ = h.get_by_role_and_label(Role::Dialog, "File Info");
        kit::type_and_commit(&mut h, "Author:", 0, "Jane");
        kit::type_and_commit(&mut h, "Keywords:", 0, "one; two");
        kit::click(&mut h, BUTTON, "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let sent = kit::journal(&h, "file.info");
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0].1["author"], "Jane");
        assert_eq!(sent[0].1["keywords"], json!(["one", "two"]));
    }

    #[test]
    fn adjust_layout_dialog_opens_from_menu_and_applies_options() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 1, "facingPages": false, "width": 612.0, "height": 792.0, "margins": 36.0})).unwrap();
        let tf = app.run("frame.create", json!({"rect": [36, 36, 576, 756], "content": "text", "text": "Heading"})).unwrap();
        let sid = designcraft_doc::StoryId(tf["story"].as_u64().unwrap());
        app.run("text.select", json!({"story": sid.0, "anchor": 0, "focus": 7})).unwrap();
        app.run("type.char", json!({"attrs": {"size": 24.0}})).unwrap();

        crate::menus::activate(&mut app, "layout.adjust", &Value::Null);
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("adjustLayout"));
        let mut h = kit::harness(app);
        let _ = h.get_by_role_and_label(Role::Dialog, "Adjust Layout");
        kit::type_and_commit(&mut h, "Width:", 0, "306 pt");
        kit::type_and_commit(&mut h, "Height:", 0, "396 pt");
        kit::click(&mut h, CHECK, "Scale margins with the page size", 0);
        kit::click(&mut h, CHECK, "Scale text with the page size", 0);
        kit::click(&mut h, CHECK, "Limit scaled text sizes", 0);
        kit::type_and_commit(&mut h, "Min:", 0, "14");
        kit::type_and_commit(&mut h, "Max:", 0, "100");
        kit::click(&mut h, BUTTON, "OK", 0);
        assert!(h.state().ui.dialog.is_none());

        let doc = &h.state().session.active().unwrap().doc;
        let pg = doc.page(0).unwrap();
        assert!((pg.width - 306.0).abs() < 1e-6 && (pg.height - 396.0).abs() < 1e-6);
        assert!((pg.margins.top - 18.0).abs() < 1e-6 && (pg.margins.inside - 18.0).abs() < 1e-6, "{:?}", pg.margins);
        let size = doc.story(sid).unwrap().char_format_of(0).over.size;
        assert_eq!(size, Some(14.0), "24 * 0.5 clamped to minFontSize 14.0");

        // Switch to another document while the dialog is open: confirming must not overwrite the new document.
        let mut app2 = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app2.run("file.new", json!({"pages": 1, "width": 612.0, "height": 792.0})).unwrap();
        crate::dialogs::open_adjust_layout(&mut app2);
        app2.ui.dialog.as_mut().unwrap().fields.insert("width".into(), json!("500 pt"));
        app2.run("file.new", json!({"pages": 1, "width": 612.0, "height": 792.0})).unwrap();
        assert!(crate::dialogs::confirm(&mut app2).is_err(), "confirmation rejected when active document changed");
        assert!((app2.session.active().unwrap().doc.settings.page_width - 612.0).abs() < 1e-6);
    }

    #[test]
    fn adjust_layout_dialog_preserves_valid_asymmetric_margins_across_auto_adjust_toggle() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 1, "facingPages": false, "width": 612.0, "height": 792.0})).unwrap();
        app.run("document.preferences", json!({"horizontalUnits": "points", "verticalUnits": "points"})).unwrap();
        app.run("layout.marginsAndColumns", json!({"pages": [0], "margins": {"top": 36, "bottom": 36, "inside": 400, "outside": 100}})).unwrap();
        let frame = app.run("frame.create", json!({"rect": [400, 36, 512, 200], "content": "text"})).unwrap();
        let fid = designcraft_doc::ItemId(frame["id"].as_u64().unwrap());

        crate::dialogs::open_adjust_layout(&mut app);
        let mut h = kit::harness(app);

        // Enable Auto-adjust without changing the page size: inside 400 pt must not clamp to 306 pt.
        kit::click(&mut h, CHECK, "Scale margins with the page size", 0);
        assert!(kit::draft(&h).b("autoAdjustMargins"));
        assert_eq!(kit::draft(&h).s("marginInside"), "400 pt");
        assert_eq!(kit::draft(&h).s("marginOutside"), "100 pt");

        // Disable Auto-adjust again and confirm: margins and frame stay untouched.
        kit::click(&mut h, CHECK, "Scale margins with the page size", 0);
        assert!(!kit::draft(&h).b("autoAdjustMargins"));
        kit::click(&mut h, BUTTON, "OK", 0);
        assert!(h.state().ui.dialog.is_none());

        let doc = &h.state().session.active().unwrap().doc;
        let m = doc.page(0).unwrap().margins;
        assert_eq!((m.top, m.bottom, m.inside, m.outside), (36.0, 36.0, 400.0, 100.0));
        let b = doc.item(fid).unwrap().bounds();
        assert!((b.x0 - 400.0).abs() < 1e-6 && (b.x1 - 512.0).abs() < 1e-6, "frame stays untouched: {b:?}");

        // Proportional scaling when page width halves keeps the valid 200 / 50 asymmetric ratio.
        let mut app2 = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app2.run("file.new", json!({"pages": 1, "facingPages": false, "width": 612.0, "height": 792.0})).unwrap();
        app2.run("document.preferences", json!({"horizontalUnits": "points", "verticalUnits": "points"})).unwrap();
        app2.run("layout.marginsAndColumns", json!({"pages": [0], "margins": {"top": 36, "bottom": 36, "inside": 400, "outside": 100}})).unwrap();
        crate::dialogs::open_adjust_layout(&mut app2);
        let mut h2 = kit::harness(app2);
        kit::type_and_commit(&mut h2, "Width:", 0, "306 pt");
        kit::click(&mut h2, CHECK, "Scale margins with the page size", 0);
        assert_eq!(kit::draft(&h2).s("marginInside"), "200 pt");
        assert_eq!(kit::draft(&h2).s("marginOutside"), "50 pt");

        // Combined-fit validation still rejects explicit margins that leave no usable area.
        kit::click(&mut h2, CHECK, "Scale margins with the page size", 0);
        kit::type_and_commit(&mut h2, "Width:", 0, "612 pt");
        kit::type_and_commit(&mut h2, "Left:", 0, "550 pt");
        kit::type_and_commit(&mut h2, "Right:", 0, "100 pt");
        kit::click(&mut h2, BUTTON, "OK", 0);
        assert!(h2.state().ui.dialog.is_some(), "invalid combined margins keep dialog open");
        assert!(kit::draft(&h2).s("error").contains("margins must fit within the page size"));
    }

    #[test]
    fn adjust_layout_dialog_bleed_only_change_on_a4_preserves_custom_page_width_and_text_style() {
        let a4_w = 595.2755905511812_f64;
        let a4_h = 841.8897637795276_f64;
        for units in ["picas", "inches"] {
            let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"pages": 2, "facingPages": false, "width": a4_w, "height": a4_h, "margins": 36.0})).unwrap();
            app.run("document.preferences", json!({"horizontalUnits": units, "verticalUnits": units})).unwrap();
            app.run("layout.pageSize", json!({"pages": [1], "width": 1000.0})).unwrap();
            let tf = app.run("frame.create", json!({"rect": [36, 36, 400, 300], "content": "text", "text": "Style-driven"})).unwrap();
            let sid = designcraft_doc::StoryId(tf["story"].as_u64().unwrap());

            crate::dialogs::open_adjust_layout(&mut app);
            let mut h = kit::harness(app);
            kit::type_and_commit(&mut h, "Bleed: Top", 0, "9 pt");
            kit::click(&mut h, CHECK, "Scale text with the page size", 0);
            kit::click(&mut h, BUTTON, "OK", 0);
            assert!(h.state().ui.dialog.is_none());

            let doc = &h.state().session.active().unwrap().doc;
            assert!((doc.settings.bleed[0] - 9.0).abs() < 1e-6, "{units}: bleed updated");
            assert!((doc.settings.page_width - a4_w).abs() < 1e-9, "{units}: exact A4 width kept");
            assert!((doc.page(0).unwrap().width - 1000.0).abs() < 1e-6, "{units}: custom page 1 width kept");
            assert_eq!(doc.story(sid).unwrap().char_format_of(0).over.size, None, "{units}: style-driven text stays clean");
        }
    }

    #[test]
    fn adjust_layout_dialog_auto_adjust_on_then_off_restores_margins_and_preserves_per_page_margins() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 2, "facingPages": false, "width": 612.0, "height": 792.0, "margins": 36.0})).unwrap();
        app.run("document.preferences", json!({"horizontalUnits": "points", "verticalUnits": "points"})).unwrap();
        app.run("layout.marginsAndColumns", json!({"pages": [1], "margins": 90.0})).unwrap();

        crate::dialogs::open_adjust_layout(&mut app);
        let mut h = kit::harness(app);
        kit::type_and_commit(&mut h, "Width:", 0, "1224 pt");
        kit::click(&mut h, CHECK, "Scale margins with the page size", 0);
        assert!(kit::draft(&h).b("autoAdjustMargins"));
        assert_eq!(kit::draft(&h).s("marginInside"), "72 pt");

        kit::click(&mut h, CHECK, "Scale margins with the page size", 0);
        assert!(!kit::draft(&h).b("autoAdjustMargins"));
        assert_eq!(kit::draft(&h).s("marginInside"), "36 pt", "toggling auto-adjust off restores original margins");

        kit::click(&mut h, BUTTON, "OK", 0);
        let doc = &h.state().session.active().unwrap().doc;
        assert!((doc.page(0).unwrap().margins.inside - 36.0).abs() < 1e-6);
        assert!((doc.page(1).unwrap().margins.inside - 90.0).abs() < 1e-6, "per-page margins stay independent");
    }

    #[test]
    fn adjust_layout_dialog_previews_custom_page_zero_margins_and_allows_bleed_only_edit() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 2, "facingPages": false, "width": 612.0, "height": 792.0, "margins": 36.0})).unwrap();
        app.run("document.preferences", json!({"horizontalUnits": "points", "verticalUnits": "points"})).unwrap();
        app.run("layout.pageSize", json!({"pages": [1], "width": 1000.0})).unwrap();
        app.run("layout.marginsAndColumns", json!({"pages": [0], "margins": {"top": 36, "bottom": 36, "inside": 400, "outside": 300}})).unwrap();

        crate::dialogs::open_adjust_layout(&mut app);
        let mut h = kit::harness(app);
        assert_eq!(kit::draft(&h).m("marginInside"), Some(400.0), "the dialog shows page 0's own margins");
        assert_eq!(kit::draft(&h).m("marginOutside"), Some(300.0));
        kit::type_and_commit(&mut h, "Bleed: Top", 0, "9 pt");
        kit::click(&mut h, BUTTON, "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let doc = &h.state().session.active().unwrap().doc;
        assert!((doc.settings.bleed[0] - 9.0).abs() < 1e-6);
        assert!((doc.page(0).unwrap().width - 1000.0).abs() < 1e-6);
    }

    #[test]
    fn adjust_layout_dialog_validates_only_edited_dimensions_and_margins() {
        // Sub-1pt width (valid in layout.adjust) must not block a bleed-only edit.
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 1, "facingPages": false, "width": 10.0, "height": 10.0, "margins": 0.0})).unwrap();
        app.run("document.preferences", json!({"horizontalUnits": "points", "verticalUnits": "points"})).unwrap();
        app.run("layout.adjust", json!({"width": 0.5})).unwrap();
        crate::dialogs::open_adjust_layout(&mut app);
        let mut h = kit::harness(app);
        kit::type_and_commit(&mut h, "Bleed: Top", 0, "9 pt");
        kit::click(&mut h, BUTTON, "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let doc = &h.state().session.active().unwrap().doc;
        assert!((doc.settings.page_width - 0.5).abs() < 1e-6);
        assert!((doc.settings.bleed[0] - 9.0).abs() < 1e-6);

        // Unedited margin > 10000 pt (valid in layout.adjust up to 15552 pt) must not block a bleed-only edit.
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 1, "facingPages": false, "width": 15000.0, "height": 15000.0, "margins": 0.0})).unwrap();
        app.run("document.preferences", json!({"horizontalUnits": "points", "verticalUnits": "points"})).unwrap();
        app.run("layout.adjust", json!({"margins": {"top": 0.0, "bottom": 0.0, "inside": 12000.0, "outside": 0.0}})).unwrap();
        crate::dialogs::open_adjust_layout(&mut app);
        let mut h = kit::harness(app);
        kit::type_and_commit(&mut h, "Bleed: Top", 0, "12 pt");
        kit::click(&mut h, BUTTON, "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let doc = &h.state().session.active().unwrap().doc;
        assert!((doc.page(0).unwrap().margins.inside - 12000.0).abs() < 1e-6);
        assert!((doc.settings.bleed[0] - 12.0).abs() < 1e-6);

        // Edited out-of-range values are still rejected and keep the dialog open.
        crate::dialogs::open_adjust_layout(h.state_mut());
        h.run();
        kit::type_and_commit(&mut h, "Width:", 0, "0 pt");
        kit::click(&mut h, BUTTON, "OK", 0);
        assert!(h.state().ui.dialog.is_some());
        kit::type_and_commit(&mut h, "Width:", 0, "15000 pt");
        kit::type_and_commit(&mut h, "Top:", 0, "-1 pt");
        kit::click(&mut h, BUTTON, "OK", 0);
        assert!(h.state().ui.dialog.is_some());
    }

    #[test]
    fn adjust_layout_dialog_exposes_accessible_names_on_size_margin_and_bleed_inputs() {
        for facing in [false, true] {
            let mut app = kit::app(1, facing);
            crate::dialogs::open_adjust_layout(&mut app);
            let h = kit::harness(app);
            let _ = h.get_by_role_and_label(Role::ComboBox, "Page Size:");
            for name in ["Width:", "Height:", "Top:", "Bottom:"] {
                let _ = h.get_by_role_and_label(Role::TextInput, name);
            }
            let (side_a, side_b) = if facing { ("Inside", "Outside") } else { ("Left", "Right") };
            for side in [side_a, side_b] {
                let _ = h.get_by_role_and_label(Role::TextInput, &format!("{side}:"));
                let _ = h.get_by_role_and_label(Role::TextInput, &format!("Bleed: {side}"));
            }
            for edge in ["Top", "Bottom"] {
                let _ = h.get_by_role_and_label(Role::TextInput, &format!("Bleed: {edge}"));
            }
            for limit in ["Min:", "Max:"] {
                let _ = h.get_by_role_and_label(Role::TextInput, limit);
            }
        }
    }
    #[test]
    fn adjust_layout_dialog_ok_without_changes_runs_no_edit() {
        let mut app = kit::app(1, false);
        crate::dialogs::open_adjust_layout(&mut app);
        let mut h = kit::harness(app);
        let (undo, revision) = {
            let st = h.state().session.active().unwrap();
            (st.history.undo.len(), st.revision)
        };
        kit::click(&mut h, BUTTON, "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let st = h.state().session.active().unwrap();
        assert_eq!((st.history.undo.len(), st.revision), (undo, revision), "no edit and no undo step");
    }

    #[test]
    fn adjust_layout_dialog_sends_exact_sizes_for_orientation_swap_and_unedited_bleed_edges() {
        let a4_w = 595.2755905511812_f64;
        let a4_h = 841.8897637795276_f64;
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run(
            "file.new",
            json!({"pages": 1, "facingPages": false, "width": a4_w, "height": a4_h, "margins": 36.0, "bleed": [0.0, 0.0, 0.0, 4.2519685]}),
        )
        .unwrap();
        app.run("document.preferences", json!({"horizontalUnits": "picas", "verticalUnits": "picas"})).unwrap();
        crate::dialogs::open_adjust_layout(&mut app);
        let mut h = kit::harness(app);
        kit::click(&mut h, RADIO, "Landscape", 0);
        kit::type_and_commit(&mut h, "Bleed: Top", 0, "9 pt");
        kit::click(&mut h, BUTTON, "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let doc = &h.state().session.active().unwrap().doc;
        assert!((doc.settings.page_width - a4_h).abs() < 1e-9, "the swapped width is the exact height");
        assert!((doc.settings.page_height - a4_w).abs() < 1e-9, "the swapped height is the exact width");
        assert!((doc.settings.bleed[0] - 9.0).abs() < 1e-6);
        assert!((doc.settings.bleed[3] - 4.2519685).abs() < 1e-9, "an unedited bleed edge keeps its exact value");
    }

    #[test]
    fn adjust_layout_dialog_auto_adjust_unlinks_margins_that_scale_unequally() {
        let mut app = kit::app(1, false);
        app.run("document.preferences", json!({"horizontalUnits": "points", "verticalUnits": "points"})).unwrap();
        crate::dialogs::open_adjust_layout(&mut app);
        let mut h = kit::harness(app);
        assert!(kit::draft(&h).b("marginLinked"), "equal margins start linked");
        kit::type_and_commit(&mut h, "Width:", 0, "1224 pt");
        kit::click(&mut h, CHECK, "Scale margins with the page size", 0);
        assert_ne!(kit::draft(&h).s("marginTop"), kit::draft(&h).s("marginInside"), "the widths scaled, the heights did not");
        assert!(!kit::draft(&h).b("marginLinked"), "unequal margins are not linked");
    }

    #[test]
    fn adjust_layout_dialog_font_limits_reach_the_draft_as_they_are_typed() {
        let mut app = kit::app(1, false);
        crate::dialogs::open_adjust_layout(&mut app);
        let mut h = kit::harness(app);
        kit::click(&mut h, CHECK, "Scale text with the page size", 0);
        kit::click(&mut h, CHECK, "Limit scaled text sizes", 0);
        kit::type_into(&mut h, "Min:", 0, "14");
        assert_eq!(kit::draft(&h).s("minFontSize"), "14", "typed, not yet left");
        kit::type_into(&mut h, "Max:", 0, "100");
        assert_eq!(kit::draft(&h).s("maxFontSize"), "100");
    }

    #[test]
    fn adjust_layout_dialog_error_goes_when_the_input_changes() {
        let mut app = kit::app(1, false);
        app.run("document.preferences", json!({"horizontalUnits": "points", "verticalUnits": "points"})).unwrap();
        crate::dialogs::open_adjust_layout(&mut app);
        let mut h = kit::harness(app);
        kit::type_and_commit(&mut h, "Bleed: Top", 0, "9000 pt");
        kit::click(&mut h, BUTTON, "OK", 0);
        assert!(!kit::draft(&h).s("error").is_empty(), "the refused value is explained");
        kit::type_and_commit(&mut h, "Bleed: Top", 0, "9 pt");
        assert!(kit::draft(&h).s("error").is_empty(), "the explanation goes with the value it was about");
    }
}
