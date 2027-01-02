//! Insert Table, Convert Text to Table and Convert Table to Text on the framework's form components. Each form edits the
//! same `Dialog` draft the native bodies (`insert_table_dialog`, `convert_table_dialog`) edit, so OK runs the same
//! `table.insert`, `table.convertFromText` or `table.convertToText` with the same parameters. Also Table › Table
//! Options, whose pages (Table Setup, Row Strokes, Column Strokes, Fills, Headers and Footers, Caption) set the table's
//! options through `table.options`, and Table › Insert › Rows… and Columns…, which run `table.insertRow` and
//! `table.insertColumn` with a number and a side.

use craft_ui_panels::sections::GroupBox;
use craft_ui_widgets::choice::{Checkbox, Radio, RadioGroup, Segmented};
use craft_ui_widgets::contract::{Bind, Entry, Gap, LeastHeight, Props as _, Show as _, ShowContainer as _};
use craft_ui_widgets::display::{Divider, Shade, Text};
use craft_ui_widgets::form::{Field, FieldGroup};
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::pickers::{ComboBox, Select};
use craft_ui_widgets::text::{NumberField, StepArrows};
use designcraft_doc::{AltStrokes, CellStroke};
use designcraft_engine::cmd::table::{MAX_BODY_ROWS, MAX_COLUMNS, MAX_HEADER_FOOTER_ROWS};
use egui::Ui;
use serde_json::{Map, Value, json};

use super::frame_forms as fields;
use super::framework::Form;
use super::{Dialog, SEPARATORS, same_separators, table_style_field};
use crate::DesignApp;
use crate::panels::cell_stroke::framework as stroke;

/// Table › Insert Table and Table › Create Table.
pub(crate) const INSERT: Form = Form::new(insert_table);
/// Table › Convert Text to Table and Convert Table to Text.
pub(crate) const CONVERT: Form = Form::new(convert_table);
/// Table › Table Options.
pub(crate) const TABLE_OPTIONS: Form = Form::new(table_options);
/// The Table Options dialog's id.
pub(crate) const TABLE_OPTIONS_ID: &str = "tableOptions";
/// Table › Insert › Rows… and Columns….
pub(crate) const INSERT_TRACKS: Form = Form::new(insert_tracks).width(380.0);
/// The Insert Rows dialog's id.
pub(crate) const INSERT_ROWS_ID: &str = "insertRows";
/// The Insert Columns dialog's id.
pub(crate) const INSERT_COLUMNS_ID: &str = "insertColumns";

/// The names of the document's table styles.
fn table_styles(app: &DesignApp) -> Vec<String> {
    app.session.active().map(|st| st.doc.styles.table.iter().map(|s| s.name.clone()).collect()).unwrap_or_default()
}

/// Opens Insert Table or Convert Text to Table (`id`) with the fields `params` gives, as [`default_style_dialog`] makes it.
pub(crate) fn open_with_default_style(app: &mut DesignApp, id: &str, params: &Value) {
    let d = default_style_dialog(app, id, params);
    super::replace_dialog(app, d);
}

/// Insert Table or Convert Text to Table (`id`) with the fields `params` gives. The Table Style starts on the
/// document's default table style unless `params` names one (`null` included), so OK makes what `table.insert` or
/// `table.convertFromText` without a style would.
pub(crate) fn default_style_dialog(app: &DesignApp, id: &str, params: &Value) -> Dialog {
    let mut d = Dialog::new(id, params.clone());
    if !d.fields.contains_key("tableStyle")
        && let Some(st) = app.session.active()
    {
        let styles = &st.doc.styles;
        let default = &styles.default_table;
        if default != designcraft_doc::BASIC_TABLE && styles.table.iter().any(|t| t.name == *default) {
            d.fields.insert("tableStyle".into(), json!(default));
        }
    }
    d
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

/// Table › Insert › Rows… (`rows`) or Columns… for the table at the selection: one track, below or after the target
/// tracks, or above or before them when they are one track that starts the table. The draft names the document, the table and the target
/// tracks as the dialog opened, so OK inserts beside those tracks.
pub(crate) fn open_insert_tracks(app: &mut DesignApp, rows: bool) {
    // A previewing dialog's interaction would otherwise stay open, and the target read here would be the preview's.
    super::end_open_dialog_preview(app);
    let Ok(t) = app.run("table.get", json!({"cells": false})) else { return };
    let range = &t["range"];
    let (first, last) = if rows { ("r0", "r1") } else { ("c0", "c1") };
    // Before the target only for a single track that starts the table (Open question 7).
    let at_start = range[first].as_u64() == Some(0) && range[first] == range[last];
    let side = if rows {
        if at_start { "above" } else { "below" }
    } else {
        // Columns count in logical order: a right-to-left table's first column is at its right.
        let rtl = t["options"]["direction"] == "rightToLeft";
        if at_start != rtl { "left" } else { "right" }
    };
    let mut dialog = Dialog::new(
        if rows { INSERT_ROWS_ID } else { INSERT_COLUMNS_ID },
        json!({
            "uid": app.session.active().map(|doc| doc.uid),
            "epoch": app.session.active().map(|doc| doc.identity_epoch),
            "story": t["story"],
            "table": t["table"],
            "tracks": [range[first], range[last]],
            "where": side,
            "count": 1
        }),
    );
    dialog.contents = app.session.active().map(|doc| doc.doc.clone());
    super::replace_dialog(app, dialog);
}

/// The open document a table dialog's draft was opened in (its `uid`, and its `epoch` when given), by index; `None`
/// when it has closed. A document that was reverted or replaced keeps its uid but not its epoch, and an edited one
/// holds other contents than the draft's `contents`: either draft is refused.
pub(super) fn draft_document(app: &DesignApp, d: &Dialog) -> Result<Option<usize>, String> {
    let (uid, epoch) = (d.fields.get("uid").and_then(Value::as_u64), d.fields.get("epoch").and_then(Value::as_u64));
    let docs = app.session.documents();
    let Some(i) = uid.map_or(app.session.active_index(), |uid| docs.iter().position(|doc| doc.uid == uid)) else { return Ok(None) };
    if epoch.is_some_and(|e| docs.get(i).is_some_and(|doc| doc.identity_epoch != e)) {
        return Err("the document the dialog opened in was reverted".into());
    }
    // The saved table id and track indices may name others once the document has changed (undo restores the id
    // counter). A selection change keeps the contents.
    if d.contents.as_ref().is_some_and(|c| docs.get(i).is_some_and(|doc| !std::sync::Arc::ptr_eq(&doc.doc, c))) {
        return Err("the document changed while the dialog was open".into());
    }
    Ok(Some(i))
}

/// Makes the document a table dialog's draft was opened in active for its OK. A draft whose document has closed,
/// was reverted or was edited since is refused, with the reason on the status line: the dialog closes, so it can't
/// show it.
pub(super) fn activate_draft_document(app: &mut DesignApp, d: &Dialog, feature: &str) -> Result<(), String> {
    let r = draft_document(app, d).and_then(|i| match i {
        Some(i) if app.session.active_index() != Some(i) => app.run("file.activate", json!({"index": i})).map(drop),
        None if d.fields.get("uid").and_then(Value::as_u64).is_some() => Err("the document the dialog opened in was closed".into()),
        _ => Ok(()),
    });
    if let Err(e) = &r {
        app.status_error(feature, e);
    }
    r
}

/// Insert Rows' or Insert Columns' OK: `table.insertRow` or `table.insertColumn` beside the tracks the dialog opened on,
/// in the document it opened in. A refusal keeps the dialog open with the reason as its status line, announced.
pub(crate) fn confirm_insert_tracks(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    activate_draft_document(app, &d, if d.id == INSERT_ROWS_ID { "Insert Rows" } else { "Insert Columns" })?;
    let (cmd, tracks) = if d.id == INSERT_ROWS_ID { ("table.insertRow", "rows") } else { ("table.insertColumn", "cols") };
    let mut p = json!({"story": d.fields.get("story"), "table": d.fields.get("table"), "where": d.s("where")});
    p[tracks] = d.fields.get("tracks").cloned().unwrap_or(Value::Null);
    if let Some(count) = d.fields.get("count") {
        p["count"] = count.clone();
    }
    let r = app.run(cmd, p);
    if let Err(e) = &r {
        let mut d = d;
        d.fields.insert("status".into(), json!(e));
        d.announce_status = true;
        app.ui.dialog = Some(d);
    }
    r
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
    open_with_default_style(app, "insertTable", p);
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
    let mut d = default_style_dialog(app, "insertTable", p);
    d.fields.insert("create".into(), json!(true));
    d.fields.insert("uid".into(), json!(app.session.active().map(|doc| doc.uid)));
    d.fields.insert("epoch".into(), json!(app.session.active().map(|doc| doc.identity_epoch)));
    super::replace_dialog(app, d);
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
        // The cursor arms in the active document, so the dialog's own must still be it.
        let bound = draft_document(app, &d).and_then(|i| match i {
            Some(i) if app.session.active_index() == Some(i) => Ok(()),
            Some(_) => Err("the document the dialog opened in is no longer the active one".into()),
            None => Err("the document the dialog opened in was closed".into()),
        });
        if let Err(e) = bound.and_then(|()| crate::canvas::table_cursor::arm(app, params)) {
            app.status(e.clone());
            app.ui.dialog = Some(d);
            return Err(e);
        }
        return Ok(Value::Null);
    }
    let r = app.run("table.insert", params);
    if let Err(e) = &r {
        app.status(e.clone());
        app.ui.dialog = Some(d);
    }
    r
}

/// Number, then Insert: Above or Below for rows, Left or Right for columns. A refusal shows under them.
fn insert_tracks(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &'static str| crate::i18n::tr(&lang, s).to_owned();
    let rows = d.id == INSERT_ROWS_ID;
    let sides = if rows { [("above", tr("Above")), ("below", tr("Below"))] } else { [("left", tr("Left")), ("right", tr("Right"))] };
    let (title, number, insert) = (super::dialog_title(app, d), crate::i18n::tr_context(&lang, "Number:", "count").to_owned(), tr("Insert:"));
    let status = d.fields.get("status").and_then(Value::as_str).map(str::to_owned);
    Stack::new().id_salt(("insert_tracks_form", rows)).fill_width().show(ui, |ui, _| {
        FieldGroup::new(title.clone()).id_salt(("insert_tracks_fields", rows)).show(ui, |ui, _| {
            Field::new(number.clone()).id_salt(("insert_tracks_count", rows)).show(ui, |ui, _| {
                // `table.insertRow` and `table.insertColumn` take a `count` up to the table's limit on that axis.
                let limit = if rows { designcraft_doc::MAX_TABLE_ROWS } else { designcraft_doc::MAX_TABLE_COLS };
                count_field(ui, d, "count", &number, 1.0, limit as f64);
            });
            Field::new(insert.clone()).id_salt(("insert_tracks_where", rows)).show(ui, |ui, _| {
                let before = d.s("where");
                let shown = RadioGroup::new(insert.clone(), Bind::given(before.clone())).id_salt(("insert_tracks_side", rows)).show(ui, |ui, _| {
                    Row::new().id_salt(("insert_tracks_sides", rows)).show(ui, |ui, _| {
                        for (value, caption) in &sides {
                            Radio::new((*value).to_owned()).label(caption.clone()).show(ui);
                        }
                    });
                });
                let mut next = before.clone();
                for event in shown.output.events {
                    event.apply(&mut next);
                }
                if next != before {
                    d.fields.insert("where".into(), json!(next));
                }
            });
        });
        if let Some(message) = &status {
            Text::new(message.clone()).shade(Shade::Muted).show(ui);
        }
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

/// A pattern page's Preserve Local Formatting, kept in the draft's `key` (unchecked when the dialog opens).
fn preserve_local_check(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str) {
    let on = d.b(key);
    let out = Checkbox::new(Bind::given(on)).label(label.to_owned()).id_salt(("preserve_local", key.to_owned())).show(ui);
    let mut next = on;
    for event in out.events {
        event.apply(&mut next);
    }
    if next != on {
        d.fields.insert(key.into(), json!(next));
    }
}

/// The draft key of the Fills page's Preserve Local Formatting.
const FILLS_PRESERVE: &str = "fillsPreserve";

/// The Table Options pages: the section id `app.tableOptionsDialog` takes and the caption in the section list.
const SECTIONS: [(&str, &str); 6] = [
    ("setup", "Table Setup"),
    ("rowStrokes", "Row Strokes"),
    ("columnStrokes", "Column Strokes"),
    ("fills", "Fills"),
    ("headers", "Headers and Footers"),
    ("caption", "Caption"),
];

/// The stroke attributes of the Table Border fields, as `table.options border` takes them.
const BORDER_KEYS: [&str; 6] = ["weight", "type", "color", "tint", "gapColor", "gapTint"];

/// The Repeat Header and Repeat Footer choices: a `Break` by its serde name, or `none` for Don't Repeat.
const REPEATS: [(&str, &str); 4] =
    [("everyColumn", "Every Text Column"), ("oncePerFrame", "Once per Frame"), ("oncePerPage", "Once per Page"), ("none", "Don't Repeat")];

/// The Stroke Drawing Order choices, by `StrokeOrder`'s serde names.
const STROKE_ORDERS: [(&str, &str); 4] =
    [("bestJoins", "Best Joins"), ("rowsInFront", "Row Strokes in Front"), ("columnsInFront", "Column Strokes in Front"), ("legacy", "Legacy Joins")];

/// The most caption paragraphs `table.options` takes.
const MAX_CAPTION_PARAGRAPHS: f64 = 20.0;

/// Space Before and Space After, in points: `table.options`' limits.
const SPACE_RANGE: (f64, f64) = (-1000.0, 1000.0);

/// One value per border attribute over the table's four sides; null where the sides differ, so the field shows mixed.
fn border_value(o: &designcraft_doc::TableOptions) -> Value {
    let sides: Vec<Value> = (0..4)
        .map(|i| {
            let s = o.border_for(i);
            json!({"weight": s.weight, "type": s.kind, "color": s.color, "tint": s.tint, "gapColor": s.gap_color, "gapTint": s.gap_tint})
        })
        .collect();
    let mut out = Map::new();
    for key in BORDER_KEYS {
        let first = &sides[0][key];
        out.insert(key.into(), if sides.iter().all(|side| &side[key] == first) { first.clone() } else { Value::Null });
    }
    Value::Object(out)
}

/// Table › Table Options… for the table at the selection, on `p["section"]` (Table Setup by default). `seed` holds the
/// table's values as `table.options` parameters, so OK sends only what was edited. The draft also names the table and
/// keeps the document as it opened, so OK edits that table and refuses once the document has changed.
pub(crate) fn open_table_options(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let section = match p.get("section").and_then(Value::as_str) {
        None => "setup",
        Some(s) if SECTIONS.iter().any(|(id, _)| *id == s) => s,
        Some(s) => return Err(format!("unknown Table Options section `{s}`; use setup, rowStrokes, columnStrokes, fills, headers or caption")),
    };
    // Read the table first: when there is none, the open dialog keeps its preview.
    let table = app.session.execute("table.get", &json!({"cells": false})).map_err(|e| e.to_string())?;
    // A previewing dialog's interaction would otherwise stay open, and OK's edit would get no undo step.
    super::end_open_dialog_preview(app);
    let unit = super::doc_unit(app);
    let st = app.session.active().ok_or("no document open")?;
    let (document, contents) = (json!({"uid": st.uid, "epoch": st.identity_epoch}), st.doc.clone());
    let story = designcraft_doc::StoryId(table["story"].as_u64().ok_or("no table")?);
    let id = table["table"].as_u64().ok_or("no table")?;
    let t = st.doc.story(story).and_then(|s| s.find_table(id)).ok_or("no table")?;
    let o = &t.options;
    let repeat = |on: bool, at: designcraft_doc::Break| if on { json!(at) } else { json!("none") };
    let caption = json!({"paragraphs": table["caption"]["paragraphs"].as_array().map_or(0, Vec::len), "position": o.caption_position});
    let mut seed = Map::new();
    for (key, value) in [
        ("bodyRows", table["bodyRows"].clone()),
        ("columns", json!(t.columns.len())),
        ("headerRows", table["headerRows"].clone()),
        ("footerRows", table["footerRows"].clone()),
        ("border", border_value(o)),
        ("spaceBefore", json!(o.space_before)),
        ("spaceAfter", json!(o.space_after)),
        ("fitToFrame", json!(o.fit_to_frame)),
        ("strokeOrder", json!(o.stroke_order)),
        ("direction", json!(o.direction)),
        ("repeatHeader", json!(o.repeat_header)),
        ("headerBreak", json!(o.header_break)),
        ("skipFirstHeader", json!(o.skip_first_header)),
        ("repeatFooter", json!(o.repeat_footer)),
        ("footerBreak", json!(o.footer_break)),
        ("skipLastFooter", json!(o.skip_last_footer)),
        ("headerColumns", json!(o.header_cols)),
        ("headerColumnsSide", json!(o.header_cols_side)),
        ("caption", caption.clone()),
    ] {
        seed.insert(key.into(), value);
    }
    let mut fields = Map::new();
    for key in [
        "bodyRows",
        "columns",
        "headerRows",
        "footerRows",
        "border",
        "fitToFrame",
        "strokeOrder",
        "direction",
        "skipFirstHeader",
        "skipLastFooter",
        "headerColumns",
        "headerColumnsSide",
    ] {
        fields.insert(key.into(), seed.get(key).cloned().unwrap_or(Value::Null));
    }
    fields.insert("headerRepeat".into(), repeat(o.repeat_header, o.header_break));
    fields.insert("footerRepeat".into(), repeat(o.repeat_footer, o.footer_break));
    fields.insert("captionParagraphs".into(), caption["paragraphs"].clone());
    fields.insert("captionPosition".into(), caption["position"].clone());
    fields.insert("captionStyle".into(), json!(""));
    for axis in &FILL_AXES {
        let current = table["options"][axis.option].clone();
        fields.insert(axis.on.into(), json!(!current.is_null()));
        fields.insert(axis.pattern.into(), if current.is_null() { default_fill_pattern() } else { current.clone() });
        seed.insert(axis.option.into(), current);
    }
    for (axis, current) in STROKE_AXES.iter().zip([&o.row_strokes, &o.column_strokes]) {
        fields.insert(axis.on.into(), json!(current.is_some()));
        fields.insert(axis.option.into(), stroke_pattern_param(current.as_ref().unwrap_or(&default_stroke_pattern())));
        seed.insert(axis.option.into(), current.as_ref().map_or(Value::Null, stroke_pattern_param));
    }
    for key in STROKE_AXES.iter().map(|axis| axis.preserve).chain([FILLS_PRESERVE]) {
        fields.insert(key.into(), json!(false));
    }
    fields.insert("section".into(), json!(section));
    fields.insert("shown".into(), json!([section]));
    fields.insert("seed".into(), Value::Object(seed));
    fields.insert("story".into(), json!(story.0));
    fields.insert("table".into(), json!(id));
    fields.insert("document".into(), document);
    let mut d = super::Dialog::new(TABLE_OPTIONS_ID, Value::Object(fields));
    // The spacing fields show and read the document's unit from when the dialog opened.
    d.unit = unit;
    for key in ["spaceBefore", "spaceAfter"] {
        let points = d.fields.get("seed").and_then(|seed| seed[key].as_f64()).unwrap_or(0.0);
        d.set_measure(key, points);
    }
    d.contents = Some(contents);
    app.ui.dialog = Some(d);
    Ok(Value::Null)
}

/// Table › Table Options › Alternating Fills…: Table Options on its Fills page.
pub(crate) fn open_alternating_fills(app: &mut DesignApp) -> Result<Value, String> {
    open_table_options(app, &json!({"section": "fills"}))
}

/// Puts `key: value` in `out` when the table's value in `seed` is another.
fn changed(out: &mut Map<String, Value>, seed: &Value, key: &str, value: Value) {
    if seed[key] != value {
        out.insert(key.into(), value);
    }
}

/// A pattern axis's draft value: its pattern while it is on, else null.
fn pattern_value(d: &Dialog, on: &str, key: &str) -> Value {
    if d.b(on) { d.fields.get(key).cloned().unwrap_or(Value::Null) } else { Value::Null }
}

/// A pattern page's axes, each `(table.options key, draft value)`. With `replace` (the page was shown and its Preserve
/// Local Formatting is unchecked) every axis that is on is sent, changed or not, and marked false in `preserve`, so OK
/// clears the cells formatted since. Otherwise, and for an axis turned off, only a change is sent.
fn pattern_params(seed: &Value, axes: &[(&str, Value)], replace: bool, out: &mut Map<String, Value>, preserve: &mut Map<String, Value>) {
    for (key, value) in axes {
        if replace && !value.is_null() {
            out.insert((*key).into(), value.clone());
            preserve.insert((*key).into(), json!(false));
        } else {
            changed(out, seed, key, value.clone());
        }
    }
}

/// The `table.options` parameters of OK, without `story` and `table`: the draft values that differ from the table's,
/// and the patterns that replace the cells' own formatting as a per-pattern `preserveLocal`.
fn table_options_params(d: &Dialog) -> Map<String, Value> {
    let seed = d.fields.get("seed").cloned().unwrap_or(Value::Null);
    let mut out = Map::new();
    let mut release = Map::new();
    for key in ["bodyRows", "columns", "headerRows", "footerRows", "headerColumns"] {
        if let Some(n) = d.n(key).filter(|n| n.is_finite()) {
            changed(&mut out, &seed, key, json!(n.max(0.0).round() as u64));
        }
    }
    for key in ["strokeOrder", "direction", "headerColumnsSide"] {
        changed(&mut out, &seed, key, json!(d.s(key)));
    }
    for key in ["fitToFrame", "skipFirstHeader", "skipLastFooter"] {
        changed(&mut out, &seed, key, json!(d.b(key)));
    }
    for (draft, repeat, at) in [("headerRepeat", "repeatHeader", "headerBreak"), ("footerRepeat", "repeatFooter", "footerBreak")] {
        // Don't Repeat leaves the break mode as it was, for when repeating is turned back on.
        let choice = d.s(draft);
        changed(&mut out, &seed, repeat, json!(choice != "none"));
        if choice != "none" {
            changed(&mut out, &seed, at, json!(choice));
        }
    }
    for key in ["spaceBefore", "spaceAfter"] {
        if let Some(points) = d.m(key).filter(|v| v.is_finite())
            && seed[key].as_f64().is_none_or(|before| (before - points).abs() > 1e-6)
        {
            out.insert(key.into(), json!(points));
        }
    }
    // Only the border attributes edited, so each side keeps the others.
    let border = d.fields.get("border").cloned().unwrap_or(Value::Null);
    let mut edit = Map::new();
    for key in BORDER_KEYS {
        if !border[key].is_null() && border[key] != seed["border"][key] {
            edit.insert(key.into(), border[key].clone());
        }
    }
    if !edit.is_empty() {
        out.insert("border".into(), Value::Object(edit));
    }
    // A page never shown has no edits, and leaves the cells' own formatting alone.
    let shown = |page: &str| d.fields.get("shown").and_then(Value::as_array).is_some_and(|pages| pages.iter().any(|p| p == page));
    let fills: Vec<(&str, Value)> = FILL_AXES.iter().map(|axis| (axis.option, pattern_value(d, axis.on, axis.pattern))).collect();
    pattern_params(&seed, &fills, shown("fills") && !d.b(FILLS_PRESERVE), &mut out, &mut release);
    for axis in &STROKE_AXES {
        let value = pattern_value(d, axis.on, axis.option);
        pattern_params(&seed, &[(axis.option, value)], shown(axis.option) && !d.b(axis.preserve), &mut out, &mut release);
    }
    let mut caption = Map::new();
    let had = seed["caption"]["paragraphs"].as_u64().unwrap_or(0);
    if let Some(n) = d.n("captionParagraphs").filter(|n| n.is_finite()).map(|n| n.max(0.0).round() as u64)
        && n != had
    {
        caption.insert("paragraphs".into(), json!(n));
        let style = d.s("captionStyle");
        if n > had && !style.is_empty() {
            caption.insert("style".into(), json!(style));
        }
    }
    changed(&mut caption, &seed["caption"], "position", json!(d.s("captionPosition")));
    if !caption.is_empty() {
        out.insert("caption".into(), Value::Object(caption));
    }
    if !release.is_empty() {
        out.insert("preserveLocal".into(), Value::Object(release));
    }
    out
}

/// Apply the Table Options that differ from the table's, as one `table.options` (one undo step). The patterns of a
/// shown page whose Preserve Local Formatting is unchecked replace the cells' own formatting; every other pattern and
/// the border keep it.
pub(crate) fn confirm_table_options(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    // The saved table id may name another table once the document has changed (undo restores the id counter).
    match super::dialog_document(app, d) {
        super::DialogDocument::Ready => {}
        super::DialogDocument::Inactive => return Err("Table Options: the document the dialog opened in is not the active document".into()),
        super::DialogDocument::Changed => return Err("Table Options: the document changed while the dialog was open".into()),
        super::DialogDocument::Gone => return Err("Table Options: the document the dialog opened in was closed or reverted".into()),
    }
    let mut params = table_options_params(d);
    if params.is_empty() {
        return Ok(Value::Null);
    }
    for key in ["story", "table"] {
        params.insert(key.into(), d.fields.get(key).cloned().unwrap_or(Value::Null));
    }
    app.run("table.options", Value::Object(params))
}

/// The least height of the Table Options pages; they keep the tallest page's height on top of it.
const PAGE_HEIGHT: f32 = 360.0;
/// The most a page's measured height counts for: a run in a narrower room, where the text wraps, does not stretch the
/// pages.
const PAGE_MOST: f32 = 640.0;

/// The section list beside the page shown, a divider between them, as Text Frame Options has them. The pages keep the
/// height of the tallest page shown so far, so OK and Cancel under them stay where they are on every page.
fn table_options(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let sections: Vec<(&str, String)> = SECTIONS.iter().map(|(id, caption)| (*id, tr(caption))).collect();
    let tallest = egui::Id::unique("table_options_page_height");
    let held: f32 = ui.data(|data| data.get_temp(tallest)).unwrap_or(0.0);
    Row::new().id_salt("table_options_layout").fill_width().gap(Gap::Section).least_height(LeastHeight::Points(held.max(PAGE_HEIGHT))).show(
        ui,
        |ui, _| {
            Stack::new().id_salt("table_options_sections").show(ui, |ui, _| {
                if let Some(next) = super::framework::section_list(ui, "table_options_sections", tr("Table Options"), &sections, &d.s("section")) {
                    d.fields.insert("section".into(), json!(next));
                }
                mark_shown(d);
            });
            Divider::vertical().show(ui);
            let page = Stack::new().id_salt("table_options_page").fill_width().show(ui, |ui, _| match d.s("section").as_str() {
                "rowStrokes" => strokes_page(app, ui, d, &STROKE_AXES[0]),
                "columnStrokes" => strokes_page(app, ui, d, &STROKE_AXES[1]),
                "headers" => headers_page(app, ui, d),
                "fills" => fills_page(app, ui, d),
                "caption" => caption_page(app, ui, d),
                _ => setup_page(app, ui, d),
            });
            // Only the run that is drawn tells how tall a page is: a measuring run's height would never shrink again.
            let measuring = ui.is_sizing_pass() || craft_ui_widgets::runtime::measure::active(ui.ctx());
            let used = page.output.rect.height().min(PAGE_MOST);
            if !measuring && used > held {
                ui.data_mut(|data| data.insert_temp(tallest, used));
            }
        },
    );
    None
}

/// Notes the page shown in the draft's `shown`: OK applies a pattern page's patterns over the cells' own formatting only
/// once the page was shown.
fn mark_shown(d: &mut Dialog) {
    let section = json!(d.s("section"));
    let shown = d.fields.entry("shown").or_insert_with(|| json!([]));
    if let Some(pages) = shown.as_array_mut()
        && !pages.contains(&section)
    {
        pages.push(section);
    }
}

/// A whole-number field of a Table Options page under its label.
fn count_row(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str, (min, max): (f64, f64)) {
    Field::new(label.to_owned()).id_salt(("table_options_field", key.to_owned())).show(ui, |ui, _| count_field(ui, d, key, label, min, max));
}

/// Header Rows and Footer Rows, on both Table Setup and Headers and Footers: the same draft keys, so the pages agree.
fn header_footer_counts(ui: &mut Ui, d: &mut Dialog, tr: &dyn Fn(&str) -> String) {
    count_row(ui, d, "headerRows", &tr("Header Rows"), (0.0, MAX_HEADER_FOOTER_ROWS as f64));
    count_row(ui, d, "footerRows", &tr("Footer Rows"), (0.0, MAX_HEADER_FOOTER_ROWS as f64));
}

/// Table Setup: Table Dimensions (with Table Direction while right-to-left controls show), Table Border, Table Spacing
/// and Stroke Drawing Order.
fn setup_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let orders = fields::captioned(&lang, &STROKE_ORDERS);
    // A right-to-left table shows its direction even with Show Right-to-Left Features off, so it can be set back.
    let was_rtl = d.fields.get("seed").is_some_and(|seed| seed["direction"] == "rightToLeft");
    let show_direction = crate::show_rtl_control(app, was_rtl);
    Stack::new().id_salt("table_options_setup").fill_width().show(ui, |ui, _| {
        GroupBox::new(tr("Table Dimensions"), None).id_salt("table_options_dimensions").show(ui, |ui, _| {
            FieldGroup::new(tr("Table Dimensions")).id_salt("table_options_dimension_fields").show(ui, |ui, _| {
                count_row(ui, d, "bodyRows", &tr("Body Rows"), (1.0, MAX_BODY_ROWS as f64));
                let columns = crate::i18n::tr_context(&lang, "Columns", "table").to_string();
                count_row(ui, d, "columns", &columns, (1.0, MAX_COLUMNS as f64));
                header_footer_counts(ui, d, &tr);
                fields::check(ui, d, "fitToFrame", &tr("Fit to Frame Width"), true);
                if show_direction {
                    let label = tr("Table Direction");
                    fields::field(ui, &label, "direction", |ui| {
                        let right_to_left = d.s("direction") == "rightToLeft";
                        let entries = [Entry::new(false, tr("Left to Right")), Entry::new(true, tr("Right to Left"))];
                        let out = Segmented::new(label.clone(), Bind::given(right_to_left), &entries).id_salt("table_options_direction").show(ui);
                        if let Some(next) = out.events.committed().filter(|next| **next != right_to_left) {
                            d.fields.insert("direction".into(), json!(if *next { "rightToLeft" } else { "leftToRight" }));
                        }
                    });
                }
            });
        });
        GroupBox::new(tr("Table Border"), None).id_salt("table_options_border").show(ui, |ui, _| {
            let current = d.fields.get("border").cloned().unwrap_or(Value::Null);
            // The dialog's table, for a Type pick with no cell selected (the caret at the table's marker).
            let id = |key: &str| d.fields.get(key).and_then(Value::as_u64);
            let whole = id("story").zip(id("table")).map(|(story, table)| (designcraft_doc::StoryId(story), table));
            if let Some((key, value)) = stroke::stroke_fields(app, ui, "table_options_border", &current, true, whole) {
                let mut border = current.as_object().cloned().unwrap_or_default();
                border.insert(key.into(), value);
                d.fields.insert("border".into(), Value::Object(border));
            }
        });
        GroupBox::new(tr("Table Spacing"), None).id_salt("table_options_spacing").show(ui, |ui, _| {
            FieldGroup::new(tr("Table Spacing")).id_salt("table_options_spacing_fields").show(ui, |ui, _| {
                for (key, label) in [("spaceBefore", tr("Space Before")), ("spaceAfter", tr("Space After"))] {
                    fields::field(ui, &label, key, |ui| {
                        fields::resolved(ui, d, key, &label, true, Some(SPACE_RANGE));
                    });
                }
            });
        });
        GroupBox::new(tr("Stroke Drawing Order"), None).id_salt("table_options_stroke_order").show(ui, |ui, _| {
            FieldGroup::new(tr("Stroke Drawing Order")).id_salt("table_options_stroke_order_fields").show(ui, |ui, _| {
                let draw = tr("Draw");
                fields::field(ui, &draw, "strokeOrder", |ui| fields::select(ui, d, "strokeOrder", &draw, &orders, true));
            });
        });
    });
}

/// Headers and Footers: the row counts, how header and footer rows repeat (disabled while there are none), and the
/// header columns (Position disabled while there are none).
fn headers_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let repeats = fields::captioned(&lang, &REPEATS);
    let sides = fields::captioned(&lang, &[("left", "Left"), ("right", "Right")]);
    Stack::new().id_salt("table_options_headers").fill_width().show(ui, |ui, _| {
        GroupBox::new(tr("Table Dimensions"), None).id_salt("table_options_header_counts").show(ui, |ui, _| {
            FieldGroup::new(tr("Table Dimensions")).id_salt("table_options_header_count_fields").show(ui, |ui, _| {
                header_footer_counts(ui, d, &tr);
            });
        });
        for (title, count, choice, repeat, skip, skip_label) in [
            ("Header", "headerRows", "headerRepeat", "Repeat Header", "skipFirstHeader", "Skip First"),
            ("Footer", "footerRows", "footerRepeat", "Repeat Footer", "skipLastFooter", "Skip Last"),
        ] {
            // Read after the counts above, so the controls follow a count edited in this pass.
            let on = d.n(count).is_some_and(|n| n >= 1.0);
            GroupBox::new(tr(title), None).id_salt(("table_options_repeat", title)).show(ui, |ui, _| {
                FieldGroup::new(tr(title)).id_salt(("table_options_repeat_fields", title)).enabled(on).show(ui, |ui, _| {
                    let label = tr(repeat);
                    fields::field(ui, &label, choice, |ui| fields::select(ui, d, choice, &label, &repeats, on));
                    fields::check(ui, d, skip, &tr(skip_label), on);
                });
            });
        }
        GroupBox::new(tr("Header Columns"), None).id_salt("table_options_header_columns").show(ui, |ui, _| {
            FieldGroup::new(tr("Header Columns")).id_salt("table_options_header_column_fields").show(ui, |ui, _| {
                // At least one column stays a body column.
                let most = (d.n("columns").unwrap_or(1.0).round() - 1.0).max(0.0);
                count_row(ui, d, "headerColumns", &tr("Header Columns"), (0.0, most));
                let on = d.n("headerColumns").is_some_and(|n| n >= 1.0);
                let label = tr("Position");
                fields::field(ui, &label, "headerColumnsSide", |ui| fields::select(ui, d, "headerColumnsSide", &label, &sides, on));
            });
        });
    });
}

/// Caption: how many caption paragraphs, before or after the table, and the paragraph style of the ones OK adds
/// (enabled only while the count is above the table's).
fn caption_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let positions = fields::captioned(&lang, &[("before", "Before Table"), ("after", "After Table")]);
    let styles: Vec<(String, String)> = std::iter::once((String::new(), tr("Same as the Table's Paragraph")))
        .chain(app.session.active().into_iter().flat_map(|st| st.doc.styles.paragraph.iter().map(|s| (s.name.clone(), s.name.clone()))))
        .collect();
    Stack::new().id_salt("table_options_caption").fill_width().show(ui, |ui, _| {
        GroupBox::new(tr("Caption"), None).id_salt("table_options_caption_box").show(ui, |ui, _| {
            FieldGroup::new(tr("Caption")).id_salt("table_options_caption_fields").show(ui, |ui, _| {
                count_row(ui, d, "captionParagraphs", &tr("Caption Paragraphs"), (0.0, MAX_CAPTION_PARAGRAPHS));
                let position = tr("Position");
                fields::field(ui, &position, "captionPosition", |ui| fields::select(ui, d, "captionPosition", &position, &positions, true));
                let had = d.fields.get("seed").and_then(|seed| seed["caption"]["paragraphs"].as_f64()).unwrap_or(0.0);
                let adds = d.n("captionParagraphs").is_some_and(|n| n > had);
                let style = tr("Paragraph Style");
                fields::field(ui, &style, "captionStyle", |ui| fields::select(ui, d, "captionStyle", &style, &styles, adds));
            });
        });
    });
}

/// Fills: Rows, then Columns, each an Alternating Pattern select and its pattern (the first run's count, colour and tint,
/// the next run's, and the rows or columns skipped at the start and end), the pattern disabled while it is None; then
/// Preserve Local Formatting.
fn fills_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) {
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
        preserve_local_check(ui, d, FILLS_PRESERVE, &tr("Preserve Local Formatting"));
    });
}

/// One direction of Alternating Strokes: its Table Options page, which is also its `table.options` parameter and the
/// draft key of its pattern, the draft keys of whether it is on, of the Custom pick and of Preserve Local Formatting,
/// and its labels.
struct StrokeAxis {
    option: &'static str,
    on: &'static str,
    custom: &'static str,
    preserve: &'static str,
    count: &'static str,
    columns: bool,
}

const STROKE_AXES: [StrokeAxis; 2] = [
    StrokeAxis {
        option: "rowStrokes",
        on: "rowStrokesOn",
        custom: "rowStrokesCustom",
        preserve: "rowStrokesPreserve",
        count: "Rows",
        columns: false,
    },
    StrokeAxis {
        option: "columnStrokes",
        on: "columnStrokesOn",
        custom: "columnStrokesCustom",
        preserve: "columnStrokesPreserve",
        count: "Columns",
        columns: true,
    },
];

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

/// Table › Table Options › Alternating Row Strokes… (`axis` "rows") or Alternating Column Strokes… ("columns"): Table
/// Options on its Row Strokes or Column Strokes page.
pub(crate) fn open_alternating_strokes(app: &mut DesignApp, axis: &str) -> Result<Value, String> {
    let section = match axis {
        "rows" => "rowStrokes",
        "columns" => "columnStrokes",
        _ => return Err(format!("unknown axis `{axis}`; use rows or columns")),
    };
    open_table_options(app, &json!({"section": section}))
}

/// Row Strokes or Column Strokes: Alternating Pattern; the First and Next runs, each its count of rows or columns and
/// its stroke; Skip First and Skip Last; Preserve Local Formatting. The runs and skips are disabled while the pattern is
/// None.
fn strokes_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog, axis: &StrokeAxis) {
    let lang = app.ui.language.clone();
    let tr = |s: &'static str| crate::i18n::tr(&lang, s).to_owned();
    let on = d.b(axis.on);
    let mut pattern = d.fields.get(axis.option).and_then(Value::as_object).cloned().unwrap_or_default();
    let before = pattern.clone();
    let entries = preset_entries(&lang, axis.columns);
    let salt = format!("strokes_{}", axis.option);
    let custom = d.b(axis.custom);
    let (mut next_on, mut next_custom) = (on, custom);
    Stack::new().id_salt(("alternating_strokes_form", axis.option)).fill_width().show(ui, |ui, _| {
        let label = tr("Alternating Pattern");
        Field::new(label.clone()).id_salt(("alternating_strokes_pattern", axis.option)).show(ui, |ui, _| {
            (next_on, next_custom) = preset_select(ui, &label, ("strokes", axis.option), &entries, (on, custom), &mut pattern);
        });
        for (run, title, stroke_key, min) in [("first", "First", "firstStroke", 1.0), ("next", "Next", "nextStroke", 0.0)] {
            GroupBox::new(tr(title), None).id_salt(("alternating_strokes_run", axis.option, run)).show(ui, |ui, _| {
                let count = tr(axis.count);
                Field::new(count.clone()).id_salt(("alternating_strokes_count", axis.option, run)).enabled(next_on).show(ui, |ui, _| {
                    pattern_count(ui, &mut pattern, (salt.as_str(), run), &count, min);
                });
                let current = pattern.get(stroke_key).cloned().unwrap_or(Value::Null);
                let id = format!("alternating_strokes_{}_{run}", axis.option);
                if let Some((key, value)) = stroke::table_stroke_fields(app, ui, &id, &current, next_on) {
                    let mut edited = current.as_object().cloned().unwrap_or_default();
                    edited.insert(key.into(), if key == "type" { stroke_type_param(value) } else { value });
                    pattern.insert(stroke_key.into(), Value::Object(edited));
                }
            });
        }
        for (key, label) in [("skipFirst", "Skip First"), ("skipLast", "Skip Last")] {
            let label = tr(label);
            Field::new(label.clone()).id_salt(("alternating_strokes_count", axis.option, key)).enabled(next_on).show(ui, |ui, _| {
                pattern_count(ui, &mut pattern, (salt.as_str(), key), &label, 0.0);
            });
        }
        preserve_local_check(ui, d, axis.preserve, &tr("Preserve Local Formatting"));
    });
    if next_on != on {
        d.fields.insert(axis.on.into(), json!(next_on));
    }
    if next_custom != custom {
        d.fields.insert(axis.custom.into(), json!(next_custom));
    }
    if pattern != before {
        d.fields.insert(axis.option.into(), Value::Object(pattern));
    }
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
    use egui_kittest::kittest::{NodeT as _, Queryable};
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

    /// Create Table (a selected frame) and Insert Table (a caret), opened over Text Frame Options with its preview on,
    /// end that preview: the frame goes back to its own options.
    #[test]
    fn create_and_insert_table_end_an_open_text_frame_options_preview() {
        for caret in [false, true] {
            let mut app = kit::app(1, false);
            let r = app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text", "text": "Hello"})).unwrap();
            let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
            if caret {
                app.run("text.select", json!({"story": r["story"], "anchor": 2})).unwrap();
            } else {
                app.run("selection.set", json!({"ids": [id.0]})).unwrap();
            }
            let columns = |app: &DesignApp| app.session.doc().unwrap().doc.item(id).unwrap().text_frame().unwrap().options.columns;
            let before = columns(&app);
            let mut d = Dialog::new("textFrameOptions", json!({}));
            super::super::seed_text_frame_options(&app, &mut d);
            d.fields.insert("columns".into(), json!((before + 2).to_string()));
            d.fields.insert("preview".into(), json!(true));
            super::super::text_frame_preview(&mut app, &mut d);
            assert_ne!(columns(&app), before, "caret={caret}: the preview shows on the page");
            app.ui.dialog = Some(d);
            let cmd = if caret { "app.insertTableDialog" } else { "app.createTableDialog" };
            app.run(cmd, json!({})).unwrap();
            assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("insertTable"), "{cmd} opens its dialog");
            assert_eq!(columns(&app), before, "{cmd}: the preview ended with the dialog it replaced");
            assert!(app.session.active().unwrap().interaction.is_none(), "{cmd}: no preview interaction is left open");
        }
    }

    /// Create Table's OK arms the table cursor in the document the dialog opened in: once another document is active
    /// (the control channel can switch it), OK refuses and arms nothing.
    #[test]
    fn create_table_ok_refuses_once_another_document_is_active() {
        let mut app = kit::app(1, false);
        app.run("app.createTableDialog", json!({})).unwrap();
        let d = app.ui.dialog.take().expect("Create Table opens its dialog");
        app.run("file.new", json!({"pages": 1, "facingPages": false, "width": 612.0, "height": 792.0})).unwrap();
        assert_eq!(app.session.documents().len(), 2);
        assert!(super::confirm_insert_table(&mut app, d).is_err(), "the dialog's document is not the active one");
        assert!(app.ui.table_cursor.is_none(), "no table cursor is armed for the other document");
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

    /// A 3×2 table with one header row, the caret in its first cell.
    fn options_app() -> DesignApp {
        let mut app = kit::app(1, false);
        app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "caret": true})).unwrap();
        app.run("table.insert", json!({"rows": 3, "cols": 2})).unwrap();
        app.run("table.options", json!({"headerRows": 1})).unwrap();
        app
    }

    fn options(h: &mut egui_kittest::Harness<'_, DesignApp>) -> Value {
        h.state_mut().run("table.get", json!({"cells": false})).unwrap()["options"].clone()
    }

    fn ok(h: &mut egui_kittest::Harness<'_, DesignApp>) {
        kit::click(h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none());
    }

    fn open_on(h: &mut egui_kittest::Harness<'_, DesignApp>, section: &str) {
        h.state_mut().run("app.tableOptionsDialog", json!({"section": section})).unwrap();
        kit::steps(h, 3);
    }

    /// Natural Tab reaches the Table Direction choice: one roving stop, on its picked entry.
    fn tab_to_direction(h: &mut egui_kittest::Harness<'_, DesignApp>) {
        let stops = h
            .query_all_by(|node| {
                matches!(node.role(), Role::Button | Role::ComboBox | Role::TextInput | Role::SpinButton | Role::CheckBox | Role::RadioButton)
            })
            .count();
        for _ in 0..=stops {
            if h.query_all_by_role(Role::RadioButton)
                .any(|node| node.is_focused() && matches!(node.accesskit_node().label().as_deref(), Some("Left to Right" | "Right to Left")))
            {
                return;
            }
            kit::key(h, egui::Key::Tab, egui::Modifiers::NONE);
        }
        panic!("natural Tab did not reach Table Direction");
    }

    /// Fit to Frame Width in Table Setup, turned on with the pointer and off with the keyboard: OK sends only it, as one
    /// undo step each time.
    #[test]
    fn table_options_fit_to_frame_width_turns_on_and_off() {
        let mut app = options_app();
        kit::open(&mut app, "app.tableOptionsDialog");
        let mut h = kit::harness_sized(app, egui::vec2(1200.0, 1600.0));
        let (undo, journal) = (kit::undo_steps(&h), kit::journal(&h, "table.options").len());
        kit::click(&mut h, &[Role::CheckBox], "Fit to Frame Width", 0);
        ok(&mut h);
        assert_eq!(options(&mut h)["fitToFrame"], true);

        kit::reopen(&mut h, "app.tableOptionsDialog");
        for _ in 0..40 {
            if h.get_by_role_and_label(Role::CheckBox, "Fit to Frame Width").is_focused() {
                break;
            }
            kit::key(&mut h, egui::Key::Tab, egui::Modifiers::NONE);
        }
        assert!(h.get_by_role_and_label(Role::CheckBox, "Fit to Frame Width").is_focused(), "Tab reaches it");
        kit::key(&mut h, egui::Key::Space, egui::Modifiers::NONE);
        ok(&mut h);
        assert!(options(&mut h).get("fitToFrame").is_none());
        let sent: Vec<Value> = kit::journal(&h, "table.options")[journal..].iter().map(|(_, p)| p.clone()).collect();
        assert_eq!(sent.iter().map(|p| p["fitToFrame"].clone()).collect::<Vec<_>>(), [json!(true), json!(false)]);
        assert!(sent.iter().all(|p| p.as_object().unwrap().len() == 3), "with story and table, nothing else: {sent:?}");
        assert_eq!(kit::undo_steps(&h), undo + 2);
    }

    /// Table Setup shows Table Direction only with Show Right-to-Left Features on, or for a table that is already right to
    /// left; Right to Left and OK make the table right to left.
    #[test]
    fn table_options_direction_follows_show_right_to_left_features() {
        let mut app = options_app();
        app.run("prefs.set", json!({"rtlFeatures": false})).unwrap();
        kit::open(&mut app, "app.tableOptionsDialog");
        let mut h = kit::harness_sized(app, egui::vec2(1200.0, 1600.0));
        assert!(h.query_by_label("Right to Left").is_none(), "hidden while the preference is off");
        h.state_mut().run("prefs.set", json!({"rtlFeatures": true})).unwrap();
        kit::steps(&mut h, 3);
        kit::click(&mut h, &[Role::RadioButton], "Right to Left", 0);
        ok(&mut h);
        assert_eq!(options(&mut h)["direction"], "rightToLeft");
        h.state_mut().run("prefs.set", json!({"rtlFeatures": false})).unwrap();
        kit::reopen(&mut h, "app.tableOptionsDialog");
        let _ = h.get_by_role_and_label(Role::RadioButton, "Right to Left");
    }

    /// Picking the direction the table has sends nothing; Right to Left by keyboard is one `table.options {direction}`
    /// and one undo step. Alternating row fills switch on and off, and Repeat Header toggles, each as one edit.
    #[test]
    fn table_options_direction_noop_and_option_toggles_keep_identity_payloads_and_undo() {
        let mut app = options_app();
        app.run("prefs.set", json!({"rtlFeatures": true})).unwrap();
        let before = app.run("table.get", json!({})).unwrap();
        kit::open(&mut app, "app.tableOptionsDialog");
        let mut h = kit::harness_sized(app, egui::vec2(1200.0, 1600.0));
        let doc = h.state().session.doc().unwrap().doc.clone();
        let undo = kit::undo_steps(&h);
        let journal = kit::journal(&h, "table.options").len();
        kit::click(&mut h, &[Role::RadioButton], "Left to Right", 0);
        ok(&mut h);
        assert_eq!(kit::journal(&h, "table.options").len(), journal, "the direction the table has is no edit");
        assert!(std::sync::Arc::ptr_eq(&h.state().session.doc().unwrap().doc, &doc));
        assert_eq!(kit::undo_steps(&h), undo);

        kit::reopen(&mut h, "app.tableOptionsDialog");
        tab_to_direction(&mut h);
        kit::key(&mut h, egui::Key::ArrowRight, egui::Modifiers::NONE);
        assert!(h.get_by_role_and_label(Role::RadioButton, "Right to Left").is_focused(), "the arrow moves within the choice");
        kit::key(&mut h, egui::Key::Space, egui::Modifiers::NONE);
        assert_eq!(kit::draft(&h).s("direction"), "rightToLeft");
        ok(&mut h);
        let sent: Vec<Value> = kit::journal(&h, "table.options")[journal..].iter().map(|(_, p)| p.clone()).collect();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["direction"], "rightToLeft");
        let keys: Vec<&String> = sent[0].as_object().unwrap().keys().filter(|k| !matches!(k.as_str(), "story" | "table")).collect();
        assert_eq!(keys, ["direction"], "only the edited option is sent");
        assert_eq!(kit::undo_steps(&h), undo + 1);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state_mut().run("table.get", json!({})).unwrap(), before);

        let journal = kit::journal(&h, "table.options").len();
        open_on(&mut h, "fills");
        kit::pick(&mut h, "Alternating Row Fills", "Every Other Row");
        ok(&mut h);
        assert!(options(&mut h)["altRows"].is_object());
        assert_eq!(kit::undo_steps(&h), undo + 1);
        open_on(&mut h, "fills");
        kit::pick(&mut h, "Alternating Row Fills", "None");
        ok(&mut h);
        assert!(options(&mut h)["altRows"].is_null());
        assert_eq!(kit::journal(&h, "table.options").len(), journal + 2);

        let journal = kit::journal(&h, "table.options").len();
        let undo = kit::undo_steps(&h);
        let repeat = options(&mut h)["repeatHeader"].as_bool().unwrap();
        open_on(&mut h, "headers");
        kit::pick(&mut h, "Repeat Header", if repeat { "Don't Repeat" } else { "Every Text Column" });
        ok(&mut h);
        let sent: Vec<Value> = kit::journal(&h, "table.options")[journal..].iter().map(|(_, p)| p.clone()).collect();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["repeatHeader"], json!(!repeat));
        assert_eq!(options(&mut h)["repeatHeader"], json!(!repeat));
        assert_eq!(kit::undo_steps(&h), undo + 1);
        kit::steps(&mut h, 3);
        assert_eq!(kit::journal(&h, "table.options").len(), journal + 1, "idle cannot repeat the edit");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(options(&mut h)["repeatHeader"], json!(repeat));
    }
}
