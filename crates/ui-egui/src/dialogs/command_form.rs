//! The framework form of the generic command dialogs (`cmd:<command>`): one field per parameter of the command's
//! documentation, as the native form lists them. A flag is a check box, a parameter with a list of values a picker (with
//! a blank first entry), and any other parameter a text field showing the documented value spec as its hint. The form edits
//! the same draft fields, and OK runs the command with them as the controller always has.

use super::framework::Form;
use super::text_forms::{Attrs, check, field, message, select_at, text_of};
use super::{CommandField, Dialog, dialog_command_fields, humanize};
use crate::DesignApp;
use craft_ui_widgets::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui_widgets::form::FieldGroup;
use craft_ui_widgets::layout_components::Stack;
use craft_ui_widgets::text::TextField;
use designcraft_doc::page_range::{PageNumbering, resolve_page_range};
use egui::Ui;
use serde_json::{Value, json};

/// Any command's generic dialog.
pub(crate) const COMMAND_FORM: Form = Form::new(command_form);

/// Whether the dialog `id` is the generic form of a command: a `cmd:` dialog with no form of its own.
pub(crate) fn is_generic(id: &str) -> bool {
    id.starts_with("cmd:") && ![super::STEP_AND_REPEAT, super::CORNER_OPTIONS, super::TOC].contains(&id)
}

fn command_form(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let lang = lang.as_str();
    let command = d.id.strip_prefix("cmd:").unwrap_or_default().to_owned();
    let mut fields = dialog_command_fields(&command, d, designcraft_engine::find_command(&command).map_or("", |c| c.params));
    if command == super::MOVE_PAGES {
        // The documentation counts the command's pages from 0, the form from 1.
        let count = app.session.active().map_or(0, |st| st.doc.page_count());
        // A group lands at `to` with all its pages, so its last place is the one where the last page still fits.
        let group = d
            .fields
            .get("pages")
            .and_then(super::move_pages_text)
            .and_then(|text| resolve_page_range(None, &text, count, PageNumbering::Absolute).ok())
            .map_or(0, |p| p.len());
        for f in &mut fields {
            let last = if f.key == "to" && (1..=count).contains(&group) { count - group + 1 } else { count };
            f.hint = format!("1–{last}");
        }
    }
    let none = Value::Null;
    let a = Attrs::new("", &none);
    // The document's layouts, for a parameter that names one: it is picked from them, not typed.
    let layouts: Vec<(String, (f64, f64))> = app
        .session
        .active()
        .map(|st| {
            st.doc
                .layouts()
                .iter()
                .map(|l| {
                    (l.name.clone(), st.doc.page(l.start).map_or((st.doc.settings.page_width, st.doc.settings.page_height), |p| (p.width, p.height)))
                })
                .collect()
        })
        .unwrap_or_default();
    // The other open documents, for a parameter that names one: picked by title, with the path
    // when another has the same title.
    let active = app.session.active_index();
    let docs = app.session.documents();
    let documents: Vec<(u64, String)> = docs
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != active)
        .map(|(_, st)| {
            let title = st.title();
            let same: Vec<u64> = docs.iter().filter(|o| o.title() == title).map(|o| o.uid).collect();
            match st.path.as_deref() {
                Some(path) if same.len() > 1 => (st.uid, format!("{title} ({path})")),
                // Unsaved documents have no path to tell them apart by: their order does.
                None if same.len() > 1 => (st.uid, format!("{title} ({})", same.iter().position(|u| *u == st.uid).map_or(1, |n| n + 1))),
                _ => (st.uid, title),
            }
        })
        .collect();
    let title = super::dialog_title(app, d);
    Stack::new().id_salt(("command_form", command.clone())).fill_width().show(ui, |ui, _| {
        FieldGroup::new(title.clone()).id_salt(("command_form_fields", command.clone())).show(ui, |ui, _| {
            for f in &fields {
                // The user types Topic; `topics` is the alternative array accepted by the engine's API.
                if command == super::INDEX_REFERENCE && f.key == "topics" {
                    continue;
                }
                let label = format!("{}{}", crate::i18n::tr(lang, &humanize(&f.key)), if f.optional { "" } else { " *" });
                let picks = Picks { layouts: &layouts, documents: &documents, command: &command };
                field(ui, &label, &f.key, |ui| parameter(ui, d, &a, lang, f, &label, &picks));
            }
        });
        if let Some(status) = d.fields.get("status").and_then(Value::as_str).map(str::to_owned) {
            message(ui, crate::i18n::tr(lang, &status), false);
        }
    });
    None
}

/// What a parameter that names a layout or a document is picked from, and the command the dialog runs.
struct Picks<'a> {
    /// The document's layouts: name and first page size.
    layouts: &'a [(String, (f64, f64))],
    /// The other open documents: uid and caption.
    documents: &'a [(u64, String)],
    command: &'a str,
}

/// The control of one parameter.
fn parameter(ui: &mut Ui, d: &mut Dialog, a: &Attrs, lang: &str, f: &CommandField, label: &str, picks: &Picks) {
    let Picks { layouts, documents, command } = *picks;
    if f.key == "document" && !documents.is_empty() {
        // Which open document, kept by its uid: OK gives the command its index then.
        let current = d.fields.get(super::DOCUMENT_UID).and_then(Value::as_u64);
        let captions: Vec<String> = documents.iter().map(|(_, caption)| caption.clone()).collect();
        let at = documents.iter().position(|(uid, _)| Some(*uid) == current);
        if let Some(picked) = select_at(ui, &f.key, label, &captions, at, None, true) {
            d.fields.insert(super::DOCUMENT_UID.into(), json!(documents[picked].0));
        }
    } else if f.key == "layout" && !layouts.is_empty() {
        // Pick which layout: its name, size and the rest of the draft follow it in Alternate Layout Options.
        let current = d.s("layout");
        let captions: Vec<String> = layouts.iter().map(|(name, _)| name.clone()).collect();
        let at = captions.iter().position(|name| *name == current);
        if let Some(picked) = select_at(ui, &f.key, label, &captions, at, Some(current), true) {
            let (name, (w, h)) = layouts[picked].clone();
            d.fields.insert("layout".into(), json!(name));
            if command == "layout.alternate.options" {
                d.fields.insert("name".into(), json!(name));
                d.fields.insert("width".into(), json!(w));
                d.fields.insert("height".into(), json!(h));
                d.fields.insert("sizeWas".into(), json!([w, h]));
            }
        }
    } else if f.boolean {
        // Moving deletes the pages unless told otherwise: a draft with no value shows that, not an unchecked box.
        if command == super::MOVE_PAGES_TO_DOCUMENT && f.key == "deleteAfterMoving" && !d.fields.contains_key(&f.key) {
            d.fields.insert(f.key.clone(), json!(true));
        }
        check(ui, d, a, &f.key, label, true);
    } else if !f.choices.is_empty() {
        // A blank first entry (no value), then the documented values.
        let current = d.s(&f.key);
        let mut captions = vec!["—".to_owned()];
        captions.extend(f.choices.iter().map(|c| crate::i18n::tr(lang, &humanize(c)).to_owned()));
        let at = if current.is_empty() { Some(0) } else { f.choices.iter().position(|c| *c == current).map(|p| p + 1) };
        if let Some(picked) = select_at(ui, &f.key, label, &captions, at, Some(current), true) {
            let value = if picked == 0 { String::new() } else { f.choices[picked - 1].clone() };
            d.fields.insert(f.key.clone(), json!(value));
        }
    } else {
        let value = d.fields.get(&f.key).unwrap_or(&Value::Null);
        let current = if command == super::MOVE_PAGES && f.key == "pages" {
            super::move_pages_text(value).unwrap_or_else(|| text_of(value))
        } else {
            text_of(value)
        };
        let mut field =
            TextField::new(label.to_owned(), Bind::given(current.clone())).id_salt(("command_form_text", f.key.clone())).limit(None::<usize>);
        if !f.hint.is_empty() {
            field = field.placeholder(f.hint.clone());
        }
        if let Some(next) = field.show(ui).events.landed().filter(|next| **next != current).cloned() {
            d.fields.insert(f.key.clone(), Value::String(next));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::table_layout_kit as kit;
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};

    /// Guards the generic command form: every documented parameter has a control, what is typed and checked stays in the
    /// draft until OK, and OK runs the command with the parameters the native form gave it. `facingPages` has no documented
    /// type, so it is a text field the command reads as JSON, as in the native form.
    #[test]
    fn command_form_edits_the_documented_parameters_and_ok_runs_the_command() {
        let fields = super::super::command_fields(designcraft_engine::find_command("file.new").unwrap().params);
        assert!(fields.iter().any(|f| f.key == "title") && fields.iter().any(|f| f.key == "primaryTextFrame" && f.boolean), "{fields:?}");
        let mut app = kit::app(1, false);
        app.ui.dialog = Some(Dialog::new("cmd:file.new", json!({})));
        let mut h = kit::harness(app);
        let documents = h.state().session.documents().len();
        kit::type_into(&mut h, "Title", 0, "Flyer");
        kit::type_into(&mut h, "Pages", 0, "3");
        kit::type_into(&mut h, "Facing pages", 0, "false");
        kit::click_first(&mut h, "Primary text frame");
        let d = kit::draft(&h);
        assert_eq!((d.s("title"), d.s("pages"), d.s("facingPages")), ("Flyer".to_owned(), "3".to_owned(), "false".to_owned()));
        assert!(d.b("primaryTextFrame"));
        assert_eq!(h.state().session.documents().len(), documents, "the fields only edit the draft");
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let doc = &h.state().session.active().unwrap().doc;
        assert_eq!((doc.title.as_str(), doc.page_count(), doc.settings.facing_pages), ("Flyer", 3, false));
        assert!(doc.spreads.iter().any(|s| !s.items.is_empty()), "primaryTextFrame reaches the command");
    }

    /// Guards the refusal path of the generic form: a command that refuses its parameters keeps the dialog open with the
    /// reason shown, and Cancel closes it without running anything.
    #[test]
    fn command_form_keeps_the_dialog_open_when_the_command_refuses() {
        let mut app = kit::app(1, false);
        app.ui.dialog = Some(Dialog::new("cmd:file.new", json!({"width": 0})));
        let mut h = kit::harness(app);
        let documents = h.state().session.documents().len();
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.as_ref().is_some_and(|d| d.s("status").contains("page size out of range")));
        kit::click(&mut h, &[Role::Button], "Cancel", 0);
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(h.state().session.documents().len(), documents);
    }

    /// Guards the prefix rule of the framework registry: a `cmd:` dialog with a form of its own is not the generic one.
    #[test]
    fn only_commands_without_a_form_of_their_own_are_generic() {
        assert!(is_generic("cmd:file.new"));
        assert!(!is_generic(super::super::STEP_AND_REPEAT) && !is_generic(super::super::TOC) && !is_generic(super::super::CORNER_OPTIONS));
        assert!(!is_generic("insertTable"));
    }

    /// Guards the dual-shape `layout.pages.move` dialog: single-page drafts keep `From`/`To`, while multi-page drafts
    /// render `Pages`/`Before`/`After`/`To` and move the group together in one undo step.
    #[test]
    fn move_pages_group_form_renders_and_moves_selected_pages() {
        let params = designcraft_engine::find_command("layout.pages.move").unwrap().params;
        let single_keys: Vec<_> =
            dialog_command_fields("layout.pages.move", &Dialog::new("cmd:layout.pages.move", json!({"from": 0, "to": 0})), params)
                .into_iter()
                .map(|f| f.key)
                .collect();
        assert_eq!(single_keys, ["from", "to"]);

        let mut app = kit::app(4, false);
        let orig: Vec<_> = (0..4).map(|i| app.session.active().unwrap().doc.page(i).unwrap().id).collect();
        app.ui.dialog = Some(Dialog::new("cmd:layout.pages.move", json!({"pages": [1, 3]})));
        let mut h = kit::harness(app);
        kit::type_into(&mut h, "Pages *", 0, "2, 4");
        kit::type_into(&mut h, "Before", 0, "1");
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let doc = &h.state().session.active().unwrap().doc;
        let ids: Vec<_> = (0..4).map(|i| doc.page(i).unwrap().id).collect();
        assert_eq!(ids, [orig[1], orig[3], orig[0], orig[2]]);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        let doc = &h.state().session.active().unwrap().doc;
        let ids: Vec<_> = (0..4).map(|i| doc.page(i).unwrap().id).collect();
        assert_eq!(ids, orig);
    }

    /// #348: Move Pages… counts pages from 1 as the Pages panel does. In a 19-page document "19" is the last page, not an
    /// error, and "1" is the first place. A position that is no page of the document is refused by name and moves nothing.
    #[test]
    fn move_pages_form_counts_pages_from_one() {
        let order =
            |h: &egui_kittest::Harness<'_, DesignApp>| -> Vec<_> { h.state().session.active().unwrap().doc.pages().map(|(_, _, p)| p.id).collect() };
        let mut app = kit::app(19, true);
        kit::open(&mut app, "layout.pages.move");
        let mut h = kit::harness(app);
        let hints: Vec<_> = h.query_all_by_role(Role::TextInput).filter_map(|n| n.accesskit_node().placeholder().map(str::to_owned)).collect();
        assert_eq!(hints, ["1–19", "1–19"]);
        let before = order(&h);
        for (from, to, field, page) in [("0", "1", "From", "0"), ("20", "1", "From", "20"), ("19", "20", "To", "20"), ("last", "1", "From", "last")] {
            kit::type_into(&mut h, "From *", 0, from);
            kit::type_into(&mut h, "To *", 0, to);
            kit::click(&mut h, &[Role::Button], "OK", 0);
            let status = kit::draft(&h).s("status");
            assert!(status.starts_with(field) && status.contains(page), "{from} to {to}: {status}");
            assert_eq!((order(&h), kit::undo_steps(&h)), (before.clone(), 0), "{from} to {to}: nothing moved");
        }
        kit::type_into(&mut h, "From *", 0, "19");
        kit::type_into(&mut h, "To *", 0, "1");
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let mut moved = before;
        moved.rotate_right(1);
        assert_eq!(order(&h), moved);
        assert_eq!(kit::journal(&h, "layout.pages.move").last().unwrap().1, json!({"from": 18, "to": 0}), "the command still counts from 0");
    }

    /// In the group form the hint of To is the last place where the whole group fits, as OK checks.
    #[test]
    fn move_pages_group_form_hints_the_last_place_of_to() {
        let mut app = kit::app(5, false);
        app.ui.dialog = Some(Dialog::new("cmd:layout.pages.move", json!({"pages": "1-2"})));
        let h = kit::harness(app);
        let hints: Vec<_> = h.query_all_by_role(Role::TextInput).filter_map(|n| n.accesskit_node().placeholder().map(str::to_owned)).collect();
        assert_eq!(hints.iter().filter(|s| *s == "1–4").count(), 1, "{hints:?}");
        assert!(hints.iter().all(|s| s == "1–4" || s == "1–5"), "{hints:?}");
    }

    /// The places of a group count from 1 too: after the last page, and "to" up to the place where its last page still fits.
    #[test]
    fn move_pages_group_form_counts_places_from_one() {
        let run = |field: &str, place: &str| {
            let mut app = kit::app(5, false);
            app.ui.dialog = Some(Dialog::new("cmd:layout.pages.move", json!({"pages": "1-2", field: place})));
            let r = super::super::confirm(&mut app);
            r.map(|_| app.session.journal.last().unwrap().1.clone())
        };
        assert_eq!(run("after", "5"), Ok(json!({"pages": [0, 1], "after": 4})));
        assert_eq!(run("before", "5"), Ok(json!({"pages": [0, 1], "before": 4})));
        assert_eq!(run("to", "4"), Ok(json!({"pages": [0, 1], "to": 3})));
        assert_eq!(run("to", "5"), Err("`to` must be 1..=4, not 5".to_owned()));
        assert!(run("after", "0").is_err() && run("before", "6").is_err());
    }
}
