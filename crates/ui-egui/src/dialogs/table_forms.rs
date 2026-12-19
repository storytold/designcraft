//! Insert Table, Convert Text to Table and Convert Table to Text on the framework's form components. Each form edits the
//! same `Dialog` draft the native bodies (`insert_table_dialog`, `convert_table_dialog`) edit, so OK runs the same
//! `table.insert`, `table.convertFromText` or `table.convertToText` with the same parameters. Also Table › Table
//! Options › Alternating Fills, which sets the table's row and column fill patterns through `table.options`.

use craft_ui_panels::sections::GroupBox;
use craft_ui_widgets::choice::Checkbox;
use craft_ui_widgets::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft_ui_widgets::form::{Field, FieldGroup};
use craft_ui_widgets::layout_components::Stack;
use craft_ui_widgets::pickers::{ComboBox, Select};
use craft_ui_widgets::text::{NumberField, StepArrows};
use designcraft_engine::cmd::table::{MAX_BODY_ROWS, MAX_COLUMNS, MAX_HEADER_FOOTER_ROWS};
use egui::Ui;
use serde_json::{Map, Value, json};

use super::framework::Form;
use super::{Dialog, SEPARATORS, same_separators, table_style_field};
use crate::DesignApp;
use crate::panels::cell_stroke::framework as stroke;

/// Table › Insert Table and Table › Create Table.
pub(crate) const INSERT: Form = Form::new(insert_table);
/// Table › Convert Text to Table and Convert Table to Text.
pub(crate) const CONVERT: Form = Form::new(convert_table);
/// Table › Table Options › Alternating Fills.
pub(crate) const ALTERNATING_FILLS: Form = Form::new(alternating_fills);
/// The Alternating Fills dialog's id.
pub(crate) const ALTERNATING_FILLS_ID: &str = "alternatingFills";

/// The names of the document's table styles.
fn table_styles(app: &DesignApp) -> Vec<String> {
    app.session.active().map(|st| st.doc.styles.table.iter().map(|s| s.name.clone()).collect()).unwrap_or_default()
}

/// Table Dimensions (body rows and columns, then header and footer rows, within `table.insert`'s limits, then header
/// columns and their side) and the Table Style to apply. The same form is Insert Table at a text caret and Create Table
/// without one (the draft's `create` flag), where OK arms the table cursor instead of inserting.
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
    let header_cols_label = format!("{}:", tr("Header Columns"));
    let side_label = format!("{}:", tr("Position"));
    let sides = super::frame_forms::captioned(&lang, &[("left", "Left"), ("right", "Right")]);
    Stack::new().id_salt("insert_table_form").fill_width().show(ui, |ui, _| {
        GroupBox::new(tr("Table Dimensions"), None).id_salt("insert_table_dimensions").show(ui, |ui, _| {
            FieldGroup::new(tr("Table Dimensions")).id_salt("insert_table_fields").show(ui, |ui, _| {
                for (key, label, min, max) in &dimensions {
                    Field::new(label.clone()).id_salt(("insert_table_field", *key)).show(ui, |ui, _| {
                        count_field(ui, d, key, label, *min, *max as f64);
                    });
                }
                // Up to one fewer than the columns: one column always stays a body column. Read after the
                // Columns field above, so the limit follows an edit made in this pass.
                let most = (d.n("columns").unwrap_or(1.0) - 1.0).max(0.0);
                Field::new(header_cols_label.clone()).id_salt(("insert_table_field", "headerColumns")).enabled(most > 0.0).show(ui, |ui, _| {
                    count_field(ui, d, "headerColumns", &header_cols_label, 0.0, most);
                });
                let any = d.n("headerColumns").is_some_and(|n| n >= 1.0) && most > 0.0;
                Field::new(side_label.clone()).id_salt(("insert_table_field", "headerColumnsSide")).enabled(any).show(ui, |ui, _| {
                    super::frame_forms::select(ui, d, "headerColumnsSide", &side_label, &sides, any);
                });
            });
        });
        Field::new(style_label.clone()).id_salt("insert_table_style_field").show(ui, |ui, _| {
            style_select(ui, d, &styles, &style_label);
        });
    });
    None
}

/// Whether Table › Insert Table is available: there is a text caret to insert at.
pub(crate) fn insert_table_enabled(app: &DesignApp) -> bool {
    app.session.active().is_some_and(|d| d.selection.text.is_some())
}

/// Whether Table › Create Table is available: a document is open and there is no text caret (with one, Insert Table
/// is the command).
pub(crate) fn create_table_enabled(app: &DesignApp) -> bool {
    app.session.active().is_some_and(|d| d.selection.text.is_none())
}

/// `app.insertTableDialog`: the Insert Table dialog at a text caret. Without one (its shortcut pressed with nothing to
/// insert at) it is Create Table.
pub(crate) fn open_insert_table(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    if !insert_table_enabled(app) {
        return open_create_table(app, p);
    }
    app.ui.dialog = Some(Dialog::new("insertTable", p.clone()));
    Ok(Value::Null)
}

/// `app.createTableDialog`: the same dialog titled Create Table, whose OK arms the table cursor. A second Create Table
/// while the cursor is armed disarms it.
pub(crate) fn open_create_table(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    if app.ui.table_cursor.is_some() {
        crate::canvas::table_cursor::disarm(app);
        return Ok(Value::Null);
    }
    if !create_table_enabled(app) {
        return Err(if app.session.active().is_none() { "no document open" } else { "the insertion point is in text: use Insert Table" }.into());
    }
    let mut d = Dialog::new("insertTable", p.clone());
    d.fields.insert("create".into(), json!(true));
    app.ui.dialog = Some(d);
    Ok(Value::Null)
}

/// The `table.insert` parameters the Insert/Create Table draft gives: the counts as whole numbers within the dialog's
/// limits, header columns kept below the column count.
fn insert_params(d: &Dialog) -> Value {
    let whole = |key: &str, default: f64, min: f64| d.n(key).unwrap_or(default).max(min) as u64;
    let cols = whole("columns", 4.0, 1.0);
    let side = if d.s("headerColumnsSide") == "right" { "right" } else { "left" };
    json!({"rows": whole("bodyRows", 4.0, 1.0), "cols": cols,
        "headerRows": whole("headerRows", 0.0, 0.0), "footerRows": whole("footerRows", 0.0, 0.0),
        "headerColumns": whole("headerColumns", 0.0, 0.0).min(cols - 1), "headerColumnsSide": side,
        "tableStyle": super::table_style_value(d)})
}

/// OK in Insert/Create Table. Insert Table runs `table.insert` at the caret: the table and its style in one step, and
/// a style that is gone leaves the document alone with the dialog open to be corrected. Create Table arms the table
/// cursor with the same parameters; the drag on the canvas runs the command.
pub(crate) fn confirm_insert_table(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    let params = insert_params(&d);
    if d.b("create") {
        crate::canvas::table_cursor::arm(app, params);
        return Ok(Value::Null);
    }
    let r = app.run("table.insert", params);
    if let Err(e) = &r {
        app.status(e.clone());
        app.ui.dialog = Some(d);
    }
    r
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

/// One direction of Alternating Fills: the draft keys of its pattern and its switch, its `table.options` parameter, and
/// its labels.
struct FillAxis {
    pattern: &'static str,
    on: &'static str,
    option: &'static str,
    title: &'static str,
    switch: &'static str,
    first: &'static str,
    next: &'static str,
    skip_first: &'static str,
    skip_last: &'static str,
}

const FILL_AXES: [FillAxis; 2] = [
    FillAxis {
        pattern: "rows",
        on: "rowsOn",
        option: "altRows",
        title: "Rows",
        switch: "Alternating Row Fills",
        first: "First Rows",
        next: "Next Rows",
        skip_first: "Skip First Rows",
        skip_last: "Skip Last Rows",
    },
    FillAxis {
        pattern: "cols",
        on: "colsOn",
        option: "altCols",
        title: "Columns",
        switch: "Alternating Column Fills",
        first: "First Columns",
        next: "Next Columns",
        skip_first: "Skip First Columns",
        skip_last: "Skip Last Columns",
    },
];

/// The largest count a pattern field takes: the rows or columns in a run, or skipped at either end.
const MAX_FILL_COUNT: f64 = 9999.0;

/// The pattern a direction starts with when it is switched on: one row or column of 10% black, then one unfilled.
fn default_fill_pattern() -> Value {
    json!({"first": 1, "firstColor": "[Black]", "firstTint": 0.1, "next": 1, "nextColor": "[None]", "nextTint": 1.0, "skipFirst": 0, "skipLast": 0})
}

/// Table › Table Options › Alternating Fills… for the table at the selection. The draft holds each direction's pattern
/// (the table's own, or the default pattern while it has none) and whether it is on; `seed` holds the table's values,
/// so OK changes only what was edited. The draft also names the table and keeps the document as it opened, so OK edits
/// that table and refuses once the document has changed.
pub(crate) fn open_alternating_fills(app: &mut DesignApp) -> Result<Value, String> {
    // Read the table first: when there is none, the open dialog keeps its preview.
    let table = app.session.execute("table.get", &json!({"cells": false})).map_err(|e| e.to_string())?;
    // A previewing dialog's interaction would otherwise stay open, and OK's edit would get no undo step.
    super::end_open_dialog_preview(app);
    let st = app.session.active().ok_or("no document open")?;
    let (document, contents) = (json!({"uid": st.uid, "epoch": st.identity_epoch}), st.doc.clone());
    let mut fields = Map::new();
    let mut seed = Map::new();
    for axis in &FILL_AXES {
        let current = table["options"][axis.option].clone();
        fields.insert(axis.on.into(), json!(!current.is_null()));
        fields.insert(axis.pattern.into(), if current.is_null() { default_fill_pattern() } else { current.clone() });
        seed.insert(axis.option.into(), current);
    }
    fields.insert("seed".into(), Value::Object(seed));
    fields.insert("story".into(), table["story"].clone());
    fields.insert("table".into(), table["table"].clone());
    fields.insert("document".into(), document);
    let mut d = super::Dialog::new(ALTERNATING_FILLS_ID, Value::Object(fields));
    d.contents = Some(contents);
    app.ui.dialog = Some(d);
    Ok(Value::Null)
}

/// Apply the Alternating Fills directions that differ from the table's, as one `table.options`.
pub(crate) fn confirm_alternating_fills(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    // The saved table id may name another table once the document has changed (undo restores the id counter).
    match super::dialog_document(app, d) {
        super::DialogDocument::Ready => {}
        super::DialogDocument::Inactive => return Err("Alternating Fills: the document the dialog opened in is not the active document".into()),
        super::DialogDocument::Changed => return Err("Alternating Fills: the document changed while the dialog was open".into()),
        super::DialogDocument::Gone => return Err("Alternating Fills: the document the dialog opened in was closed or reverted".into()),
    }
    let seed = d.fields.get("seed").cloned().unwrap_or(Value::Null);
    let mut params = Map::new();
    for axis in &FILL_AXES {
        let value = if d.b(axis.on) { d.fields.get(axis.pattern).cloned().unwrap_or(Value::Null) } else { Value::Null };
        if seed[axis.option] != value {
            params.insert(axis.option.into(), value);
        }
    }
    if params.is_empty() {
        return Ok(Value::Null);
    }
    for key in ["story", "table"] {
        params.insert(key.into(), d.fields.get(key).cloned().unwrap_or(Value::Null));
    }
    app.run("table.options", Value::Object(params))
}

/// Rows, then Columns: each a switch and its pattern (the first run's count, colour and tint, the next run's, and the
/// rows or columns skipped at the start and end), the pattern disabled while the switch is off.
fn alternating_fills(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &'static str| crate::i18n::tr(&lang, s).to_owned();
    Stack::new().id_salt("alternating_fills_form").fill_width().show(ui, |ui, _| {
        for axis in &FILL_AXES {
            GroupBox::new(tr(axis.title), None).id_salt(("alternating_fills", axis.pattern)).show(ui, |ui, _| {
                let on = d.b(axis.on);
                let out = Checkbox::new(Bind::given(on)).label(tr(axis.switch)).id_salt(("alternating_fills_on", axis.pattern)).show(ui);
                let mut next = on;
                for event in out.events {
                    event.apply(&mut next);
                }
                if next != on {
                    d.fields.insert(axis.on.into(), json!(next));
                }
                let mut pattern = d.fields.get(axis.pattern).and_then(Value::as_object).cloned().unwrap_or_default();
                let before = pattern.clone();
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
    });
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
            vec![(
                "table.insert".to_owned(),
                json!({"rows": 6, "cols": 3, "headerRows": 1, "footerRows": 0, "headerColumns": 0, "headerColumnsSide": "left", "tableStyle": "Grid"})
            )]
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
    /// edited row pattern and the newly switched-on column pattern to that table as one undo step.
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
        kit::click(&mut h, &[Role::CheckBox], "Alternating Column Fills", 0);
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
        kit::click(&mut h, &[Role::CheckBox], "Alternating Row Fills", 0);
        kit::steps(&mut h, 2);
        h.state_mut().run("table.options", json!({"headerRows": 1})).unwrap();
        let before = kit::journal(&h, "table.options").len();
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none(), "a dialog whose document changed closes");
        assert_eq!(kit::journal(&h, "table.options").len(), before, "nothing is applied");
        assert!(h.state_mut().run("table.get", json!({"cells": false})).unwrap()["options"]["altRows"].is_null());
    }
}
