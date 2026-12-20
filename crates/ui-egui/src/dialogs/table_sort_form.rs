//! Table › Sort…: Sort By and Then By columns, each ascending or descending, on the framework's form components. OK
//! runs `table.sortRows` on the table and rows the dialog was opened for.

use craft_ui_widgets::choice::{Radio, RadioGroup};
use craft_ui_widgets::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft_ui_widgets::display::{Shade, Text};
use craft_ui_widgets::form::{Field, FieldGroup};
use craft_ui_widgets::layout_components::Stack;
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::runtime::focus::Initial;
use egui::Ui;
use serde_json::{Value, json};

use super::Dialog;
use super::framework::Form;
use crate::DesignApp;

/// The Sort dialog's id.
pub(crate) const ID: &str = "sortRows";
/// Table › Sort…. It has no text field, so the focus starts in its first control, Sort By.
pub(crate) const FORM: Form = Form::new(sort_form).width(420.0).initial_focus(Initial::First);

/// The Then By value for no second key.
const NONE: &str = "none";
/// How many characters of a header row's text a column's caption shows.
const HEADER_CHARS: usize = 30;

fn tr(app: &DesignApp, s: &str) -> String {
    crate::i18n::tr(&app.ui.language, s).to_owned()
}

/// Opens the Sort dialog on the target table: Sort By starts at the caret's column, and the dialog keeps the table and
/// the target rows, which decide whether the selected body rows or all of them are sorted (as `table.sortRows` does).
pub fn open(app: &mut DesignApp) {
    // A previewing dialog's interaction would otherwise stay open, and the rows read here would be the preview's.
    super::end_open_dialog_preview(app);
    let Ok(t) = app.run("table.get", json!({"cells": false})) else { return };
    let count = |v: &Value, k: &str| v[k].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
    let (h, f) = (count(&t, "headerRows"), count(&t, "footerRows"));
    let (nr, nc) = (t["rows"].as_array().map_or(0, Vec::len), t["columns"].as_array().map_or(0, Vec::len));
    let (r0, r1, c0) = (count(&t["range"], "r0"), count(&t["range"], "r1"), count(&t["range"], "c0"));
    let headers = header_texts(app, &t, h > 0, nc);
    let body_end = nr.saturating_sub(f);
    let selected = r1.min(body_end.saturating_sub(1)) > r0.max(h);
    let mut dialog = Dialog::new(
        ID,
        json!({
            "uid": app.session.active().map(|doc| doc.uid),
            "epoch": app.session.active().map(|doc| doc.identity_epoch),
            "story": t["story"],
            "table": t["table"],
            "rows": [r0, r1],
            "selected": selected,
            "bodyRows": body_end.saturating_sub(h),
            "headers": headers,
            "column": c0.min(nc.saturating_sub(1)).to_string(),
            "order": "ascending",
            "thenBy": NONE,
            "thenOrder": "ascending",
        }),
    );
    dialog.contents = app.session.active().map(|doc| doc.doc.clone());
    super::replace_dialog(app, dialog);
}

/// Each column's text in the first header row, on one line, when the table has header rows; empty strings otherwise.
fn header_texts(app: &DesignApp, t: &Value, has_header: bool, nc: usize) -> Vec<String> {
    let (Some(sid), Some(tid)) = (t["story"].as_u64(), t["table"].as_u64()) else { return vec![String::new(); nc] };
    let table = app.session.active().and_then(|st| st.doc.story(designcraft_doc::StoryId(sid))).and_then(|story| story.tables.get(&tid));
    let Some(table) = table.filter(|_| has_header) else { return vec![String::new(); nc] };
    let owners = table.owners();
    (0..nc)
        .map(|c| {
            let (r, oc) = owners.get(c).copied().unwrap_or((0, c));
            let text = table.cell(r, oc).map_or(String::new(), |cell| cell.text.text.split_whitespace().collect::<Vec<_>>().join(" "));
            text.chars().take(HEADER_CHARS).collect::<String>().trim_end().to_owned()
        })
        .collect()
}

/// The columns as the dropdowns list them: "Column n", and ": " with the header text when there is one.
fn column_entries(app: &DesignApp, d: &Dialog) -> Vec<(String, String)> {
    let headers: Vec<String> = d
        .fields
        .get("headers")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|v| v.as_str().unwrap_or_default().to_owned()).collect())
        .unwrap_or_default();
    let column = tr(app, "Column {n}");
    headers
        .iter()
        .enumerate()
        .map(|(c, header)| {
            let name = column.replace("{n}", &(c + 1).to_string());
            (c.to_string(), if header.is_empty() { name } else { format!("{name}: {header}") })
        })
        .collect()
}

fn sort_form(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let (title, sort_by, then_by, order) = (tr(app, "Sort"), tr(app, "Sort By:"), tr(app, "Then By:"), tr(app, "Order:"));
    let orders = [("ascending".to_owned(), tr(app, "Ascending")), ("descending".to_owned(), tr(app, "Descending"))];
    let columns = column_entries(app, d);
    let mut then_columns = vec![(NONE.to_owned(), tr(app, "None"))];
    then_columns.extend(columns.iter().cloned());
    let scope = if d.b("selected") {
        tr(app, "Sorts the selected body rows")
    } else {
        tr(app, "Sorts all {n} body rows").replace("{n}", &d.n("bodyRows").unwrap_or(0.0).to_string())
    };
    Stack::new().id_salt("table_sort_form").fill_width().show(ui, |ui, _| {
        FieldGroup::new(title.clone()).id_salt("table_sort_fields").show(ui, |ui, _| {
            Field::new(sort_by.clone()).id_salt("table_sort_by").show(ui, |ui, _| choice(ui, d, "column", sort_by.clone(), &columns));
            Field::new(order.clone()).id_salt("table_sort_order").show(ui, |ui, _| radios(ui, d, "order", &order, &orders, true));
            Field::new(then_by.clone()).id_salt("table_sort_then_by").show(ui, |ui, _| choice(ui, d, "thenBy", then_by.clone(), &then_columns));
            let then = d.s("thenBy") != NONE;
            Field::new(order.clone())
                .id_salt("table_sort_then_order")
                .enabled(then)
                .show(ui, |ui, _| radios(ui, d, "thenOrder", &order, &orders, then));
        });
        Text::new(scope.clone()).shade(Shade::Muted).show(ui);
        if let Some(status) = d.fields.get("status").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            Text::new(crate::i18n::tr(&app.ui.language, status).to_owned()).show(ui);
        }
    });
    None
}

/// A dropdown over the string draft field `key`: `entries` are the values and their captions.
fn choice(ui: &mut Ui, d: &mut Dialog, key: &str, label: String, entries: &[(String, String)]) {
    let current = d.s(key);
    let entries: Vec<Entry<String>> = entries.iter().map(|(value, caption)| Entry::new(value.clone(), caption.clone())).collect();
    let out = Select::new(label, Bind::given(current.clone()), &entries).id_salt(("table_sort_select", key)).show(ui);
    if let Some(next) = out.events.committed().filter(|next| **next != current) {
        d.fields.insert(key.into(), json!(next));
    }
}

/// Ascending and Descending over the draft field `key`, named `label`; disabled (and shown so) unless `enabled`.
fn radios(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str, entries: &[(String, String)], enabled: bool) {
    let before = d.s(key);
    let shown = RadioGroup::new(label.to_owned(), Bind::given(before.clone())).id_salt(("table_sort_order", key)).show(ui, |ui, _| {
        Stack::new().show(ui, |ui, _| {
            for (value, caption) in entries {
                Radio::new(value.clone()).label(caption.clone()).id_salt(("table_sort_radio", key, value.as_str())).enabled(enabled).show(ui);
            }
        });
    });
    let mut next = before.clone();
    for event in shown.output.events {
        event.apply(&mut next);
    }
    if next != before {
        d.fields.insert(key.into(), json!(next));
    }
}

/// OK: sorts the rows the dialog was opened for. A refusal keeps the dialog open with the reason as its status line,
/// announced.
pub(crate) fn confirm(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    // The table belongs to the document the dialog was opened for: that document becomes active first, and when it
    // has closed, nothing is sorted. A reverted or edited document is refused.
    let has_uid = d.fields.get("uid").and_then(Value::as_u64).is_some();
    match super::table_forms::draft_document(app, &d)? {
        Some(i) if app.session.active_index() != Some(i) => {
            app.run("file.activate", json!({"index": i}))?;
        }
        None if has_uid => return Ok(Value::Null),
        _ => {}
    }
    let column = |key: &str| d.s(key).parse::<u64>().map_or(Value::Null, |c| json!(c));
    let p = json!({
        "story": d.fields.get("story"),
        "table": d.fields.get("table"),
        "rows": d.fields.get("rows"),
        "column": column("column"),
        "descending": d.s("order") == "descending",
        "thenBy": column("thenBy"),
        "thenDescending": d.s("thenOrder") == "descending",
    });
    let r = app.run("table.sortRows", p);
    if let Err(e) = &r {
        let mut held = d;
        held.fields.insert("status".into(), json!(e));
        held.announce_status = true;
        app.ui.dialog = Some(held);
    }
    r
}
