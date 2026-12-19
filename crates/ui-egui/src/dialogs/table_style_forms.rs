//! Cell Style Options, Table Style Options, Delete Cell Style and Delete Table Style on the framework's forms. The
//! options forms edit a draft of the style's settings and OK sends the edited ones to `style.cell.edit` or
//! `style.table.edit` (a new name goes as `rename`); the delete forms choose what the cells or tables using the style
//! take, and OK runs `style.cell.delete` or `style.table.delete`.

use craft_ui_panels::sections::GroupBox;
use craft_ui_widgets::contract::{Props as _, ShowContainer as _};
use craft_ui_widgets::layout_components::Stack;
use egui::Ui;
use serde_json::{Map, Value, json};

use super::Dialog;
use super::framework::Form;
use super::text_forms::{Attrs, Spec, field, line, message, number_edit, pick, text};
use crate::DesignApp;
use crate::panels::cell_stroke::framework as stroke;

/// Cell Style Options.
pub(crate) const CELL_STYLE_OPTIONS: Form = Form::new(cell_style_options).width(480.0);
/// Table Style Options.
pub(crate) const TABLE_STYLE_OPTIONS: Form = Form::new(table_style_options).width(480.0);
/// Delete Cell Style: what the cells using it take.
pub(crate) const DELETE_CELL_STYLE: Form = Form::new(delete_cell_style).width(380.0).fixed_size();
/// Delete Table Style: what the tables using it take.
pub(crate) const DELETE_TABLE_STYLE: Form = Form::new(delete_table_style).width(380.0).fixed_size();

/// The form ids and what each is for.
pub(crate) const IDS: [&str; 4] = ["cellStyleOptions", "tableStyleOptions", "deleteCellStyle", "deleteTableStyle"];

fn tr(app: &DesignApp, s: &str) -> String {
    crate::i18n::tr(&app.ui.language, s).to_string()
}

/// The options dialog of cell style (`cell`) or table style `name`; the built-in styles have none.
pub(crate) fn open_options(app: &mut DesignApp, cell: bool, name: &str) {
    if name == if cell { designcraft_doc::NO_CELL_STYLE } else { designcraft_doc::BASIC_TABLE } {
        return;
    }
    let id = if cell { "cellStyleOptions" } else { "tableStyleOptions" };
    let mut d = Dialog::new(id, json!({"name": name, "rename": name}));
    d.document = active_document(app);
    app.ui.dialog = Some(d);
}

/// The delete dialog of cell style (`cell`) or table style `name`.
pub(crate) fn open_delete(app: &mut DesignApp, cell: bool, name: &str) {
    let id = if cell { "deleteCellStyle" } else { "deleteTableStyle" };
    let mut d = Dialog::new(id, json!({"name": name}));
    d.document = active_document(app);
    app.ui.dialog = Some(d);
}

/// The document a dialog edits: its `(uid, identity_epoch)`. A dialog opened on one document never reads or
/// changes the styles of another, whichever is active when it is shown or confirmed.
fn active_document(app: &DesignApp) -> Option<(u64, u64)> {
    app.session.active().map(|st| (st.uid, st.identity_epoch))
}

/// Whether the active document is the one `d` opened on; when not, the form says so.
fn on_opening_document(app: &DesignApp, ui: &mut Ui, d: &Dialog) -> bool {
    let same = active_document(app) == d.document;
    if !same {
        line(ui, &tr(app, "The document this dialog opened on is no longer active."));
    }
    same
}

/// A dialog's title.
pub(crate) fn title(id: &str) -> &'static str {
    match id {
        "cellStyleOptions" => "Cell Style Options",
        "tableStyleOptions" => "Table Style Options",
        "deleteCellStyle" => "Delete Cell Style",
        _ => "Delete Table Style",
    }
}

/// What the dialog shows for `key`: the draft's edit, else the style's own value under `base_key`.
fn shown(d: &Dialog, base: &Value, key: &str, base_key: &str) -> Value {
    d.fields.get(key).cloned().unwrap_or_else(|| base.get(base_key).cloned().unwrap_or(Value::Null))
}

/// A stroke as `stroke_fields` and the style commands name its attributes.
fn stroke_value(s: &designcraft_doc::CellStroke) -> Map<String, Value> {
    let mut v = Map::new();
    v.insert("weight".into(), json!(s.weight));
    v.insert("color".into(), json!(s.color));
    v.insert("tint".into(), json!(s.tint));
    v.insert("type".into(), serde_json::to_value(s.kind.clone()).unwrap_or(Value::Null));
    v.insert("gapColor".into(), json!(s.gap_color));
    v.insert("gapTint".into(), json!(s.gap_tint));
    v
}

/// The stroke the dialog shows: the style's, and the edits over it. Empty where the style sets none and nothing was edited.
fn stroke_shown(d: &Dialog, own: Option<&designcraft_doc::CellStroke>, key: &str) -> Map<String, Value> {
    let mut v = own.map(stroke_value).unwrap_or_default();
    if let Some(edits) = d.fields.get(key).and_then(Value::as_object) {
        if v.is_empty() {
            v = stroke_value(&designcraft_doc::CellStroke::default());
        }
        v.extend(edits.iter().map(|(k, x)| (k.clone(), x.clone())));
    }
    v
}

/// Whether the style the dialog has chosen as Based On (else its stored one) gives a stroke: a stroke edited over it
/// would be a whole stroke from the defaults and replace that one.
fn base_gives_stroke(app: &DesignApp, d: &Dialog, cell: bool, stored_base: Option<&str>) -> bool {
    let chosen = d.fields.get("basedOn").and_then(Value::as_str).or(stored_base).filter(|b| !b.is_empty());
    let Some((base, st)) = chosen.zip(app.session.active()) else { return false };
    if cell {
        designcraft_doc::resolve_cell_style(&st.doc.styles.cell, base).strokes.iter().any(|e| !e.is_empty())
    } else {
        let resolved = st.doc.styles.resolve_table_style(base);
        resolved.border.is_some() || resolved.borders.iter().any(|e| !e.is_empty())
    }
}

/// Why the stroke fields are not offered: the command replaces all edges with one whole stroke from the defaults, which
/// would drop edges a style sets one by one (an imported one) and the stroke it inherits from Based On.
fn stroke_lock(per_edge: &[designcraft_doc::CellStrokeAttrs; 4], inherits: bool) -> Option<&'static str> {
    if per_edge.iter().any(|edge| !edge.is_empty()) {
        Some("This style sets its edges one by one. They stay as they are.")
    } else if inherits {
        Some("This style takes its stroke from the style it is based on. Change it there.")
    } else {
        None
    }
}

/// The stroke fields, writing an edit to the draft under `key`; a style with a `lock` shows its note instead.
fn stroke_form(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, own: Option<&designcraft_doc::CellStroke>, lock: Option<&str>, key: &str, salt: &str) {
    if let Some(note) = lock {
        line(ui, &tr(app, note));
        return;
    }
    let shown = Value::Object(stroke_shown(d, own, key));
    if let Some((attribute, value)) = stroke::stroke_fields(app, ui, salt, &shown, true, None) {
        let mut edits = d.fields.get(key).and_then(Value::as_object).cloned().unwrap_or_default();
        edits.insert(attribute.into(), value);
        d.fields.insert(key.into(), Value::Object(edits));
    }
}

/// The Style Name and Based On fields every options form starts with. `styles` are the names Based On can take.
fn name_and_based_on(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, base: &Value, styles: &[String]) {
    let lang = app.ui.language.clone();
    let (name_label, based_label) = (tr(app, "Style Name:"), tr(app, "Based On:"));
    let plain_base = Value::Null;
    let plain = Attrs::new("", &plain_base);
    field(ui, &name_label, "style_name", |ui| text(ui, d, &plain, "rename", &name_label, true));
    // No base is its own choice: the built-in style can hold formatting, so choosing it is not the same.
    let mut entries: Vec<(String, String)> = vec![(String::new(), tr(app, "No Base Style"))];
    entries.extend(styles.iter().map(|n| (n.clone(), crate::i18n::style_name(&lang, n).to_string())));
    let current =
        d.fields.get("basedOn").and_then(Value::as_str).map(str::to_owned).or_else(|| base.get("basedOn").and_then(Value::as_str).map(str::to_owned));
    let current = current.unwrap_or_default();
    field(ui, &based_label, "style_based_on", |ui| {
        if let Some(picked) = pick(ui, "table_style_based_on", &based_label, &current, &entries, true) {
            d.fields.insert("basedOn".into(), json!(picked));
        }
    });
}

/// The draft's fields but the status, to tell whether a form pass edited one.
fn fields_before(d: &Dialog) -> Map<String, Value> {
    d.fields.iter().filter(|(k, _)| *k != "status").map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// The status line of the form, which an edit of a field since `before` takes away: the reason it showed was about the
/// fields as they were.
fn status_line(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, before: &Map<String, Value>) {
    if fields_before(d) != *before {
        d.fields.remove("status");
        d.announce_status = false;
    }
    let status = d.s("status");
    if !status.is_empty() {
        line(ui, &tr(app, &status));
    }
}

/// The names of the document's cell styles, `[None]` first.
fn cell_style_names(app: &DesignApp) -> Vec<String> {
    app.session.active().map(|st| st.doc.styles.cell.iter().map(|s| s.name.clone()).collect()).unwrap_or_default()
}

/// The names of the document's table styles, `[Basic Table]` first.
fn table_style_names(app: &DesignApp) -> Vec<String> {
    app.session.active().map(|st| st.doc.styles.table.iter().map(|s| s.name.clone()).collect()).unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------------------------------
// Cell Style Options

/// The sides of `insets`, in the order of the fields.
const INSET_SIDES: [&str; 4] = ["top", "left", "bottom", "right"];

fn cell_style_options(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    if !on_opening_document(app, ui, d) {
        return None;
    }
    let name = d.s("name");
    let style = app.session.active().and_then(|st| st.doc.styles.cell.iter().find(|c| c.name == name).cloned());
    let Some(style) = style else {
        line(ui, &tr(app, "No style named {name}").replace("{name}", &name));
        return None;
    };
    let before = fields_before(d);
    let base = serde_json::to_value(&style).unwrap_or_default();
    let lang = app.ui.language.clone();
    let styles: Vec<String> = cell_style_names(app).into_iter().filter(|n| *n != name).collect();
    let paragraph_styles: Vec<(String, String)> = app
        .session
        .active()
        .map(|st| st.doc.styles.paragraph.iter().map(|p| (p.name.clone(), crate::i18n::style_name(&lang, &p.name).to_string())).collect())
        .unwrap_or_default();
    let vj_options: Vec<(String, String)> = [("top", "Top"), ("center", "Center"), ("bottom", "Bottom"), ("justify", "Justify")]
        .iter()
        .map(|(v, c)| ((*v).to_owned(), tr(app, c)))
        .collect();
    let (fill_label, tint_label, vj_label, para_label) =
        (tr(app, "Color"), tr(app, "Tint"), tr(app, "Vertical Justification:"), tr(app, "Paragraph Style:"));
    let inset_labels = ["Top", "Left", "Bottom", "Right"].map(|l| tr(app, l));
    let inherits_stroke = style.stroke.is_none() && base_gives_stroke(app, d, true, style.based_on.as_deref());
    // The insets come from the Based On chosen in the dialog, as the stroke lock follows it.
    let chosen_base = d.fields.get("basedOn").and_then(Value::as_str).map(|b| (!b.is_empty()).then(|| b.to_owned()));
    let inherited_insets = app
        .session
        .active()
        .map(|st| {
            let mut styles = st.doc.styles.cell.clone();
            if let Some(chosen) = chosen_base
                && let Some(own) = styles.iter_mut().find(|c| c.name == name)
            {
                own.based_on = chosen;
            }
            designcraft_doc::resolve_cell_style(&styles, &name).inset_overrides
        })
        .unwrap_or_default();
    Stack::new().id_salt("cell_style_options").fill_width().show(ui, |ui, _| {
        name_and_based_on(app, ui, d, &base, &styles);
        GroupBox::new(tr(app, "Cell Fill"), None).id_salt("cell_style_fill").show(ui, |ui, _| {
            field(ui, &fill_label, "cell_style_fill_color", |ui| {
                let current = shown(d, &base, "fill", "fill");
                if let Some(swatch) = stroke::swatch_select(app, ui, "cell_style_fill", &fill_label, current.as_str()) {
                    d.fields.insert("fill".into(), json!(swatch));
                }
            });
            field(ui, &tint_label, "cell_style_fill_tint", |ui| {
                let current = shown(d, &base, "tint", "fillTint").as_f64();
                if let Some(percent) = stroke::percent_field(ui, "cell_style_tint", &tint_label, current) {
                    d.fields.insert("tint".into(), json!(percent / 100.0));
                }
            });
        });
        // Each side shows the edit over the style's value, inherited ones included, and an edit sends that side
        // alone: the other sides keep their value and what they inherit.
        GroupBox::new(tr(app, "Cell Insets"), None).id_salt("cell_style_insets").show(ui, |ui, _| {
            for (i, (label, side)) in inset_labels.iter().zip(INSET_SIDES).enumerate() {
                let edited = d.fields.get("insets").and_then(|v| v.get(side)).and_then(Value::as_f64);
                field(ui, label, &format!("cell_style_inset{i}"), |ui| {
                    let spec = Spec::real(0.0, 1000.0).unit("pt");
                    if let Some(Some(v)) = number_edit(ui, &format!("cell_style_inset{i}"), label, edited.or(inherited_insets[i]), &spec, true) {
                        let mut sides = d.fields.get("insets").and_then(Value::as_object).cloned().unwrap_or_default();
                        sides.insert(side.into(), json!(v));
                        d.fields.insert("insets".into(), Value::Object(sides));
                    }
                });
            }
        });
        field(ui, &vj_label, "cell_style_vj", |ui| {
            let current = shown(d, &base, "vj", "vj").as_str().unwrap_or_default().to_owned();
            if let Some(picked) = pick(ui, "cell_style_vj_pick", &vj_label, &current, &vj_options, true) {
                d.fields.insert("vj".into(), json!(picked));
            }
        });
        field(ui, &para_label, "cell_style_paragraph", |ui| {
            let current = shown(d, &base, "paragraphStyle", "paragraphStyle").as_str().unwrap_or_default().to_owned();
            if let Some(picked) = pick(ui, "cell_style_paragraph_pick", &para_label, &current, &paragraph_styles, true) {
                d.fields.insert("paragraphStyle".into(), json!(picked));
            }
        });
        GroupBox::new(tr(app, "Cell Stroke"), None).id_salt("cell_style_stroke").show(ui, |ui, _| {
            stroke_form(app, ui, d, style.stroke.as_ref(), stroke_lock(&style.strokes, inherits_stroke), "stroke", "cell_style_stroke");
        });
        status_line(app, ui, d, &before);
    });
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// Table Style Options

/// The regions of a table style, each set to a cell style: the draft key and the label.
const REGIONS: [(&str, &str); 5] =
    [("header", "Header"), ("body", "Body"), ("footer", "Footer"), ("leftColumn", "Left Column"), ("rightColumn", "Right Column")];

/// The choice of a region that takes the body's cell style; no cell style has this name.
const SAME_AS_BODY: &str = "\u{0}same-as-body";

fn table_style_options(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    if !on_opening_document(app, ui, d) {
        return None;
    }
    let name = d.s("name");
    let style = app.session.active().and_then(|st| st.doc.styles.table.iter().find(|t| t.name == name).cloned());
    let Some(style) = style else {
        line(ui, &tr(app, "No style named {name}").replace("{name}", &name));
        return None;
    };
    let before = fields_before(d);
    let base = serde_json::to_value(&style).unwrap_or_default();
    let lang = app.ui.language.clone();
    let styles: Vec<String> = table_style_names(app).into_iter().filter(|n| *n != name).collect();
    let cell_styles: Vec<(String, String)> =
        cell_style_names(app).into_iter().map(|n| (n.clone(), crate::i18n::style_name(&lang, &n).to_string())).collect();
    // The regions that can take the body's cell style have it as their first choice.
    let mut with_same: Vec<(String, String)> = vec![(SAME_AS_BODY.to_owned(), tr(app, "Same as Body"))];
    with_same.extend(cell_styles.iter().cloned());
    let inherits_stroke = style.border.is_none() && base_gives_stroke(app, d, false, style.based_on.as_deref());
    let region_labels = REGIONS.map(|(_, label)| format!("{}:", tr(app, label)));
    Stack::new().id_salt("table_style_options").fill_width().show(ui, |ui, _| {
        name_and_based_on(app, ui, d, &base, &styles);
        GroupBox::new(tr(app, "Cell Styles"), None).id_salt("table_style_regions").show(ui, |ui, _| {
            for ((key, _), label) in REGIONS.iter().zip(&region_labels) {
                // The body is the style the other regions can take.
                let same_key = (*key != "body").then(|| format!("{key}SameAsBody"));
                field(ui, label, &format!("table_style_{key}"), |ui| {
                    // A region on Same as Body gets the body's style, whatever name it stores.
                    let same = same_key.as_ref().is_some_and(|k| {
                        d.fields
                            .get(k)
                            .and_then(Value::as_bool)
                            .unwrap_or_else(|| !d.fields.contains_key(*key) && base.get(k).and_then(Value::as_bool) == Some(true))
                    });
                    let current = if same { SAME_AS_BODY.to_owned() } else { shown(d, &base, key, key).as_str().unwrap_or_default().to_owned() };
                    let options = if same_key.is_some() { &with_same } else { &cell_styles };
                    if let Some(picked) = pick(ui, &format!("table_style_{key}_pick"), label, &current, options, true) {
                        match &same_key {
                            Some(k) if picked == SAME_AS_BODY => {
                                d.fields.remove(*key);
                                d.fields.insert(k.clone(), json!(true));
                            }
                            _ => {
                                if let Some(k) = &same_key {
                                    d.fields.remove(k);
                                }
                                d.fields.insert((*key).into(), json!(picked));
                            }
                        }
                    }
                });
            }
        });
        GroupBox::new(tr(app, "Table Border"), None).id_salt("table_style_border").show(ui, |ui, _| {
            stroke_form(app, ui, d, style.border.as_ref(), stroke_lock(&style.borders, inherits_stroke), "border", "table_style_border");
        });
        status_line(app, ui, d, &before);
    });
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// Delete styles

fn delete_style(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog, cell: bool) -> Option<bool> {
    if !on_opening_document(app, ui, d) {
        return None;
    }
    let name = d.s("name");
    let before = fields_before(d);
    let lang = app.ui.language.clone();
    let question = crate::i18n::tr(&lang, if cell { "Delete the cell style \"{name}\"?" } else { "Delete the table style \"{name}\"?" })
        .replace("{name}", crate::i18n::style_name(&lang, &name));
    let st = app.session.active()?;
    fn uses(tables: &std::collections::BTreeMap<u64, std::sync::Arc<designcraft_doc::Table>>, name: &str, cell: bool, depth: usize) -> bool {
        tables.values().any(|t| {
            (if cell { t.cells.iter().any(|c| c.style == name) } else { t.style == name })
                || (depth < designcraft_doc::TABLE_LOOKUP_DEPTH && t.cells.iter().any(|c| uses(&c.text.tables, name, cell, depth + 1)))
        })
    }
    let in_use = st.doc.stories.values().any(|s| uses(&s.tables, &name, cell, 0));
    let names: Vec<String> = if cell { cell_style_names(app) } else { table_style_names(app) }.into_iter().filter(|n| *n != name).collect();
    let default = if cell { designcraft_doc::NO_CELL_STYLE } else { designcraft_doc::BASIC_TABLE };
    if !d.fields.contains_key("replaceWith") {
        d.fields.insert("replaceWith".into(), json!(default));
    }
    let entries: Vec<(String, String)> = names.iter().map(|n| (n.clone(), crate::i18n::style_name(&lang, n).to_string())).collect();
    let replace = d.s("replaceWith");
    let prompt = crate::i18n::tr(
        &lang,
        match (in_use, cell) {
            (true, true) => "This style is in use. Cells using it will be reassigned to:",
            (true, false) => "This style is in use. Tables using it will be reassigned to:",
            (false, _) => "Replace with:",
        },
    )
    .to_string();
    Stack::new().id_salt(("delete_table_style", cell)).fill_width().show(ui, |ui, _| {
        line(ui, &question);
        message(ui, &prompt, false);
        if let Some(next) = pick(ui, if cell { "delete_cell_replace" } else { "delete_table_replace" }, &prompt, &replace, &entries, true) {
            d.fields.insert("replaceWith".into(), json!(next));
        }
        status_line(app, ui, d, &before);
    });
    None
}

fn delete_cell_style(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    delete_style(app, ui, d, true)
}

fn delete_table_style(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    delete_style(app, ui, d, false)
}

// ---------------------------------------------------------------------------------------------------------------------
// OK

/// The stroke the edit sends: the whole stroke (the command replaces the style's), from the style's with the edits over it.
fn stroke_params(d: &Dialog, own: Option<&designcraft_doc::CellStroke>, key: &str) -> Option<Value> {
    d.fields.contains_key(key).then(|| Value::Object(stroke_shown(d, own, key)))
}

/// OK of an options form or a delete form; the form stays open, with the reason, when the command refuses.
pub(crate) fn confirm(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    let cell = matches!(d.id.as_str(), "cellStyleOptions" | "deleteCellStyle");
    let name = d.s("name");
    let result = if active_document(app) != d.document {
        Err(tr(app, "The document this dialog opened on is no longer active."))
    } else if d.id.starts_with("delete") {
        let replace = d.s("replaceWith");
        let default = if cell { designcraft_doc::NO_CELL_STYLE } else { designcraft_doc::BASIC_TABLE };
        let params = json!({"name": name, "replaceWith": if replace.is_empty() { default } else { replace.as_str() }});
        app.run(if cell { "style.cell.delete" } else { "style.table.delete" }, params)
    } else {
        let mut params = json!({"name": name});
        // A cleared name goes to the command, which refuses it, instead of keeping the old name.
        let rename = d.s("rename").trim().to_owned();
        if rename != name {
            params["rename"] = json!(rename);
        }
        let own = app.session.active().and_then(|st| {
            if cell {
                st.doc.styles.cell.iter().find(|c| c.name == name).and_then(|c| c.stroke.clone())
            } else {
                st.doc.styles.table.iter().find(|t| t.name == name).and_then(|t| t.border.clone())
            }
        });
        let (keys, stroke_key, stroke_param): (&[&str], &str, &str) = if cell {
            (&["fill", "tint", "insets", "vj", "paragraphStyle"], "stroke", "stroke")
        } else {
            (
                &[
                    "header",
                    "body",
                    "footer",
                    "leftColumn",
                    "rightColumn",
                    "headerSameAsBody",
                    "footerSameAsBody",
                    "leftColumnSameAsBody",
                    "rightColumnSameAsBody",
                ],
                "border",
                "border",
            )
        };
        for key in keys {
            if let Some(v) = d.fields.get(*key) {
                params[*key] = v.clone();
            }
        }
        // The empty choice is no base; a built-in style is sent by name.
        if let Some(v) = d.fields.get("basedOn") {
            params["basedOn"] = if v.as_str() == Some("") { Value::Null } else { v.clone() };
        }
        // A stroke typed before the Based On changed to a style that gives one would replace that stroke, and the
        // form no longer shows it: it is left out, and the style keeps inheriting.
        let stored_base = app.session.active().and_then(|st| {
            if cell {
                st.doc.styles.cell.iter().find(|c| c.name == name).and_then(|c| c.based_on.clone())
            } else {
                st.doc.styles.table.iter().find(|t| t.name == name).and_then(|t| t.based_on.clone())
            }
        });
        let drops_stroke = own.is_none() && base_gives_stroke(app, &d, cell, stored_base.as_deref());
        if !drops_stroke && let Some(s) = stroke_params(&d, own.as_ref(), stroke_key) {
            params[stroke_param] = s;
        }
        app.run(if cell { "style.cell.edit" } else { "style.table.edit" }, params)
    };
    if let Err(e) = &result {
        // Keep the dialog open with the reason (a taken name, a based-on loop).
        let mut d = d;
        d.fields.insert("status".into(), json!(e));
        d.announce_status = true;
        app.ui.dialog = Some(d);
    }
    result
}

#[cfg(test)]
mod tests {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable as _;
    use serde_json::json;

    use super::super::framework::style_forms::tests::{app_of, choose, click, dialog, journal, open, shows, type_into};

    fn cell_style(h: &super::super::framework::style_forms::tests::Window, name: &str) -> Option<designcraft_doc::CellStyle> {
        h.state().session.active().unwrap().doc.styles.cell.iter().find(|c| c.name == name).cloned()
    }

    #[test]
    fn every_table_style_dialog_has_a_framework_form() {
        for id in super::IDS {
            assert!(super::super::framework::form(id).is_some(), "{id} is registered with the host");
        }
    }

    #[test]
    fn cell_style_options_rename_and_rebase_in_one_edit_and_a_taken_name_keeps_the_dialog_open() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Shaded", "fill": "[Black]"})).unwrap();
        app.run("style.cell.create", json!({"name": "Other"})).unwrap();
        super::open_options(&mut app, true, "Shaded");
        let mut h = open(app);
        assert!(shows(&h, "Style Name:"));
        assert_eq!(dialog(&h).s("rename"), "Shaded", "the field starts at the style's name");

        type_into(&mut h, Role::TextInput, "Style Name:", "Other");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_some(), "a taken name keeps the dialog open");
        assert!(!dialog(&h).s("status").is_empty(), "and says why");
        assert!(cell_style(&h, "Shaded").is_some());

        type_into(&mut h, Role::TextInput, "Style Name:", "Dark");
        choose(&mut h, "Based On:", "Other");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert!(cell_style(&h, "Shaded").is_none());
        let dark = cell_style(&h, "Dark").expect("renamed");
        assert_eq!((dark.based_on.as_deref(), dark.fill.as_deref()), (Some("Other"), Some("[Black]")), "the settings it had stay");
        let edits = journal(&h, "style.cell.edit");
        assert_eq!(edits.last().unwrap()["rename"], "Dark");
    }

    #[test]
    fn table_style_options_set_the_cell_style_of_a_region() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Head"})).unwrap();
        app.run("style.table.create", json!({"name": "Data"})).unwrap();
        super::open_options(&mut app, false, "Data");
        let mut h = open(app);
        choose(&mut h, "Header:", "Head");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let styles = &h.state().session.active().unwrap().doc.styles;
        assert_eq!(styles.table.iter().find(|t| t.name == "Data").unwrap().header.as_deref(), Some("Head"));
    }

    #[test]
    fn a_region_on_same_as_body_shows_it_and_can_be_put_back_there() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Head"})).unwrap();
        app.run("style.table.create", json!({"name": "Data", "header": "Head"})).unwrap();
        let doc = std::sync::Arc::make_mut(&mut app.session.active_mut().unwrap().doc);
        doc.styles_mut().table.iter_mut().find(|t| t.name == "Data").unwrap().header_same_as_body = Some(true);
        super::open_options(&mut app, false, "Data");
        let mut h = open(app);
        let header = |h: &super::super::framework::style_forms::tests::Window| {
            h.state().session.active().unwrap().doc.styles.table.iter().find(|t| t.name == "Data").unwrap().header_same_as_body
        };
        let picked = |h: &super::super::framework::style_forms::tests::Window| h.get_by_role_and_label(Role::ComboBox, "Header:").value();
        assert_eq!(picked(&h).as_deref(), Some("Same as Body"), "the header takes the body's style, not the one it stores");
        choose(&mut h, "Header:", "Head");
        click(&mut h, Role::Button, "OK");
        assert_eq!(header(&h), Some(false), "a cell style of its own");

        super::open_options(h.state_mut(), false, "Data");
        h.run();
        choose(&mut h, "Header:", "Same as Body");
        click(&mut h, Role::Button, "OK");
        assert_eq!(header(&h), Some(true), "back on the body's style");
    }

    #[test]
    fn a_refusal_goes_when_the_user_changes_a_field() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Shaded"})).unwrap();
        app.run("style.cell.create", json!({"name": "Other"})).unwrap();
        super::open_options(&mut app, true, "Shaded");
        let mut h = open(app);
        type_into(&mut h, Role::TextInput, "Style Name:", "Other");
        click(&mut h, Role::Button, "OK");
        assert!(!dialog(&h).s("status").is_empty(), "refused, with the reason");
        type_into(&mut h, Role::TextInput, "Style Name:", "Fresh");
        assert!(dialog(&h).s("status").is_empty(), "the reason is gone once the name changed");
    }

    #[test]
    fn the_inset_fields_follow_the_based_on_chosen_in_the_dialog() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Tight", "insets": [1, 1, 1, 1]})).unwrap();
        app.run("style.cell.create", json!({"name": "Roomy", "insets": [9, 9, 9, 9]})).unwrap();
        app.run("style.cell.create", json!({"name": "Child", "basedOn": "Tight"})).unwrap();
        super::open_options(&mut app, true, "Child");
        let mut h = open(app);
        let top = |h: &super::super::framework::style_forms::tests::Window| h.get_by_role_and_label(Role::SpinButton, "Top").value();
        let before = top(&h);
        choose(&mut h, "Based On:", "Roomy");
        assert_ne!(top(&h), before, "the Top field shows what the chosen base gives");
    }

    #[test]
    fn deleting_a_cell_style_takes_the_chosen_replacement_and_cancel_deletes_nothing() {
        let setup = || {
            let mut app = app_of();
            app.run("style.cell.create", json!({"name": "Shaded"})).unwrap();
            app.run("style.cell.create", json!({"name": "Plain"})).unwrap();
            super::open_delete(&mut app, true, "Shaded");
            app
        };
        let mut h = open(setup());
        assert_eq!(dialog(&h).s("replaceWith"), designcraft_doc::NO_CELL_STYLE, "the default replacement");
        click(&mut h, Role::Button, "Cancel");
        assert!(cell_style(&h, "Shaded").is_some(), "Cancel deletes nothing");

        let mut h = open(setup());
        choose(&mut h, "Replace with:", "Plain");
        assert_eq!(dialog(&h).s("replaceWith"), "Plain");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert!(cell_style(&h, "Shaded").is_none());
        assert_eq!(journal(&h, "style.cell.delete"), [json!({"name": "Shaded", "replaceWith": "Plain"})]);
    }

    #[test]
    fn deleting_a_table_style_rebases_the_styles_based_on_it_onto_the_replacement() {
        let mut app = app_of();
        app.run("style.table.create", json!({"name": "Data"})).unwrap();
        app.run("style.table.create", json!({"name": "Ruled"})).unwrap();
        app.run("style.table.create", json!({"name": "Boxed", "basedOn": "Ruled"})).unwrap();
        super::open_delete(&mut app, false, "Ruled");
        let mut h = open(app);
        choose(&mut h, "Replace with:", "Data");
        click(&mut h, Role::Button, "OK");
        let styles = &h.state().session.active().unwrap().doc.styles;
        assert!(styles.table.iter().all(|t| t.name != "Ruled"));
        assert_eq!(styles.table.iter().find(|t| t.name == "Boxed").unwrap().based_on.as_deref(), Some("Data"));
    }

    #[test]
    fn a_cleared_style_name_is_refused_with_the_dialog_kept_open() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Shaded"})).unwrap();
        super::open_options(&mut app, true, "Shaded");
        let mut h = open(app);
        // The framework's text field cannot be emptied by typing here, so the draft is set as the field would.
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("rename".into(), json!("  "));
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_some(), "the dialog stays");
        assert!(!dialog(&h).s("status").is_empty(), "and says why");
        assert!(cell_style(&h, "Shaded").is_some(), "the style keeps its name");
    }

    #[test]
    fn editing_one_inset_side_sends_that_side_and_the_inherited_ones_stay() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Base", "insets": [6, 7, 8, 9]})).unwrap();
        app.run("style.cell.create", json!({"name": "Roomy", "basedOn": "Base"})).unwrap();
        super::open_options(&mut app, true, "Roomy");
        let mut h = open(app);
        type_into(&mut h, Role::SpinButton, "Top", "4");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let roomy = cell_style(&h, "Roomy").unwrap();
        assert_eq!(roomy.insets, None, "no full set of four is written");
        assert_eq!(roomy.inset_overrides, [Some(4.0), None, None, None]);
    }

    #[test]
    fn a_style_with_edges_set_one_by_one_keeps_them_when_another_setting_changes() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Edged"})).unwrap();
        let edge = designcraft_doc::CellStrokeAttrs { weight: Some(3.0), ..Default::default() };
        let doc = std::sync::Arc::make_mut(&mut app.session.active_mut().unwrap().doc);
        doc.styles_mut().cell.iter_mut().find(|c| c.name == "Edged").unwrap().strokes[1] = edge.clone();
        super::open_options(&mut app, true, "Edged");
        let mut h = open(app);
        assert!(shows(&h, "This style sets its edges one by one. They stay as they are."));
        click(&mut h, Role::Button, "OK");
        assert_eq!(cell_style(&h, "Edged").unwrap().strokes[1], edge);
    }

    #[test]
    fn a_style_that_inherits_its_stroke_offers_no_partial_stroke_edit() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Base", "stroke": {"weight": 2, "color": "[Paper]"}})).unwrap();
        app.run("style.cell.create", json!({"name": "Child", "basedOn": "Base"})).unwrap();
        super::open_options(&mut app, true, "Child");
        let mut h = open(app);
        assert!(shows(&h, "This style takes its stroke from the style it is based on. Change it there."));
        click(&mut h, Role::Button, "OK");
        assert!(cell_style(&h, "Child").unwrap().stroke.is_none(), "the child keeps inheriting");
    }

    #[test]
    fn a_stroke_typed_before_a_base_that_gives_one_is_chosen_is_dropped_on_ok() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Base", "stroke": {"weight": 2, "color": "[Paper]"}})).unwrap();
        app.run("style.cell.create", json!({"name": "Plain"})).unwrap();
        super::open_options(&mut app, true, "Plain");
        let mut h = open(app);
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("stroke".into(), json!({"weight": 5}));
        choose(&mut h, "Based On:", "Base");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none(), "OK is not refused");
        let plain = cell_style(&h, "Plain").unwrap();
        assert_eq!(plain.based_on.as_deref(), Some("Base"));
        assert!(plain.stroke.is_none(), "the typed stroke is dropped and the style inherits");
    }

    #[test]
    fn choosing_a_built_in_base_keeps_its_name_and_no_base_is_its_own_choice() {
        let mut app = app_of();
        app.run("style.table.edit", json!({"name": designcraft_doc::BASIC_TABLE, "spaceBefore": 7})).unwrap();
        app.run("style.table.create", json!({"name": "Data"})).unwrap();
        super::open_options(&mut app, false, "Data");
        let mut h = open(app);
        choose(&mut h, "Based On:", designcraft_doc::BASIC_TABLE);
        click(&mut h, Role::Button, "OK");
        let based = h.state().session.active().unwrap().doc.styles.table.iter().find(|t| t.name == "Data").unwrap().based_on.clone();
        assert_eq!(based.as_deref(), Some(designcraft_doc::BASIC_TABLE));

        // No Base Style is a different choice from the built-in one: it clears the base.
        super::open_options(h.state_mut(), false, "Data");
        h.run();
        choose(&mut h, "Based On:", "No Base Style");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let based = h.state().session.active().unwrap().doc.styles.table.iter().find(|t| t.name == "Data").unwrap().based_on.clone();
        assert_eq!(based, None);
    }

    #[test]
    fn a_dialog_does_not_edit_the_styles_of_another_document() {
        let mut app = app_of();
        app.run("style.cell.create", json!({"name": "Shaded"})).unwrap();
        super::open_options(&mut app, true, "Shaded");
        app.run("file.new", json!({})).unwrap();
        app.run("style.cell.create", json!({"name": "Shaded", "fill": "[Black]"})).unwrap();
        let mut h = open(app);
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("rename".into(), json!("Renamed"));
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_some(), "refused, the dialog stays");
        assert!(journal(&h, "style.cell.edit").is_empty(), "no command ran");
        assert!(cell_style(&h, "Shaded").is_some(), "the active document keeps its style");
    }

    #[test]
    fn the_built_in_styles_have_no_options_dialog() {
        let mut app = app_of();
        super::open_options(&mut app, true, designcraft_doc::NO_CELL_STYLE);
        super::open_options(&mut app, false, designcraft_doc::BASIC_TABLE);
        assert!(app.ui.dialog.is_none());
    }
}
