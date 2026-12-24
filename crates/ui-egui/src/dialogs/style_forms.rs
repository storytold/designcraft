//! The framework forms of the style dialogs: Paragraph Style Options and Character Style Options (sections beside a
//! page, the General page, the live preview), Delete Style (one form for every kind), the style group dialogs (New and
//! Rename Style Group, Copy To Group, Delete Style Group) and Load Styles. The options forms edit the draft the native
//! window edits and leave OK, Cancel, the preview and every command to the existing controller; the delete, group and
//! load forms confirm here, each with one command.

#[path = "cjk_forms.rs"]
pub(crate) mod cjk_forms;
#[path = "tab_forms.rs"]
pub(crate) mod tab_forms;

use super::Form;
use crate::DesignApp;
use crate::dialogs::text_forms::{self, Attrs};
use crate::dialogs::{CharFields, Dialog, paragraph_forms};
use crate::panels::styles::StyleRow;
use crate::panels::styles::framework::{join, shown_path};
use craft_ui_widgets::choice::{Radio, RadioGroup};
use craft_ui_widgets::contract::{Bind, Gap, Props as _, Scroll, Show as _, ShowContainer as _};
use craft_ui_widgets::display::{Divider, Text};
use craft_ui_widgets::form::FieldGroup;
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::text::TextField;
use designcraft_doc::StyleKind;
use egui::Ui;
use serde_json::{Map, Value, json};
use text_forms::{field, heading, line, message, pick, pick_list_described, push, toggle};

/// Paragraph Style Options, with its live preview.
pub(crate) const PARAGRAPH_STYLE_OPTIONS: Form = Form::new(paragraph_style_options).width(760.0).footer(preview);
/// Character Style Options, with its live preview.
pub(crate) const CHARACTER_STYLE_OPTIONS: Form = Form::new(character_style_options).width(760.0).footer(preview);
/// Delete Style, for every kind: what the uses of the deleted styles take, and whether they keep their look.
pub(crate) const DELETE_STYLE: Form = Form::new(delete_style).width(400.0).fixed_size();
pub(crate) const DELETE_PARAGRAPH_STYLE: Form = DELETE_STYLE;
pub(crate) const DELETE_CHARACTER_STYLE: Form = DELETE_STYLE;
pub(crate) const DELETE_OBJECT_STYLE: Form = DELETE_STYLE;
/// New Style Group and Rename Style Group: the group's name.
pub(crate) const STYLE_GROUP_NAME: Form = Form::new(style_group_name).width(380.0).fixed_size();
/// Copy To Group: the group the copies go to.
pub(crate) const COPY_TO_GROUP: Form = Form::new(copy_to_group).width(380.0);
/// Delete Style Group: a confirmation, then a replacement for each style in the group.
pub(crate) const DELETE_STYLE_GROUP: Form = Form::new(delete_style_group).width(400.0).fixed_size();
/// The Ruby dialog: the reading over the selected text and the four ruby panes.
pub(crate) const RUBY: Form = Form::new(cjk_forms::ruby).width(700.0);
/// Load Styles: which styles of the chosen file to bring in, and what to do on a name conflict.
pub(crate) const LOAD_STYLES: Form = Form::new(load_styles).width(480.0);

fn tr(app: &DesignApp, s: &str) -> String {
    crate::i18n::tr(&app.ui.language, s).to_string()
}

/// The Preview check box in the footer, level with the buttons, and the preview it turns on: the changed attributes go through the
/// same engine commands as OK, on the page, until Cancel or OK takes the preview back.
fn preview(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    if d.b("new") {
        return;
    }
    let label = tr(app, "Preview");
    if let Some(on) = toggle(ui, "style_preview", &label, Some(d.b("preview")), true) {
        d.fields.insert("preview".into(), json!(on));
    }
    app.ui.style_preview = d.b("preview");
    crate::dialogs::style_options_preview(app, d);
}

/// The sections beside the page they show: a navigation list, as tall as its rows.
fn section_nav(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, sections: &[(&str, &str)], title: &str) {
    let captioned: Vec<(&str, String)> = sections.iter().map(|(id, caption)| (*id, tr(app, caption))).collect();
    let current = d.s("section");
    Stack::new().id_salt("style_sections_box").show(ui, |ui, _| {
        if let Some(next) = super::section_list(ui, "style_sections", title.to_owned(), &captioned, &current) {
            d.fields.insert("section".into(), json!(next));
            ui.ctx().request_repaint();
        }
    });
}

/// The summary of what OK would leave a style setting: its Based On, then each setting.
fn summary(ui: &mut Ui, text: &str) {
    Stack::new().id_salt("style_summary").fill_width().scroll(Scroll::vertical()).room_height(180.0).show(ui, |ui, _| message(ui, text, false));
}

/// A status line: why OK did not apply.
fn status_line(ui: &mut Ui, d: &Dialog, lang: &str) {
    let status = d.s("status");
    if !status.is_empty() {
        line(ui, crate::i18n::tr(lang, &status));
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Paragraph Style Options

fn paragraph_style_options(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let name = d.s("name");
    let new = d.b("new");
    let doc = app.session.active().map(|s| s.doc.clone())?;
    let style = match doc.styles.para(&name) {
        _ if new => designcraft_doc::ParagraphStyle {
            name: String::new(),
            based_on: None,
            next_style: None,
            para: Default::default(),
            chars: Default::default(),
            shortcut: String::new(),
        },
        Some(s) => s.clone(),
        None => {
            line(ui, &format!("No style named {name}"));
            return None;
        }
    };
    if new && !d.fields.contains_key("rename") {
        d.fields.insert("rename".into(), json!(crate::dialogs::next_style_name(&doc.styles, true)));
    }
    let mut style = style;
    let reset = !new && d.b("resetToBase");
    if reset {
        style.para = Default::default();
        style.chars = Default::default();
    }
    let names: Vec<String> = doc.styles.paragraph.iter().map(|p| p.name.clone()).filter(|n| new || *n != name).collect();
    // A new style shows what it would inherit from its Based On (as does one reset to it).
    let based_name = d.fields.get("basedOn").and_then(Value::as_str).map(str::to_string).or(style.based_on.clone()).unwrap_or_default();
    // An existing style shows its own settings over the Based On chosen here.
    let (pp, cp) =
        if new || reset { doc.styles.resolve_para_style(&based_name) } else { crate::dialogs::style_over(&doc.styles, &based_name, &style) };
    let units = doc.settings.horizontal_units;
    let pv = serde_json::to_value(&pp).unwrap_or_default();
    let cv = serde_json::to_value(&cp).unwrap_or_default();
    {
        let app: &DesignApp = app;
        let cjk = crate::cjk_features(app);
        let cnames: Vec<String> = doc.styles.character.iter().map(|c| c.name.clone()).collect();
        let cf = CharFields { base: &cv, sparse: false };
        let base = [
            ("general", "General"),
            ("chars", "Basic Character Formats"),
            ("advanced", "Advanced Character Formats"),
            ("indents", "Indents and Spacing"),
            ("tabs", "Tabs"),
            ("rules", "Paragraph Rules"),
            ("border", "Paragraph Border"),
            ("shading", "Paragraph Shading"),
            ("keep", "Keep Options"),
            ("hyph", "Hyphenation"),
            ("justify", "Justification"),
            ("span", "Span Columns"),
            ("nested", "Drop Caps and Nested Styles"),
            ("grep", "GREP Style"),
            ("bullets", "Bullets and Numbering"),
            ("color", "Character Color"),
            ("openType", "OpenType Features"),
            ("underline", "Underline Options"),
            ("strikethrough", "Strikethrough Options"),
            ("export", "Export Tagging"),
        ];
        let sections = crate::dialogs::style_cjk::sections(cjk, true, &base);
        let title = tr(app, "Paragraph Style Options");
        let section = d.s("section");
        let lang = app.ui.language.as_str();
        let attrs = Attrs::new("p.", &pv);
        Stack::new().id_salt("paragraph_style_options").fill_width().show(ui, |ui, _| {
            Row::new().id_salt("paragraph_style_layout").fill_width().gap(Gap::Section).show(ui, |ui, _| {
                section_nav(app, ui, d, &sections, &title);
                Divider::vertical().show(ui);
                Stack::new().id_salt("paragraph_style_page").fill_width().show(ui, |ui, _| match section.as_str() {
                    "export" => export_tagging(app, ui, d, &name),
                    "nested" => paragraph_forms::nested_styles(lang, ui, d, &attrs, &cnames, &|| true),
                    "grep" => paragraph_forms::grep_styles(lang, ui, d, &attrs, &cnames),
                    // The shared character sections (dialogs/char_sections.rs).
                    "chars" => crate::dialogs::char_sections::basic(app, ui, d, &cf),
                    "indents" => {
                        let show_direction = crate::show_rtl_control(app, pv["direction"].as_str() == Some("rightToLeft"));
                        indents(lang, ui, d, &attrs, units, show_direction);
                    }
                    "tabs" => tabs_page(app, ui, d, &pv, &doc),
                    "rules" => text_forms::rules_form(app, ui, d, "p.", &pv),
                    "hyph" => text_forms::hyphenation_form(lang, ui, d, "p.", &pv, units),
                    "justify" => text_forms::justification_form(lang, ui, d, "p.", &pv),
                    "color" => crate::dialogs::char_sections::color(app, ui, d, &cf, &doc),
                    "advanced" => crate::dialogs::char_sections::advanced(app, ui, d, &cf),
                    "openType" => crate::dialogs::char_sections::open_type(app, ui, d, &cf),
                    "underline" => crate::dialogs::char_sections::line(app, ui, d, &cf, &doc, "underline"),
                    "strikethrough" => crate::dialogs::char_sections::line(app, ui, d, &cf, &doc, "strikethrough"),
                    "border" | "shading" => paragraph_forms::border_shading(lang, ui, d, &attrs, &doc, section == "border"),
                    "keep" => paragraph_forms::keep_options(lang, ui, d, &attrs),
                    "span" => paragraph_forms::span_columns(lang, ui, d, &attrs, &doc),
                    "bullets" => {
                        let (char_styles, families, fonts, _) = crate::dialogs::list_parts(app);
                        let bullets = paragraph_forms::Bullets {
                            char_styles: &char_styles,
                            families: &families,
                            fonts: &fonts,
                            family: &cp.font_family,
                            style: &cp.font_style,
                        };
                        paragraph_forms::bullets_and_numbering(lang, ui, d, &attrs, &doc, &bullets);
                    }
                    s if crate::dialogs::style_cjk::is_section(s) => cjk_forms::page(app, ui, d, s, &cf, Some(&pv), &doc),
                    _ => paragraph_general(app, ui, d, &doc, &style, &names, &based_name),
                });
            });
            // Why OK didn't apply (a pattern that can't compile, a taken name).
            status_line(ui, d, lang);
        });
    }
    None
}

/// Paragraph Style Options › General: name, Based On, Next Style, Reset To Base and the settings the style has.
fn paragraph_general(
    app: &DesignApp,
    ui: &mut Ui,
    d: &mut Dialog,
    doc: &designcraft_doc::Document,
    style: &designcraft_doc::ParagraphStyle,
    names: &[String],
    based_name: &str,
) {
    let none = Value::Null;
    let plain = Attrs::new("", &none);
    let (name, new) = (d.s("name"), d.b("new"));
    let lang = app.ui.language.as_str();
    if !d.fields.contains_key("rename") {
        d.fields.insert("rename".into(), json!(name));
    }
    let based = d
        .fields
        .get("basedOn")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or(style.based_on.clone())
        .unwrap_or_else(|| "[No Paragraph Style]".into());
    let entries: Vec<(String, String)> = names.iter().map(|n| (n.clone(), crate::i18n::style_name(lang, n).to_string())).collect();
    // Next Style: the style of the paragraph that follows when Enter ends this one.
    let next = match d.fields.get("nextStyle") {
        Some(Value::String(n)) => n.clone(),
        Some(_) => String::new(),
        None => style.next_style.clone().filter(|n| *n != name).unwrap_or_default(),
    };
    let mut next_entries = vec![(String::new(), tr(app, "[Same style]"))];
    next_entries.extend(entries.iter().filter(|(n, _)| n != designcraft_doc::NO_PARA_STYLE).cloned());
    let (name_label, based_label, next_label) = (tr(app, "Style Name:"), tr(app, "Based On:"), tr(app, "Next Style:"));
    Stack::new().id_salt("paragraph_general").fill_width().show(ui, |ui, _| {
        FieldGroup::new(tr(app, "General")).id_salt("paragraph_general_fields").show(ui, |ui, _| {
            field(ui, &name_label, "rename", |ui| text_forms::text(ui, d, &plain, "rename", &name_label, true));
            field(ui, &based_label, "basedOn", |ui| {
                if let Some(picked) = pick(ui, "style_based_on", &based_label, &based, &entries, true) {
                    d.fields.insert("basedOn".into(), json!(picked));
                }
            });
            field(ui, &next_label, "nextStyle", |ui| {
                if let Some(picked) = pick(ui, "style_next", &next_label, &next, &next_entries, true) {
                    d.fields.insert("nextStyle".into(), if picked.is_empty() { Value::Null } else { json!(picked) });
                }
            });
            shortcut_field(app, ui, d, &doc.styles, (ShortcutKind::Paragraph, name.as_str()), &style.shortcut);
        });
        // Reset To Base: the style keeps nothing of its own (the edits made here stay).
        if !new && push(ui, "reset_to_base", &tr(app, "Reset To Base"), !based_name.is_empty() && based_name != designcraft_doc::NO_PARA_STYLE) {
            d.fields.insert("resetToBase".into(), json!(true));
        }
        heading(ui, &tr(app, "Style Settings:"));
        summary(ui, &crate::dialogs::paragraph_style_summary(lang, d, style, &doc.styles));
        if new && let Some(on) = toggle(ui, "style_apply", &tr(app, "Apply Style to Selection"), Some(d.b("apply")), true) {
            d.fields.insert("apply".into(), json!(on));
        }
    });
}

/// Indents and Spacing: alignment, paragraph direction, the five distances, Align to Grid and Ignore Optical Margin.
fn indents(lang: &str, ui: &mut Ui, d: &mut Dialog, a: &Attrs, units: designcraft_geom::Unit, show_direction: bool) {
    use designcraft_doc::GridAlign;
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let aligns: Vec<(Value, String)> =
        designcraft_doc::Align::ALL.iter().filter_map(|al| Some((serde_json::to_value(al).ok()?, tr(al.label())))).collect();
    let grid: Vec<(Value, String)> = [(GridAlign::None, "None"), (GridAlign::AllLines, "All Lines"), (GridAlign::FirstLineOnly, "First Line Only")]
        .into_iter()
        .filter_map(|(value, caption)| Some((serde_json::to_value(value).ok()?, tr(caption))))
        .collect();
    Stack::new().id_salt("style_indents").fill_width().show(ui, |ui, _| {
        FieldGroup::new(tr("Indents and Spacing")).id_salt("style_indents_fields").show(ui, |ui, _| {
            text_forms::field(ui, &tr("Alignment:"), "align", |ui| text_forms::choice(ui, d, a, "align", &tr("Alignment:"), &aligns, true));
            if show_direction {
                let label = tr("Paragraph Direction:");
                let choices = [tr("Left to Right"), tr("Right to Left")];
                let current = usize::from(a.get(d, "direction").as_str() == Some("rightToLeft"));
                text_forms::field(ui, &label, "direction", |ui| {
                    if let Some(picked) = text_forms::select_at(ui, "p.direction", &label, &choices, Some(current), None, true) {
                        let direction = [designcraft_doc::TextDirection::LeftToRight, designcraft_doc::TextDirection::RightToLeft][picked];
                        let align = serde_json::from_value(a.get(d, "align")).unwrap_or_default();
                        a.set(d, "direction", json!(direction));
                        a.set(d, "align", json!(crate::panels::properties::mirrored_align(align)));
                    }
                });
            }
            for (caption, key) in [
                ("Left Indent:", "leftIndent"),
                ("First Line Indent:", "firstLineIndent"),
                ("Right Indent:", "rightIndent"),
                ("Space Before:", "spaceBefore"),
                ("Space After:", "spaceAfter"),
            ] {
                text_forms::field(ui, &tr(caption), key, |ui| text_forms::measure(ui, d, a, key, &tr(caption), units, true));
            }
            // The CJK Grid Settings section edits the same `p.gridAlign` field.
            text_forms::field(ui, &tr("Align to Grid:"), "gridAlign", |ui| {
                text_forms::choice(ui, d, a, "gridAlign", &tr("Align to Grid:"), &grid, true)
            });
        });
        text_forms::check(ui, d, a, "ignoreOpticalMargin", &tr("Ignore Optical Margin"), true);
    });
}

/// Export Tagging: the tag and class a style exports with, and whether it splits the document (EPUB and HTML).
fn export_tagging(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, name: &str) {
    let none = Value::Null;
    let plain = Attrs::new("", &none);
    let lang = app.ui.language.as_str();
    let et = app.session.active().and_then(|s| s.doc.styles.export_tag(name, false).cloned()).unwrap_or_default();
    if !d.fields.contains_key("x.tag") {
        d.fields.insert("x.tag".into(), json!(if et.tag.is_empty() { "[Automatic]" } else { et.tag.as_str() }));
        d.fields.insert("x.class".into(), json!(et.class));
        d.fields.insert("x.split".into(), json!(et.split));
    }
    let tags: Vec<(String, String)> =
        ["[Automatic]", "p", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "pre", "li", "figcaption", "aside", "div"]
            .into_iter()
            .map(|t| (t.to_owned(), crate::i18n::tr(lang, t).to_string()))
            .collect();
    let (tag_label, class_label) = (tr(app, "Tag:"), tr(app, "Class:"));
    Stack::new().id_salt("style_export").fill_width().show(ui, |ui, _| {
        FieldGroup::new(tr(app, "EPUB and HTML")).id_salt("style_export_fields").show(ui, |ui, _| {
            field(ui, &tag_label, "x_tag", |ui| {
                let current = d.s("x.tag");
                if let Some(next) = pick(ui, "style_export_tag", &tag_label, &current, &tags, true) {
                    d.fields.insert("x.tag".into(), json!(next));
                }
            });
            field(ui, &class_label, "x_class", |ui| text_forms::text(ui, d, &plain, "x.class", &class_label, true));
        });
        if let Some(on) = toggle(ui, "style_export_split", &tr(app, "Split Document (EPUB only)"), Some(d.b("x.split")), true) {
            d.fields.insert("x.split".into(), json!(on));
        }
    });
}

/// Tabs: the style's stops on a ruler as wide as the first page's column, edited in `p.tabs` (and the indents in
/// `p.leftIndent` and the others) until OK.
fn tabs_page(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, pv: &Value, doc: &designcraft_doc::Document) {
    tab_forms::tabs(app, ui, d, pv, doc);
}

// ---------------------------------------------------------------------------------------------------------------------
// Character Style Options

fn character_style_options(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let name = d.s("name");
    let new = d.b("new");
    let doc = app.session.active().map(|st| st.doc.clone())?;
    let styles = &doc.styles;
    let style = match styles.char_style(&name) {
        _ if new => designcraft_doc::CharacterStyle { name: String::new(), based_on: None, chars: Default::default(), shortcut: String::new() },
        Some(s) if name != designcraft_doc::NO_CHAR_STYLE => s.clone(),
        _ => {
            line(ui, &format!("No style named {name}"));
            return None;
        }
    };
    if !d.fields.contains_key("rename") {
        d.fields.insert("rename".into(), json!(if new { crate::dialogs::next_style_name(styles, false) } else { name.clone() }));
    }
    let based = d
        .fields
        .get("basedOn")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or(style.based_on.clone())
        .unwrap_or_else(|| designcraft_doc::NO_CHAR_STYLE.into());
    // The fields show the style's own attributes over those its Based On gives it.
    let mut shown = styles.char_style_attrs(&based);
    shown.merge(&style.chars);
    let base = serde_json::to_value(&shown).unwrap_or_default();
    {
        let app: &DesignApp = app;
        let cf = CharFields { base: &base, sparse: true };
        let cjk = crate::cjk_features(app);
        let list = [
            ("general", "General"),
            ("chars", "Basic Character Formats"),
            ("advanced", "Advanced Character Formats"),
            ("color", "Character Color"),
            ("openType", "OpenType Features"),
            ("underline", "Underline Options"),
            ("strikethrough", "Strikethrough Options"),
        ];
        let sections = crate::dialogs::style_cjk::sections(cjk, false, &list);
        let title = tr(app, "Character Style Options");
        let section = d.s("section");
        Stack::new().id_salt("character_style_options").fill_width().show(ui, |ui, _| {
            Row::new().id_salt("character_style_layout").fill_width().gap(Gap::Section).show(ui, |ui, _| {
                section_nav(app, ui, d, &sections, &title);
                Divider::vertical().show(ui);
                Stack::new().id_salt("character_style_page").fill_width().show(ui, |ui, _| match section.as_str() {
                    // The shared character sections (dialogs/char_sections.rs, from the frame dialogs' branch).
                    "chars" => crate::dialogs::char_sections::basic(app, ui, d, &cf),
                    "advanced" => crate::dialogs::char_sections::advanced(app, ui, d, &cf),
                    "color" => crate::dialogs::char_sections::color(app, ui, d, &cf, &doc),
                    "openType" => crate::dialogs::char_sections::open_type(app, ui, d, &cf),
                    "underline" => crate::dialogs::char_sections::line(app, ui, d, &cf, &doc, "underline"),
                    "strikethrough" => crate::dialogs::char_sections::line(app, ui, d, &cf, &doc, "strikethrough"),
                    s if crate::dialogs::style_cjk::is_section(s) => cjk_forms::page(app, ui, d, s, &cf, None, &doc),
                    _ => {
                        character_general(app, ui, d, styles, &style, &based);
                        if new && let Some(on) = toggle(ui, "style_apply", &tr(app, "Apply Style to Selection"), Some(d.b("apply")), true) {
                            d.fields.insert("apply".into(), json!(on));
                        }
                    }
                });
            });
            // Why OK didn't apply (a taken name, an action in progress), below every section.
            status_line(ui, d, &app.ui.language);
        });
    }
    None
}

/// Character Style Options › General: name, Based On, and a summary of the style's settings.
fn character_general(
    app: &DesignApp,
    ui: &mut Ui,
    d: &mut Dialog,
    styles: &designcraft_doc::Styles,
    style: &designcraft_doc::CharacterStyle,
    based: &str,
) {
    let none = Value::Null;
    let plain = Attrs::new("", &none);
    let lang = app.ui.language.as_str();
    let (name, new) = (d.s("name"), d.b("new"));
    let entries: Vec<(String, String)> = styles
        .character
        .iter()
        // Not itself, nor a style based on it.
        .filter(|s| new || !styles.char_based_on_cycles(&name, &s.name))
        .map(|s| (s.name.clone(), crate::i18n::style_name(lang, &s.name).to_string()))
        .collect();
    // What OK would leave the style setting, after its Based On.
    let mut own = serde_json::to_value(&style.chars).unwrap_or_default();
    if let Some(o) = own.as_object_mut() {
        for (k, v) in d.fields.iter().filter_map(|(k, v)| Some((k.strip_prefix("c.")?, v))) {
            if v.is_null() {
                o.remove(k);
            } else {
                o.insert(k.to_string(), v.clone());
            }
        }
    }
    let mut parts = vec![crate::i18n::style_name(lang, based).to_string()];
    parts.extend(
        own.as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| format!("{}: {}", crate::dialogs::setting_label(lang, k), crate::dialogs::setting_text(v))),
    );
    let (name_label, based_label) = (tr(app, "Style Name:"), tr(app, "Based On:"));
    Stack::new().id_salt("character_general").fill_width().show(ui, |ui, _| {
        FieldGroup::new(tr(app, "General")).id_salt("character_general_fields").show(ui, |ui, _| {
            field(ui, &name_label, "rename", |ui| text_forms::text(ui, d, &plain, "rename", &name_label, true));
            field(ui, &based_label, "basedOn", |ui| {
                if let Some(picked) = pick(ui, "style_based_on", &based_label, based, &entries, true) {
                    d.fields.insert("basedOn".into(), json!(picked));
                }
            });
            shortcut_field(app, ui, d, styles, (ShortcutKind::Character, name.as_str()), &style.shortcut);
        });
        heading(ui, &tr(app, "Style Settings:"));
        message(ui, &parts.join(" + "), false);
    });
}

/// The kinds of style that take a shortcut. One chord belongs to at most one style of any kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShortcutKind {
    Paragraph,
    Character,
    Cell,
    Table,
}

/// The Shortcut field of the style dialogs, held in the `shortcut` field once changed. A click or Enter on the
/// recorder starts recording (`shortcutRecording`); the next chord with Cmd or Ctrl held, or a function key, becomes
/// the shortcut, and Escape stops. Clear leaves the style without one. A chord an app command or another style holds
/// is refused, naming its holder, and recording goes on.
pub(crate) fn shortcut_field(
    app: &DesignApp,
    ui: &mut Ui,
    d: &mut Dialog,
    styles: &designcraft_doc::Styles,
    own: (ShortcutKind, &str),
    stored: &str,
) {
    use craft_keymap::{Chord, Key};
    let platform = app.keymap.platform();
    let current = match d.fields.get("shortcut") {
        Some(Value::String(s)) => s.clone(),
        _ => stored.to_owned(),
    };
    // The recorder takes focus back while it records, so a control that took focus since (a click on Style Name)
    // ends the recording before the recorder is shown.
    let recorder_key = egui::Id::unique("style_shortcut_recorder");
    let mut recording = d.b("shortcutRecording");
    if recording {
        let recorder = ui.data(|m| m.get_temp::<egui::Id>(recorder_key));
        let focused = ui.memory(|m| m.focused());
        if focused.is_some() && focused != recorder {
            recording = false;
            stop_recording(d);
        }
    }
    let shown = if recording {
        tr(app, "Press keys…")
    } else {
        match Chord::parse(&current) {
            Ok(c) => c.display(platform),
            Err(_) if current.is_empty() => tr(app, "None"),
            Err(_) => current.clone(),
        }
    };
    let label = tr(app, "Shortcut:");
    let hint = if platform.is_mac() {
        tr(app, "Click, then press a key with Command or Control held, or a function key. Escape stops.")
    } else {
        tr(app, "Click, then press a key with Ctrl held, or a function key. Escape stops.")
    };
    field(ui, &label, "shortcut", |ui| {
        Row::new().id_salt("style_shortcut_row").gap(Gap::Tight).show(ui, |ui, _| {
            let out = craft_menu::shortcuts::ChordRecorder::new(tr(app, "Shortcut"), recording, shown.clone())
                .id_salt("style_shortcut")
                .description(hint.clone())
                .tooltip(hint.clone())
                .show(ui);
            ui.data_mut(|m| m.insert_temp(recorder_key, out.response.id));
            if out.started {
                out.response.request_focus();
                d.fields.insert("shortcutRecording".into(), json!(true));
            } else if recording
                && (!out.response.has_focus()
                    // A click on a part that takes no focus (a label, blank space) clears focus, and the recorder takes it
                    // back while it records, so the press itself ends the recording.
                    || ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !out.response.rect.contains(p))))
            {
                // Focus went elsewhere (a click outside, another control): recording ends with nothing recorded.
                stop_recording(d);
            }
            for chord in out.chords {
                if chord == Chord::plain(Key::Escape) {
                    stop_recording(d);
                    break;
                }
                match shortcut_refusal(app, styles, own, chord) {
                    None => {
                        d.fields.insert("shortcut".into(), json!(chord.to_string()));
                        d.fields.remove("shortcutRefused");
                        d.fields.remove("shortcutRecording");
                        break;
                    }
                    Some(why) => {
                        craft_ui::runtime::access::announce(ui.ctx(), why.clone(), craft_ui::runtime::access::Politeness::Polite);
                        d.fields.insert("shortcutRefused".into(), json!(why));
                    }
                }
            }
            if push(ui, "style_shortcut_clear", &tr(app, "Clear"), !current.is_empty()) {
                d.fields.insert("shortcut".into(), json!(""));
                d.fields.remove("shortcutRefused");
                d.fields.remove("shortcutRecording");
            }
        });
    });
    let refused = d.s("shortcutRefused");
    if !refused.is_empty() {
        message(ui, &refused, true);
    }
}

/// Recording ends without a chord taken: the refusal of an earlier try no longer applies to anything shown.
fn stop_recording(d: &mut Dialog) {
    d.fields.remove("shortcutRecording");
    d.fields.remove("shortcutRefused");
}

/// `chord` with Ctrl counted as Cmd, as the engine compares style shortcuts: a document's shortcuts must differ on
/// every system, and off macOS the two are one key.
fn cmd_folded(c: craft_keymap::Chord) -> craft_keymap::Chord {
    craft_keymap::Chord::new(craft_keymap::Mods { cmd: c.mods.cmd || c.mods.ctrl, ctrl: false, ..c.mods }, c.key)
}

/// Why `chord` can't be the style's shortcut: no Cmd or Ctrl and not a function key (typing keeps those keys), a
/// text-editing chord, a chord the system keeps, or one an app command or another style holds.
fn shortcut_refusal(app: &DesignApp, styles: &designcraft_doc::Styles, own: (ShortcutKind, &str), chord: craft_keymap::Chord) -> Option<String> {
    let keymap = &app.keymap;
    let platform = keymap.platform();
    let chord = chord.effective(platform);
    let shown = chord.display(platform);
    if !(chord.has_command() || chord.is_function_key()) {
        let needs = if platform.is_mac() {
            "A style shortcut needs Command or Control held, or a function key."
        } else {
            "A style shortcut needs Ctrl held, or a function key."
        };
        return Some(tr(app, needs));
    }
    if keymap.is_reserved(&chord) {
        return Some(tr(app, "{chord} is reserved by the system.").replace("{chord}", &shown));
    }
    // The document may be opened on another system: a chord that edits text there (Ctrl+K on macOS) is refused too.
    use craft_keymap::{Platform, text_editing_chords};
    let edits_text = [Platform::Mac, Platform::Windows, Platform::Linux].into_iter().any(|p| text_editing_chords(p).contains(&chord.effective(p)));
    if edits_text || !keymap.typing_rule().fires(&chord, platform) {
        return Some(tr(app, "{chord} edits text, so it can't apply a style.").replace("{chord}", &shown));
    }
    if let Some(command) = keymap.holders(&chord).first() {
        let label = keymap.bindable(command).map_or_else(|| command.id.to_string(), |c| tr(app, &c.label));
        return Some(tr(app, "{chord} is the shortcut of {command}.").replace("{chord}", &shown).replace("{command}", &label));
    }
    let holder = styles
        .paragraph
        .iter()
        .map(|s| (ShortcutKind::Paragraph, &s.name, &s.shortcut))
        .chain(styles.character.iter().map(|s| (ShortcutKind::Character, &s.name, &s.shortcut)))
        .chain(styles.cell.iter().map(|s| (ShortcutKind::Cell, &s.name, &s.shortcut)))
        .chain(styles.table.iter().map(|s| (ShortcutKind::Table, &s.name, &s.shortcut)))
        .find(|(kind, name, sc)| (*kind, name.as_str()) != own && craft_keymap::Chord::parse(sc).is_ok_and(|c| cmd_folded(c) == cmd_folded(chord)));
    holder.map(|(kind, name, _)| {
        let message = match kind {
            ShortcutKind::Paragraph => "{chord} is the shortcut of paragraph style {name}.",
            ShortcutKind::Character => "{chord} is the shortcut of character style {name}.",
            ShortcutKind::Cell => "{chord} is the shortcut of cell style {name}.",
            ShortcutKind::Table => "{chord} is the shortcut of table style {name}.",
        };
        tr(app, message).replace("{chord}", &shown).replace("{name}", crate::i18n::style_name(&app.ui.language, name))
    })
}

// ---------------------------------------------------------------------------------------------------------------------
// Delete Style (every kind) and the style group dialogs

/// The dialog ids this module titles and confirms: the group dialogs and the Delete Style form of each kind.
pub(crate) const IDS: [&str; 6] =
    [GROUP_NAME_ID, COPY_TO_GROUP_ID, DELETE_GROUP_ID, "deleteParagraphStyle", "deleteCharacterStyle", "deleteObjectStyle"];
/// New Style Group and Rename Style Group.
pub(crate) const GROUP_NAME_ID: &str = "styleGroupName";
/// Copy To Group.
pub(crate) const COPY_TO_GROUP_ID: &str = "copyToGroup";
/// Delete Style Group.
pub(crate) const DELETE_GROUP_ID: &str = "deleteStyleGroup";

/// The Delete Style dialog's id for `kind`.
fn delete_id(kind: StyleKind) -> &'static str {
    match kind {
        StyleKind::Paragraph => "deleteParagraphStyle",
        StyleKind::Character => "deleteCharacterStyle",
        StyleKind::Object => "deleteObjectStyle",
        StyleKind::Cell => "deleteCellStyle",
        StyleKind::Table => "deleteTableStyle",
    }
}

/// The kind a Delete Style dialog deletes, by its id.
pub(crate) fn delete_kind(id: &str) -> Option<StyleKind> {
    StyleKind::ALL.into_iter().find(|k| delete_id(*k) == id)
}

/// The kind a group dialog acts on.
fn kind_of(d: &Dialog) -> Option<StyleKind> {
    delete_kind(&d.id).or_else(|| StyleKind::parse(&d.s("kind")))
}

/// A list of names in the draft.
fn names_in(d: &Dialog, key: &str) -> Vec<String> {
    d.fields.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

/// The styles a Delete Style dialog deletes: `names`, else `name`.
fn deleted(d: &Dialog) -> Vec<String> {
    let names = names_in(d, "names");
    if names.is_empty() { vec![d.s("name")] } else { names }
}

/// The document `(uid, identity_epoch)` that is active.
fn active_document(app: &DesignApp) -> Option<(u64, u64)> {
    app.session.active().map(|st| (st.uid, st.identity_epoch))
}

/// Whether the active document is the one the dialog opened on (its `document`, or the `doc` field the control channel
/// sets).
fn on_document(app: &DesignApp, d: &Dialog) -> bool {
    let active = active_document(app);
    d.document.is_none_or(|doc| Some(doc) == active) && d.fields.get("doc").is_none_or(|doc| *doc == crate::object_style_dialog::document_key(app))
}

/// A new dialog bound to the active document.
fn bound_dialog(app: &DesignApp, id: &str, fields: Value) -> Dialog {
    let mut d = Dialog::new(id, fields);
    d.document = active_document(app);
    d
}

/// The Delete Style dialog for `names` of `kind`: the replacement their uses take and, for text, cell and table styles,
/// Preserve Formatting.
pub(crate) fn open_delete(app: &mut DesignApp, kind: StyleKind, names: &[String]) {
    let Some(first) = names.first() else { return };
    let mut fields = json!({"name": first});
    if names.len() > 1 {
        fields["names"] = json!(names);
    }
    let dialog = bound_dialog(app, delete_id(kind), fields);
    crate::dialogs::replace_dialog(app, dialog);
}

/// New Style Group: a group inside `parent` (`""`: the root), named with the first free "Style Group N", that takes
/// `names` in (New Group From Styles).
pub(crate) fn open_new_group(app: &mut DesignApp, kind: StyleKind, parent: &str, names: Vec<String>) {
    let Some(st) = app.session.active() else { return };
    let groups = st.doc.styles.groups_of(kind);
    let lang = &app.ui.language;
    let name = (1..)
        .map(|n: u32| crate::i18n::tr(lang, "Style Group {n}").replace("{n}", &n.to_string()))
        .find(|n| !groups.contains(&join(parent, n)))
        .unwrap_or_default();
    let fields = json!({"kind": kind.id(), "parent": parent, "names": names, "name": name});
    let dialog = bound_dialog(app, GROUP_NAME_ID, fields);
    crate::dialogs::replace_dialog(app, dialog);
}

/// Rename Style Group: the last segment of `group`'s path.
pub(crate) fn open_rename_group(app: &mut DesignApp, kind: StyleKind, group: &str) {
    let fields = json!({"kind": kind.id(), "group": group, "parent": designcraft_doc::group_of(group), "name": designcraft_doc::leaf_of(group)});
    let dialog = bound_dialog(app, GROUP_NAME_ID, fields);
    crate::dialogs::replace_dialog(app, dialog);
}

/// Copy To Group for `names` and `groups` of `kind`.
pub(crate) fn open_copy_to_group(app: &mut DesignApp, kind: StyleKind, names: Vec<String>, groups: Vec<String>) {
    if names.is_empty() && groups.is_empty() {
        return;
    }
    let fields = json!({"kind": kind.id(), "names": names, "groups": groups, "group": ""});
    let dialog = bound_dialog(app, COPY_TO_GROUP_ID, fields);
    crate::dialogs::replace_dialog(app, dialog);
}

/// The styles in `group` and its subgroups, in the order the panel lists them.
fn styles_in_group(styles: &designcraft_doc::Styles, kind: StyleKind, group: &str) -> Vec<String> {
    fn find<'a>(node: &'a designcraft_doc::StyleGroupNode, path: &str) -> Option<&'a designcraft_doc::StyleGroupNode> {
        if node.path == path {
            return Some(node);
        }
        node.groups.iter().find_map(|g| find(g, path))
    }
    fn collect(node: &designcraft_doc::StyleGroupNode, out: &mut Vec<String>) {
        out.extend(node.styles.iter().cloned());
        node.groups.iter().for_each(|g| collect(g, out));
    }
    let tree = styles.group_tree(kind);
    let mut out = Vec::new();
    if let Some(node) = find(&tree, group) {
        collect(node, &mut out);
    }
    out
}

/// Delete Style Group: a confirmation, then one Delete Style page per style in the group. Nothing changes until the last
/// page's OK.
pub(crate) fn open_delete_group(app: &mut DesignApp, kind: StyleKind, group: &str) {
    let Some(st) = app.session.active() else { return };
    let names = styles_in_group(&st.doc.styles, kind, group);
    let fields = json!({"kind": kind.id(), "group": group, "names": names, "page": 0, "replace": {}, "preserve": {}});
    let dialog = bound_dialog(app, DELETE_GROUP_ID, fields);
    crate::dialogs::replace_dialog(app, dialog);
}

/// A dialog's title.
pub(crate) fn title(d: &Dialog) -> &'static str {
    match d.id.as_str() {
        GROUP_NAME_ID if d.fields.contains_key("group") => "Rename Style Group",
        GROUP_NAME_ID => "New Style Group",
        COPY_TO_GROUP_ID => "Copy To Group",
        DELETE_GROUP_ID => "Delete Style Group",
        "deleteParagraphStyle" => "Delete Paragraph Style",
        "deleteCharacterStyle" => "Delete Character Style",
        _ => "Delete Object Style",
    }
}

/// The accept and cancel labels where they are not OK and Cancel: Delete Style Group's confirmation asks Yes or No.
pub(crate) fn footer_labels(d: &Dialog) -> Option<(&'static str, &'static str)> {
    (d.id == DELETE_GROUP_ID && page_of(d) == 0).then_some(("Yes", "No"))
}

/// The question over a Delete Style page.
fn delete_question(lang: &str, kind: StyleKind, names: &[String]) -> String {
    if let [name] = names {
        let key = match kind {
            StyleKind::Paragraph => "Delete the paragraph style \"{name}\"?",
            StyleKind::Character => "Delete the character style \"{name}\"?",
            StyleKind::Object => "Delete the object style \"{name}\"?",
            StyleKind::Cell => "Delete the cell style \"{name}\"?",
            StyleKind::Table => "Delete the table style \"{name}\"?",
        };
        return crate::i18n::tr(lang, key).replace("{name}", crate::i18n::style_name(lang, name));
    }
    crate::i18n::tr(lang, "Delete {n} {kind} styles?").replace("{n}", &names.len().to_string()).replace("{kind}", crate::i18n::tr(lang, kind.label()))
}

/// Whether anything in the document uses one of `names`: text and tables are looked for in every story and in the
/// text of its table cells, footnotes and endnotes, where the engine's delete reassigns them too. A cell style is
/// also in use by a linked cell without a style name that its table style's regions give it.
fn in_use(doc: &designcraft_doc::Document, kind: StyleKind, names: &[String]) -> bool {
    let named = |s: &str| names.iter().any(|n| n == s);
    if kind == StyleKind::Object {
        return doc.placed_items().iter().any(|it| named(&it.object_style));
    }
    let mut used = false;
    for story in doc.stories.values() {
        story.for_each_text(&mut |s: &designcraft_doc::Story| {
            used = used
                || match kind {
                    StyleKind::Paragraph => s.paras.iter().any(|f| named(&f.style)),
                    StyleKind::Character => s.chars.iter().any(|r| named(&r.format.style)),
                    StyleKind::Cell => s.tables.values().any(|t| {
                        // A linked cell that stores no style name (as an IDML import leaves one) takes the region
                        // styles its place gives it.
                        let regions = doc.styles.table_style_of(t);
                        let nc = t.columns.len().max(1);
                        t.cells.iter().enumerate().any(|(i, c)| {
                            named(&c.style)
                                || (c.style.is_empty() && !c.unlinked && regions.region_styles(t, i / nc, i % nc).iter().any(|n| named(n)))
                        })
                    }),
                    StyleKind::Table => s.tables.values().any(|t| named(&t.style)),
                    StyleKind::Object => false,
                };
        });
    }
    used
}

/// The prompt over the replacement: what the uses take, or "Replace with:" when nothing uses the styles.
fn replace_prompt(kind: StyleKind, used: bool) -> &'static str {
    match (used, kind) {
        (false, _) => "Replace with:",
        (true, StyleKind::Paragraph | StyleKind::Character) => "This style is in use. Text using it will be reassigned to:",
        (true, StyleKind::Object) => "This style is in use. Objects using it will be reassigned to:",
        (true, StyleKind::Cell) => "This style is in use. Cells using it will be reassigned to:",
        (true, StyleKind::Table) => "This style is in use. Tables using it will be reassigned to:",
    }
}

/// The styles the uses can take instead, as (name, caption): the kind's styles but `excluded`, with its "no style" and
/// default replacement first where the list lacks them.
fn replacements(lang: &str, styles: &designcraft_doc::Styles, kind: StyleKind, excluded: &[String]) -> Vec<(String, String)> {
    let mut names: Vec<String> = styles.names(kind).into_iter().map(str::to_owned).collect();
    for builtin in [kind.plain(), kind.default_replacement()] {
        if !names.iter().any(|n| n == builtin) {
            names.insert(0, builtin.to_owned());
        }
    }
    names.retain(|n| !excluded.contains(n));
    names.into_iter().map(|n| (n.clone(), crate::i18n::style_name(lang, &n).to_owned())).collect()
}

/// The draft's replacement, or the kind's "no style", so a delete keeps the text's look unless the user picks another.
fn replacement(d: &Dialog, kind: StyleKind) -> String {
    let replace = d.s("replaceWith");
    if replace.is_empty() { kind.plain().to_owned() } else { replace }
}

/// Whether the page keeps the text's look: on unless unticked, and only when the replacement is the kind's "no style".
fn preserves(d: &Dialog, kind: StyleKind) -> bool {
    kind != StyleKind::Object && replacement(d, kind) == kind.plain() && d.fields.get("preserveFormatting").and_then(Value::as_bool).unwrap_or(true)
}

/// A Delete Style page for `names` of `kind`: the question, the replacement (none of `excluded`) and Preserve
/// Formatting. `salt` keeps each page's controls apart.
fn delete_page(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, (kind, names): (StyleKind, &[String]), excluded: &[String], salt: &str) {
    let lang = app.ui.language.clone();
    let Some(st) = app.session.active() else { return };
    let question = delete_question(&lang, kind, names);
    let prompt = crate::i18n::tr(&lang, replace_prompt(kind, in_use(&st.doc, kind, names))).to_owned();
    let entries = replacements(&lang, &st.doc.styles, kind, excluded);
    if !d.fields.contains_key("replaceWith") {
        d.fields.insert("replaceWith".into(), json!(kind.plain()));
    }
    let replace = d.s("replaceWith");
    Stack::new().id_salt(("delete_style", salt.to_owned())).fill_width().show(ui, |ui, _| {
        line(ui, &question);
        message(ui, &prompt, false);
        if let Some(next) = pick(ui, &format!("{salt}_replace"), &prompt, &replace, &entries, true) {
            d.fields.insert("replaceWith".into(), json!(next));
        }
        if kind != StyleKind::Object {
            // Keeping the look only means something when the uses take no other style.
            let plain = replacement(d, kind) == kind.plain();
            let label = crate::i18n::tr(&lang, "Preserve Formatting").to_owned();
            if let Some(on) = toggle(ui, &format!("{salt}_preserve"), &label, Some(preserves(d, kind)), plain) {
                d.fields.insert("preserveFormatting".into(), json!(on));
            }
            if !plain {
                let only = crate::i18n::tr(&lang, "Applies only when replacing with {plain}")
                    .replace("{plain}", crate::i18n::style_name(&lang, kind.plain()));
                message(ui, &only, false);
            }
        }
    });
}

/// The Delete Style form of every kind.
fn delete_style(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let kind = kind_of(d)?;
    if !on_document(app, d) {
        line(ui, &tr(app, "The document this dialog opened on is no longer active."));
        return None;
    }
    let names = deleted(d);
    delete_page(app, ui, d, (kind, names.as_slice()), &names, "delete_style");
    status_line(ui, d, &app.ui.language.clone());
    None
}

/// A refusal keeps the dialog open with the reason, announced once.
fn keep_open(app: &mut DesignApp, mut d: Dialog, reason: &str) {
    d.fields.insert("status".into(), json!(reason));
    d.announce_status = true;
    app.ui.dialog = Some(d);
}

/// OK of a Delete Style form: one `style.delete` of every named style.
pub(crate) fn confirm_delete(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    let Some(kind) = kind_of(&d) else { return Err(format!("no style kind for `{}`", d.id)) };
    if !on_document(app, &d) {
        let reason = tr(app, "The document this dialog opened on is no longer active.");
        keep_open(app, d, &reason);
        return Err(reason);
    }
    let names = deleted(&d);
    let replace = replacement(&d, kind);
    let mut params = json!({"kind": kind.id(), "replaceWith": replace});
    match names.as_slice() {
        [name] => params["name"] = json!(name),
        _ => params["names"] = json!(names),
    }
    if kind != StyleKind::Object && replace == kind.plain() {
        params["preserveFormatting"] = json!(preserves(&d, kind));
    }
    let r = app.run("style.delete", params);
    match &r {
        Ok(v) => warn_lost_look(app, v),
        Err(e) => keep_open(app, d, e),
    }
    r
}

/// A delete whose Preserve Formatting couldn't keep every look says so in the status line, announced, worded from the
/// result's `lostLook`.
fn warn_lost_look(app: &mut DesignApp, result: &Value) {
    let lang = app.ui.language.clone();
    let t = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    let lines: Vec<String> = result
        .get("lostLook")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|l| {
            let text = |key: &str| l.get(key).and_then(Value::as_str).unwrap_or_default();
            let flag = |key: &str| l.get(key).and_then(Value::as_bool).unwrap_or(false);
            let mut places: Vec<String> = l
                .get("paragraphStyles")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|n| t("paragraph style \"{name}\"").replace("{name}", crate::i18n::style_name(&lang, n)))
                .collect();
            let settings = l.get("paragraphSettings").and_then(Value::as_u64).unwrap_or(0);
            if settings > 0 {
                places.push(t("{count} settings of paragraphs' own formatting").replace("{count}", &settings.to_string()));
            }
            for (key, label) in [
                ("footnoteReference", "the footnote reference style"),
                ("footnoteMarks", "footnote custom marks"),
                ("toc", "tables of contents"),
                ("endnotes", "the endnotes"),
                ("linkedFiles", "linked files"),
            ] {
                if flag(key) {
                    places.push(t(label));
                }
            }
            t("Preserve Formatting can't keep the look \"{style}\" gave to {places}; they use \"{replacement}\" instead")
                .replace("{style}", crate::i18n::style_name(&lang, text("style")))
                .replace("{places}", &places.join(", "))
                .replace("{replacement}", crate::i18n::style_name(&lang, text("replacedWith")))
        })
        .collect();
    if !lines.is_empty() {
        let text = lines.join(" ");
        app.status(text.clone());
        app.ui.style_announcement = Some(text);
    }
}

/// Why `name` can't be the group's name inside `parent`, if it can't. `own`: the group being renamed, which may keep its
/// name.
fn group_name_problem(lang: &str, groups: &[String], parent: &str, name: &str, own: Option<&str>) -> Option<String> {
    let name = name.trim();
    if name.is_empty() {
        return Some(crate::i18n::tr(lang, "A group name can't be empty").to_owned());
    }
    if name.contains('/') {
        return Some(crate::i18n::tr(lang, "A group name can't contain \"/\"").to_owned());
    }
    let path = join(parent, name);
    if let Err(reason) = designcraft_doc::check_group_path(&path) {
        return Some(crate::i18n::tr(lang, &reason).to_owned());
    }
    if own != Some(path.as_str()) && groups.contains(&path) {
        return Some(crate::i18n::tr(lang, "a group `{path}` already exists").replace("{path}", &path));
    }
    None
}

/// What stands against the draft's name, from the active document's groups.
fn draft_group_problem(app: &DesignApp, d: &Dialog) -> Option<String> {
    let kind = kind_of(d)?;
    let groups = app.session.active().map(|st| st.doc.styles.groups_of(kind)).unwrap_or_default();
    let own = d.fields.get("group").and_then(Value::as_str);
    group_name_problem(&app.ui.language, &groups, &d.s("parent"), &d.s("name"), own)
}

/// New Style Group and Rename Style Group: one Name field; why the name can't be used shows under it as it is typed.
fn style_group_name(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let label = tr(app, "Name:");
    let mut name = d.s("name");
    let problem = draft_group_problem(app, d);
    Stack::new().id_salt("style_group_name").fill_width().show(ui, |ui, _| {
        let _ = TextField::new(label.clone(), Bind::bound(&mut name)).id_salt("style_group_name_field").limit(None::<usize>).show(ui);
        if let Some(problem) = &problem {
            let shown = Text::new(problem.clone()).tone(craft_theme::variant::Tone::Bad).show(ui);
            ui.ctx().accesskit_node_builder(shown.id, |b| b.set_live(egui::accesskit::Live::Polite));
        }
    });
    if name != d.s("name") {
        d.fields.insert("name".into(), json!(name));
        d.fields.remove("status");
    }
    None
}

/// OK of the group name dialog: `style.group.create` (with the styles New Group From Styles takes in) or
/// `style.group.rename`. A name that can't be used keeps the dialog open.
fn confirm_group_name(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    let Some(kind) = kind_of(&d) else { return Err("no style kind".into()) };
    if !on_document(app, &d) {
        let reason = tr(app, "The document this dialog opened on is no longer active.");
        keep_open(app, d, &reason);
        return Err(reason);
    }
    if let Some(problem) = draft_group_problem(app, &d) {
        keep_open(app, d, &problem);
        return Err(problem);
    }
    let name = d.s("name").trim().to_owned();
    let parent = d.s("parent");
    let r = match d.fields.get("group").and_then(Value::as_str).map(str::to_owned) {
        Some(group) if group == join(&parent, &name) => return Ok(Value::Null),
        Some(group) => app.run("style.group.rename", json!({"kind": kind.id(), "group": group, "to": name})).inspect(|done| {
            let to = done["group"].as_str().map_or_else(|| join(&parent, &name), str::to_owned);
            crate::list_select::styles_moved(app, kind, done, &[(group.clone(), to)]);
        }),
        None => {
            let mut params = json!({"kind": kind.id(), "name": name, "parent": parent});
            let names = names_in(&d, "names");
            if !names.is_empty() {
                params["names"] = json!(names);
            }
            app.run("style.group.create", params).inspect(|done| {
                crate::list_select::styles_moved(app, kind, done, &[]);
                // The new group shows: every group it sits in opens.
                let path = done["group"].as_str().unwrap_or_default();
                for (at, _) in path.match_indices('/') {
                    app.ui.style_groups_open.insert((kind, path[..at].to_owned()), true);
                }
            })
        }
    };
    if let Err(e) = &r {
        keep_open(app, d, e);
    }
    r
}

/// Copy To Group: where the copies go, "[Root]" or a group, in the panel's tree order, each group by its last level
/// indented by its depth; a screen reader hears its full path described, so two groups of one name differ.
fn copy_to_group(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let kind = kind_of(d)?;
    let groups = app.session.active().map(|st| st.doc.styles.groups_of(kind)).unwrap_or_default();
    let mut targets: Vec<String> = vec![String::new()];
    targets.extend(groups);
    let paths: Vec<Option<String>> = targets.iter().map(|g| (!g.is_empty()).then(|| shown_path(g))).collect();
    let captions: Vec<String> = targets
        .iter()
        .map(|g| {
            if g.is_empty() {
                tr(app, "[Root]")
            } else {
                // An em space per level indents a group under the one it sits in.
                format!("{}{}", "\u{2003}".repeat(g.matches('/').count() + 1), designcraft_doc::leaf_of(g))
            }
        })
        .collect();
    let chosen = d.s("group");
    let at = targets.iter().position(|g| *g == chosen);
    let label = tr(app, "Copy To Group");
    let lang = app.ui.language.clone();
    Stack::new().id_salt("copy_to_group").fill_width().show(ui, |ui, _| {
        if let Some(picked) = pick_list_described(ui, "copy_to_group_targets", &label, &captions, &paths, at, 12) {
            d.fields.insert("group".into(), json!(targets[picked]));
        }
        status_line(ui, d, &lang);
    });
    None
}

/// OK of Copy To Group: one `style.copyToGroup`.
fn confirm_copy_to_group(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    let Some(kind) = kind_of(&d) else { return Err("no style kind".into()) };
    if !on_document(app, &d) {
        let reason = tr(app, "The document this dialog opened on is no longer active.");
        keep_open(app, d, &reason);
        return Err(reason);
    }
    let mut params = json!({"kind": kind.id(), "group": d.s("group")});
    for key in ["names", "groups"] {
        let list = names_in(&d, key);
        if !list.is_empty() {
            params[key] = json!(list);
        }
    }
    let r = app.run("style.copyToGroup", params);
    if let Err(e) = &r {
        keep_open(app, d, e);
    }
    r
}

/// The page Delete Style Group shows: 0 for the confirmation, then one per style.
fn page_of(d: &Dialog) -> usize {
    d.fields.get("page").and_then(Value::as_u64).and_then(|p| usize::try_from(p).ok()).unwrap_or(0)
}

/// Delete Style Group: the confirmation, then a Delete Style page for each style in the group with Apply to All.
fn delete_style_group(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let kind = kind_of(d)?;
    if !on_document(app, d) {
        line(ui, &tr(app, "The document this dialog opened on is no longer active."));
        return None;
    }
    let names = names_in(d, "names");
    let page = page_of(d);
    let lang = app.ui.language.clone();
    if page == 0 {
        let question = crate::i18n::tr(&lang, "Delete the group \"{group}\" and the {n} styles in it?")
            .replace("{group}", &shown_path(&d.s("group")))
            .replace("{n}", &names.len().to_string());
        line(ui, &question);
        status_line(ui, d, &lang);
        return None;
    }
    let name = names.get(page - 1).cloned()?;
    delete_page(app, ui, d, (kind, std::slice::from_ref(&name)), &names, &format!("delete_group_{page}"));
    let label = crate::i18n::tr(&lang, "Apply to All").to_owned();
    if let Some(on) = toggle(ui, &format!("delete_group_all_{page}"), &label, Some(d.b("applyAll")), true) {
        d.fields.insert("applyAll".into(), json!(on));
    }
    status_line(ui, d, &lang);
    None
}

/// Sets `name` to `value` in the draft's map `key`, which starts empty.
fn put(d: &mut Dialog, key: &str, name: &str, value: Value) {
    let entry = d.fields.entry(key).or_insert_with(|| json!({}));
    if !entry.is_object() {
        *entry = json!({});
    }
    if let Some(map) = entry.as_object_mut() {
        map.insert(name.to_owned(), value);
    }
}

/// OK of a Delete Style Group page: the confirmation turns to the first style's page; a style's page keeps its
/// replacement and turns to the next. The last page, or Apply to All, sends one `style.group.delete` with every
/// replacement.
fn confirm_delete_group(app: &mut DesignApp, mut d: Dialog) -> Result<Value, String> {
    let Some(kind) = kind_of(&d) else { return Err("no style kind".into()) };
    if !on_document(app, &d) {
        let reason = tr(app, "The document this dialog opened on is no longer active.");
        keep_open(app, d, &reason);
        return Err(reason);
    }
    let names = names_in(&d, "names");
    let page = page_of(&d);
    let mut finished = names.is_empty();
    if page > 0 {
        let replace = replacement(&d, kind);
        let preserve = preserves(&d, kind);
        let rest = if d.b("applyAll") { names.get(page - 1..) } else { names.get(page - 1..page) };
        for name in rest.unwrap_or_default() {
            put(&mut d, "replace", name, json!(replace));
            put(&mut d, "preserve", name, json!(preserve));
        }
        finished = d.b("applyAll") || page >= names.len();
    }
    if !finished {
        // The next style's page starts from its own defaults.
        for key in ["replaceWith", "preserveFormatting", "applyAll", "status"] {
            d.fields.remove(key);
        }
        d.fields.insert("page".into(), json!(page + 1));
        app.ui.dialog = Some(d);
        return Ok(Value::Null);
    }
    let group = d.s("group");
    // A style that joined or left the group while the dialog was open got no page of its own: ask again.
    let now = app.session.active().map(|st| styles_in_group(&st.doc.styles, kind, &group)).unwrap_or_default();
    if now != names {
        let reason = tr(app, "The group's styles changed while this dialog was open. Choose their replacements again.");
        open_delete_group(app, kind, &group);
        app.status(reason.clone());
        return Err(reason);
    }
    let replace = d.fields.get("replace").cloned().unwrap_or_else(|| json!({}));
    let mut params = json!({"kind": kind.id(), "group": group, "replace": replace});
    if kind != StyleKind::Object {
        params["preserve"] = d.fields.get("preserve").cloned().unwrap_or_else(|| json!({}));
    }
    let r = app.run("style.group.delete", params);
    match &r {
        Ok(v) => {
            let text = crate::i18n::tr(&app.ui.language, "Deleted the group \"{group}\"").replace("{group}", &shown_path(&group));
            app.status(text.clone());
            app.ui.style_announcement = Some(text);
            warn_lost_look(app, v);
        }
        Err(e) => keep_open(app, d, e),
    }
    r
}

/// OK of the dialogs in [`IDS`].
pub(crate) fn confirm(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    match d.id.as_str() {
        GROUP_NAME_ID => confirm_group_name(app, d),
        COPY_TO_GROUP_ID => confirm_copy_to_group(app, d),
        DELETE_GROUP_ID => confirm_delete_group(app, d),
        _ => confirm_delete(app, d),
    }
}

/// The style group UI commands: `app.newStyleGroup`, `app.newGroupFromStyles`, `app.copyToGroup` and
/// `app.deleteStyleGroup`, each `{kind, group?}`, open their dialogs on the panel's selected rows; `group` names the
/// group they act in or on instead of the selection's. `None` for another id.
pub(crate) fn ui_command(app: &mut DesignApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    if !matches!(id, "app.newStyleGroup" | "app.newGroupFromStyles" | "app.copyToGroup" | "app.deleteStyleGroup") {
        return None;
    }
    Some(group_command(app, id, p))
}

fn group_command(app: &mut DesignApp, id: &str, p: &Value) -> Result<Value, String> {
    designcraft_engine::cmd::has_doc(&app.session)?;
    let k = p.get("kind").and_then(Value::as_str).unwrap_or_default();
    let kind = StyleKind::parse(k).ok_or_else(|| format!("unknown kind `{k}`"))?;
    let doc = active_document(app).unwrap_or_default();
    let rows = app.ui.lists.styles(kind).of(doc).keys().to_vec();
    let group = p.get("group").and_then(Value::as_str).map(str::to_owned);
    let names: Vec<String> = rows.iter().filter_map(StyleRow::style).filter(|n| !kind.is_builtin(n)).map(str::to_owned).collect();
    let lead_group = app.ui.lists.styles(kind).of(doc).lead().and_then(StyleRow::group).map(str::to_owned);
    match id {
        "app.newStyleGroup" => open_new_group(app, kind, &group.or(lead_group).unwrap_or_default(), Vec::new()),
        "app.newGroupFromStyles" => {
            if names.is_empty() {
                return Err("select one or more styles that aren't built in".into());
            }
            open_new_group(app, kind, &group.unwrap_or_default(), names);
        }
        "app.copyToGroup" => {
            let groups = match group {
                Some(g) => vec![g],
                None => rows.iter().filter_map(StyleRow::group).map(str::to_owned).collect(),
            };
            if names.is_empty() && groups.is_empty() {
                return Err("select the styles or groups to copy".into());
            }
            open_copy_to_group(app, kind, names, groups);
        }
        _ => {
            let Some(group) = group.or(lead_group) else { return Err("select a style group".into()) };
            open_delete_group(app, kind, &group);
        }
    }
    Ok(Value::Null)
}

// ---------------------------------------------------------------------------------------------------------------------
// Load Styles

/// The kinds Load Styles lists, with their headings, in the order it lists them.
const LOAD_KINDS: [(&str, &str); 5] = [
    ("paragraph", "Paragraph Styles"),
    ("character", "Character Styles"),
    ("object", "Object Styles"),
    ("table", "Table Styles"),
    ("cell", "Cell Styles"),
];

/// The conflict choices: what the command takes and the dialog's label.
const CHOICES: [(&str, &str); 3] = [("redefine", "Use Incoming Definition"), ("useExisting", "Keep Existing"), ("autoRename", "Auto-Rename")];

/// A row of Load Styles: a style of the file, whether it is chosen, whether it conflicts with this document's, its own
/// conflict choice, and (for a conflicting one) the settings of both definitions.
struct LoadRow {
    name: String,
    on: bool,
    conflict: bool,
    choice: Option<String>,
    incoming: Vec<(String, Value)>,
    existing: Vec<(String, Value)>,
}

/// `[{key, value}]` as pairs.
fn settings(v: Option<&Value>) -> Vec<(String, Value)> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|kv| Some((kv.get("key")?.as_str()?.to_owned(), kv.get("value").cloned().unwrap_or(Value::Null))))
        .collect()
}

fn load_rows(d: &Dialog, key: &str) -> Vec<LoadRow> {
    d.fields
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .filter_map(|row| {
            Some(LoadRow {
                name: row.get("name")?.as_str()?.to_owned(),
                on: row.get("on") != Some(&json!(false)),
                conflict: row.get("conflict") == Some(&json!(true)),
                choice: row.get("choice").and_then(Value::as_str).map(str::to_owned),
                incoming: settings(row.get("incoming")),
                existing: settings(row.get("existing")),
            })
        })
        .collect()
}

/// The comparison of a conflicting row, one side: "Label: value" for each setting that side has, "≠ " before one that
/// differs from the other side or that only this side has.
fn comparison_lines(lang: &str, side: &[(String, Value)], other: &[(String, Value)]) -> Vec<(String, String, bool)> {
    side.iter()
        .map(|(key, value)| {
            let label = crate::dialogs::setting_label(lang, key.rsplit('.').next().unwrap_or(key));
            let text = compared_text(value);
            let differs = other.iter().find(|(k, _)| k == key).is_none_or(|(_, v)| v != value);
            (label, text, differs)
        })
        .collect()
}

/// A setting's value in the comparison: as the settings summary writes it, but an object with no `value` or `kind` (a
/// tab stop) shows its fields' values, so two such settings can be told apart.
fn compared_text(v: &Value) -> String {
    match v {
        Value::Array(a) => a.iter().map(compared_text).collect::<Vec<_>>().join(", "),
        Value::Object(o) if !o.contains_key("value") && !o.contains_key("kind") => {
            o.values().map(compared_text).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
        }
        _ => crate::dialogs::setting_text(v),
    }
}

/// One column of the comparison pane: its heading and its lines, each read as "{side} {label} {value}" with "differs"
/// in its description; a differing line starts with "≠ " and reads in the strong weight, so colour is not its only
/// sign.
fn comparison_column(ui: &mut Ui, lang: &str, side: &str, lines: &[(String, String, bool)]) {
    let side = crate::i18n::tr(lang, side).to_owned();
    let differs = crate::i18n::tr(lang, "differs").to_owned();
    Stack::new().id_salt(("load_compare", side.clone())).fill_width().show(ui, |ui, _| {
        heading(ui, &side);
        for (label, value, differ) in lines {
            let shown = format!("{}{label}: {value}", if *differ { "≠ " } else { "" });
            // Styled text draws its spans; its label is only the accessible name, which a plain Text would draw.
            let span = craft_ui_widgets::primitives::Span::new(shown);
            let text = Text::styled(vec![if *differ { span.strong() } else { span }]).label(format!("{side} {label} {value}"));
            let text = if *differ { text.role(craft_ui_widgets::style::TypeRole::BodyStrong).description(differs.clone()) } else { text };
            text.show(ui);
        }
    });
}

/// The path of the file the styles come from, Select All and Deselect All, the styles to bring in by kind (each under
/// its group, a conflicting one with its own conflict choice), the choice that sets every conflict, and the comparison
/// of the focused conflicting style's two definitions.
fn load_styles(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    use craft_ui_widgets::choice::Checkbox;
    // The listing and its comparison were read against the document the dialog opened on.
    if !on_document(app, d) {
        line(ui, &tr(app, "The document this dialog opened on is no longer active."));
        return None;
    }
    let (select_all, deselect_all) = (tr(app, "Select All"), tr(app, "Deselect All"));
    let lang = app.ui.language.clone();
    let listed: Vec<(&str, &str, Vec<LoadRow>)> = LOAD_KINDS.iter().map(|(key, title)| (*key, *title, load_rows(d, key))).collect();
    let conflicts = listed.iter().flat_map(|(_, _, rows)| rows).filter(|row| row.on && row.conflict).count();
    let mut set_all = None;
    let mut toggled: Vec<(&str, usize, bool)> = Vec::new();
    let mut chosen_rows: Vec<(&str, usize, String)> = Vec::new();
    let mut focused: Option<(String, usize)> =
        d.fields.get("focus").and_then(|f| Some((f.get("kind")?.as_str()?.to_owned(), usize::try_from(f.get("at")?.as_u64()?).ok()?)));
    let (set_title, none_label) = (tr(app, "Set all conflicts to"), tr(app, "No conflicts"));
    let policy = d.s("conflicts");
    let choices: Vec<(String, String)> = CHOICES.iter().map(|(value, label)| ((*value).to_owned(), tr(app, label))).collect();
    let mut chosen = None;
    Stack::new().id_salt("load_styles").fill_width().show(ui, |ui, _| {
        message(ui, &d.s("path"), false);
        Row::new().id_salt("load_styles_buttons").show(ui, |ui, _| {
            if push(ui, "load_select_all", &select_all, true) {
                set_all = Some(true);
            }
            if push(ui, "load_deselect_all", &deselect_all, true) {
                set_all = Some(false);
            }
        });
        Stack::new().id_salt("load_styles_list").fill_width().scroll(Scroll::vertical()).room_height(240.0).show(ui, |ui, _| {
            for (key, title, rows) in &listed {
                if rows.is_empty() {
                    continue;
                }
                heading(ui, &tr(app, title));
                let mut last_group = "";
                // Rows of one group sit together under one heading, each group in the file's order within it.
                let mut order: Vec<usize> = (0..rows.len()).collect();
                order.sort_by_key(|&i| designcraft_doc::group_of(&rows[i].name));
                for at in order {
                    let row = &rows[at];
                    let group = designcraft_doc::group_of(&row.name);
                    let depth = if group.is_empty() { 0 } else { group.matches('/').count() + 1 };
                    if group != last_group && !group.is_empty() {
                        Stack::new().id_salt(("load_style_group", format!("{key}{at}"))).indent(u8::try_from(depth - 1).unwrap_or(u8::MAX)).show(
                            ui,
                            |ui, _| {
                                message(ui, &shown_path(group), false);
                            },
                        );
                    }
                    last_group = group;
                    Stack::new().id_salt(("load_style_indent", format!("{key}{at}"))).indent(u8::try_from(depth).unwrap_or(u8::MAX)).show(
                        ui,
                        |ui, _| {
                            Row::new().id_salt(("load_style_row", format!("{key}{at}"))).show(ui, |ui, _| {
                                let shown =
                                    if group.is_empty() { crate::i18n::style_name(&lang, &row.name) } else { designcraft_doc::leaf_of(&row.name) };
                                let out =
                                    Checkbox::new(Bind::given(row.on)).label(shown.to_owned()).id_salt(("load_style", format!("{key}{at}"))).show(ui);
                                if out.response.has_focus() || out.response.clicked() {
                                    focused = Some(((*key).to_owned(), at));
                                }
                                if let Some(next) = out.events.committed().copied().filter(|next| *next != row.on) {
                                    toggled.push((*key, at, next));
                                }
                                if row.conflict {
                                    let current = row.choice.clone().unwrap_or_else(|| policy.clone());
                                    if let Some(next) = pick(ui, &format!("load_style_choice_{key}{at}"), shown, &current, &choices, row.on) {
                                        chosen_rows.push((*key, at, next));
                                        focused = Some(((*key).to_owned(), at));
                                    }
                                }
                            });
                        },
                    );
                }
            }
        });
        if conflicts == 0 {
            line(ui, &none_label);
        } else {
            let shown = RadioGroup::new(set_title.clone(), Bind::given(policy.clone())).id_salt("load_styles_conflicts").show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    for (value, caption) in &choices {
                        Radio::new(value.clone()).label(caption.clone()).show(ui);
                    }
                });
            });
            // Every commit counts, the selected option's too: a click on it clears the rows' own choices.
            chosen = shown.output.events.committed().cloned();
        }
        // The comparison of the focused row's two definitions.
        let row = focused.as_ref().and_then(|(key, at)| listed.iter().find(|(k, _, _)| *k == key.as_str()).and_then(|(_, _, rows)| rows.get(*at)));
        if let Some(row) = row {
            Divider::horizontal().show(ui);
            if row.conflict {
                Row::new().id_salt("load_compare").fill_width().show(ui, |ui, _| {
                    comparison_column(ui, &lang, "Incoming", &comparison_lines(&lang, &row.incoming, &row.existing));
                    comparison_column(ui, &lang, "Existing", &comparison_lines(&lang, &row.existing, &row.incoming));
                });
            } else {
                line(ui, &tr(app, "No conflict"));
            }
        }
    });
    status_line(ui, d, &lang);
    if let Some(on) = set_all {
        for (key, _) in LOAD_KINDS {
            for row in d.fields.get_mut(key).and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut) {
                row.insert("on".into(), json!(on));
            }
        }
    }
    let row_at = |d: &mut Dialog, key: &str, at: usize, field: &str, value: Value| {
        if let Some(row) = d.fields.get_mut(key).and_then(Value::as_array_mut).and_then(|rows| rows.get_mut(at)).and_then(Value::as_object_mut) {
            row.insert(field.into(), value);
        }
    };
    for (key, at, on) in toggled {
        row_at(d, key, at, "on", json!(on));
    }
    for (key, at, choice) in chosen_rows {
        row_at(d, key, at, "choice", json!(choice));
    }
    if let Some(next) = chosen {
        // "Set all conflicts to" sets every row's choice.
        d.fields.insert("conflicts".into(), json!(next));
        for (key, _) in LOAD_KINDS {
            for row in d.fields.get_mut(key).and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut) {
                row.remove("choice");
            }
        }
    }
    if let Some((key, at)) = focused {
        d.fields.insert("focus".into(), json!({"kind": key, "at": at}));
    }
    None
}

/// OK of Load Styles: one `style.load` of the chosen styles of every kind, with each conflicting row's own choice where
/// it differs from the dialog's; the result is reported, an error in an alert.
pub(crate) fn confirm_load(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    if !on_document(app, &d) {
        let reason = tr(app, "The document this dialog opened on is no longer active.");
        keep_open(app, d, &reason);
        return Err(reason);
    }
    let policy = d.s("conflicts");
    let mut params = json!({"path": d.s("path"), "conflicts": policy});
    let mut per_style = Map::new();
    let (mut asked, mut kept) = (false, false);
    for (key, _) in LOAD_KINDS {
        let rows = load_rows(&d, key);
        params[key] = json!(rows.iter().filter(|row| row.on).map(|row| row.name.as_str()).collect::<Vec<_>>());
        asked |= rows.iter().any(|row| row.on);
        kept |= rows.iter().any(|row| row.on && row.conflict && row.choice.as_deref().unwrap_or(policy.as_str()) == "useExisting");
        let own: Map<String, Value> = rows
            .iter()
            .filter(|row| row.on && row.conflict)
            .filter_map(|row| row.choice.as_ref().filter(|c| **c != policy).map(|c| (row.name.clone(), json!(c))))
            .collect();
        if !own.is_empty() {
            per_style.insert(key.to_owned(), Value::Object(own));
        }
    }
    if !per_style.is_empty() {
        params["conflictsFor"] = Value::Object(per_style);
    }
    if !asked {
        let text = tr(app, "No styles loaded");
        app.status(text.clone());
        app.ui.style_announcement = Some(text);
        return Ok(Value::Null);
    }
    match app.run("style.load", params) {
        Ok(done) => {
            app.report_styles_loaded(&done, kept);
            Ok(done)
        }
        Err(e) => {
            app.report_styles_failed(&e);
            Err(e)
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers, PointerButton, accesskit::Role, vec2};
    use egui_kittest::{Harness, kittest::Queryable};

    pub(crate) type Window = Harness<'static, DesignApp>;

    pub(crate) fn app_of() -> DesignApp {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = "en".to_owned();
        app.run("file.new", json!({})).unwrap();
        app
    }

    /// The app's dialog host with the framework installed, as the desktop shell runs it.
    pub(crate) fn open(mut app: DesignApp) -> Window {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(1280.0, 1000.0)).build_ui_state(
            move |ui, app: &mut DesignApp| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                crate::dialogs::show(app, ui.ctx());
            },
            app,
        );
        h.input_mut().max_texture_side = Some(8192);
        steps(&mut h, 3);
        h
    }

    fn event(h: &mut Window, event: Event) {
        let mut raw = std::mem::take(h.input_mut());
        raw.events.push(event);
        let ctx = h.ctx.clone();
        h.state_mut().raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }

    fn steps(h: &mut Window, count: usize) {
        for _ in 0..count {
            let mut raw = std::mem::take(h.input_mut());
            let ctx = h.ctx.clone();
            h.state_mut().raw_input_hook(&ctx, &mut raw);
            *h.input_mut() = raw;
            h.step();
        }
    }

    fn key(h: &mut Window, key: Key) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        }
        steps(h, 3);
    }

    fn click_at(h: &mut Window, at: egui::Pos2) {
        event(h, Event::PointerMoved(at));
        for pressed in [true, false] {
            event(h, Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        }
        steps(h, 3);
    }

    /// Clicks the first control of `role` named `label`.
    pub(crate) fn click(h: &mut Window, role: Role, label: &str) {
        let at = h.query_all_by_role_and_label(role, label).next().unwrap_or_else(|| panic!("no {role:?} named {label}")).rect().center();
        click_at(h, at);
    }

    /// Scrolls the section list by real wheel events over it until the radio button named `label` is in its 380 pt window,
    /// then clicks it.
    fn click_section(h: &mut Window, label: &str) {
        let window = h.ctx.content_rect();
        for _ in 0..20 {
            let target = h.query_all_by_role_and_label(Role::ListItem, label).next().unwrap_or_else(|| panic!("no section {label}")).rect();
            if window.contains_rect(target) {
                break;
            }
            event(h, Event::PointerMoved(egui::pos2(target.center().x, window.center().y)));
            let delta = (target.center().y - window.center().y).clamp(-300.0, 300.0);
            event(
                h,
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0.0, -delta),
                    phase: egui::TouchPhase::Move,
                    modifiers: Modifiers::NONE,
                    source: egui::MouseWheelSource::Unknown,
                },
            );
            steps(h, 2);
        }
        click(h, Role::ListItem, label);
    }

    /// Chooses `option` in the menu named `label`.
    pub(crate) fn choose(h: &mut Window, label: &str, option: &str) {
        click(h, Role::ComboBox, label);
        let at = h.get_by_label(option).rect().center();
        click_at(h, at);
    }

    /// Types `text` over what the field named `label` of `role` holds, by real pointer and key events.
    pub(crate) fn type_into(h: &mut Window, role: Role, label: &str, text: &str) {
        click(h, role, label);
        for pressed in [true, false] {
            event(h, Event::Key { key: Key::A, physical_key: None, pressed, repeat: false, modifiers: Modifiers::COMMAND });
        }
        event(h, Event::Text(text.into()));
        event(h, Event::ModifiersChanged(Modifiers::NONE));
        steps(h, 3);
    }

    pub(crate) fn dialog(h: &Window) -> &Dialog {
        h.state().ui.dialog.as_ref().expect("the dialog is open")
    }

    pub(crate) fn shows(h: &Window, label: &str) -> bool {
        h.query_all_by_label(label).next().is_some()
    }

    pub(crate) fn journal(h: &Window, command: &str) -> Vec<Value> {
        h.state().session.journal.iter().filter(|(id, _)| id == command).map(|(_, params)| params.clone()).collect()
    }

    fn para_style(h: &Window, name: &str) -> designcraft_doc::ParagraphStyle {
        h.state().session.active().unwrap().doc.styles.para(name).cloned().unwrap_or_else(|| panic!("no paragraph style {name}"))
    }

    /// A document with paragraph style `Body` applied to its text.
    fn with_body_style() -> DesignApp {
        let mut app = app_of();
        app.run("style.paragraph.create", json!({"name": "Body"})).unwrap();
        let story = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text"})).unwrap()["story"].as_u64().unwrap();
        app.run("text.insert", json!({"text": "Hello"})).unwrap();
        app.run("text.select", json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
        app.run("style.paragraph.apply", json!({"name": "Body"})).unwrap();
        app
    }

    #[test]
    fn every_style_dialog_has_a_framework_form() {
        for id in [
            "paragraphStyleOptions",
            "characterStyleOptions",
            "deleteParagraphStyle",
            "deleteCharacterStyle",
            "deleteObjectStyle",
            "loadStyles",
            "ruby",
        ] {
            assert!(super::super::form(id).is_some(), "{id} is registered with the host");
        }
    }

    #[test]
    fn delete_paragraph_style_reassigns_text_to_the_chosen_style_and_cancel_keeps_it() {
        let setup = || {
            let mut app = with_body_style();
            app.run("style.paragraph.create", json!({"name": "Other"})).unwrap();
            app.ui.dialog = Some(Dialog::new("deleteParagraphStyle", json!({"name": "Body"})));
            app
        };
        let story_style = |h: &Window| h.state().session.active().unwrap().doc.stories.values().next().unwrap().paras[0].style.clone();
        let mut h = open(setup());
        assert!(shows(&h, "Delete the paragraph style \"Body\"?"));
        assert!(shows(&h, "This style is in use. Text using it will be reassigned to:"));
        choose(&mut h, "This style is in use. Text using it will be reassigned to:", "Other");
        assert_eq!(dialog(&h).s("replaceWith"), "Other");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert!(h.state().session.active().unwrap().doc.styles.para("Body").is_none(), "style removed");
        assert_eq!(story_style(&h), "Other", "text reassigned to the chosen style");

        let mut h = open(setup());
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().ui.dialog.is_none());
        assert!(h.state().session.active().unwrap().doc.styles.para("Body").is_some());
        assert_eq!(story_style(&h), "Body");
    }

    #[test]
    fn delete_character_style_defaults_to_none_and_reassigns_to_the_chosen_style() {
        let setup = || {
            let mut app = app_of();
            app.run("style.character.create", json!({"name": "Key Term"})).unwrap();
            app.run("style.character.create", json!({"name": "Plain"})).unwrap();
            app.ui.dialog = Some(Dialog::new("deleteCharacterStyle", json!({"name": "Key Term"})));
            app
        };
        let mut h = open(setup());
        assert_eq!(dialog(&h).s("replaceWith"), designcraft_doc::NO_CHAR_STYLE, "the default replacement");
        assert!(shows(&h, "Replace with:"));
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert!(h.state().session.active().unwrap().doc.styles.char_style("Key Term").is_none());

        let mut h = open(setup());
        choose(&mut h, "Replace with:", "Plain");
        assert_eq!(dialog(&h).s("replaceWith"), "Plain");
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().session.active().unwrap().doc.styles.char_style("Key Term").is_some(), "Cancel deletes nothing");
    }

    #[test]
    fn paragraph_style_general_renames_and_sets_the_next_style_in_one_command() {
        let mut app = with_body_style();
        app.run("style.paragraph.create", json!({"name": "Caption"})).unwrap();
        crate::dialogs::open_style_options(&mut app, true, "Body");
        let mut h = open(app);
        assert_eq!(dialog(&h).s("rename"), "Body");
        type_into(&mut h, Role::TextInput, "Style Name:", "Headline");
        assert_eq!(dialog(&h).s("rename"), "Headline");
        choose(&mut h, "Next Style:", "Caption");
        assert_eq!(dialog(&h).s("nextStyle"), "Caption");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let style = para_style(&h, "Headline");
        assert_eq!(style.next_style.as_deref(), Some("Caption"));
        assert!(h.state().session.active().unwrap().doc.styles.para("Body").is_none(), "renamed, not copied");
        assert_eq!(journal(&h, "style.paragraph.edit").len(), 1, "one edit command");
    }

    #[test]
    fn a_new_paragraph_style_is_made_with_the_typed_name_and_its_edits() {
        let mut app = app_of();
        crate::dialogs::open_new_style(&mut app, true);
        let mut h = open(app);
        assert_eq!(dialog(&h).s("rename"), "Paragraph Style 1");
        assert!(h.query_by_role_and_label(Role::CheckBox, "Preview").is_none(), "a new style has no preview");
        type_into(&mut h, Role::TextInput, "Style Name:", "Headline");
        click(&mut h, Role::ListItem, "Keep Options");
        click(&mut h, Role::CheckBox, "Keep Lines Together");
        assert_eq!(dialog(&h).fields["p.keepLinesTogether"], json!(true));
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(para_style(&h, "Headline").para.keep_lines_together, Some(true));
        assert_eq!(journal(&h, "style.paragraph.create").len(), 1);
    }

    #[test]
    fn paragraph_style_indents_edit_a_measure_in_points_whatever_the_unit() {
        let mut app = with_body_style();
        crate::dialogs::open_style_options(&mut app, true, "Body");
        app.ui.dialog.as_mut().unwrap().fields.insert("section".into(), json!("indents"));
        let mut h = open(app);
        type_into(&mut h, Role::TextInput, "Left Indent:", "10pt");
        key(&mut h, Key::Tab);
        assert_eq!(dialog(&h).fields["p.leftIndent"], json!(10.0));
        click(&mut h, Role::Button, "OK");
        assert_eq!(para_style(&h, "Body").para.left_indent, Some(10.0));
    }

    #[test]
    fn preview_shows_the_edit_on_the_page_and_cancel_takes_it_back() {
        let mut app = with_body_style();
        crate::dialogs::open_style_options(&mut app, true, "Body");
        app.ui.dialog.as_mut().unwrap().fields.insert("section".into(), json!("indents"));
        let mut h = open(app);
        assert!(h.query_by_role_and_label(Role::CheckBox, "Preview").is_some());
        click(&mut h, Role::CheckBox, "Preview");
        assert!(dialog(&h).b("preview") && h.state().ui.style_preview, "the choice is remembered for the next dialog");
        type_into(&mut h, Role::TextInput, "Left Indent:", "10pt");
        key(&mut h, Key::Tab);
        assert_eq!(para_style(&h, "Body").para.left_indent, Some(10.0), "the page shows the edit while the dialog is open");
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(para_style(&h, "Body").para.left_indent, None, "Cancel restores the document");
    }

    #[test]
    fn character_style_general_renames_the_style() {
        let mut app = app_of();
        app.run("style.character.create", json!({"name": "Key Term"})).unwrap();
        crate::dialogs::open_style_options(&mut app, false, "Key Term");
        let mut h = open(app);
        type_into(&mut h, Role::TextInput, "Style Name:", "Term");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let styles = &h.state().session.active().unwrap().doc.styles;
        assert!(styles.char_style("Term").is_some() && styles.char_style("Key Term").is_none());
    }

    /// A points field reads a length typed in another unit: 5 mm in the Size field is 5 mm of type, not 5 pt.
    #[test]
    fn character_size_converts_a_typed_millimetre_length() {
        let mut app = app_of();
        app.run("style.character.create", json!({"name": "Key Term"})).unwrap();
        crate::dialogs::open_style_options(&mut app, false, "Key Term");
        let mut h = open(app);
        click_section(&mut h, "Basic Character Formats");
        type_into(&mut h, Role::SpinButton, "Size:", "5mm");
        click(&mut h, Role::Button, "OK");
        let size = h.state().session.active().unwrap().doc.styles.char_style("Key Term").unwrap().chars.size;
        let five_mm = 5.0 * 72.0 / 25.4;
        assert!(size.is_some_and(|pt| (pt - five_mm).abs() < 0.01), "5mm is {five_mm} pt, the style got {size:?}");
    }

    fn load_dialog() -> DesignApp {
        let mut app = app_of();
        app.ui.dialog = Some(Dialog::new(
            "loadStyles",
            json!({
                "path": "/tmp/book.designcraft",
                "paragraph": [{"name": "Alpha", "on": true, "conflict": false}, {"name": "Beta", "on": true, "conflict": true}],
                "character": [{"name": "Gamma", "on": true}],
                "conflicts": "redefine",
            }),
        ));
        app
    }

    /// The comparison pane draws "Label: value", a differing line strong with "≠ " before it, and names each line
    /// "{side} {label} {value}" for assistive technology.
    #[test]
    fn load_styles_comparison_draws_labelled_values_and_marks_differences() {
        let mut app = app_of();
        let settings = |size: u64| json!([{"key": "size", "value": size}, {"key": "leading", "value": 14}]);
        app.ui.dialog = Some(Dialog::new(
            "loadStyles",
            json!({
                "path": "/tmp/book.designcraft",
                "paragraph": [{"name": "Beta", "on": true, "conflict": true, "incoming": settings(30), "existing": settings(12)}],
                "conflicts": "redefine",
                "focus": {"kind": "paragraph", "at": 0},
            }),
        ));
        let h = open(app);
        let galleys: Vec<_> =
            h.output().shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.clone()) } else { None }).collect();
        let painted: Vec<String> = galleys.iter().map(|g| g.job.text.clone()).collect();
        let face = |text: &str| galleys.iter().find(|g| g.job.text == text).and_then(|g| g.job.sections.first()).map(|s| s.format.font_id.clone());
        let (size, leading) = (crate::dialogs::setting_label("en", "size"), crate::dialogs::setting_label("en", "leading"));
        assert!(painted.contains(&format!("≠ {size}: 30")), "a differing line is drawn marked: {painted:?}");
        assert!(painted.contains(&format!("{leading}: 14")), "an equal line is drawn unmarked: {painted:?}");
        assert!(!painted.iter().any(|t| t.starts_with("Incoming ")), "no line is drawn as its accessible name: {painted:?}");
        assert_ne!(face(&format!("≠ {size}: 30")), face(&format!("{leading}: 14")), "a differing line is drawn in the strong face");
        assert!(shows(&h, &format!("Incoming {size} 30")) && shows(&h, &format!("Existing {size} 12")), "each line is named by side");
    }

    #[test]
    fn load_styles_toggles_styles_marks_conflicts_and_chooses_how_to_resolve_them() {
        let mut h = open(load_dialog());
        assert!(shows(&h, "/tmp/book.designcraft"));
        assert!(h.query_all_by_role_and_label(Role::ComboBox, "Beta").next().is_some(), "the conflicting style has its own choice");
        let on = |h: &Window, key: &str, at: usize| dialog(h).fields[key][at]["on"] != json!(false);
        click(&mut h, Role::CheckBox, "Alpha");
        assert!(!on(&h, "paragraph", 0) && on(&h, "paragraph", 1) && on(&h, "character", 0));
        click(&mut h, Role::Button, "Deselect All");
        assert!(!on(&h, "paragraph", 0) && !on(&h, "paragraph", 1) && !on(&h, "character", 0));
        assert!(shows(&h, "No conflicts"), "a conflicting style that is not chosen conflicts with nothing");
        click(&mut h, Role::Button, "Select All");
        assert!(on(&h, "paragraph", 0) && on(&h, "paragraph", 1) && on(&h, "character", 0));
        click(&mut h, Role::RadioButton, "Auto-Rename");
        assert_eq!(dialog(&h).s("conflicts"), "autoRename");
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().ui.dialog.is_none());
    }

    #[test]
    fn the_tab_ruler_adds_a_stop_where_the_strip_is_clicked() {
        let mut app = with_body_style();
        crate::dialogs::open_style_options(&mut app, true, "Body");
        app.ui.dialog.as_mut().unwrap().fields.insert("section".into(), json!("tabs"));
        let width = app.session.active().unwrap().doc.page(0).and_then(|p| p.column_rects().first().map(|r| r.width())).unwrap();
        let mut h = open(app);
        let rect = h.get_by_role_and_label(Role::Group, "Tabs").rect();
        let at = egui::pos2(rect.min.x + PAD_FOR_TEST + 60.0, rect.min.y + 5.0);
        click_at(&mut h, at);
        let stops = dialog(&h).fields["p.tabs"].as_array().cloned().expect("a stop was added");
        assert_eq!(stops.len(), 1);
        let scale = (rect.width() - 2.0 * PAD_FOR_TEST) / width as f32;
        let expected = f64::from(((at.x - (rect.min.x + PAD_FOR_TEST)) / scale * 2.0).round() / 2.0);
        assert!((stops[0]["position"].as_f64().unwrap() - expected).abs() < 1.0, "{stops:?} at {expected}");
        click(&mut h, Role::Button, "OK");
        assert_eq!(para_style(&h, "Body").para.tabs.as_ref().map(Vec::len), Some(1), "OK keeps the stop in the style");
    }

    /// The ruler's inset of position 0 from its left edge.
    const PAD_FOR_TEST: f32 = 10.0;

    #[test]
    fn escape_cancels_each_style_dialog_without_a_command() {
        let makers: Vec<Box<dyn Fn() -> DesignApp>> = vec![
            Box::new(|| {
                let mut app = with_body_style();
                crate::dialogs::open_style_options(&mut app, true, "Body");
                app
            }),
            Box::new(|| {
                let mut app = app_of();
                app.run("style.character.create", json!({"name": "Key Term"})).unwrap();
                crate::dialogs::open_style_options(&mut app, false, "Key Term");
                app
            }),
            Box::new(|| {
                let mut app = with_body_style();
                app.ui.dialog = Some(Dialog::new("deleteParagraphStyle", json!({"name": "Body"})));
                app
            }),
            Box::new(load_dialog),
        ];
        for make in makers {
            let app = make();
            let id = app.ui.dialog.as_ref().unwrap().id.clone();
            let (commands, doc) = (app.session.journal.len(), app.session.active().unwrap().doc.clone());
            let mut h = open(app);
            key(&mut h, Key::Escape);
            assert!(h.state().ui.dialog.is_none(), "one Escape closes {id}");
            assert_eq!(h.state().session.journal.len(), commands, "{id}: Escape runs no command");
            assert_eq!(h.state().session.active().unwrap().doc, doc, "{id}: the document is unchanged");
        }
    }

    /// Successor, under the framework host, of `cjk_sections_draw`: every CJK section of both style dialogs and the Ruby
    /// panes draws and leaves its dialog open.
    #[test]
    fn cjk_sections_draw_in_both_style_dialogs() {
        let ids = [
            "cjk.autoTcy",
            "cjk.tcy",
            "cjk.rubyPlacement",
            "cjk.rubyFont",
            "cjk.rubyLonger",
            "cjk.rubyColor",
            "cjk.kenten",
            "cjk.kentenColor",
            "cjk.shatai",
            "cjk.composition",
            "cjk.grid",
            "cjk.warichu",
        ];
        for id in ids {
            for dialog_id in ["paragraphStyleOptions", "characterStyleOptions"] {
                let mut app = with_body_style();
                app.run("style.character.create", json!({"name": "Emphasis"})).unwrap();
                app.run("prefs.set", json!({"cjkFeatures": true})).unwrap();
                let name = if dialog_id == "paragraphStyleOptions" { "Body" } else { "Emphasis" };
                app.ui.dialog = Some(Dialog::new(dialog_id, json!({"name": name, "section": id})));
                let h = open(app);
                assert!(h.state().ui.dialog.is_some(), "{dialog_id} {id} stays open");
            }
        }
    }

    #[test]
    fn kenten_and_japanese_composition_reach_the_style() {
        let mut app = with_body_style();
        app.run("prefs.set", json!({"cjkFeatures": true})).unwrap();
        app.ui.dialog = Some(Dialog::new("paragraphStyleOptions", json!({"name": "Body", "section": "cjk.kenten"})));
        let mut h = open(app);
        choose(&mut h, "Kenten Type:", "Black Circle");
        assert_eq!((dialog(&h).fields["c.kenten"].clone(), dialog(&h).fields["c.kentenKind"].clone()), (json!(true), json!("blackCircle")));
        click_section(&mut h, "Japanese Composition Settings");
        choose(&mut h, "Hanging Type:", "Standard");
        assert_eq!(dialog(&h).s("p.kinsokuHang"), "regular");
        click(&mut h, Role::Button, "OK");
        let style = para_style(&h, "Body");
        assert_eq!(style.chars.kenten, Some(true));
        assert_eq!(style.para.kinsoku_hang, Some(designcraft_doc::cjk::KinsokuHang::Regular));
    }

    /// Successor, under the framework host, of `ruby_dialog_applies_its_settings_with_type_ruby`.
    #[test]
    fn the_ruby_dialog_applies_its_reading_with_type_ruby() {
        let mut app = app_of();
        app.run("prefs.set", json!({"cjkFeatures": true})).unwrap();
        let r = app.run("frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": "漢字かな"})).unwrap();
        app.run("text.select", json!({"story": r["story"], "anchor": 0, "focus": "漢字".len()})).unwrap();
        app.run("app.rubyDialog", json!({})).unwrap();
        let mut h = open(app);
        assert_eq!((dialog(&h).id.as_str(), dialog(&h).s("section").as_str()), ("ruby", "cjk.rubyPlacement"));
        type_into(&mut h, Role::TextInput, "Ruby:", "かんじ");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let a = h.state_mut().run("type.selectionAttrs", json!({})).unwrap();
        assert_eq!(a["chars"]["ruby"], "かんじ");
        assert_eq!(journal(&h, "type.ruby").len(), 1);
    }

    /// Delete Style Group changes nothing until its last page: Cancel on the second style's page runs no command, and
    /// Apply to All on the first style's page finishes with one `style.group.delete` that replaces every style in the
    /// group.
    #[test]
    fn delete_style_group_cancels_on_any_page() {
        let names = ["Kit/One", "Kit/Two", "Kit/Three"];
        let setup = || {
            let mut app = app_of();
            for name in names {
                app.run("style.paragraph.create", json!({"name": name})).unwrap();
            }
            super::open_delete_group(&mut app, StyleKind::Paragraph, "Kit");
            app
        };
        let style_commands = |h: &Window| h.state().session.journal.iter().filter(|(id, _)| id.starts_with("style.")).count();

        let mut h = open(setup());
        let before = style_commands(&h);
        click(&mut h, Role::Button, "Yes");
        click(&mut h, Role::Button, "OK");
        assert!(shows(&h, "Delete the paragraph style \"Kit/Two\"?"), "the second style's page");
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(style_commands(&h), before, "nothing ran");
        assert!(names.iter().all(|n| h.state().session.active().unwrap().doc.styles.para(n).is_some()), "the group's styles stay");

        let mut h = open(setup());
        click(&mut h, Role::Button, "Yes");
        click(&mut h, Role::CheckBox, "Apply to All");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let sent = journal(&h, "style.group.delete");
        assert_eq!(sent.len(), 1, "one command for the whole group");
        assert!(names.iter().all(|n| sent[0]["replace"].get(*n).is_some()), "every style has its replacement: {sent:?}");
    }

    /// Copy To Group lists the groups as the panel's tree does: a subgroup after its parent and before the next top-level
    /// group, by its last level, with its full path in its description so two groups of one name differ.
    #[test]
    fn copy_to_group_lists_groups_in_tree_order() {
        use egui_kittest::kittest::NodeT as _;
        let mut app = app_of();
        for name in ["G/A", "G/S/B", "G copy/C", "G copy/S/D", "Loose"] {
            app.run("style.paragraph.create", json!({"name": name})).unwrap();
        }
        open_copy_to_group(&mut app, StyleKind::Paragraph, vec!["Loose".to_owned()], Vec::new());
        let h = open(app);
        let mut rows: Vec<(f32, String, Option<String>)> = h
            .query_all_by_role(Role::ListItem)
            .map(|node| {
                let item = node.accesskit_node();
                (node.rect().top(), item.label().unwrap_or_default().trim().to_owned(), item.description())
            })
            .collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        let at = |label: &str, path: Option<&str>| {
            rows.iter().position(|(_, l, d)| l == label && d.as_deref() == path).unwrap_or_else(|| panic!("no row {label} ({path:?}) in {rows:?}"))
        };
        let (root, g, g_s, copy, copy_s) =
            (at("[Root]", None), at("G", Some("G")), at("S", Some("G › S")), at("G copy", Some("G copy")), at("S", Some("G copy › S")));
        assert!(root < g, "[Root] comes first: {rows:?}");
        assert!(g < g_s && g_s < copy, "a subgroup follows its parent, before the next top-level group: {rows:?}");
        assert!(copy < copy_s, "{rows:?}");
    }

    /// A linked cell that stores no style name, as an IDML import leaves one, uses the region style its table style
    /// gives it, so deleting that cell style asks where its cells go.
    #[test]
    fn cells_without_a_style_name_use_their_region_style_for_delete() {
        let mut app = app_of();
        let frame = app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "text": ""})).unwrap();
        app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 0})).unwrap();
        let made = app.run("table.insert", json!({"rows": 3, "cols": 2, "headerRows": 1})).unwrap();
        app.run("style.cell.create", json!({"name": "Heading", "vj": "center"})).unwrap();
        app.run("style.cell.create", json!({"name": "Unused", "vj": "bottom"})).unwrap();
        app.run("style.table.create", json!({"name": "Grid", "header": "Heading"})).unwrap();
        app.run("style.table.apply", json!({"name": "Grid", "table": made["table"]})).unwrap();
        let (sid, tid) = (made["story"].as_u64().unwrap(), made["table"].as_u64().unwrap());
        app.session
            .edit(|d, _| {
                let t = d.story_mut(designcraft_doc::StoryId(sid)).and_then(|st| st.find_table_mut(tid)).unwrap();
                t.cells.iter_mut().for_each(|c| c.style.clear());
                Ok(())
            })
            .unwrap();
        let doc = &app.session.active().unwrap().doc;
        assert!(in_use(doc, StyleKind::Cell, &["Heading".to_owned()]), "the header cells take Heading from the table style");
        assert!(!in_use(doc, StyleKind::Cell, &["Unused".to_owned()]), "no region gives Unused");
    }
}
