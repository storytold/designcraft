//! Framework forms of Find/Change (Text, GREP, Glyph and Object, with the Find and Change Format Settings over it), Find/Replace
//! Font and User Dictionary. They edit the drafts and run the commands the native bodies do: the buttons that act at once
//! (Find Next, Change, Change All, Count, Add, Remove) call the same engine commands, and OK, Cancel and Done go through
//! the host's `confirm` and `cancel`.

use super::frame_forms::{field, message, text};
use super::special_codes::{SpecialPickerMode, insert_special_token, special_menu_body};
use super::text_forms::pick_list;
use super::{CHANGE_FORMAT, CharFields, Dialog, FIND_FORMAT, FORMAT_EDIT, FORMAT_SECTIONS};
use super::{char_sections, framework::Form};
use crate::DesignApp;
use craft_ui_panels::dialog::Dialog as FrameworkDialog;
use craft_ui_panels::sections::{DialogRole, FooterButton, GroupBox};
use craft_ui_widgets::buttons::{Button, IconButton};
use craft_ui_widgets::choice::Segmented;
use craft_ui_widgets::contract::{Bind, Entry, Gap, LeastHeight, Pad, PopupKind, Props as _, Scroll, Show as _, ShowContainer as _, Sizing, Trigger};
use craft_ui_widgets::display::{Divider, Text};
use craft_ui_widgets::form::{Field, FieldGroup, Help};
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::menu::Menu;
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::primitives::IconSpec;
use craft_ui_widgets::runtime::overlay::Backdrop;
use craft_ui_widgets::style::{SurfaceKind, TypeRole};
use craft_ui_widgets::text::TextField;
use designcraft_doc::ItemId;
use egui::Ui;
use serde_json::{Map, Value, json};

/// Find/Change.
pub(crate) const FIND_CHANGE: Form = Form::new(find_change);
/// Find/Replace Font.
pub(crate) const FIND_FONT: Form = Form::new(find_font);
/// User Dictionary.
pub(crate) const USER_DICTIONARY: Form = Form::new(user_dictionary);

/// The height of a format box, as InDesign gives it: room for a few lines of what is specified.
const FORMAT_BOX_HEIGHT: f32 = 50.0;

/// How many fonts the Find/Replace Font list shows before it scrolls.
const FONT_LIST_ROWS: usize = 8;

/// A picker over `current` from `options` (value, caption), with the value picked in this pass. A value none of them has
/// shows as the placeholder.
pub(super) fn picker(ui: &mut Ui, salt: &str, label: &str, current: &str, options: &[(String, String)], searchable: bool) -> Option<String> {
    let entries: Vec<Entry<String>> = options.iter().map(|(value, caption)| Entry::new(value.clone(), caption.clone())).collect();
    let mut picker =
        Select::new(label.to_owned(), Bind::given(current.to_owned()), &entries).keeps_name(true).id_salt(("find_picker", salt.to_owned()));
    if searchable {
        picker = picker.searchable();
    }
    if !options.iter().any(|(value, _)| value == current) {
        picker = picker.placeholder(current.to_owned());
    }
    picker.show(ui).events.committed().cloned().filter(|next| next != current)
}

/// A line of wrapping text.
fn line(ui: &mut Ui, text: &str) {
    Text::new(text.to_owned()).sizing(Sizing::FillWidth).show(ui);
}

/// A bold heading.
fn heading(ui: &mut Ui, text: &str) {
    Text::new(text.to_owned()).role(TypeRole::BodyStrong).show(ui);
}

// ---------------------------------------------------------------------------------------------------------------------
// Find/Change

fn find_change(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let modes = [
        Entry::new("text".to_owned(), tr("Text")),
        Entry::new("grep".to_owned(), tr("GREP")),
        Entry::new("glyph".to_owned(), tr("Glyph")),
        Entry::new("object".to_owned(), tr("Object")),
    ];
    Stack::new().id_salt("find_change").fill_width().show(ui, |ui, _| {
        let mode = super::find_mode(d);
        let out = Segmented::new(tr("Find/Change"), Bind::given(mode.to_owned()), &modes).id_salt("find_change_mode").show(ui);
        if let Some(next) = out.events.committed().cloned().filter(|next| next != mode)
            && d.set_field("mode", json!(next))
        {
            app.session.reset_find_scope();
        }
        match super::find_mode(d) {
            "object" => object_page(app, ui, d, &lang),
            "glyph" => super::find_glyph::glyph_page(app, ui, d, &lang),
            _ => text_page(app, ui, d, &lang),
        }
        if d.fields.get(FORMAT_EDIT).is_some_and(Value::is_object) {
            format_settings(app, ui, d);
        }
    });
    // Another dialog can take its place without closing it.
    app.last_find = super::find_query(d);
    None
}

/// Find/Change › Object: the Find and Change Object Format boxes, kind, layer and label, and Find Next, Change, Change
/// All, Change/Find and Find All over objects.
fn object_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog, lang: &str) {
    use super::object_format;
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let any = || (String::new(), tr("(any)"));
    let kinds: Vec<(String, String)> =
        std::iter::once(any()).chain(["text", "graphic", "shape", "line", "group"].iter().map(|kind| ((*kind).to_owned(), tr(kind)))).collect();
    let layers: Vec<(String, String)> = std::iter::once(any())
        .chain(app.session.active().into_iter().flat_map(|st| st.doc.layers.iter().map(|l| (l.name.clone(), l.name.clone())).collect::<Vec<_>>()))
        .collect();
    object_format::format_box(ui, d, lang, true);
    FieldGroup::new(tr("Find")).id_salt("find_objects").show(ui, |ui, _| {
        for (key, label, options) in [("objKind", "Kind:", &kinds), ("objLayer", "Layer:", &layers)] {
            field(ui, &tr(label), key, |ui| {
                if let Some(next) = picker(ui, key, &tr(label), &d.s(key), options, false) {
                    d.fields.insert(key.into(), json!(next));
                }
            });
        }
        field(ui, &tr("Label:"), "objLabel", |ui| {
            text(ui, d, "objLabel", &tr("Label:"), true);
        });
    });
    object_format::format_box(ui, d, lang, false);
    let criteria = object_format::criteria(d);
    let change = object_format::change(d);
    let selected = app.session.active().is_some_and(|st| !st.selection.items.is_empty());
    let mut change_params = criteria.clone();
    change_params["change"] = change.clone().unwrap_or_else(|| json!({}));
    let mut change_selected = change_params.clone();
    change_selected["selected"] = json!(true);
    // The status is stored in English and translated where it is shown.
    let next_status = |r: Result<Value, String>| match r {
        Ok(Value::Null) => "No matches".to_string(),
        Ok(_) => "Found".to_string(),
        Err(e) => e,
    };
    let changed = |r: Result<Value, String>| match r {
        Ok(v) => format!("{} changed", v["changed"].as_u64().unwrap_or(0)),
        Err(e) => e,
    };
    let mut status = None;
    Row::new().id_salt("find_objects_actions").show(ui, |ui, _| {
        if Button::new(tr("Find Next")).id_salt("find_next_object").show(ui).clicked() {
            status = Some(next_status(app.run("find.nextObject", criteria.clone())));
        }
        // Change acts on the selected objects that meet the criteria; nothing changes without a Change Object Format.
        if Button::new(tr("Change")).id_salt("change_object").enabled(selected && change.is_some()).show(ui).clicked() {
            status = Some(changed(app.run("find.changeObjects", change_selected.clone())));
        }
        if Button::new(tr("Change All")).id_salt("change_all_objects").enabled(change.is_some()).show(ui).clicked() {
            status = Some(changed(app.run("find.changeObjects", change_params.clone())));
        }
        if Button::new(tr("Change/Find")).id_salt("change_find_object").enabled(selected && change.is_some()).show(ui).clicked() {
            let r = app.run("find.changeObjects", change_selected.clone()).and_then(|_| app.run("find.nextObject", criteria.clone()));
            status = Some(next_status(r));
        }
        if Button::new(tr("Find All")).id_salt("find_all_objects").show(ui).clicked() {
            status = Some(match app.run("find.objects", criteria.clone()) {
                Ok(r) => {
                    let ids: Vec<ItemId> = r["ids"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(ItemId).collect();
                    let template = if crate::canvas::hidden::any_unseen(app, &ids) { SOME_UNSEEN } else { "{count} found" };
                    template.replace("{count}", &ids.len().to_string())
                }
                Err(e) => e,
            });
        }
    });
    if let Some(status) = status {
        set_status(d, status, None);
    }
    let status = d.s("status");
    if !status.is_empty() {
        message(ui, &find_change_status(lang, &status));
    }
    if d.fields.get(object_format::EDIT).is_some_and(Value::is_object) {
        object_format::options_dialog(app, ui, d);
    }
}

/// Find/Change's messages with a count, as they are stored (in English, the count filled in).
const FIND_CHANGE_COUNTS: [&str; 7] =
    ["{count} match(es)", "{count} replacement(s) made", "{count} found", SOME_UNSEEN, "{count} changed", TABLES_SKIPPED, RETURNS_KEPT];

/// What Find All says when it left objects unselected because no view shows them.
const SOME_UNSEEN: &str = "{count} found; those on hidden spreads are not selected";

/// What Change says about matches it left alone because of a table: the table itself, and a return that gives a table
/// its paragraph or a place where a copied table would part a table from its caption.
const TABLES_SKIPPED: &str = "{count} match(es) skipped: a table is not changed as text";
const RETURNS_KEPT: &str = "{count} match(es) kept: a table keeps its own paragraph and its caption";

/// A Find/Change status in `lang`: a count message by its template, anything else as [`crate::i18n::tr`] has it.
pub(super) fn find_change_status(lang: &str, status: &str) -> String {
    for template in FIND_CHANGE_COUNTS {
        if let Some((before, after)) = template.split_once("{count}")
            && let Some(count) = status.strip_prefix(before).and_then(|s| s.strip_suffix(after))
            && !count.is_empty()
            && count.bytes().all(|b| b.is_ascii_digit())
        {
            return crate::i18n::tr(lang, template).replace("{count}", count);
        }
    }
    crate::i18n::tr(lang, status).to_string()
}

/// What the live region says for Find/Change's status: the status as the dialog shows it, and the notes under it.
pub(super) fn find_change_announcement(lang: &str, d: &Dialog) -> String {
    let mut lines = vec![find_change_status(lang, &d.s("status"))];
    lines.extend(status_notes(lang, d));
    lines.join(". ")
}

/// The notes under Find/Change's status, in `lang`: what the Change that made it left alone or left out.
fn status_notes(lang: &str, d: &Dialog) -> Vec<String> {
    let tables = d.fields.get(TABLE_NOTES).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    let mut notes: Vec<String> = tables.map(|note| find_change_status(lang, note)).collect();
    if d.b(OBJECTS_LEFT_OUT) {
        notes.push(crate::i18n::tr(lang, "Objects in the clipboard were left out").to_string());
    }
    notes
}

/// What the `find.change` result `r` says it left alone because of tables, as status messages in English.
fn table_notes(r: &Value) -> Vec<String> {
    [("tablesSkipped", TABLES_SKIPPED), ("returnsKept", RETURNS_KEPT)]
        .into_iter()
        .filter_map(|(key, note)| Some(note.replace("{count}", &r[key].as_u64().filter(|n| *n > 0)?.to_string())))
        .collect()
}

/// The status line for an OK that only closes Find/Change.
pub(super) const NOT_CHANGED_AGAIN: &str = "OK changed nothing more; Change All changes every match";

/// The status line for a Change All made as Find/Change closes: what it left alone because of tables, if anything.
pub(super) fn closing_status(lang: &str, r: &Value) -> Option<String> {
    let notes = table_notes(r);
    let made = format!("{} replacement(s) made", r["count"]);
    (!notes.is_empty()).then(|| std::iter::once(&made).chain(&notes).map(|line| find_change_status(lang, line)).collect::<Vec<_>>().join(". "))
}

/// Find/Change's Search picker, for text, GREP and glyph searches: a change of domain lets go of the bounds a Selection
/// search keeps.
pub(super) fn scope_field(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let scopes: Vec<(String, String)> = [("allDocuments", "All Documents"), ("document", "Document"), ("story", "Story"), ("selection", "Selection")]
        .iter()
        .map(|(value, caption)| ((*value).to_owned(), tr(caption)))
        .collect();
    field(ui, &tr("Search:"), "scope", |ui| {
        if let Some(next) = picker(ui, "scope", &tr("Search:"), &d.s("scope"), &scopes, false)
            && d.set_field("scope", json!(next))
        {
            app.session.reset_find_scope();
        }
    });
}

/// Find/Change › Text and GREP.
fn text_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let (find_formatted, change_formatted) = (super::format_set(d, FIND_FORMAT), super::format_set(d, CHANGE_FORMAT));
    let find_help = find_formatted.then(|| tr("With a Find Format, only text that has it is found; with nothing in Find what, all text that has it"));
    let change_help = change_formatted.then(|| tr("With a Change Format and nothing in Change to, the found text stays and is only formatted"));
    let grep = super::find_mode(d) == "grep";
    FieldGroup::new(tr("Find/Change")).id_salt("find_text").show(ui, |ui, _| {
        for (caption, key, help, find_field) in [("Find what:", "find", &find_help, true), ("Change to:", "change", &change_help, false)] {
            let mut f = Field::new(tr(caption)).id_salt(("find_field", key));
            if let Some(help) = help {
                f = f.help(Help::Text(help.clone().into()));
            }
            f.show(ui, |ui, _| {
                let mode = match (grep, find_field) {
                    (false, find) => SpecialPickerMode::Text { find },
                    (true, true) => SpecialPickerMode::GrepFind,
                    (true, false) => SpecialPickerMode::GrepChange { allow_found: !find_formatted || !d.s("find").is_empty() },
                };
                find_text_field(ui, d, key, &tr(caption), lang, mode);
            });
        }
        scope_field(app, ui, d, lang);
    });
    Row::new().id_salt("find_options").show(ui, |ui, _| {
        // The box shows the mode's default until it is changed, and goes on following the mode.
        let unset = d.fields.get("caseSensitive").and_then(serde_json::Value::as_bool).is_none();
        if unset {
            d.fields.insert("caseSensitive".into(), json!(grep));
        }
        super::frame_forms::check(ui, d, "caseSensitive", &tr("Case sensitive"), true);
        if unset && d.b("caseSensitive") == grep {
            d.fields.remove("caseSensitive");
        }
        super::frame_forms::check(ui, d, "wholeWord", &tr("Whole word"), true);
    });
    format_box(ui, d, lang, true);
    format_box(ui, d, lang, false);
    let params = super::find_change_params(d);
    // Change and Change/Find act on the text Find Next found.
    let mut found = params.clone();
    found["found"] = json!(true);
    let selected = app.session.active().and_then(|st| st.selection.text).is_some_and(|t| !t.is_caret());
    // The status is stored in English and translated where it is shown.
    let next_status = |r: Result<Value, String>| match r {
        Ok(Value::Null) => "No matches".to_string(),
        Ok(_) => "Found".to_string(),
        Err(e) => e,
    };
    let changed = |r: Result<Value, String>| match r {
        Ok(v) => format!("{} replacement(s) made", v["count"]),
        Err(e) => e,
    };
    // What a Change left alone or left out goes under the count.
    let mut status = None;
    let mut change = None;
    Row::new().id_salt("find_actions").show(ui, |ui, _| {
        if Button::new(tr("Find Next")).id_salt("find_next").show(ui).clicked() {
            let r = app.run("find.next", params.clone());
            status = Some(next_status(r));
        }
        if Button::new(tr("Change")).id_salt("find_change").enabled(selected).show(ui).clicked() {
            let r = super::run_find_change(app, d, found.clone());
            change = r.clone().ok();
            status = Some(changed(r));
        }
        if Button::new(tr("Change All")).id_salt("find_change_all").show(ui).clicked() {
            let r = super::run_find_change(app, d, params.clone());
            change = r.clone().ok();
            status = Some(changed(r));
        }
        if Button::new(tr("Change/Find")).id_salt("find_change_find").enabled(selected).show(ui).clicked() {
            let r = super::run_find_change(app, d, found.clone());
            change = r.clone().ok();
            let r = r.and_then(|_| app.run("find.next", params.clone()));
            status = Some(next_status(r));
        }
        if Button::new(tr("Count")).id_salt("find_count").show(ui).clicked() {
            let r = match app.run("find.find", params.clone()) {
                Ok(v) => format!("{} match(es)", v.as_array().map_or(0, |a| a.len())),
                Err(e) => e,
            };
            status = Some(r);
        }
    });
    if let Some(status) = status {
        set_status(d, status, change.as_ref());
    }
    let status = d.s("status");
    if !status.is_empty() {
        message(ui, &find_change_status(lang, &status));
    }
    for note in status_notes(lang, d) {
        message(ui, &note);
    }
}

/// Stores a new Find/Change status, with the notes for the result of the `find.change` that made it (`change`), and
/// announces it.
pub(super) fn set_status(d: &mut Dialog, status: String, change: Option<&Value>) {
    d.fields.insert("status".into(), json!(status));
    d.fields.insert(OBJECTS_LEFT_OUT.into(), json!(change.is_some_and(|r| r["clipboardObjectsLeftOut"] == json!(true))));
    d.fields.insert(TABLE_NOTES.into(), json!(change.map(table_notes).unwrap_or_default()));
    d.announce_status = true;
}

/// The draft field that says the last Change left the clipboard's objects out.
const OBJECTS_LEFT_OUT: &str = "statusObjectsLeftOut";

/// The draft field with the last Change's [`table_notes`].
const TABLE_NOTES: &str = "statusTableNotes";

#[derive(Clone, Default)]
struct FieldCaret {
    text: String,
    caret: usize,
    /// A pick from the special-character menu moved the caret: the field takes the keyboard back on the next pass, once the
    /// menu has closed, so typing goes in at the caret.
    refocus: bool,
}

/// Find/Change text field (`Find what:` / `Change to:`) with a special-character menu button that inserts into the
/// current caret position.
fn find_text_field(ui: &mut Ui, d: &mut Dialog, key: &str, caption: &str, lang: &str, mode: SpecialPickerMode) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let find_field = matches!(mode, SpecialPickerMode::Text { find: true } | SpecialPickerMode::GrepFind);
    let caret_id = ui.make_persistent_id(("find_field_caret", key));
    let mut value = d.s(key);
    let mut state = ui.ctx().data(|data| data.get_temp::<FieldCaret>(caret_id)).filter(|s| s.text == value).unwrap_or_else(|| FieldCaret {
        text: value.clone(),
        caret: value.len(),
        refocus: false,
    });
    let mut picked = None;
    Row::new().id_salt(("find_field_row", key)).show(ui, |ui, _| {
        let out = TextField::new(caption.to_owned(), Bind::given(value.clone()))
            .caret(Bind::bound(&mut state.caret))
            .id_salt(("frame_form_text", key))
            .limit(None::<usize>)
            .show(ui);
        // A measuring run moves no focus, so the request stays until a run takes it.
        if state.refocus && craft_ui_widgets::runtime::focus::request(ui.ctx(), craft_ui_widgets::runtime::focus::FocusTarget::Id(out.response.id)) {
            state.refocus = false;
        }
        if let Some(next) = out.events.landed().filter(|next| **next != value).cloned() {
            value = next;
            state.text = value.clone();
            d.fields.insert(key.into(), json!(value));
        }
        let picker_label = tr(if find_field { "Insert Special Character for Find" } else { "Insert Special Character for Change" });
        let opener = IconButton::new(IconSpec::svg(crate::icons::id("chevron-right")))
            .id_salt(("find_special", key))
            .label(picker_label.clone())
            .tooltip(picker_label.clone())
            .popup(PopupKind::Menu)
            .show(ui);
        let _ = Menu::new(picker_label).id_salt(("find_special_menu", key)).opened_by(&opener.response, Trigger::Click).show(ui, |ui, _| {
            special_menu_body(ui, lang, mode, &mut picked);
        });
    });
    if let Some(pick) = picked {
        state.caret = insert_special_token(&mut value, state.caret, &pick.open, pick.close, mode.grep());
        state.text = value.clone();
        state.refocus = true;
        d.fields.insert(key.into(), json!(value));
    }
    ui.ctx().data_mut(|data| data.insert_temp(caret_id, state));
}

/// Find/Change's Find Format (`find`) or Change Format: what the found text must have or what Change All also gives the
/// changed text, with a button that opens its settings and one that clears it.
fn format_box(ui: &mut Ui, d: &mut Dialog, lang: &str, find: bool) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let (key, label, specify) = if find {
        (FIND_FORMAT, "Find Format:", "Specify attributes to find")
    } else {
        (CHANGE_FORMAT, "Change Format:", "Specify attributes to change")
    };
    let summary = super::format_summary(lang, d.fields.get(key));
    Stack::new().id_salt(("find_format_box", key)).fill_width().show(ui, |ui, _| {
        Text::new(tr(label)).show(ui);
        // A sunken box that lists what is specified, with the specify and clear buttons at its side.
        Row::new().id_salt(("find_format_row", key)).fill_width().least_height(LeastHeight::Points(FORMAT_BOX_HEIGHT)).show(ui, |ui, _| {
            Stack::new().id_salt(("find_format_summary", key)).surface(SurfaceKind::Sunken).pad(Pad::Regular).fill().show(ui, |ui, _| {
                if !summary.is_empty() {
                    Text::new(summary.clone()).sizing(Sizing::FillWidth).show(ui);
                }
            });
            Stack::new().id_salt(("find_format_buttons", key)).show(ui, |ui, _| {
                let specify = tr(specify);
                if IconButton::new(IconSpec::svg(crate::icons::id("find-format")))
                    .id_salt(("find_format_specify", key))
                    .label(specify.clone())
                    .tooltip(specify)
                    .show(ui)
                    .clicked()
                {
                    let current = d.fields.get(key).cloned().unwrap_or_default();
                    let mut edit = Map::new();
                    edit.insert("for".into(), json!(if find { "find" } else { "change" }));
                    edit.insert("section".into(), json!("style"));
                    for name in ["charStyle", "paraStyle"] {
                        if let Some(v) = current.get(name) {
                            edit.insert(name.into(), v.clone());
                        }
                    }
                    for (k, v) in current.get("chars").and_then(Value::as_object).into_iter().flatten() {
                        edit.insert(format!("c.{k}"), v.clone());
                    }
                    d.fields.insert(FORMAT_EDIT.into(), Value::Object(edit));
                }
                let clear = tr("Clear specified attributes");
                if IconButton::new(IconSpec::svg(crate::icons::id("trash")))
                    .id_salt(("find_format_clear", key))
                    .label(clear.clone())
                    .tooltip(clear)
                    .show(ui)
                    .clicked()
                {
                    d.fields.remove(key);
                }
            });
        });
    });
}

/// Find or Change Format Settings, over Find/Change: Style Options (the character and paragraph style the found text has
/// or the changed text gets, [Any Style] for none), then the character sections of Character Style Options with every
/// field blank (any value, or left as it is). OK makes it the Find or Change Format, Cancel drops it.
fn format_settings(app: &DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let lang = app.ui.language.as_str();
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let Some(doc) = app.session.active().map(|st| st.doc.clone()) else {
        d.fields.remove(FORMAT_EDIT);
        return;
    };
    let mut fd = Dialog::new("changeFormat", d.fields.get(FORMAT_EDIT).cloned().unwrap_or_default());
    fd.unit = d.unit;
    if fd.s("section").is_empty() {
        fd.fields.insert("section".into(), json!("style"));
    }
    let find = fd.s("for") == "find";
    let base = json!({});
    let cf = CharFields { base: &base, sparse: true };
    let mut opened = true;
    let dialog = FrameworkDialog::new(tr(if find { "Find Format Settings" } else { "Change Format Settings" }))
        .id_salt("find_format_settings")
        .opened(Bind::bound(&mut opened))
        .enabled(ui.is_enabled())
        .backdrop(Backdrop::None)
        .closable(false)
        .outer_gesture(false)
        .close_on_enter(true)
        .buttons([FooterButton::new(tr("OK"), DialogRole::Accept).stays_open(true), FooterButton::new(tr("Cancel"), DialogRole::Cancel)]);
    let out = super::framework::in_own_window(dialog, super::framework::own_windows(app), true)
        .show(ui, |ui, _| {
            let section = fd.s("section");
            Row::new().id_salt("find_format_layout").fill_width().gap(Gap::Section).show(ui, |ui, _| {
                let captioned: Vec<(&str, String)> = FORMAT_SECTIONS.iter().map(|(id, caption)| (*id, tr(caption))).collect();
                if let Some(next) = super::framework::section_list(ui, "find_format_sections", tr("Format Settings"), &captioned, &section) {
                    fd.fields.insert("section".into(), json!(next));
                    ui.ctx().request_repaint();
                }
                Divider::vertical().show(ui);
                Stack::new().id_salt("find_format_page").fill_width().show(ui, |ui, _| match section.as_str() {
                    "chars" => char_sections::basic(app, ui, &mut fd, &cf),
                    "advanced" => char_sections::advanced(app, ui, &mut fd, &cf),
                    "color" => char_sections::color(app, ui, &mut fd, &cf, &doc),
                    "openType" => char_sections::open_type(app, ui, &mut fd, &cf),
                    "underline" => char_sections::line(app, ui, &mut fd, &cf, &doc, "underline"),
                    "strikethrough" => char_sections::line(app, ui, &mut fd, &cf, &doc, "strikethrough"),
                    _ => style_options(lang, ui, &mut fd, &doc.styles),
                });
            });
        })
        .output;
    if out.picked == Some(0) {
        d.fields.remove(FORMAT_EDIT);
        let mut format = Map::new();
        for key in ["charStyle", "paraStyle"] {
            if let Some(v) = fd.fields.get(key).filter(|v| v.is_string()) {
                format.insert(key.into(), v.clone());
            }
        }
        let chars: Map<String, Value> =
            fd.fields.iter().filter(|(_, v)| !v.is_null()).filter_map(|(k, v)| Some((k.strip_prefix("c.")?.to_string(), v.clone()))).collect();
        if !chars.is_empty() {
            format.insert("chars".into(), Value::Object(chars));
        }
        let key = if find { FIND_FORMAT } else { CHANGE_FORMAT };
        if format.is_empty() {
            d.fields.remove(key);
        } else {
            d.fields.insert(key.into(), Value::Object(format));
        }
    } else if out.closed.is_some() {
        d.fields.remove(FORMAT_EDIT);
    } else {
        d.fields.insert(FORMAT_EDIT.into(), Value::Object(fd.fields));
    }
}

/// Format Settings › Style Options: the character and paragraph style ([Any Style]: any, or as it is).
fn style_options(lang: &str, ui: &mut Ui, fd: &mut Dialog, styles: &designcraft_doc::Styles) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let any = tr("[Any Style]");
    let named = |names: Vec<&str>| -> Vec<(String, String)> {
        std::iter::once((String::new(), any.clone()))
            .chain(names.into_iter().map(|n| (n.to_owned(), crate::i18n::style_name(lang, n).to_string())))
            .collect()
    };
    let chars = named(styles.character.iter().map(|s| s.name.as_str()).collect());
    let paras = named(styles.paragraph.iter().map(|s| s.name.as_str()).collect());
    heading(ui, &tr("Style Options"));
    FieldGroup::new(tr("Style Options")).id_salt("find_format_styles").show(ui, |ui, _| {
        for (key, label, options) in [("charStyle", "Character Style:", &chars), ("paraStyle", "Paragraph Style:", &paras)] {
            field(ui, &tr(label), key, |ui| {
                let current = fd.fields.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
                if let Some(next) = picker(ui, key, &tr(label), &current, options, false) {
                    if next.is_empty() {
                        fd.fields.remove(key);
                    } else {
                        fd.fields.insert(key.into(), json!(next));
                    }
                }
            });
        }
    });
}

// ---------------------------------------------------------------------------------------------------------------------
// Find/Replace Font

/// The family a replacement keeps its style in: the style of the same name, else Regular, else the first.
fn replacement_style(styles: &[String], preferred: &str) -> Option<String> {
    styles
        .iter()
        .find(|s| s.eq_ignore_ascii_case(preferred))
        .or_else(|| styles.iter().find(|s| s.eq_ignore_ascii_case("Regular")))
        .or_else(|| styles.first())
        .cloned()
}

fn find_font(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    // Listed once when the dialog opens (it scans every story).
    if !d.fields.contains_key("_fonts") {
        let list = app.session.execute("font.list", &json!({})).unwrap_or_default();
        d.fields.insert("_fonts".into(), list);
    }
    let fonts = d.fields.get("_fonts").and_then(Value::as_array).cloned().unwrap_or_default();
    if !fonts.iter().any(|font| font["family"] == d.s("family") && font["style"] == d.s("style"))
        && let Some(font) = fonts.first()
    {
        d.fields.insert("family".into(), font["family"].clone());
        d.fields.insert("style".into(), font["style"].clone());
    }
    let key = format!("{}\n{}", d.s("family"), d.s("style"));
    if let Some(font) = fonts.iter().find(|f| f["family"] == d.s("family") && f["style"] == d.s("style"))
        && d.s("_fontKey") != key
    {
        d.fields.insert("_fontKey".into(), json!(key));
        d.fields.insert("toFamily".into(), font["replacementFamily"].clone());
        d.fields.insert("toStyle".into(), font["replacementStyle"].clone());
    }
    if d.s("toFamily").is_empty() {
        d.fields.insert("toFamily".into(), json!(designcraft_fonts::FALLBACK_FAMILY));
    }
    let db = crate::panels::fonts(app);
    let styles = db.styles(&d.s("toFamily"));
    if !styles.iter().any(|style| *style == d.s("toStyle"))
        && let Some(style) = replacement_style(&styles, &d.s("style"))
    {
        d.fields.insert("toStyle".into(), json!(style));
    }
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let missing = |f: &Value| f["missing"] == true || f["styleMissing"] == true;
    let english = app.session.prefs.show_font_names_in_english;
    let families: Vec<(String, String)> = crate::panels::font_menu(app).iter().map(|f| (f.family.clone(), f.label(english).to_owned())).collect();
    let style_options: Vec<(String, String)> = styles.iter().map(|s| (s.clone(), s.clone())).collect();
    let missing_count = fonts.iter().filter(|f| missing(f)).count();
    let at = fonts.iter().position(|f| f["family"] == d.s("family") && f["style"] == d.s("style")).unwrap_or(0);
    let rendered = fonts.get(at).filter(|f| f["family"] == d.s("family") && f["style"] == d.s("style")).map(|font| {
        format!(
            "{}: {} {}",
            tr("Currently Rendered With"),
            font["resolvedFamily"].as_str().unwrap_or(""),
            font["resolvedStyle"].as_str().unwrap_or("")
        )
    });
    Stack::new().id_salt("find_font").fill_width().show(ui, |ui, _| {
        if d.b("onOpen") && fonts.iter().any(missing) {
            line(ui, &tr("This document uses unavailable fonts. Choose replacements, or select Done to continue with fallback fonts."));
        }
        if !d.s("error").is_empty() {
            line(ui, &d.s("error"));
        }
        // In a browser, which can't look beside the file: the package folder (or its Document Fonts folder) brings the
        // document's own fonts, as opening it on the desktop does.
        if missing_count > 0
            && app.services.pick_folder.is_some()
            && Button::new(tr("Choose the Document's Folder…")).id_salt("find_font_document_folder").show(ui).clicked()
            && let Err(e) = app.pick_folder("documentFonts")
        {
            d.fields.insert("error".into(), json!(e));
        }
        line(
            &mut *ui,
            &tr("Fonts in Document: {count}    Missing: {missing}")
                .replace("{count}", &fonts.len().to_string())
                .replace("{missing}", &missing_count.to_string()),
        );
        let labels: Vec<String> = fonts
            .iter()
            .map(|f| {
                format!("{}{} {}", if missing(f) { "\u{26A0} " } else { "" }, f["family"].as_str().unwrap_or(""), f["style"].as_str().unwrap_or(""))
            })
            .collect();
        if let Some(next) = pick_list(ui, "find_font_list", &tr("Fonts in Document"), &labels, Some(at), FONT_LIST_ROWS)
            && let Some(font) = fonts.get(next)
        {
            d.fields.insert("family".into(), font["family"].clone());
            d.fields.insert("style".into(), font["style"].clone());
        }
        if let Some(rendered) = &rendered {
            line(ui, rendered);
        }
        GroupBox::new(tr("Replace With"), None).id_salt("find_font_replace_box").show(ui, |ui, _| {
            FieldGroup::new(tr("Replace With")).id_salt("find_font_replace").show(ui, |ui, _| {
                field(ui, &tr("Font Family:"), "to_family", |ui| {
                    if let Some(family) = picker(ui, "toFamily", &tr("Font Family:"), &d.s("toFamily"), &families, true) {
                        let styles = crate::panels::fonts(app).styles(&family);
                        let style = if styles.iter().any(|s| s == "Regular") { Some("Regular".to_owned()) } else { styles.first().cloned() };
                        d.fields.insert("toFamily".into(), json!(family));
                        d.fields.insert("toStyle".into(), json!(style.unwrap_or_default()));
                    }
                });
                field(ui, &tr("Font Style:"), "to_style", |ui| {
                    if let Some(style) = picker(ui, "toStyle", &tr("Font Style:"), &d.s("toStyle"), &style_options, false) {
                        d.fields.insert("toStyle".into(), json!(style));
                    }
                });
            });
        });
        message(ui, &tr("Replace All updates this font throughout text and styles. Done keeps remaining fallback fonts."));
    });
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// User Dictionary

fn user_dictionary(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let words = app.session.execute("hyphenation.list", &json!({})).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let (mut add, mut hyphenate, mut remove) = (false, false, None);
    Stack::new().id_salt("user_dictionary").fill_width().show(ui, |ui, _| {
        heading(ui, &tr("Hyphenation Exceptions"));
        line(ui, &tr("Type a word with ~ at each allowed break (ex~am~ple); without ~ the word is never hyphenated."));
        line(
            ui,
            &tr("~~ marks a second-choice break and ~~~ a poor but acceptable one. A ~ before the word means never hyphenate it. Type \\~ for a tilde that is part of the word."),
        );
        Row::new().id_salt("user_dictionary_add").fill_width().show(ui, |ui, _| {
            text(ui, d, "word", &tr("Word"), true);
            hyphenate |= Button::new(tr("Hyphenate")).id_salt("user_dictionary_hyphenate_button").show(ui).clicked();
            add |=
                Button::new(crate::i18n::tr_context(&lang, "Add", "dictionary").to_owned()).id_salt("user_dictionary_add_button").show(ui).clicked();
        });
        let status = d.s("status");
        if !status.is_empty() {
            line(ui, &status);
        }
        Stack::new().id_salt("user_dictionary_words").fill_width().scroll(Scroll::vertical()).room_height(180.0).show(ui, |ui, _| {
            for (at, word) in words.iter().enumerate() {
                let word = word.as_str().unwrap_or("").to_owned();
                Row::new().id_salt(("user_dictionary_word", at)).fill_width().show(ui, |ui, _| {
                    Text::new(word.clone()).sizing(Sizing::FillWidth).show(ui);
                    if Button::new(tr("Remove")).id_salt(("user_dictionary_remove", at)).size(craft_theme::ControlSize::Sm).show(ui).clicked() {
                        remove = Some(word.clone());
                    }
                });
            }
        });
    });
    if add {
        let word = d.s("word");
        if !word.trim().is_empty() {
            match app.run("hyphenation.addException", json!({"word": word.trim()})) {
                Ok(_) => {
                    d.fields.insert("word".into(), json!(""));
                    d.fields.remove("status");
                }
                Err(e) => app.status_error("User Dictionary", e),
            }
        }
    }
    if hyphenate {
        let word = d.s("word");
        if !word.trim().is_empty() {
            match app.run("dictionary.hyphenate", json!({"word": word.trim()})) {
                Ok(found) => {
                    let marked = found["word"].as_str().unwrap_or(word.trim()).to_owned();
                    let status = crate::i18n::tr(
                        &lang,
                        if found["source"] == "none" { "This word has no hyphenation points." } else { "Word shows the hyphenation points." },
                    );
                    d.fields.insert("word".into(), json!(marked));
                    // The field changes while the button has the focus: say so.
                    d.fields.insert("status".into(), json!(status));
                    d.announce_status = true;
                }
                Err(e) => app.status_error("User Dictionary", e),
            }
        }
    }
    if let Some(word) = remove {
        let _ = app.run("hyphenation.removeException", json!({"word": word}));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::table_layout_kit as kit;
    use super::*;
    use egui::{Key, Modifiers, accesskit::Role};
    use egui_kittest::kittest::{NodeT, Queryable};

    const BUTTON: &[Role] = &[Role::Button];
    const CHECK: &[Role] = &[Role::CheckBox];
    const RADIO: &[Role] = &[Role::RadioButton];
    /// A row of a dialog's section list.
    const SECTION: &[Role] = &[Role::ListItem];

    fn open(app: DesignApp, id: &str, fields: Value) -> egui_kittest::Harness<'static, DesignApp> {
        let mut app = app;
        app.ui.dialog = Some(Dialog::new(id, fields));
        kit::harness(app)
    }

    fn app_with_text() -> DesignApp {
        let mut app = kit::app(1, false);
        app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text", "text": "Hello world"})).unwrap();
        app
    }

    /// Closed and opened again, Find/Change has the query it had, in every page, and none of the last result.
    #[test]
    fn find_change_opens_with_its_last_query() {
        let mut h = open(app_with_text(), "findChange", json!({}));
        kit::type_and_commit(&mut h, "Find what:", 0, "WORLD");
        kit::type_and_commit(&mut h, "Change to:", 0, "there");
        kit::click(&mut h, CHECK, "Case sensitive", 0);
        kit::click(&mut h, BUTTON, "Count", 0);
        h.state_mut().ui.dialog.as_mut().unwrap().fields.extend([
            (CHANGE_FORMAT.to_owned(), json!({"chars": {"underline": true}})),
            (super::super::object_format::FIND.to_owned(), json!({"objectStyle": "Box"})),
            ("objKind".to_owned(), json!("text")),
            ("objLayer".to_owned(), json!("Layer 1")),
            ("objLabel".to_owned(), json!("price")),
            ("scope".to_owned(), json!("selection")),
        ]);
        h.run();
        let closed = kit::draft(&h).fields.clone();
        assert!(closed["status"].is_string());

        super::super::cancel(h.state_mut());
        h.state_mut().run("app.findChange", json!({})).unwrap();
        h.run();
        let opened = &kit::draft(&h).fields;
        for key in ["find", "change", "caseSensitive", CHANGE_FORMAT, super::super::object_format::FIND, "objKind", "objLayer", "objLabel"] {
            assert_eq!(opened.get(key), Some(&closed[key]), "{key}");
        }
        assert_eq!((opened["scope"].as_str(), opened.get("status")), (Some("document"), None));

        // OK keeps it too.
        super::super::confirm(h.state_mut()).unwrap();
        h.state_mut().run("app.findChange", json!({})).unwrap();
        assert_eq!(kit::draft(&h).s("find"), "WORLD");
    }

    /// Find/Change in `mode`, from "a" to `change`, over a frame of "a b a" with the caret at its start.
    fn finding_a(mode: &str, change: &str) -> egui_kittest::Harness<'static, DesignApp> {
        let mut app = kit::app(1, false);
        let frame = app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text", "text": "a b a"})).unwrap();
        app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 0})).unwrap();
        open(app, "findChange", json!({"mode": mode, "find": "a", "change": change}))
    }

    fn story_text(h: &egui_kittest::Harness<'_, DesignApp>) -> String {
        h.state().session.doc().unwrap().doc.stories.values().next().unwrap().text.clone()
    }

    fn reopen_find(h: &mut egui_kittest::Harness<'_, DesignApp>) {
        h.state_mut().run("app.findChange", json!({})).unwrap();
        h.run();
    }

    /// Once Change, Change All or Change/Find has changed text, OK only closes, also when Find/Change was closed or opened
    /// anew in between; with another query it changes all again.
    #[test]
    fn find_change_ok_does_not_change_twice() {
        let closed_only = json!({"count": 0, "alreadyChanged": true});
        for mode in ["text", "grep"] {
            for (button, changed) in [("Change", "aa b a"), ("Change All", "aa b aa"), ("Change/Find", "aa b a")] {
                for between in ["", "cancel", "open"] {
                    let mut h = finding_a(mode, "aa");
                    kit::click(&mut h, BUTTON, "Find Next", 0);
                    kit::click(&mut h, BUTTON, button, 0);
                    assert_eq!(story_text(&h), changed, "{mode}, {button}: {}", kit::draft(&h).s("status"));
                    if between == "cancel" {
                        super::super::cancel(h.state_mut());
                    }
                    if !between.is_empty() {
                        reopen_find(&mut h);
                    }
                    for _ in 0..2 {
                        assert_eq!(super::super::confirm(h.state_mut()).unwrap(), closed_only);
                        assert_eq!(story_text(&h), changed, "{mode}, {button}, {between}, then OK");
                        assert_eq!(h.state().ui.status, NOT_CHANGED_AGAIN);
                        reopen_find(&mut h);
                    }
                    kit::type_and_commit(&mut h, "Change to:", 0, "c");
                    super::super::confirm(h.state_mut()).unwrap();
                    assert!(!story_text(&h).contains('a'), "another query: {}", story_text(&h));
                }
            }
        }
    }

    /// OK that changed text does not do so again in that document, whatever was changed in another one since.
    #[test]
    fn find_change_ok_changes_each_document_once() {
        let mut h = finding_a("text", "aa");
        for _ in 0..2 {
            super::super::confirm(h.state_mut()).unwrap();
            assert_eq!(story_text(&h), "aa b aa");
            reopen_find(&mut h);
        }
        super::super::cancel(h.state_mut());
        h.state_mut().run("file.new", json!({})).unwrap();
        h.state_mut().run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text", "text": "a b"})).unwrap();
        // All Documents has the changed one in it, so that OK leaves them all.
        reopen_find(&mut h);
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("scope".into(), json!("allDocuments"));
        super::super::confirm(h.state_mut()).unwrap();
        assert_eq!(story_text(&h), "a b");
        reopen_find(&mut h);
        super::super::confirm(h.state_mut()).unwrap();
        assert_eq!(story_text(&h), "aa b");
        h.state_mut().session.set_active(0);
        reopen_find(&mut h);
        super::super::confirm(h.state_mut()).unwrap();
        assert_eq!(story_text(&h), "aa b aa");
    }

    /// Find/Change from "a" to "aa" in All Documents, over "a b a" in front and `other` in a second document.
    fn finding_in_two_documents(other: &str) -> egui_kittest::Harness<'static, DesignApp> {
        let mut h = finding_a("text", "aa");
        super::super::cancel(h.state_mut());
        h.state_mut().run("file.new", json!({})).unwrap();
        h.state_mut().run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text", "text": other})).unwrap();
        h.state_mut().session.set_active(0);
        reopen_find(&mut h);
        set_scope(&mut h, "allDocuments");
        h
    }

    fn set_scope(h: &mut egui_kittest::Harness<'_, DesignApp>, scope: &str) {
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("scope".into(), json!(scope));
        h.run();
    }

    /// With All Documents, only the documents that a Change button changed count as changed: OK still changes the others.
    #[test]
    fn find_change_ok_changes_the_documents_that_a_change_left() {
        // Change/Find is at the last match of the first document and goes on to the second one.
        for (button, finds, other, changed) in [("Change", 1, "a", "aa b a"), ("Change/Find", 2, "a", "a b aa"), ("Change All", 0, "b", "aa b aa")] {
            let mut h = finding_in_two_documents(other);
            for _ in 0..finds {
                kit::click(&mut h, BUTTON, "Find Next", 0);
            }
            kit::click(&mut h, BUTTON, button, 0);
            assert_eq!(h.state().session.active_index(), Some(usize::from(button == "Change/Find")), "{button}");
            h.state_mut().session.set_active(1);
            assert_eq!(story_text(&h), other, "{button} left the second document");
            if other == "b" {
                let story = h.state().session.doc().unwrap().doc.stories.keys().next().unwrap().0;
                h.state_mut().run("text.select", json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
                h.state_mut().run("text.insert", json!({"text": "a "})).unwrap();
            }
            set_scope(&mut h, "document");
            super::super::confirm(h.state_mut()).unwrap();
            assert!(story_text(&h).starts_with("aa"), "{button}, then OK in the second document: {}", story_text(&h));
            h.state_mut().session.set_active(0);
            reopen_find(&mut h);
            assert_eq!(super::super::confirm(h.state_mut()).unwrap()["alreadyChanged"], json!(true), "{button}");
            assert_eq!(story_text(&h), changed, "{button}, then OK in the first document");
        }
    }

    #[test]
    fn find_change_ok_leaves_a_glyph_it_has_changed() {
        let mut h = finding_a("text", "");
        let story = h.state().session.doc().unwrap().doc.stories.keys().next().unwrap().0;
        h.state_mut().run("text.select", json!({"story": story, "anchor": 0, "focus": 1})).unwrap();
        h.state_mut().run("app.loadGlyphInFind", json!({})).unwrap();
        let d = h.state_mut().ui.dialog.as_mut().unwrap();
        let mut glyph = d.fields["glyph"].clone();
        glyph["char"] = json!("c");
        d.fields.insert("changeGlyph".into(), glyph);
        h.run();
        kit::click(&mut h, BUTTON, "Change All", 0);
        assert_eq!(story_text(&h), "c b c", "{}", kit::draft(&h).s("status"));
        assert_eq!(super::super::confirm(h.state_mut()).unwrap()["alreadyChanged"], json!(true));
    }

    /// GREP minds case until the box says otherwise; a text search does not.
    #[test]
    fn find_change_grep_is_case_sensitive_by_default() {
        let mut h = open(app_with_text(), "findChange", json!({}));
        kit::type_and_commit(&mut h, "Find what:", 0, "hello");
        kit::click(&mut h, BUTTON, "Count", 0);
        assert_eq!(kit::draft(&h).s("status"), "1 match(es)");
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("mode".into(), json!("grep"));
        h.run();
        kit::click(&mut h, BUTTON, "Count", 0);
        assert_eq!(kit::draft(&h).s("status"), "0 match(es)");
    }

    /// A request that sends `caseSensitive: null` leaves the mode's default in charge, and the box says so.
    #[test]
    fn find_change_null_case_sensitive_shows_the_grep_default() {
        let h = open(app_with_text(), "findChange", json!({"mode": "grep", "caseSensitive": null}));
        let case = h.get_by_role_and_label(Role::CheckBox, "Case sensitive");
        assert_eq!(case.accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    }

    /// Regression: Find/Change in the framework host runs the same find and change commands as the native window, and its
    /// Text/GREP/Glyph/Object switch sets its `mode`.
    #[test]
    fn find_change_runs_count_and_change_all_and_switches_modes() {
        let mut h = open(app_with_text(), "findChange", json!({}));
        let _ = h.get_by_role_and_label(Role::Dialog, "Find/Change");
        kit::type_and_commit(&mut h, "Find what:", 0, "world");
        kit::type_and_commit(&mut h, "Change to:", 0, "there");
        assert_eq!((kit::draft(&h).s("find"), kit::draft(&h).s("change")), ("world".to_owned(), "there".to_owned()));
        kit::click(&mut h, BUTTON, "Count", 0);
        assert_eq!(kit::draft(&h).s("status"), "1 match(es)");
        kit::click(&mut h, BUTTON, "Change All", 0);
        assert_eq!(kit::draft(&h).s("status"), "1 replacement(s) made");
        let sent = kit::journal(&h, "find.change");
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!((sent[0].1["find"].as_str(), sent[0].1["change"].as_str()), (Some("world"), Some("there")));
        let left = h.state_mut().run("find.find", json!({"find": "world", "scope": "document"})).unwrap();
        assert_eq!(left.as_array().map(Vec::len), Some(0), "the text was changed");
        kit::click(&mut h, RADIO, "GREP", 0);
        assert_eq!(kit::draft(&h).s("mode"), "grep");
        kit::click(&mut h, RADIO, "Object", 0);
        assert_eq!(kit::draft(&h).s("mode"), "object");
        kit::click(&mut h, BUTTON, "Find All", 0);
        assert!(kit::draft(&h).s("status").ends_with("found"), "{}", kit::draft(&h).s("status"));
    }

    /// The Glyphs panel beside the dialogs, as in the window.
    fn glyphs_and_dialogs(app: &mut DesignApp, ui: &mut Ui) {
        crate::panels::glyphs::show(app, ui);
        crate::dialogs::show(app, ui.ctx());
    }

    /// A glyph loaded from the Glyphs panel's cell menu opens Find/Change on the Glyph page, and Find Next selects that
    /// character, set in that font, in the text.
    #[test]
    fn find_change_glyph_loaded_from_the_glyphs_panel_is_found() {
        let mut app = kit::app(1, false);
        let frame = app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text", "text": "Hello world"})).unwrap();
        let sid = designcraft_doc::StoryId(frame["story"].as_u64().unwrap());
        app.run("text.select", json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        let at = app.session.active().unwrap().doc.story(sid).unwrap().text.find('w').unwrap();
        let mut h = kit::panel_harness(app, egui::vec2(1000.0, 900.0), glyphs_and_dialogs);
        let cell = h
            .query_all_by(|n| n.role() == Role::GridCell && n.label().is_some_and(|l| l.ends_with("U+0077")))
            .next()
            .expect("the panel's grid names the cell of w")
            .rect()
            .center();
        kit::event(&mut h, egui::Event::PointerMoved(cell));
        for pressed in [true, false] {
            kit::event(&mut h, egui::Event::PointerButton { pos: cell, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        }
        kit::steps(&mut h, 3);
        kit::click(&mut h, &[Role::MenuItem], "Load Glyph In Find", 0);
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("findChange"), "status: {:?}", h.state().ui.status);
        kit::click(&mut h, BUTTON, "Find Next", 0);
        let selected = h.state().session.active().and_then(|st| st.selection.text).expect("Find Next selects text");
        assert_eq!((selected.story, selected.range()), (sid, at..at + 'w'.len_utf8()), "{}", kit::draft(&h).s("status"));
    }

    /// Regression: Find Format Settings opens over Find/Change; OK makes its choices the Find Format, and Escape drops
    /// them while Find/Change itself stays open.
    #[test]
    fn find_format_settings_ok_sets_the_format_and_escape_keeps_find_change_open() {
        let mut app = app_with_text();
        app.run("style.character.create", json!({"name": "Emph"})).unwrap();
        let mut h = open(app, "findChange", json!({}));
        kit::click(&mut h, BUTTON, "Specify attributes to find", 0);
        assert!(kit::draft(&h).fields.get(FORMAT_EDIT).is_some_and(Value::is_object), "the settings are open");
        let _ = h.get_by_role_and_label(Role::Dialog, "Find Format Settings");
        kit::pick(&mut h, "Character Style:", "Emph");
        kit::click(&mut h, SECTION, "Basic Character Formats", 0);
        // A character attribute cycles unset, on, off, unset.
        kit::click(&mut h, CHECK, "Underline", 0);
        assert_eq!(kit::draft(&h).fields[FORMAT_EDIT]["c.underline"], true);
        kit::click(&mut h, CHECK, "Underline", 0);
        assert_eq!(kit::draft(&h).fields[FORMAT_EDIT]["c.underline"], false);
        kit::click(&mut h, CHECK, "Underline", 0);
        assert!(kit::draft(&h).fields[FORMAT_EDIT]["c.underline"].is_null());
        kit::click(&mut h, CHECK, "Ligatures", 0);
        kit::type_and_commit(&mut h, "Size:", 0, "14");
        assert_eq!(kit::draft(&h).fields[FORMAT_EDIT]["c.size"], 14.0);
        kit::key(&mut h, Key::Enter, Modifiers::NONE);
        let d = kit::draft(&h);
        assert!(d.fields.get(FORMAT_EDIT).is_none(), "OK closes the settings");
        assert_eq!(d.fields[FIND_FORMAT], json!({"charStyle": "Emph", "chars": {"ligatures": true, "size": 14.0}}));

        kit::click(&mut h, BUTTON, "Specify attributes to find", 0);
        kit::pick(&mut h, "Character Style:", "[Any Style]");
        kit::key(&mut h, Key::Escape, Modifiers::NONE);
        let d = kit::draft(&h);
        assert!(d.fields.get(FORMAT_EDIT).is_none(), "Escape closes the settings");
        assert_eq!(d.fields[FIND_FORMAT]["charStyle"], "Emph", "and drops the edit");
        assert_eq!(d.id, "findChange", "Find/Change stays open");
    }

    /// Regression: Find/Replace Font lists the document's fonts, selects one, and Done closes without a command.
    #[test]
    fn find_font_lists_the_fonts_and_done_closes_without_replacing() {
        let mut h = open(app_with_text(), "findFont", json!({}));
        let _ = h.get_by_role_and_label(Role::Dialog, "Find/Replace Font");
        let d = kit::draft(&h);
        assert!(!d.s("family").is_empty() && !d.s("toFamily").is_empty(), "a font is selected and a replacement chosen");
        let label = format!("{} {}", d.s("family"), d.s("style"));
        // The list's rows are list items (a listbox's options before the list was a framework `List`).
        let listed = [Role::ListItem, Role::ListBoxOption]
            .into_iter()
            .flat_map(|role| h.query_all_by_role(role))
            .any(|node| node.accesskit_node().label().is_some_and(|name| name.ends_with(&label)));
        assert!(listed, "the selected font is a row of the list");
        kit::click(&mut h, BUTTON, "Done", 0);
        assert!(h.state().ui.dialog.is_none());
        assert!(kit::journal(&h, "font.replace").is_empty());
    }

    /// Regression: Replace All sends the chosen font and replacement to `font.replace` and keeps the dialog open.
    /// In a browser (it has a folder picker and can't look beside the file), Find Font offers Choose the Document's
    /// Folder… while fonts are missing, and the button asks for the document's fonts; on the desktop, or with none
    /// missing, there is no such button.
    #[test]
    fn find_font_offers_the_documents_folder_in_a_browser_while_fonts_are_missing() {
        const BUTTON_LABEL: &str = "Choose the Document's Folder\u{2026}";
        let fonts = |missing: bool| json!({"_fonts": [{"family": "Gone Family", "style": "Regular", "missing": missing}]});
        let h = open(app_with_text(), "findFont", fonts(true));
        assert!(!kit::shows(&h, BUTTON_LABEL), "the desktop reads the folder beside the file itself");
        let asked: std::sync::Arc<std::sync::Mutex<Vec<String>>> = std::sync::Arc::default();
        let browser = || {
            let mut app = app_with_text();
            let seen = asked.clone();
            app.services.pick_folder = Some(Box::new(move |request: crate::ImportRequest| seen.lock().unwrap().push(request.purpose)));
            app
        };
        let h = open(browser(), "findFont", fonts(false));
        assert!(!kit::shows(&h, BUTTON_LABEL), "nothing is missing");
        let mut h = open(browser(), "findFont", fonts(true));
        kit::click(&mut h, BUTTON, BUTTON_LABEL, 0);
        assert_eq!(*asked.lock().unwrap(), ["folder:documentFonts"]);
        assert_eq!(kit::draft(&h).s("error"), "", "the request went out");
    }

    #[test]
    fn find_font_replace_all_sends_the_draft_and_stays_open() {
        let mut h = open(app_with_text(), "findFont", json!({}));
        let d = kit::draft(&h).clone();
        kit::click(&mut h, BUTTON, "Replace All", 0);
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("findFont"), "the dialog stays for more replacements");
        let sent = kit::journal(&h, "font.replace");
        let failed = !kit::draft(&h).s("error").is_empty();
        assert!(failed || sent.len() == 1, "ran once or reported why not: {sent:?}");
        if let Some((_, params)) = sent.first() {
            assert_eq!((params["family"].as_str(), params["toFamily"].as_str()), (Some(d.s("family").as_str()), Some(d.s("toFamily").as_str())));
        }
    }

    /// Regression: User Dictionary adds a typed exception, lists it, and removes it, each at once.
    #[test]
    fn user_dictionary_adds_lists_and_removes_exceptions() {
        let mut h = open(kit::app(1, false), "userDictionary", json!({}));
        let _ = h.get_by_role_and_label(Role::Dialog, "User Dictionary");
        kit::type_and_commit(&mut h, "Word", 0, "ex~am~ple");
        kit::click(&mut h, BUTTON, "Add", 0);
        let sent = kit::journal(&h, "hyphenation.addException");
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0].1["word"], "ex~am~ple");
        assert_eq!(kit::draft(&h).s("word"), "", "the field is cleared");
        let _ = h.get_by_label("ex~am~ple");
        kit::click(&mut h, BUTTON, "Remove", 0);
        assert_eq!(kit::journal(&h, "hyphenation.removeException").len(), 1);
        assert!(h.query_by_label("ex~am~ple").is_none());
    }

    /// Regression: the character pages of the format settings write their attributes as `c.<name>` and leave the rest
    /// unset, which is what makes a Change Format sparse.
    #[test]
    fn format_settings_character_pages_set_only_what_was_touched() {
        let mut h = open(app_with_text(), "findChange", json!({}));
        kit::click(&mut h, BUTTON, "Specify attributes to change", 0);
        let language = crate::panels::properties::LANGUAGES[0];
        kit::click(&mut h, SECTION, "Advanced Character Formats", 0);
        kit::type_and_commit(&mut h, "Horizontal Scale:", 0, "120");
        kit::pick(&mut h, "Language:", language);
        kit::click(&mut h, SECTION, "Character Color", 0);
        kit::click(&mut h, RADIO, "Stroke", 0);
        kit::pick(&mut h, "Color:", "[Black]");
        kit::click(&mut h, SECTION, "OpenType Features", 0);
        kit::click(&mut h, CHECK, "Fractions", 0);
        kit::click(&mut h, SECTION, "Underline Options", 0);
        kit::click(&mut h, CHECK, "Underline On", 0);
        kit::type_and_commit(&mut h, "Weight:", 0, "2");
        kit::key(&mut h, Key::Enter, Modifiers::NONE);
        let format = &kit::draft(&h).fields[CHANGE_FORMAT];
        assert_eq!(
            format["chars"],
            json!({"hScale": 1.2, "language": language, "stroke": "[Black]", "otfFeatures": ["frac"], "underline": true, "underlineWeight": 2.0}),
            "{format}"
        );
        assert!(kit::draft(&h).fields.get(FIND_FORMAT).is_none(), "the Find Format is untouched");
    }

    /// A dialog keeps its status line in English and shows it in the interface language.
    #[test]
    fn dialog_status_lines_are_shown_in_the_interface_language() {
        let english = "Choose a text anchor.";
        let german = crate::i18n::tr("de", english);
        for (id, fields) in [
            ("pdfImport", json!({"path": "sample.pdf", "page": "1-2", "pages": 3})),
            ("parentOptions", json!({"prefix": "A", "name": "Parent"})),
            ("goToRow", json!({"row": "1"})),
            ("colorTheme", json!({"name": "Theme", "colors": []})),
        ] {
            let mut app = kit::app(1, false);
            app.ui.language = "de".into();
            let mut d = Dialog::new(id, fields);
            d.fields.insert("status".into(), json!(english));
            app.ui.dialog = Some(d);
            let h = kit::harness(app);
            assert_eq!(kit::draft(&h).s("status"), english, "{id}: the status stays English");
            assert!(h.query_by_label(german).is_some(), "{id}: the status line is German");
            assert_eq!(h.query_by_label(english).is_some(), german == english, "{id}: no English status line beside a German one");
        }
    }

    /// New Cross-Reference refuses OK without a destination of the Link To kind, and the line it stores reads in the
    /// interface language.
    #[test]
    fn insert_xref_refusal_is_shown_in_the_interface_language() {
        for (link_to, english) in [("paragraph", "Choose a destination paragraph."), ("anchor", "Choose a text anchor.")] {
            let (mut app, _) = kit::two_paragraphs();
            app.ui.language = "de".into();
            app.run("app.insertXrefDialog", json!({})).unwrap();
            app.ui.dialog.as_mut().unwrap().fields.insert("linkTo".into(), json!(link_to));
            assert!(crate::dialogs::confirm(&mut app).is_err(), "{link_to}: OK is refused");
            let german = crate::i18n::tr("de", english);
            let mut h = kit::harness(app);
            kit::steps(&mut h, 2);
            assert_eq!(kit::draft(&h).s("status"), english, "{link_to}: the status stays English");
            assert!(h.query_by_label(german).is_some(), "{link_to}: the status line is German");
            assert_eq!(h.query_by_label(english).is_some(), german == english, "{link_to}: no English status line beside a German one");
        }
    }

    /// Print with Layouts and none chosen keeps its refusal in English and shows it in the interface language.
    #[test]
    fn print_refusal_is_shown_in_the_interface_language() {
        let english = "Choose at least one layout.";
        let mut app = kit::app(1, false);
        app.ui.language = "de".into();
        app.ui.dialog = Some(crate::dialogs::print_dialog::draft(&mut app, json!({"range": "layouts", "layouts": []})));
        assert!(crate::dialogs::confirm(&mut app).is_err(), "OK is refused");
        let german = crate::i18n::tr("de", english);
        let mut h = kit::harness(app);
        kit::steps(&mut h, 2);
        assert_eq!(kit::draft(&h).s("status"), english, "the status stays English");
        assert!(h.query_all_by_label_contains(german).next().is_some(), "the status line is German");
    }

    /// Find/Change keeps its count messages in English and shows them in the interface language.
    #[test]
    fn find_change_counts_are_shown_in_the_interface_language() {
        for (lang, template, count) in [
            ("de", "{count} found", "2"),
            ("cs", "{count} match(es)", "3"),
            ("sv", "{count} replacement(s) made", "4"),
            ("ru", "{count} changed", "5"),
        ] {
            let shown = find_change_status(lang, &template.replace("{count}", count));
            assert_eq!(shown, crate::i18n::tr(lang, template).replace("{count}", count), "{lang}: {template}");
        }
        assert_eq!(find_change_status("fr", "No matches"), crate::i18n::tr("fr", "No matches"));
        assert_eq!(find_change_status("", "2 found"), "2 found");
        // A message that only looks like a count stays as it is.
        assert_eq!(find_change_status("de", "null replacement(s) made"), "null replacement(s) made");
        assert_eq!(find_change_status("de", " found"), " found");
    }

    const MENU_ITEM: &[Role] = &[Role::MenuItem];

    /// Reproduces #3231: Find/Change exposes special-character pickers for both Find what and Change to in Text and
    /// GREP modes, allowing forced line breaks and paragraph returns to be swapped independently.
    #[test]
    fn find_change_special_character_picker_replaces_breaks_in_text_and_grep_modes() {
        let mut app = kit::app(1, false);
        let text = format!("Para 1\nLine 1{}Line 2", designcraft_doc::FORCED_LINE_BREAK);
        let frame = app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text", "text": text})).unwrap();
        let sid = designcraft_doc::StoryId(frame["story"].as_u64().unwrap());

        let mut h = open(app, "findChange", json!({}));
        let find_btn = h.get_by_role_and_label(Role::Button, "Insert Special Character for Find");
        let change_btn = h.get_by_role_and_label(Role::Button, "Insert Special Character for Change");
        assert!(find_btn.accesskit_node().has_popup().is_some());
        assert!(change_btn.accesskit_node().has_popup().is_some());

        // Text mode: replace Shift+Enter (^n) with Enter (^p) without disturbing the existing Enter.
        kit::click(&mut h, BUTTON, "Insert Special Character for Find", 0);
        kit::click(&mut h, MENU_ITEM, "Forced Line Break (^n)", 0);
        assert_eq!(kit::draft(&h).s("find"), "^n");

        kit::click(&mut h, BUTTON, "Insert Special Character for Change", 0);
        kit::click(&mut h, MENU_ITEM, "Paragraph Return (^p)", 0);
        assert_eq!(kit::draft(&h).s("change"), "^p");

        kit::click(&mut h, BUTTON, "Count", 0);
        assert_eq!(kit::draft(&h).s("status"), "1 match(es)");
        kit::click(&mut h, BUTTON, "Change All", 0);
        assert_eq!(kit::draft(&h).s("status"), "1 replacement(s) made");
        {
            let st = h.state().session.doc().unwrap();
            st.doc.check().unwrap();
            assert_eq!(st.doc.story(sid).unwrap().text, "Para 1\nLine 1\nLine 2");
        }

        // Also verify a categorized submenu item in Text mode (White Space > Em Space).
        kit::click(&mut h, BUTTON, "Insert Special Character for Change", 0);
        let ws = h.get_by_role_and_label(Role::MenuItem, "White Space").rect().center();
        kit::event(&mut h, egui::Event::PointerMoved(ws));
        kit::steps(&mut h, 24);
        kit::click(&mut h, MENU_ITEM, "Em Space (^m)", 0);
        assert_eq!(kit::draft(&h).s("change"), "^p^m");

        // GREP mode: reverse — replace Enter (\r) with Shift+Enter (\n) without touching existing \u{2028}.
        let mut app = kit::app(1, false);
        let reverse_text = format!("Para 1\nPara 2{}Line 2", designcraft_doc::FORCED_LINE_BREAK);
        let reverse_frame = app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text", "text": reverse_text})).unwrap();
        let rev_sid = designcraft_doc::StoryId(reverse_frame["story"].as_u64().unwrap());
        let mut h = open(app, "findChange", json!({}));

        kit::click(&mut h, RADIO, "GREP", 0);
        assert_eq!(kit::draft(&h).s("mode"), "grep");

        kit::click(&mut h, BUTTON, "Insert Special Character for Find", 0);
        kit::click(&mut h, MENU_ITEM, r"Paragraph Return (\r)", 0);
        assert_eq!(kit::draft(&h).s("find"), r"\r");

        kit::click(&mut h, BUTTON, "Insert Special Character for Change", 0);
        kit::click(&mut h, MENU_ITEM, r"Forced Line Break (\n)", 0);
        assert_eq!(kit::draft(&h).s("change"), r"\n");

        kit::click(&mut h, BUTTON, "Count", 0);
        assert_eq!(kit::draft(&h).s("status"), "1 match(es)");
        kit::click(&mut h, BUTTON, "Change All", 0);
        assert_eq!(kit::draft(&h).s("status"), "1 replacement(s) made");
        let st = h.state().session.doc().unwrap();
        st.doc.check().unwrap();
        assert_eq!(
            st.doc.story(rev_sid).unwrap().text,
            format!("Para 1{}Para 2{}Line 2", designcraft_doc::FORCED_LINE_BREAK, designcraft_doc::FORCED_LINE_BREAK)
        );
    }

    /// Keyboard navigation opens the picker, Escape closes only the picker menu without closing Find/Change, and
    /// picking inserts at the field's current caret position (with UTF-8 and literal-caret safety).
    #[test]
    fn find_change_special_picker_keyboard_escape_keeps_dialog_open_and_inserts_at_caret() {
        let token_cases: &[(&str, usize, &str, bool, &str, usize, Option<&str>)] = &[
            ("éx", 1, "^n", false, "^néx", 2, None),
            ("a^", 2, "^p", false, "a^^^p", 5, None),
            ("a^", 2, r"\n", true, r"a^\n", 4, None),
            ("", 0, "~m", true, "~m", 2, Some("\u{2003}")),
            ("~", 1, "~m", true, r"\~~m", 4, Some("~\u{2003}")),
            ("é~", 3, "~m", true, "é\\~~m", 6, Some("é~\u{2003}")),
            ("~", 1, ".", true, r"\~.", 3, None),
            ("~~", 2, "~m", true, "~~~m", 4, Some("\u{2011}\u{2003}")),
            ("~~~", 3, "~m", true, r"~~\~~m", 6, Some("\u{2011}~\u{2003}")),
            (r"\~", 2, "~m", true, r"\~~m", 4, Some("~\u{2003}")),
            (r"a\", 2, r"\r", true, r"a\\\r", 5, Some("a\\\n")),
            (r"~\", 2, "~m", true, r"~\\~m", 5, Some("~\\\u{2003}")),
            (r"a\\", 3, "~m", true, r"a\\~m", 5, Some("a\\\u{2003}")),
            ("a^", 2, "\"", false, "a^^\"", 4, None),
        ];
        for &(seed, caret, code, grep, expected, expected_caret, decoded) in token_cases {
            let mut buf = String::from(seed);
            assert_eq!(insert_special_token(&mut buf, caret, code, "", grep), expected_caret, "caret for {seed:?} + {code:?}");
            assert_eq!(buf, expected, "text for {seed:?} + {code:?}");
            if let Some(lit) = decoded {
                let rep = designcraft_compose::grep::Replacement::grep_literal(&buf).unwrap();
                assert_eq!(rep.expand(None, Default::default(), usize::MAX).unwrap().text, lit, "decoded for {seed:?} + {code:?}");
            }
        }
        // Paired GREP syntax goes round the caret, which lands between the halves.
        for (seed, caret, open, close, expected, expected_caret) in
            [("ab", 1, "(?<=", ")", "a(?<=)b", 5), ("é", 2, "[[=", "=]]", "é[[==]]", 5), (r"a\", 2, "(", ")", r"a\\()", 4)]
        {
            let mut buf = String::from(seed);
            assert_eq!(insert_special_token(&mut buf, caret, open, close, true), expected_caret, "caret for {seed:?} + {open:?}");
            assert_eq!(buf, expected, "text for {seed:?} + {open:?}");
        }

        let mut h = open(app_with_text(), "findChange", json!({}));
        kit::type_into(&mut h, "Find what:", 0, "ab");
        // Move caret between 'a' and 'b', Tab to the Find picker button, open via keyboard, Escape leaves dialog open.
        kit::key(&mut h, Key::ArrowLeft, Modifiers::NONE);
        kit::key(&mut h, Key::Tab, Modifiers::NONE);
        kit::key(&mut h, Key::Enter, Modifiers::NONE);
        assert!(h.query_by_role_and_label(Role::MenuItem, "Paragraph Return (^p)").is_some(), "menu opened from keyboard");
        kit::key(&mut h, Key::Escape, Modifiers::NONE);
        assert!(h.query_by_role_and_label(Role::MenuItem, "Paragraph Return (^p)").is_none(), "Escape closed the menu");
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("findChange"), "Find/Change stayed open");

        // Re-open with keyboard, move to Forced Line Break (^n), activate with Enter, and verify mid-string insertion.
        kit::key(&mut h, Key::Enter, Modifiers::NONE);
        kit::key(&mut h, Key::ArrowDown, Modifiers::NONE);
        kit::key(&mut h, Key::Enter, Modifiers::NONE);
        assert_eq!(kit::draft(&h).s("find"), "a^nb");
        // The field takes the keyboard back after the pick, so typing goes in at the caret.
        kit::type_text(&mut h, "X");
        assert_eq!(kit::draft(&h).s("find"), "a^nXb");
    }

    /// Change All with ^c inserts the formatted copy without its anchored object, and the dialog says so.
    #[test]
    fn find_change_says_when_clipboard_objects_were_left_out() {
        let mut app = kit::app(1, false);
        let f = app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text", "text": "Hello x"})).unwrap();
        let story = f["story"].clone();
        let anchored = app.run("frame.create", json!({"rect": [0, 0, 20, 20]})).unwrap()["id"].clone();
        app.run("anchored.insert", json!({"ids": [anchored], "story": story, "pos": 0})).unwrap();
        // The mark and the letter after it.
        let end = designcraft_doc::OBJECT_MARK.len_utf8() + 1;
        app.run("text.select", json!({"story": story, "anchor": 0, "focus": end})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        app.run("edit.deselectAll", json!({})).unwrap();
        let note = "Objects in the clipboard were left out";
        let mut h = open(app, "findChange", json!({"find": "x", "change": "^c"}));
        assert!(!kit::shows(&h, note));
        kit::click(&mut h, BUTTON, "Change All", 0);
        assert!(kit::shows(&h, note), "status: {}", kit::draft(&h).s("status"));
        // A status from another page replaces the note with it.
        h.state_mut().ui.dialog.as_mut().unwrap().fields.insert("mode".into(), json!("object"));
        h.run();
        kit::click(&mut h, BUTTON, "Find All", 0);
        assert!(!kit::draft(&h).b("statusObjectsLeftOut"), "status: {}", kit::draft(&h).s("status"));
    }

    /// Change and Change All say how many matches they left alone because of a table, and OK says it in the status line.
    #[test]
    fn find_change_says_when_a_table_was_skipped() {
        let mut app = kit::app(1, false);
        let f = app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text", "text": "A\nB"})).unwrap();
        app.run("text.select", json!({"story": f["story"], "anchor": 1, "focus": 1})).unwrap();
        app.run("table.insert", json!({"rows": 1, "cols": 1})).unwrap();
        app.run("edit.deselectAll", json!({})).unwrap();
        let (skipped, kept) =
            ("1 match(es) skipped: a table is not changed as text", "2 match(es) kept: a table keeps its own paragraph and its caption");
        let mut h = open(app, "findChange", json!({"mode": "grep", "find": r"\x{E009}|\r", "change": ""}));
        assert!(!kit::shows(&h, skipped));
        kit::click(&mut h, BUTTON, "Change All", 0);
        assert_eq!(kit::draft(&h).s("status"), "0 replacement(s) made");
        assert!(kit::shows(&h, skipped) && kit::shows(&h, kept));
        let said = find_change_announcement("", kit::draft(&h));
        assert!(said.contains(skipped) && said.contains(kept), "{said}");
        // Another status takes the notes away; Change on the table brings the first back.
        for _ in 0..2 {
            kit::click(&mut h, BUTTON, "Find Next", 0);
            assert!(!kit::shows(&h, skipped) && !kit::shows(&h, kept));
        }
        kit::click(&mut h, BUTTON, "Change", 0);
        assert!(kit::shows(&h, skipped) && !kit::shows(&h, kept));
        kit::click(&mut h, BUTTON, "Change/Find", 0);
        assert!(kit::shows(&h, "Found") && kit::shows(&h, skipped));

        let line = closing_status("", &json!({"count": 3, "tablesSkipped": 1})).unwrap();
        assert!(line.contains("3 replacement(s) made") && line.contains(skipped), "{line}");
        assert_eq!(closing_status("", &json!({"count": 3})), None);
    }

    /// Every entry of the Text and GREP special-character menus names a code the shared table has; every Find what token
    /// compiles on its tab; every Change to token parses as a replacement and inserts text through `find.change`, and
    /// on the Text tab inserts one character that its own code finds again.
    #[test]
    fn find_change_special_picker_tokens_are_all_valid() {
        use super::super::special_codes::{Entry, Pick, SpecialPickerMode as M, lead, menu_entries};
        use designcraft_compose::grep::{ClipText, Grep, GrepEnv, Replacement, code};
        let all = |mode: M| -> Vec<Entry> {
            let (top, groups, tail) = menu_entries(mode);
            top.into_iter().chain(groups.into_iter().chain(tail).flat_map(|(_, items)| items)).collect()
        };
        let env = GrepEnv::default();

        for mode in [M::Text { find: true }, M::GrepFind] {
            for entry in all(mode) {
                if let Entry::Code(l) | Entry::Named(_, l) = entry {
                    assert!(code(l).is_some(), "no table code {l:?}");
                }
                let Pick { open, close } = entry.pick(lead(mode));
                // Between letters, so a repeat has something to repeat and a pair something to hold.
                let pattern = format!("a{open}a{close}");
                let compiled =
                    if mode.grep() { Grep::with_env(&pattern, Default::default(), &env) } else { Grep::text(&pattern, Default::default(), &env) };
                assert!(compiled.is_ok(), "find token {pattern:?}: {:?}", compiled.err());
            }
        }
        let any_letter = all(M::GrepFind).into_iter().find_map(|e| matches!(e, Entry::Token("Any Letter", ..)).then(|| e.pick('~').open)).unwrap();
        let any_letter_re = Grep::new(&any_letter, Default::default()).unwrap();
        let sample = "Azǅ中文5.";
        let matched: Vec<&str> = any_letter_re.find_all(sample, usize::MAX).unwrap().into_iter().map(|r| &sample[r]).collect();
        assert_eq!(matched, ["A", "z", "ǅ", "中", "文"]);

        let clip = ClipText { plain: "Z", formatted_len: None };
        let session_with = |text: &str| {
            let mut s = designcraft_engine::Session::new();
            s.execute("file.new", &json!({})).unwrap();
            let f = s.execute("frame.create", &json!({"rect": [36, 36, 200, 200], "content": "text", "text": text})).unwrap();
            (s, designcraft_doc::StoryId(f["story"].as_u64().unwrap()))
        };

        for entry in all(M::GrepChange { allow_found: true }) {
            let Pick { open: code, close } = entry.pick('~');
            assert!(close.is_empty(), "paired GREP change token {code:?}");
            assert!(Replacement::grep(&code).is_ok(), "GREP change token {code:?}");
            let literal = Replacement::grep_literal(&code).and_then(|r| r.expand(None, clip, usize::MAX));
            assert!(literal.is_ok_and(|x| !x.text.contains('~')), "untranslated GREP change token {code:?} with only a Find Format");
            let (mut s, sid) = session_with("abcdefghi");
            let change = format!("{code}$1");
            let r =
                s.execute("find.change", &json!({"find": "(a)(b)(c)(d)(e)(f)(g)(h)(i)", "change": change, "grep": true, "clipboard": "Z"})).unwrap();
            assert_eq!(r["count"], 1, "GREP change failed for {code:?}");
            let out = &s.doc().unwrap().doc.story(sid).unwrap().text;
            assert!(!out.is_empty() && !out.contains('~'), "GREP change {code:?} produced {out:?}");
        }

        for entry in all(M::Text { find: false }) {
            let Pick { open: code, close } = entry.pick('^');
            assert!(close.is_empty(), "paired Text change token {code:?}");
            assert!(Replacement::text(&code).is_ok(), "Text change token {code:?}");
            let (mut s, sid) = session_with("X");
            s.execute("find.change", &json!({"find": "X", "change": code, "grep": false, "clipboard": "Z"})).unwrap();
            let out = s.doc().unwrap().doc.story(sid).unwrap().text.clone();
            if matches!(entry, Entry::Code('c' | 'C')) {
                assert_eq!(out, "Z", "clipboard token {code:?}");
                continue;
            }
            let expected_chars = if out.chars().next().is_some_and(designcraft_doc::is_break_char) {
                assert!(out.ends_with('\n'), "break token {code:?} must end its paragraph: {out:?}");
                2
            } else {
                1
            };
            assert_eq!(out.chars().count(), expected_chars, "Text token {code:?} produced {out:?}");
            assert_ne!(out, code, "Text token {code:?} stayed raw");
            assert_eq!(s.execute("find.find", &json!({"find": code, "grep": false})).unwrap().as_array().map(Vec::len), Some(1), "find {code:?}");
        }
    }

    /// With empty Find what and a Find Format in GREP mode, Change to keeps the GREP escape dialect (omitting Found
    /// groups until Find what has a pattern) so picked tokens mean the same thing both for immediate format-only
    /// replacement and after entering Find text.
    #[test]
    fn find_change_grep_empty_find_with_format_keeps_grep_dialect_and_preserves_picked_tokens() {
        let setup = || {
            let mut app = kit::app(1, false);
            let frame = app.run("frame.create", json!({"rect": [72, 72, 372, 372], "content": "text", "text": "Keep X End"})).unwrap();
            let sid = designcraft_doc::StoryId(frame["story"].as_u64().unwrap());
            app.run("style.character.create", json!({"name": "Emph"})).unwrap();
            app.run("find.change", json!({"find": "X", "change": "", "charStyle": "Emph"})).unwrap();
            (app, sid)
        };

        // 1. Immediate format-only replacement in GREP mode decodes GREP escapes.
        let (app, sid) = setup();
        let mut h = open(app, "findChange", json!({"mode": "grep", "findFormat": {"charStyle": "Emph"}}));
        kit::click(&mut h, BUTTON, "Insert Special Character for Change", 0);
        assert!(h.query_by_role_and_label(Role::MenuItem, r"Paragraph Return (\r)").is_some());
        assert!(h.query_by_role_and_label(Role::MenuItem, "Paragraph Return (^p)").is_none());
        assert!(h.query_by_role_and_label(Role::MenuItem, "Case Modifiers").is_some(), "case modifiers without found text");
        assert!(h.query_by_role_and_label(Role::MenuItem, "Found").is_none());
        kit::click(&mut h, MENU_ITEM, r"Paragraph Return (\r)", 0);
        assert_eq!(kit::draft(&h).s("change"), r"\r");
        kit::click(&mut h, BUTTON, "Change All", 0);
        assert_eq!(kit::draft(&h).s("status"), "1 replacement(s) made");
        {
            let st = h.state().session.doc().unwrap();
            st.doc.check().unwrap();
            let story = st.doc.story(sid).unwrap();
            assert_eq!(story.text, "Keep \n End");
            assert_eq!(story.paras.len(), 2);
        }

        // 2. Picking before entering Find what retains Paragraph Return meaning once a pattern is typed, and enables Found.
        let (app, sid) = setup();
        let mut h = open(app, "findChange", json!({"mode": "grep", "findFormat": {"charStyle": "Emph"}}));
        kit::click(&mut h, BUTTON, "Insert Special Character for Change", 0);
        kit::click(&mut h, MENU_ITEM, r"Paragraph Return (\r)", 0);
        assert_eq!(kit::draft(&h).s("change"), r"\r");
        kit::type_and_commit(&mut h, "Find what:", 0, "X");
        kit::click(&mut h, BUTTON, "Insert Special Character for Change", 0);
        assert!(h.query_by_role_and_label(Role::MenuItem, r"Paragraph Return (\r)").is_some());
        assert!(h.query_by_role_and_label(Role::MenuItem, "Found").is_some());
        assert!(h.query_by_role_and_label(Role::MenuItem, "Paragraph Return (^p)").is_none());
        kit::key(&mut h, Key::Escape, Modifiers::NONE);
        kit::click(&mut h, BUTTON, "Change All", 0);
        assert_eq!(kit::draft(&h).s("status"), "1 replacement(s) made");
        let st = h.state().session.doc().unwrap();
        st.doc.check().unwrap();
        let story = st.doc.story(sid).unwrap();
        assert_eq!(story.text, "Keep \n End");
        assert_eq!(story.paras.len(), 2);

        // 3. Picking a GREP token after a literal `~` in Change preserves both `~` and the picked token.
        let (app, sid) = setup();
        let mut h = open(app, "findChange", json!({"mode": "grep", "findFormat": {"charStyle": "Emph"}}));
        kit::type_and_commit(&mut h, "Change to:", 0, "~");
        kit::click(&mut h, BUTTON, "Insert Special Character for Change", 0);
        let ws = h.get_by_role_and_label(Role::MenuItem, "White Space").rect().center();
        kit::event(&mut h, egui::Event::PointerMoved(ws));
        kit::steps(&mut h, 24);
        kit::click(&mut h, MENU_ITEM, "Em Space (~m)", 0);
        assert_eq!(kit::draft(&h).s("change"), r"\~~m");
        kit::click(&mut h, BUTTON, "Change All", 0);
        assert_eq!(kit::draft(&h).s("status"), "1 replacement(s) made");
        let st = h.state().session.doc().unwrap();
        st.doc.check().unwrap();
        assert_eq!(st.doc.story(sid).unwrap().text, "Keep ~\u{2003} End");
    }
}
