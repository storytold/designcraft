//! Insert Table, Convert Text to Table and Convert Table to Text on the framework's form components. Each form edits the
//! same `Dialog` draft the native bodies (`insert_table_dialog`, `convert_table_dialog`) edit, so OK runs the same
//! `table.insert`, `table.convertFromText` or `table.convertToText` with the same parameters. Also Table › Table
//! Options › Alternating Row Strokes, Alternating Column Strokes and Alternating Fills, which set the table's stroke and
//! fill patterns through `table.options`.

use craft_ui_panels::sections::GroupBox;
use craft_ui_widgets::choice::Checkbox;
use craft_ui_widgets::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft_ui_widgets::form::{Field, FieldGroup};
use craft_ui_widgets::layout_components::Stack;
use craft_ui_widgets::pickers::{ComboBox, Select};
use craft_ui_widgets::text::{NumberField, StepArrows};
use designcraft_doc::{AltStrokes, CellStroke};
use designcraft_engine::cmd::table::{MAX_BODY_ROWS, MAX_COLUMNS, MAX_HEADER_FOOTER_ROWS};
use egui::Ui;
use serde_json::{Map, Value, json};

use super::framework::Form;
use super::{Dialog, SEPARATORS, same_separators, table_style_field};
use crate::DesignApp;
use crate::panels::cell_stroke::framework as stroke;

/// Table › Insert Table.
pub(crate) const INSERT: Form = Form::new(insert_table);
/// Table › Convert Text to Table and Convert Table to Text.
pub(crate) const CONVERT: Form = Form::new(convert_table);
/// Table › Table Options › Alternating Fills.
pub(crate) const ALTERNATING_FILLS: Form = Form::new(alternating_fills);
/// The Alternating Fills dialog's id.
pub(crate) const ALTERNATING_FILLS_ID: &str = "alternatingFills";
/// Table › Table Options › Alternating Row Strokes and Alternating Column Strokes (one form; the draft's `axis`).
pub(crate) const ALTERNATING_STROKES: Form = Form::new(alternating_strokes);
/// The Alternating Row and Column Strokes dialog's id.
pub(crate) const ALTERNATING_STROKES_ID: &str = "alternatingStrokes";

/// The names of the document's table styles.
fn table_styles(app: &DesignApp) -> Vec<String> {
    app.session.active().map(|st| st.doc.styles.table.iter().map(|s| s.name.clone()).collect()).unwrap_or_default()
}

/// Table Dimensions (body rows and columns, then header and footer rows, within `table.insert`'s limits) and the Table
/// Style to apply.
fn insert_table(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &'static str| crate::i18n::tr(&lang, s).to_owned();
    let styles = table_styles(app);
    let dimensions = [
        ("bodyRows", format!("{}:", tr("Body Rows")), 1.0, MAX_BODY_ROWS),
        ("columns", format!("{}:", crate::i18n::tr_context(&lang, "Columns", "table")), 1.0, MAX_COLUMNS),
        ("headerRows", format!("{}:", tr("Header Rows")), 0.0, MAX_HEADER_FOOTER_ROWS),
        ("footerRows", format!("{}:", tr("Footer Rows")), 0.0, MAX_HEADER_FOOTER_ROWS),
    ];
    let style_label = format!("{}:", tr("Table Style"));
    Stack::new().id_salt("insert_table_form").fill_width().show(ui, |ui, _| {
        GroupBox::new(tr("Table Dimensions"), None).id_salt("insert_table_dimensions").show(ui, |ui, _| {
            FieldGroup::new(tr("Table Dimensions")).id_salt("insert_table_fields").show(ui, |ui, _| {
                for (key, label, min, max) in &dimensions {
                    Field::new(label.clone()).id_salt(("insert_table_field", *key)).show(ui, |ui, _| {
                        count_field(ui, d, key, label, *min, *max as f64);
                    });
                }
            });
        });
        Field::new(style_label.clone()).id_salt("insert_table_style_field").show(ui, |ui, _| {
            style_select(ui, d, &styles, &style_label);
        });
    });
    None
}

/// Column Separator and Row Separator, and, converting text to a table, Number of Columns (it applies only while both
/// separators are the same) and Table Style.
fn convert_table(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &'static str| format!("{}:", crate::i18n::tr(&lang, s));
    let to_table = d.id == "convertTextToTable";
    let styles = table_styles(app);
    let title = super::dialog_title(app, d);
    Stack::new().id_salt(("convert_table_form", to_table)).fill_width().show(ui, |ui, _| {
        FieldGroup::new(title.clone()).id_salt(("convert_table_fields", to_table)).show(ui, |ui, _| {
            for (key, text, salt) in
                [("columnSeparator", "Column Separator", "convert_column_separator"), ("rowSeparator", "Row Separator", "convert_row_separator")]
            {
                let label = tr(text);
                Field::new(label.clone()).id_salt(salt).show(ui, |ui, _| separator_field(ui, d, &lang, key, &label));
            }
            if !to_table {
                return;
            }
            // Read after the separators above, so the field follows an edit made in this pass.
            let same = same_separators(d);
            let columns = tr("Number of Columns");
            Field::new(columns.clone()).id_salt("convert_table_columns_field").enabled(same).show(ui, |ui, _| {
                count_field(ui, d, "columns", &columns, 1.0, MAX_COLUMNS as f64);
            });
            let style = tr("Table Style");
            Field::new(style.clone()).id_salt("convert_table_style_field").show(ui, |ui, _| style_select(ui, d, &styles, &style));
        });
    });
    None
}

/// A whole number in `key`, from `min` to `max`: what the field commits is rounded and stored as the native field
/// stored it.
fn count_field(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str, min: f64, max: f64) {
    let out = NumberField::new(label.to_owned(), Bind::given(d.n(key)))
        .id_salt(("table_count", key))
        .range(min..=max)
        .step(1.0)
        .step_arrows(StepArrows::Leading)
        .snap_typed(true)
        .fixed_decimals(0)
        .commit_decimals(0)
        .show(ui);
    let landed = out.edit.events.landed().copied().flatten().filter(|v| v.is_finite());
    if let Some(value) = landed
        && d.n(key) != Some(value.round())
    {
        d.fields.insert(key.into(), json!(value.round()));
    }
}

/// The Table Style choice: a style the document has, or [Basic Table] while none is chosen. A style that is gone (set
/// over the control channel) stays shown, so the command that refuses it can be read against the draft.
fn style_select(ui: &mut Ui, d: &mut Dialog, styles: &[String], label: &str) {
    let current = table_style_field(d).unwrap_or_else(|| designcraft_doc::BASIC_TABLE.to_string());
    let entries: Vec<Entry<String>> = styles.iter().map(|name| Entry::new(name.clone(), name.clone())).collect();
    let mut select = Select::new(label.to_owned(), Bind::given(current.clone()), &entries).id_salt("table_style_select");
    if !styles.contains(&current) {
        select = select.placeholder(current.clone());
    }
    let out = select.show(ui);
    let mut next = current.clone();
    for event in out.events {
        event.apply(&mut next);
    }
    if next != current {
        d.fields.insert("tableStyle".into(), json!(next));
    }
}

/// A separator field: type any characters, or pick Tab, Comma or Paragraph from the list. Stored as `tab`, `comma`,
/// `paragraph` or the typed text.
fn separator_field(ui: &mut Ui, d: &mut Dialog, lang: &str, key: &str, label: &str) {
    let name = |value: &str| SEPARATORS.iter().find(|(stored, _)| *stored == value).map(|(_, caption)| crate::i18n::tr(lang, caption).to_owned());
    let stored = d.s(key);
    let shown = name(&stored).unwrap_or_else(|| stored.clone());
    let options: Vec<Entry<String>> = SEPARATORS
        .iter()
        .map(|(_, caption)| {
            let text = crate::i18n::tr(lang, caption).to_owned();
            Entry::new(text.clone(), text)
        })
        .collect();
    let out = ComboBox::new(label.to_owned(), Bind::given(shown.clone()), &options).id_salt(("convert_separator", key)).show(ui);
    let mut next = shown.clone();
    for event in out.edit.events {
        event.apply(&mut next);
    }
    if next != shown {
        let value =
            SEPARATORS.iter().find(|(_, caption)| crate::i18n::tr(lang, caption) == next).map_or(next.clone(), |(stored, _)| (*stored).to_string());
        d.fields.insert(key.into(), json!(value));
    }
}

/// One direction of Alternating Fills: the draft keys of its pattern and of whether it is on, its `table.options`
/// parameter, and its labels.
struct FillAxis {
    pattern: &'static str,
    on: &'static str,
    /// The draft key that keeps Custom shown once the user picked it.
    custom: &'static str,
    option: &'static str,
    title: &'static str,
    /// The Alternating Pattern select's label.
    switch: &'static str,
    first: &'static str,
    next: &'static str,
    skip_first: &'static str,
    skip_last: &'static str,
    columns: bool,
}

const FILL_AXES: [FillAxis; 2] = [
    FillAxis {
        pattern: "rows",
        on: "rowsOn",
        custom: "rowsCustom",
        option: "altRows",
        title: "Rows",
        switch: "Alternating Row Fills",
        first: "First Rows",
        next: "Next Rows",
        skip_first: "Skip First Rows",
        skip_last: "Skip Last Rows",
        columns: false,
    },
    FillAxis {
        pattern: "cols",
        on: "colsOn",
        custom: "colsCustom",
        option: "altCols",
        title: "Columns",
        switch: "Alternating Column Fills",
        first: "First Columns",
        next: "Next Columns",
        skip_first: "Skip First Columns",
        skip_last: "Skip Last Columns",
        columns: true,
    },
];

/// The largest count a pattern field takes: the rows or columns in a run, or skipped at either end.
const MAX_FILL_COUNT: f64 = 9999.0;

/// The pattern a direction starts with when it is switched on: one row or column of 10% black, then one unfilled.
fn default_fill_pattern() -> Value {
    json!({"first": 1, "firstColor": "[Black]", "firstTint": 0.1, "next": 1, "nextColor": "[None]", "nextTint": 1.0, "skipFirst": 0, "skipLast": 0})
}

/// Alternating Pattern choices that are not a run count: the pattern off, and counts as typed.
const PRESET_NONE: &str = "none";
const PRESET_CUSTOM: &str = "custom";

/// The Alternating Pattern choices for rows, or for columns: None, runs of 1, 2 and 3 (stored as the count), Custom.
fn preset_entries(lang: &str, columns: bool) -> Vec<Entry<String>> {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let presets = if columns {
        ["Every Other Column", "Two Columns at a Time", "Three Columns at a Time"]
    } else {
        ["Every Other Row", "Two Rows at a Time", "Three Rows at a Time"]
    };
    let mut entries = vec![Entry::new(PRESET_NONE.to_owned(), tr("None"))];
    entries.extend(presets.into_iter().zip(1u32..).map(|(caption, n)| Entry::new(n.to_string(), tr(caption))));
    entries.push(Entry::new(PRESET_CUSTOM.to_owned(), tr("Custom")));
    entries
}

/// The choice a pattern shows: None while it is off, Custom while the user picked Custom, a preset while both runs
/// have that preset's count, else Custom.
fn shown_preset(on: bool, custom: bool, pattern: &Map<String, Value>) -> String {
    if !on {
        return PRESET_NONE.into();
    }
    if custom {
        return PRESET_CUSTOM.into();
    }
    let count = |key: &str| pattern.get(key).and_then(Value::as_u64);
    match (count("first"), count("next")) {
        (Some(first), Some(next)) if first == next && (1..=3).contains(&first) => first.to_string(),
        _ => PRESET_CUSTOM.into(),
    }
}

/// The Alternating Pattern select. A preset switches the pattern on and sets both runs to its count, keeping colours
/// and strokes; Custom switches it on with the counts as they are and keeps showing Custom (`custom`, kept in the
/// draft beside the pattern) until another choice; None switches it off. Returns whether the pattern is on and whether
/// it shows Custom by the user's pick after this pass.
fn preset_select(
    ui: &mut Ui,
    label: &str,
    salt: (&str, &str),
    entries: &[Entry<String>],
    (on, custom): (bool, bool),
    pattern: &mut Map<String, Value>,
) -> (bool, bool) {
    let shown = shown_preset(on, custom, pattern);
    let out = Select::new(label.to_owned(), Bind::given(shown), entries).id_salt(("alternating_pattern", salt.0, salt.1)).show(ui);
    // A pick of the choice already shown still counts: picking Custom over counts that read as Custom keeps it.
    let Some(next) = out.events.committed() else {
        return (on, custom);
    };
    match next.as_str() {
        PRESET_NONE => (false, false),
        PRESET_CUSTOM => (true, true),
        count => {
            if let Ok(n) = count.parse::<u64>() {
                pattern.insert("first".into(), json!(n));
                pattern.insert("next".into(), json!(n));
            }
            (true, false)
        }
    }
}

/// Preserve Local Formatting, kept in the draft's `preserveLocal` (unchecked when the dialog opens).
fn preserve_local_check(ui: &mut Ui, d: &mut Dialog, label: &str, salt: &str) {
    let on = d.b("preserveLocal");
    let out = Checkbox::new(Bind::given(on)).label(label.to_owned()).id_salt(("preserve_local", salt)).show(ui);
    let mut next = on;
    for event in out.events {
        event.apply(&mut next);
    }
    if next != on {
        d.fields.insert("preserveLocal".into(), json!(next));
    }
}

/// The parts of a Table Options dialog's draft that name its table and document: the table `table.get` read, and the
/// document as the dialog opened (so OK edits that table and refuses once the document has changed).
fn table_options_draft(
    app: &mut DesignApp,
    table: &Value,
    fields: &mut Map<String, Value>,
) -> Result<std::sync::Arc<designcraft_doc::Document>, String> {
    // A previewing dialog's interaction would otherwise stay open, and OK's edit would get no undo step.
    super::end_open_dialog_preview(app);
    let st = app.session.active().ok_or("no document open")?;
    fields.insert("story".into(), table["story"].clone());
    fields.insert("table".into(), table["table"].clone());
    fields.insert("document".into(), json!({"uid": st.uid, "epoch": st.identity_epoch}));
    fields.insert("preserveLocal".into(), json!(false));
    Ok(st.doc.clone())
}

/// Send the patterns in `params` to the dialog's table as one `table.options`, with `preserveLocal: false` when one of
/// them is set and Preserve Local Formatting is unchecked. An empty `params` sends nothing. Refuses once the document the dialog opened in has changed.
fn apply_table_options(app: &mut DesignApp, d: &Dialog, title: &str, mut params: Map<String, Value>) -> Result<Value, String> {
    // The saved table id may name another table once the document has changed (undo restores the id counter).
    match super::dialog_document(app, d) {
        super::DialogDocument::Ready => {}
        super::DialogDocument::Inactive => return Err(format!("{title}: the document the dialog opened in is not the active document")),
        super::DialogDocument::Changed => return Err(format!("{title}: the document changed while the dialog was open")),
        super::DialogDocument::Gone => return Err(format!("{title}: the document the dialog opened in was closed or reverted")),
    }
    if params.is_empty() {
        return Ok(Value::Null);
    }
    if !d.b("preserveLocal") && params.values().any(|v| !v.is_null()) {
        params.insert("preserveLocal".into(), json!(false));
    }
    for key in ["story", "table"] {
        params.insert(key.into(), d.fields.get(key).cloned().unwrap_or(Value::Null));
    }
    app.run("table.options", Value::Object(params))
}

/// OK in a Table Options dialog: Alternating Row or Column Strokes, or Alternating Fills.
pub(crate) fn confirm_table_options(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    if d.id == ALTERNATING_STROKES_ID { confirm_alternating_strokes(app, d) } else { confirm_alternating_fills(app, d) }
}

/// Table › Table Options › Alternating Fills… for the table at the selection. The draft holds each direction's pattern
/// (the table's own, or the default pattern while it has none) and whether it is on; `seed` holds the table's values,
/// so OK changes only what was edited.
pub(crate) fn open_alternating_fills(app: &mut DesignApp) -> Result<Value, String> {
    // Read the table first: when there is none, the open dialog keeps its preview.
    let table = app.session.execute("table.get", &json!({"cells": false})).map_err(|e| e.to_string())?;
    let mut fields = Map::new();
    let contents = table_options_draft(app, &table, &mut fields)?;
    let mut seed = Map::new();
    for axis in &FILL_AXES {
        let current = table["options"][axis.option].clone();
        fields.insert(axis.on.into(), json!(!current.is_null()));
        fields.insert(axis.pattern.into(), if current.is_null() { default_fill_pattern() } else { current.clone() });
        seed.insert(axis.option.into(), current);
    }
    fields.insert("seed".into(), Value::Object(seed));
    let mut d = super::Dialog::new(ALTERNATING_FILLS_ID, Value::Object(fields));
    d.contents = Some(contents);
    app.ui.dialog = Some(d);
    Ok(Value::Null)
}

/// Apply the Alternating Fills directions that differ from the table's, as one `table.options`. With Preserve Local
/// Formatting unchecked, every direction that is on is sent, changed or not, so OK clears the cells formatted since.
pub(crate) fn confirm_alternating_fills(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    let seed = d.fields.get("seed").cloned().unwrap_or(Value::Null);
    let replace = !d.b("preserveLocal");
    let mut params = Map::new();
    for axis in &FILL_AXES {
        let value = if d.b(axis.on) { d.fields.get(axis.pattern).cloned().unwrap_or(Value::Null) } else { Value::Null };
        if seed[axis.option] != value || (replace && !value.is_null()) {
            params.insert(axis.option.into(), value);
        }
    }
    apply_table_options(app, d, "Alternating Fills", params)
}

/// Rows, then Columns: each an Alternating Pattern select and its pattern (the first run's count, colour and tint, the
/// next run's, and the rows or columns skipped at the start and end), the pattern disabled while it is None; then
/// Preserve Local Formatting.
fn alternating_fills(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &'static str| crate::i18n::tr(&lang, s).to_owned();
    Stack::new().id_salt("alternating_fills_form").fill_width().show(ui, |ui, _| {
        for axis in &FILL_AXES {
            GroupBox::new(tr(axis.title), None).id_salt(("alternating_fills", axis.pattern)).show(ui, |ui, _| {
                let on = d.b(axis.on);
                let mut pattern = d.fields.get(axis.pattern).and_then(Value::as_object).cloned().unwrap_or_default();
                let before = pattern.clone();
                let entries = preset_entries(&lang, axis.columns);
                let label = tr(axis.switch);
                let custom = d.b(axis.custom);
                let (mut next, mut next_custom) = (on, custom);
                Field::new(label.clone()).id_salt(("alternating_fills_pattern", axis.pattern)).show(ui, |ui, _| {
                    (next, next_custom) = preset_select(ui, &label, ("fills", axis.pattern), &entries, (on, custom), &mut pattern);
                });
                if next != on {
                    d.fields.insert(axis.on.into(), json!(next));
                }
                if next_custom != custom {
                    d.fields.insert(axis.custom.into(), json!(next_custom));
                }
                FieldGroup::new(tr(axis.switch)).id_salt(("alternating_fills_fields", axis.pattern)).enabled(next).show(ui, |ui, _| {
                    for (run, label, min) in [("first", axis.first, 1.0), ("next", axis.next, 0.0)] {
                        Field::new(tr(label)).id_salt(("alternating_fills_count", axis.pattern, run)).show(ui, |ui, _| {
                            pattern_count(ui, &mut pattern, (axis.pattern, run), &tr(label), min);
                        });
                        let (color, tint) = if run == "first" { ("firstColor", "firstTint") } else { ("nextColor", "nextTint") };
                        Field::new(tr("Color")).id_salt(("alternating_fills_color", axis.pattern, run)).show(ui, |ui, _| {
                            let current = pattern.get(color).and_then(Value::as_str).map(str::to_owned);
                            let id = format!("alternating_fills_{}_{run}", axis.pattern);
                            if let Some(name) = stroke::swatch_select(app, ui, &id, &tr("Color"), current.as_deref()) {
                                pattern.insert(color.into(), json!(name));
                            }
                        });
                        Field::new(tr("Tint")).id_salt(("alternating_fills_tint", axis.pattern, run)).show(ui, |ui, _| {
                            let id = format!("alternating_fills_{}_{run}", axis.pattern);
                            if let Some(t) = stroke::percent_field(ui, &id, &tr("Tint"), pattern.get(tint).and_then(Value::as_f64)) {
                                pattern.insert(tint.into(), json!(t / 100.0));
                            }
                        });
                    }
                    for (key, label) in [("skipFirst", axis.skip_first), ("skipLast", axis.skip_last)] {
                        Field::new(tr(label)).id_salt(("alternating_fills_count", axis.pattern, key)).show(ui, |ui, _| {
                            pattern_count(ui, &mut pattern, (axis.pattern, key), &tr(label), 0.0);
                        });
                    }
                });
                if pattern != before {
                    d.fields.insert(axis.pattern.into(), Value::Object(pattern));
                }
            });
        }
        preserve_local_check(ui, d, &tr("Preserve Local Formatting"), "alternating_fills");
    });
    None
}

/// One direction of Alternating Strokes: the axis the opening command names, its `table.options` parameter and its
/// labels.
struct StrokeAxis {
    key: &'static str,
    option: &'static str,
    title: &'static str,
    count: &'static str,
    columns: bool,
}

const STROKE_AXES: [StrokeAxis; 2] = [
    StrokeAxis { key: "rows", option: "rowStrokes", title: "Alternating Row Strokes", count: "Rows", columns: false },
    StrokeAxis { key: "columns", option: "columnStrokes", title: "Alternating Column Strokes", count: "Columns", columns: true },
];

/// The draft's axis (rows when it names none).
fn stroke_axis(d: &Dialog) -> &'static StrokeAxis {
    let key = d.s("axis");
    STROKE_AXES.iter().find(|axis| axis.key == key).unwrap_or(&STROKE_AXES[0])
}

/// The pattern a direction starts with when it is switched on: one 1 pt solid black line, then one 0.25 pt line.
fn default_stroke_pattern() -> AltStrokes {
    AltStrokes { first: 1, next: 1, ..AltStrokes::default() }
}

/// A stroke as `table.options` takes it and `stroke_fields` shows it.
fn stroke_param(s: &CellStroke) -> Value {
    json!({
        "weight": s.weight, "type": s.kind, "color": s.color, "tint": s.tint, "gapColor": s.gap_color, "gapTint": s.gap_tint,
        "overprint": s.overprint, "gapOverprint": s.gap_overprint,
    })
}

/// A stroke pattern as `table.options` takes it.
fn stroke_pattern_param(p: &AltStrokes) -> Value {
    json!({
        "first": p.first, "next": p.next, "firstStroke": stroke_param(&p.first_stroke), "nextStroke": stroke_param(&p.next_stroke),
        "skipFirst": p.skip_first, "skipLast": p.skip_last,
    })
}

/// A Type choice as the table stores it, `{"kind": …}`, so choosing the type a stroke has is no change. `"dashed"`
/// stays a name: it asks for dashes scaled to the weight.
fn stroke_type_param(value: Value) -> Value {
    match value.as_str() {
        Some(name) if name != "dashed" => json!({"kind": name}),
        _ => value,
    }
}

/// Table › Table Options › Alternating Row Strokes… (`axis` "rows") or Alternating Column Strokes… ("columns") for the
/// table at the selection. The draft holds the pattern (the table's own, or the default pattern while it has none) and
/// whether it is on; `seed` holds the table's pattern, so OK sends it only when it was edited.
pub(crate) fn open_alternating_strokes(app: &mut DesignApp, axis: &str) -> Result<Value, String> {
    let axis = STROKE_AXES.iter().find(|a| a.key == axis).ok_or_else(|| format!("unknown axis `{axis}`; use rows or columns"))?;
    // Read the table first: when there is none, the open dialog keeps its preview.
    let table = app.session.execute("table.get", &json!({"cells": false})).map_err(|e| e.to_string())?;
    let current = table["options"][axis.option].clone();
    let pattern: Option<AltStrokes> = if current.is_null() { None } else { Some(serde_json::from_value(current).map_err(|e| e.to_string())?) };
    let mut fields = Map::new();
    let contents = table_options_draft(app, &table, &mut fields)?;
    fields.insert("axis".into(), json!(axis.key));
    fields.insert("on".into(), json!(pattern.is_some()));
    fields.insert("seed".into(), pattern.as_ref().map_or(Value::Null, stroke_pattern_param));
    fields.insert("pattern".into(), stroke_pattern_param(&pattern.unwrap_or_else(default_stroke_pattern)));
    let mut d = super::Dialog::new(ALTERNATING_STROKES_ID, Value::Object(fields));
    d.contents = Some(contents);
    app.ui.dialog = Some(d);
    Ok(Value::Null)
}

/// Apply the stroke pattern when it differs from the table's, as one `table.options`. With Preserve Local Formatting
/// unchecked, a pattern that is on is sent, changed or not, so OK clears the cells formatted since.
fn confirm_alternating_strokes(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    let axis = stroke_axis(d);
    let value = if d.b("on") { d.fields.get("pattern").cloned().unwrap_or(Value::Null) } else { Value::Null };
    let replace = !d.b("preserveLocal");
    let mut params = Map::new();
    if d.fields.get("seed").unwrap_or(&Value::Null) != &value || (replace && !value.is_null()) {
        params.insert(axis.option.into(), value);
    }
    apply_table_options(app, d, axis.title, params)
}

/// Alternating Pattern; the First and Next runs, each its count of rows or columns and its stroke; Skip First and Skip
/// Last; Preserve Local Formatting. The runs and skips are disabled while the pattern is None.
fn alternating_strokes(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &'static str| crate::i18n::tr(&lang, s).to_owned();
    let axis = stroke_axis(d);
    let on = d.b("on");
    let mut pattern = d.fields.get("pattern").and_then(Value::as_object).cloned().unwrap_or_default();
    let before = pattern.clone();
    let entries = preset_entries(&lang, axis.columns);
    let salt = format!("strokes_{}", axis.key);
    let custom = d.b("custom");
    let (mut next_on, mut next_custom) = (on, custom);
    Stack::new().id_salt(("alternating_strokes_form", axis.key)).fill_width().show(ui, |ui, _| {
        let label = tr("Alternating Pattern");
        Field::new(label.clone()).id_salt(("alternating_strokes_pattern", axis.key)).show(ui, |ui, _| {
            (next_on, next_custom) = preset_select(ui, &label, ("strokes", axis.key), &entries, (on, custom), &mut pattern);
        });
        for (run, title, stroke_key, min) in [("first", "First", "firstStroke", 1.0), ("next", "Next", "nextStroke", 0.0)] {
            GroupBox::new(tr(title), None).id_salt(("alternating_strokes_run", axis.key, run)).show(ui, |ui, _| {
                let count = tr(axis.count);
                Field::new(count.clone()).id_salt(("alternating_strokes_count", axis.key, run)).enabled(next_on).show(ui, |ui, _| {
                    pattern_count(ui, &mut pattern, (salt.as_str(), run), &count, min);
                });
                let current = pattern.get(stroke_key).cloned().unwrap_or(Value::Null);
                let id = format!("alternating_strokes_{}_{run}", axis.key);
                if let Some((key, value)) = stroke::table_stroke_fields(app, ui, &id, &current, next_on) {
                    let mut edited = current.as_object().cloned().unwrap_or_default();
                    edited.insert(key.into(), if key == "type" { stroke_type_param(value) } else { value });
                    pattern.insert(stroke_key.into(), Value::Object(edited));
                }
            });
        }
        for (key, label) in [("skipFirst", "Skip First"), ("skipLast", "Skip Last")] {
            let label = tr(label);
            Field::new(label.clone()).id_salt(("alternating_strokes_count", axis.key, key)).enabled(next_on).show(ui, |ui, _| {
                pattern_count(ui, &mut pattern, (salt.as_str(), key), &label, 0.0);
            });
        }
        preserve_local_check(ui, d, &tr("Preserve Local Formatting"), &salt);
    });
    if next_on != on {
        d.fields.insert("on".into(), json!(next_on));
    }
    if next_custom != custom {
        d.fields.insert("custom".into(), json!(next_custom));
    }
    if pattern != before {
        d.fields.insert("pattern".into(), Value::Object(pattern));
    }
    None
}

/// A whole number in the pattern's `key.1`, from `min` to [`MAX_FILL_COUNT`].
fn pattern_count(ui: &mut Ui, pattern: &mut Map<String, Value>, key: (&str, &'static str), label: &str, min: f64) {
    let shown = pattern.get(key.1).and_then(Value::as_f64);
    let out = NumberField::new(label.to_owned(), Bind::given(shown))
        .id_salt(("alternating_fills_number", key.0, key.1))
        .range(min..=MAX_FILL_COUNT)
        .step(1.0)
        .step_arrows(StepArrows::Leading)
        .snap_typed(true)
        .fixed_decimals(0)
        .commit_decimals(0)
        .show(ui);
    let landed = out.edit.events.landed().copied().flatten().filter(|v| v.is_finite());
    if let Some(value) = landed
        && shown != Some(value.round())
    {
        pattern.insert(key.1.into(), json!(value.round() as u64));
    }
}

#[cfg(test)]
mod tests {
    use super::super::table_layout_kit as kit;
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;
    use serde_json::Value;

    /// A document with a text frame whose caret is ready for Insert Table.
    fn frame_app() -> DesignApp {
        let mut app = kit::app(1, false);
        app.run("style.table.create", json!({"name": "Grid"})).unwrap();
        app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text"})).unwrap();
        app
    }

    /// A text frame holding four paragraphs, all selected, and its story.
    fn text_app() -> (DesignApp, u64) {
        let mut app = kit::app(1, false);
        let text = "Name:\nAddress:\nCity:\nState:";
        let story = app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text", "text": text})).unwrap()["story"].clone();
        app.run("text.select", json!({"story": story, "anchor": 0, "focus": text.len()})).unwrap();
        (app, story.as_u64().unwrap())
    }

    fn table_counts(h: &mut egui_kittest::Harness<'_, DesignApp>) -> (usize, usize) {
        let table = h.state_mut().run("table.get", json!({})).unwrap();
        let len = |key: &str| table[key].as_array().map_or(0, Vec::len);
        (len("rows"), len("columns"))
    }

    /// Guards the Insert Table port: every field of the framework form lands in the draft, and only OK runs
    /// `table.insert`, once, with the parameters the native form gave it, as one undo step.
    #[test]
    fn insert_table_form_edits_the_draft_and_ok_inserts_the_table_once() {
        let mut app = frame_app();
        app.run("app.insertTableDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        let undo = kit::undo_steps(&h);
        kit::type_and_commit(&mut h, "Body Rows:", 0, "6");
        kit::type_and_commit(&mut h, "Columns:", 0, "3");
        kit::type_and_commit(&mut h, "Header Rows:", 0, "1");
        kit::pick(&mut h, "Table Style:", "Grid");
        let d = kit::draft(&h);
        assert_eq!((d.n("bodyRows"), d.n("columns"), d.n("headerRows"), d.n("footerRows")), (Some(6.0), Some(3.0), Some(1.0), Some(0.0)));
        assert_eq!(d.s("tableStyle"), "Grid");
        assert!(kit::journal(&h, "table.insert").is_empty(), "the fields only edit the draft");
        assert_eq!(kit::undo_steps(&h), undo);
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(
            kit::journal(&h, "table.insert"),
            vec![("table.insert".to_owned(), json!({"rows": 6, "cols": 3, "headerRows": 1, "footerRows": 0, "tableStyle": "Grid"}))]
        );
        assert_eq!(table_counts(&mut h), (7, 3), "six body rows and a header row");
        assert_eq!(kit::undo_steps(&h), undo + 1);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert!(h.state_mut().run("table.get", json!({})).is_err(), "one undo takes the table away");
    }

    /// Guards Cancel on the Insert Table port: nothing is inserted and nothing is left in the history.
    #[test]
    fn insert_table_form_cancel_inserts_nothing() {
        let mut app = frame_app();
        app.run("app.insertTableDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        let before = h.state().session.doc().unwrap().doc.clone();
        let undo = kit::undo_steps(&h);
        kit::type_and_commit(&mut h, "Body Rows:", 0, "9");
        kit::click(&mut h, &[Role::Button], "Cancel", 0);
        assert!(h.state().ui.dialog.is_none());
        assert!(kit::journal(&h, "table.insert").is_empty());
        assert_eq!(h.state().session.doc().unwrap().doc, before);
        assert_eq!(kit::undo_steps(&h), undo);
    }

    /// Guards Convert Text to Table: Number of Columns follows the separators as the native form did (dim until both are
    /// the same, which a typed name and a typed character both are), and OK runs `table.convertFromText` with them.
    #[test]
    fn convert_text_to_table_form_applies_number_of_columns_only_for_equal_separators() {
        let (mut app, _) = text_app();
        app.run("app.convertTextToTableDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        assert!(kit::disabled(&h, &[Role::SpinButton], "Number of Columns:", 0), "tab and paragraph differ");
        kit::type_and_commit(&mut h, "Column Separator:", 0, ",");
        kit::type_and_commit(&mut h, "Row Separator:", 0, "Comma");
        let d = kit::draft(&h);
        assert_eq!((d.s("columnSeparator"), d.s("rowSeparator")), (",".to_owned(), "comma".to_owned()), "a typed name is the stored one");
        assert!(!kit::disabled(&h, &[Role::SpinButton], "Number of Columns:", 0), "a comma and Comma are the same separator");
        kit::type_and_commit(&mut h, "Column Separator:", 0, "Paragraph");
        kit::type_and_commit(&mut h, "Row Separator:", 0, "Paragraph");
        kit::type_and_commit(&mut h, "Number of Columns:", 0, "2");
        assert!(kit::journal(&h, "table.convertFromText").is_empty());
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let commands = kit::journal(&h, "table.convertFromText");
        assert_eq!(commands.len(), 1);
        let params = &commands[0].1;
        assert_eq!(
            (&params["columnSeparator"], &params["rowSeparator"], &params["tableStyle"]),
            (&json!("paragraph"), &json!("paragraph"), &Value::Null)
        );
        assert_eq!(params["columns"].as_f64(), Some(2.0));
        assert_eq!(table_counts(&mut h), (2, 2));
    }

    /// Guards Convert Table to Text: it has only the two separators, and OK gives the table back as text with them.
    #[test]
    fn convert_table_to_text_form_runs_with_the_typed_separators() {
        let (mut app, story) = text_app();
        app.run("table.convertFromText", json!({"columnSeparator": "paragraph", "rowSeparator": "paragraph", "columns": 2, "tableStyle": null}))
            .unwrap();
        app.run("app.convertTableToTextDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        assert!(h.query_by_label("Number of Columns:").is_none(), "no column count when converting to text");
        kit::type_and_commit(&mut h, "Column Separator:", 0, ", ");
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(
            kit::journal(&h, "table.convertToText"),
            vec![("table.convertToText".to_owned(), json!({"columnSeparator": ", ", "rowSeparator": "paragraph"}))]
        );
        let text = h.state().session.active().unwrap().doc.story(designcraft_doc::StoryId(story)).unwrap().text.clone();
        assert_eq!(text.trim_end(), "Name:, Address:\nCity:, State:");
    }

    /// Guards Alternating Fills: the form starts from the table's row pattern, edits only the draft, and OK applies the
    /// edited row pattern and the column pattern a preset switched on to that table as one undo step.
    #[test]
    fn alternating_fills_form_applies_the_edited_patterns_on_ok() {
        let mut app = kit::app(1, false);
        app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
        app.run("table.insert", json!({"rows": 6, "cols": 3})).unwrap();
        app.run("table.options", json!({"altRows": {"first": 1, "firstColor": "[Black]", "next": 1, "nextColor": "[None]"}})).unwrap();
        app.run("app.alternatingFillsDialog", json!({})).unwrap();
        let mut h = kit::harness_sized(app, egui::vec2(1200.0, 1600.0));
        kit::steps(&mut h, 3);
        assert!(kit::draft(&h).b("rowsOn") && !kit::draft(&h).b("colsOn"), "the table fills rows only");
        assert!(kit::disabled(&h, kit::FIELD, "First Columns", 0), "an unused direction's pattern is disabled");
        let undo = kit::undo_steps(&h);
        let before = kit::journal(&h, "table.options").len();
        kit::type_and_commit(&mut h, "First Rows", 0, "2");
        kit::type_and_commit(&mut h, "Skip First Rows", 0, "1");
        kit::pick(&mut h, "Alternating Column Fills", "Every Other Column");
        kit::steps(&mut h, 2);
        // Colour pickers in order: rows first and next, then columns first and next.
        kit::pick_named_like(&mut h, "Color", 2, "[Paper]");
        kit::steps(&mut h, 2);
        assert_eq!(kit::journal(&h, "table.options").len(), before, "the fields only edit the draft");
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let options = h.state_mut().run("table.get", json!({"cells": false})).unwrap()["options"].clone();
        assert_eq!((options["altRows"]["first"].as_u64(), options["altRows"]["skipFirst"].as_u64()), (Some(2), Some(1)), "{options}");
        assert_eq!(options["altRows"]["firstColor"], "[Black]", "untouched fields keep the table's values");
        assert_eq!(options["altCols"]["firstColor"], "[Paper]", "{options}");
        assert_eq!(kit::undo_steps(&h), undo + 1, "one OK is one undo step");
    }

    /// Alternating Fills names its table by id, and undo can give that id to another table: once the document has
    /// changed, OK refuses and edits nothing.
    #[test]
    fn alternating_fills_refuses_once_the_document_changed() {
        let mut app = kit::app(1, false);
        app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
        app.run("table.insert", json!({"rows": 4, "cols": 2})).unwrap();
        app.run("app.alternatingFillsDialog", json!({})).unwrap();
        let mut h = kit::harness_sized(app, egui::vec2(1200.0, 1600.0));
        kit::steps(&mut h, 3);
        kit::pick(&mut h, "Alternating Row Fills", "Every Other Row");
        kit::steps(&mut h, 2);
        h.state_mut().run("table.options", json!({"headerRows": 1})).unwrap();
        let before = kit::journal(&h, "table.options").len();
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none(), "a dialog whose document changed closes");
        assert_eq!(kit::journal(&h, "table.options").len(), before, "nothing is applied");
        assert!(h.state_mut().run("table.get", json!({"cells": false})).unwrap()["options"]["altRows"].is_null());
    }
}
