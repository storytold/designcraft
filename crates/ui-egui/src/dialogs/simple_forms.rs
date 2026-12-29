//! Framework forms of the small dialogs: Alert, Unsaved Changes (Close Document), Delete Pages, Update Link, New
//! Workspace, Rectangle (frame size), Go to Row, Go to Page, Insert Pages, Apply Parent to Pages, Pages Panel Options
//! and Parent Options.
//!
//! Each form edits the same `Dialog` draft its native body edits, and OK and Cancel go through the host's `confirm` and
//! `cancel`, so the commands, the document and its undo steps are the ones the native windows produced. The native
//! bodies stay in `dialogs.rs` for the browser build.

use designcraft_geom::Unit;

use super::Form;
use crate::DesignApp;
use crate::dialogs::Dialog;
use crate::framework_transform::MeasureCodec;
use craft_behavior::{DisplayOrder, ItemSource, Mixed, Selection};
use craft_theme::variant::Tone;
use craft_ui_panels::sections::GroupBox;
use craft_ui_widgets::buttons::Button;
use craft_ui_widgets::choice::{Checkbox, Radio, RadioGroup, Segmented};
use craft_ui_widgets::contract::{Bind, CollectionEvent, Entry, Pad, Props as _, Scroll, Show as _, ShowCollection as _, ShowContainer as _, Sizing};
use craft_ui_widgets::display::{Shade, Text};
use craft_ui_widgets::form::{Field, FieldGroup, Help};
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::list::{List, ListRow};
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::popover::PopupList;
use craft_ui_widgets::runtime::focus::FocusRequest;
use craft_ui_widgets::style::{SurfaceKind, TypeRole};
use craft_ui_widgets::text::{NumberField, StepArrows, TextField};
use egui::Ui;
use serde_json::{Value, json};

/// Alert: one OK; import warnings list a Show button beside each line that names a frame.
pub(crate) const ALERT: Form = Form::new(alert).width(440.0).fixed_size();
/// Unsaved Changes: Save, Cancel and Don't Save, which accepts with `discard` set.
pub(crate) const CLOSE_DOCUMENT: Form = Form::new(close_document).width(380.0).extra(&[("Don't Save", "discard")]).fixed_size();
/// Delete Pages: the warning for pages that hold objects.
pub(crate) const DELETE_PAGES: Form = Form::new(delete_pages).width(380.0).fixed_size();
/// Book chapter writes outside the book folder need explicit consent.
pub(crate) const BOOK_OUTSIDE_FOLDER: Form = Form::new(book_outside_folder).width(480.0).fixed_size();
/// Save as IDML: what IDML would lose, with Save Anyway (accepting), Save as DesignCraft (the extra
/// button sets `asDesigncraft`) and Don't ask again for this document.
pub(crate) const IDML_LOSS: Form = Form::new(idml_loss).width(380.0).extra(&[("Save as DesignCraft…", "asDesigncraft")]).fixed_size();
/// Update Link: the warning for a link edited in the layout.
pub(crate) const UPDATE_LINK: Form = Form::new(update_link).width(380.0).fixed_size();
/// New Workspace: a name and what the workspace captures.
pub(crate) const NEW_WORKSPACE: Form = Form::new(new_workspace).width(380.0);
/// Rectangle: the size of the frame a frame tool click makes.
pub(crate) const FRAME_SIZE: Form = Form::new(frame_size);
/// Go to Row: the table section and the row.
pub(crate) const GO_TO_ROW: Form = Form::new(go_to_row);
/// Go to Page: a page name or number, or a page or parent from the list.
pub(crate) const GO_TO_PAGE: Form = Form::new(go_to_page).in_main_window();
/// Insert Pages: how many, where and with which parent.
pub(crate) const INSERT_PAGES: Form = Form::new(insert_pages).width(440.0);
/// Apply Parent to Pages: which parent and which 1-based page range.
pub(crate) const APPLY_PARENT: Form = Form::new(apply_parent).width(380.0);
/// Panel Options of the Pages panel.
pub(crate) const PAGES_PANEL_OPTIONS: Form = Form::new(pages_panel_options).width(380.0);
/// New Parent: prefix, name, Based on Parent, Number of Pages, Page Size and Orientation.
pub(crate) const NEW_PARENT: Form = Form::new(parent_options).width(440.0);
/// Parent Options: prefix, name, Based on Parent, Number of Pages, Page Size and Orientation.
pub(crate) const PARENT_OPTIONS: Form = Form::new(parent_options).width(440.0);

/// `s` in the interface language.
fn tr(app: &DesignApp, s: &str) -> String {
    crate::i18n::tr(&app.ui.language, s).to_owned()
}

/// A check box over the bool draft field `key`.
fn check(ui: &mut Ui, d: &mut Dialog, key: &str, label: String, enabled: bool) {
    check_in(ui, d, key, label, None, enabled);
}

/// [`check`], described to a screen reader by the `group` it is in, where another group has a check box of the same name.
fn check_in(ui: &mut Ui, d: &mut Dialog, key: &str, label: String, group: Option<&str>, enabled: bool) {
    let mut on = d.b(key);
    let mut shown = Checkbox::new(Bind::given(on)).label(label).id_salt(("simple_check", key)).enabled(enabled);
    if let Some(group) = group {
        shown = shown.description(group);
    }
    let out = shown.show(ui);
    for event in out.events {
        event.apply(&mut on);
    }
    if on != d.b(key) {
        d.fields.insert(key.into(), json!(on));
    }
}

/// A measure field over the draft field `key`, named `label`, shown and typed in `unit` as the rest of the app writes a
/// length ("3p6", "2 mm", "0.4375 in*2"): what it commits is the measure in points, written back into the draft. A text
/// that does not read as a measure commits nothing and keeps its draft, which the framework marks invalid, so the host's
/// OK waits for a value (the rule of a form dialog's OK, `crates/ui-panels/src/dialog/modal.rs`).
fn measure_field(ui: &mut Ui, d: &mut Dialog, key: &str, label: String, unit: Unit) {
    let shown = d.m_in(key, unit).filter(|v| v.is_finite());
    let out = TextField::with_codec(label, Bind::given(shown), MeasureCodec::new(unit)).id_salt(("simple_measure", key)).show(ui);
    match out.events.committed().copied() {
        Some(Some(points)) if points.is_finite() && Some(points) != shown => {
            d.set_measure_in(key, points, unit);
        }
        Some(None) if shown.is_some() => {
            d.fields.insert(key.into(), json!(""));
        }
        _ => {}
    }
}

/// A text field over the string draft field `key`, named `label`.
fn text_field(ui: &mut Ui, d: &mut Dialog, key: &str, label: String) {
    let mut text = d.s(key);
    let out = TextField::new(label, Bind::given(text.clone())).id_salt(("simple_text", key)).limit(None::<usize>).show(ui);
    for event in out.events {
        event.apply(&mut text);
    }
    if text != d.s(key) {
        d.fields.insert(key.into(), Value::String(text));
    }
}

/// A menu over the string draft field `key`: `entries` are the values and their captions.
fn choice(ui: &mut Ui, d: &mut Dialog, key: &str, label: String, entries: &[(String, String)], enabled: bool) {
    let current = d.s(key);
    let entries: Vec<Entry<String>> = entries.iter().map(|(value, caption)| Entry::new(value.clone(), caption.clone())).collect();
    let out = Select::new(label, Bind::given(current.clone()), &entries).id_salt(("simple_select", key)).enabled(enabled).show(ui);
    if let Some(next) = out.events.committed().filter(|next| **next != current) {
        d.fields.insert(key.into(), json!(next));
    }
}

/// The text a dialog shows for its status line, if it has one, in the interface language.
fn status(app: &DesignApp, d: &Dialog) -> Option<String> {
    d.fields.get("status").and_then(Value::as_str).map(|s| crate::i18n::tr(&app.ui.language, s).to_owned())
}

/// The import warnings of an alert: each line's text and the frame it names, if any.
fn alert_lines(d: &Dialog) -> Vec<(String, Option<u64>)> {
    d.fields
        .get("lines")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|l| (l.get("text").and_then(Value::as_str).unwrap_or_default().to_string(), l.get("item").and_then(Value::as_u64)))
        .collect()
}

/// An alert's message. Import warnings list one per line, scrolling when there are many, with Show beside each that
/// names a frame: Show selects that frame in view and closes the alert.
fn alert(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let show = tr(app, "Show");
    let file = d.s("file");
    let message = d.s("message");
    let lines = alert_lines(d);
    let mut chosen = None;
    Stack::new().id_salt("simple_alert").fill_width().show(ui, |ui, _| {
        if !file.is_empty() {
            Text::new(crate::rtl::isolate(&file)).role(TypeRole::BodyStrong).show(ui);
        }
        if lines.iter().all(|(_, item)| item.is_none()) {
            Text::new(message.clone()).show(ui);
            return;
        }
        Stack::new().id_salt("simple_alert_lines").fill_width().scroll(Scroll::vertical()).room_height(360.0).show(ui, |ui, _| {
            for (at, (text, item)) in lines.iter().enumerate() {
                Row::new().id_salt(("simple_alert_line", at)).fill_width().show(ui, |ui, _| {
                    if let Some(item) = item
                        && Button::new(show.clone()).id_salt(("simple_alert_show", at)).size(craft_theme::ControlSize::Sm).show(ui).clicked()
                    {
                        chosen = Some(*item);
                    }
                    Text::new(text.clone()).sizing(Sizing::FillWidth).show(ui);
                });
            }
        });
    });
    let item = chosen?;
    crate::canvas::hidden::action(app, "", |app| {
        if app.run("selection.set", json!({"ids": [item]})).is_ok() {
            let _ = app.run("view.fitSelection", json!({}));
        }
    });
    Some(false)
}

fn close_document(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let text = tr(app, "“{}” has changes that are not saved. Save them before closing?").replace("{}", &d.s("title"));
    Text::new(text).show(ui);
    None
}

fn book_outside_folder(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    Text::new(tr(app, "These chapters are not in the book's folder. Updating the book may rewrite them:")).show(ui);
    for chapter in d.fields.get("chapters").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        Text::new(chapter.to_owned()).show(ui);
    }
    None
}

fn delete_pages(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let several = d.fields.get("pages").and_then(Value::as_array).is_some_and(|p| p.len() > 1);
    let message = tr(
        app,
        if several {
            "The affected pages contain objects. Delete the pages anyway?"
        } else {
            "The affected page contains objects. Delete the page anyway?"
        },
    );
    let again = tr(app, "Don't show again");
    Stack::new().id_salt("simple_delete_pages").fill_width().show(ui, |ui, _| {
        Text::new(message.clone()).show(ui);
        check(ui, d, "dontShowAgain", again.clone(), true);
    });
    None
}

fn idml_loss(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let count = |k: &str| d.fields.get(k).and_then(Value::as_u64).unwrap_or(0);
    let (lead, keeps, again) = (
        tr(app, "IDML can't keep all of this document. Saving it as IDML loses:"),
        tr(app, "Saved as DesignCraft, the document keeps everything."),
        tr(app, "Don't ask again for this document"),
    );
    let (notes, endnotes, exceptions) = (count("editorialNotes"), count("endnotes"), count("hyphenationExceptions"));
    let note_line = tr(app, "{} editorial note(s)").replace("{}", &notes.to_string());
    let endnote_line = tr(app, "{} endnote(s): their text stays as plain text in the endnote frame").replace("{}", &endnotes.to_string());
    let exception_line = tr(app, "{} hyphenation exception(s)").replace("{}", &exceptions.to_string());
    let links = count("brokenCellLinks");
    let link_line = tr(app, "{} table cell(s) with a broken style link: they follow their table style again").replace("{}", &links.to_string());
    let profiles = d.fields.get("colorProfiles").and_then(Value::as_bool).unwrap_or(false);
    let profile_line = tr(app, "the document's colour profiles and intents (Edit › Assign Profiles)");
    let output_settings = count("outputSettings");
    let output_line = tr(app, "Output settings stored with the document (PDF export, print)");
    let inks = count("inkSettings");
    let ink_line = tr(app, "{} ink setting(s) of inks without a swatch").replace("{}", &inks.to_string());
    let removed = count("removedWords");
    let removed_line = tr(app, "{} removed dictionary word(s)").replace("{}", &removed.to_string());
    let compose_using = d.fields.get("composeUsing").and_then(Value::as_bool).unwrap_or(false);
    let compose_line = tr(app, "The Compose Using setting: the file composes with both word lists");
    Stack::new().id_salt("simple_idml_loss").fill_width().show(ui, |ui, _| {
        Text::new(lead.clone()).show(ui);
        if notes > 0 {
            Text::new(format!("•  {note_line}")).shade(Shade::Muted).show(ui);
        }
        if endnotes > 0 {
            Text::new(format!("•  {endnote_line}")).shade(Shade::Muted).show(ui);
        }
        if exceptions > 0 {
            Text::new(format!("•  {exception_line}")).shade(Shade::Muted).show(ui);
        }
        if links > 0 {
            Text::new(format!("•  {link_line}")).shade(Shade::Muted).show(ui);
        }
        if profiles {
            Text::new(format!("•  {profile_line}")).shade(Shade::Muted).show(ui);
        }
        if output_settings > 0 {
            Text::new(format!("•  {output_line}")).shade(Shade::Muted).show(ui);
        }
        if inks > 0 {
            Text::new(format!("•  {ink_line}")).shade(Shade::Muted).show(ui);
        }
        if removed > 0 {
            Text::new(format!("•  {removed_line}")).shade(Shade::Muted).show(ui);
        }
        if compose_using {
            Text::new(format!("•  {compose_line}")).shade(Shade::Muted).show(ui);
        }
        Text::new(keeps.clone()).show(ui);
        check(ui, d, "dontAskAgain", again.clone(), true);
    });
    None
}

fn update_link(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let text =
        tr(app, "“{}” has been edited in this layout. Updating replaces those edits with the text from the file.").replace("{}", &d.s("files"));
    Text::new(text).show(ui);
    None
}

fn new_workspace(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let (title, name, capture) = (tr(app, "New Workspace"), tr(app, "Name:"), tr(app, "Capture"));
    let (panels, menus) = (tr(app, "Panel Locations"), tr(app, "Menu Customization"));
    Stack::new().id_salt("simple_new_workspace").fill_width().show(ui, |ui, _| {
        FieldGroup::new(title.clone()).show(ui, |ui, _| {
            Field::new(name.clone()).id_salt("simple_workspace_name").show(ui, |ui, _| text_field(ui, d, "name", name.clone()));
        });
        GroupBox::new(capture.clone(), None).id_salt("simple_workspace_capture").show(ui, |ui, _| {
            check(ui, d, "panelLocations", panels.clone(), true);
            check(ui, d, "menuCustomization", menus.clone(), true);
        });
    });
    None
}

fn frame_size(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let (title, width, height) = (tr(app, "Rectangle"), tr(app, "Width"), tr(app, "Height"));
    // The units the dialog showed when it opened: the width in the horizontal ruler unit, the height in the vertical one.
    let (horizontal, vertical) = (d.unit, d.vertical_unit.unwrap_or(d.unit));
    Stack::new().id_salt("simple_frame_size").fill_width().show(ui, |ui, _| {
        FieldGroup::new(title.clone()).show(ui, |ui, _| {
            Field::new(width.clone()).id_salt("simple_frame_width").show(ui, |ui, _| measure_field(ui, d, "width", width.clone(), horizontal));
            Field::new(height.clone()).id_salt("simple_frame_height").show(ui, |ui, _| measure_field(ui, d, "height", height.clone(), vertical));
        });
        if let Some(message) = status(app, d) {
            Text::new(message).shade(Shade::Muted).show(ui);
        }
    });
    None
}

/// The section menu shows when the table has header or footer rows.
fn go_to_row(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let (title, section, row) = (tr(app, "Go to Row"), tr(app, "Section"), tr(app, "Row"));
    let mut sections = Vec::new();
    if d.b("hasHeader") {
        sections.push(("header".to_owned(), tr(app, "Header Rows")));
    }
    sections.push(("body".to_owned(), tr(app, "Body Rows")));
    if d.b("hasFooter") {
        sections.push(("footer".to_owned(), tr(app, "Footer Rows")));
    }
    let with_sections = d.b("hasHeader") || d.b("hasFooter");
    Stack::new().id_salt("simple_go_to_row").fill_width().show(ui, |ui, _| {
        FieldGroup::new(title.clone()).show(ui, |ui, _| {
            if with_sections {
                Field::new(section.clone())
                    .id_salt("simple_row_section")
                    .show(ui, |ui, _| choice(ui, d, "section", section.clone(), &sections, true));
            }
            Field::new(row.clone()).id_salt("simple_row_number").show(ui, |ui, _| text_field(ui, d, "row", row.clone()));
        });
        if let Some(message) = status(app, d) {
            Text::new(message).shade(Shade::Muted).show(ui);
        }
    });
    None
}

/// The rows of Go to Page's list: the pages by name, a line, then the parents.
struct PageRows<'a> {
    names: &'a [String],
    /// The row of the line, if there is one.
    line: Option<usize>,
}

impl PageRows<'_> {
    /// The name at row `at`; none for the line.
    fn name(&self, at: usize) -> Option<&String> {
        match self.line {
            Some(line) if at == line => None,
            Some(line) if at > line => self.names.get(at - 1),
            _ => self.names.get(at),
        }
    }

    /// The row of the name `at`.
    fn row(&self, at: usize) -> usize {
        at + usize::from(self.line.is_some_and(|line| at >= line))
    }

    /// The name at `row`, by position.
    fn entry(&self, row: usize) -> usize {
        row - usize::from(self.line.is_some_and(|line| row > line))
    }
}

impl DisplayOrder<usize> for PageRows<'_> {
    fn len(&self) -> usize {
        self.names.len() + usize::from(self.line.is_some())
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.len()).then_some(*key)
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        self.name(at).map(|name| std::borrow::Cow::Borrowed(name.as_str()))
    }

    fn is_section(&self, at: usize) -> bool {
        self.line == Some(at)
    }
}

impl ItemSource<usize> for PageRows<'_> {}

/// Go to Page: a field that takes a page or a parent and lists them all under its arrow. A pick fills the field, its
/// text selected, and OK goes there. With the list closed, Up and Down step through the entries; Alt+Down opens it.
fn go_to_page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let (title, page, list_label) = (tr(app, "Go to Page"), tr(app, "Page"), tr(app, "Pages and parents"));
    let help = match status(app, d) {
        Some(refusal) => Help::Status(Tone::Bad, refusal.into()),
        None => Help::Text(tr(app, "A page number or name, +n for an absolute position, or a parent prefix.").into()),
    };
    let typed = d.s("page");
    let (names, texts, pages, current) = crate::canvas::page_box(app).map_or_else(Default::default, |b| {
        let texts = b.texts();
        let current = crate::dialogs::go_to_page_entry(d, &texts).or_else(|| b.entry_of(app, &typed));
        (b.names, texts, b.pages, current)
    });
    let rows = PageRows { names: &names, line: (pages < names.len()).then_some(pages) };
    let mut text = typed.clone();
    let mut picked = None;
    let list = egui::Id::unique("go_to_page_list");
    let was_open = d.b("listOpen");
    let mut open = was_open;
    // After a pick the field takes the keyboard with its text selected, so typing replaces it.
    let refilled = d.fields.remove("refill").is_some();
    if !open && !ui.is_sizing_pass() {
        let (up, down, opens) = ui.input_mut(|i| {
            let opens = i.consume_key(egui::Modifiers::ALT, egui::Key::ArrowDown);
            (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown), opens)
        });
        open = opens;
        picked = match (up, down) {
            (true, false) => current.map(|at| at.saturating_sub(1)),
            (false, true) => Some(current.map_or(0, |at| (at + 1).min(texts.len().saturating_sub(1)))),
            _ => None,
        };
    }
    FieldGroup::new(title).show(ui, |ui, _| {
        Field::new(page.clone()).id_salt("simple_go_to_page").help(help.clone()).show(ui, |ui, _| {
            let mut field =
                TextField::new(page.clone(), Bind::given(typed.clone())).id_salt(("simple_text", "page")).limit(None::<usize>).trailing_arrow();
            if refilled {
                field = field.request_focus(FocusRequest::Take).select_all(true);
            }
            let out = field.select_on_focus().show(ui);
            for event in out.events {
                event.apply(&mut text);
            }
            // The arrow is the field's end square.
            let rect = out.response.rect;
            let arrow = if ui.layout().prefer_right_to_left() {
                rect.with_max_x(rect.left() + rect.height())
            } else {
                rect.with_min_x(rect.right() - rect.height())
            };
            if out.response.clicked() && out.response.interact_pointer_pos().is_some_and(|at| arrow.contains(at)) {
                open = !open;
            }
            let shown = PopupList::new(list_label.clone(), Bind::bound(&mut open)).opened_by(&out.response).list(list).show(ui, |ui, _| {
                let at = current.map(|at| rows.row(at));
                let selection = Selection::new(at.into_iter().collect(), at, at);
                let mut options = List::<usize>::options(list_label.clone()).id(list).selection(Bind::given(selection));
                // As the list opens, scroll to what the field names.
                if let Some(at) = at.filter(|_| !was_open) {
                    options = options.reveal(at);
                }
                let shown = options.show_items(ui, &rows, &mut |row, _| {
                    rows.name(*row).map_or_else(ListRow::separator, |name| ListRow::new(name.clone()).option().check(Some(*row) == at))
                });
                shown.events.into_iter().find_map(|event| match event {
                    CollectionEvent::Activate(row) => Some(rows.entry(row)),
                    _ => None,
                })
            });
            picked = shown.inner.flatten().or(picked);
        });
    });
    d.fields.insert("listOpen".into(), json!(open));
    if text != typed {
        // What was picked before is typed over.
        d.fields.remove("entry");
    }
    if let Some((at, next)) = picked.and_then(|at| Some((at, texts.get(at)?))) {
        text.clone_from(next);
        d.fields.insert("entry".into(), json!(at));
        d.fields.insert("refill".into(), json!(true));
        ui.ctx().request_repaint();
    }
    if text != typed {
        d.fields.remove("status");
        d.fields.insert("page".into(), Value::String(text));
    }
    None
}

/// Insert Pages, as InDesign's: how many, where (after or before a page, at the start or the end of the document) and
/// with which parent.
fn insert_pages(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let st = app.session.active()?;
    let pages: Vec<String> = (0..st.doc.page_count()).map(|i| app.session.page_label(i)).collect();
    let mut parents = vec![(String::new(), tr(app, "[None]"))];
    parents.extend(st.doc.parents.iter().map(|p| (p.id.0.to_string(), p.parent.as_ref().map(|i| i.label()).unwrap_or_default())));
    let wheres: Vec<(String, String)> =
        [("after", "After Page"), ("before", "Before Page"), ("start", "At Start of Document"), ("end", "At End of Document")]
            .into_iter()
            .map(|(value, caption)| (value.to_owned(), tr(app, caption)))
            .collect();
    let (title, count_label, insert, page_label, parent) =
        (tr(app, "Insert Pages"), tr(app, "Pages:"), tr(app, "Insert:"), tr(app, "Page"), tr(app, "Parent:"));
    let count = d.n("count").unwrap_or(1.0).clamp(1.0, 9999.0) as u32;
    FieldGroup::new(title).show(ui, |ui, _| {
        Field::new(count_label.clone()).id_salt("simple_insert_count").show(ui, |ui, _| {
            let out = NumberField::new(count_label.clone(), Bind::given(Some(f64::from(count))))
                .id_salt("simple_insert_count_field")
                .range(1.0..=9999.0)
                .step(1.0)
                .step_arrows(StepArrows::Leading)
                .snap_typed(true)
                .fixed_decimals(0)
                .commit_decimals(0)
                .show(ui);
            if let Some(Some(next)) = out.edit.events.landed().filter(|next| next.is_some_and(f64::is_finite)) {
                let next = next.clamp(1.0, 9999.0) as u32;
                if next != count {
                    d.fields.insert("count".into(), json!(next));
                }
            }
        });
        Field::new(insert.clone()).id_salt("simple_insert_where").show(ui, |ui, _| {
            Row::new().id_salt("simple_insert_where_row").fill_width().show(ui, |ui, _| {
                choice(ui, d, "insert", insert.clone(), &wheres, true);
                // The page, by name: At Start and At End need none.
                let current = (d.n("page").unwrap_or(0.0).max(0.0) as usize).min(pages.len().saturating_sub(1));
                let entries: Vec<Entry<usize>> = pages.iter().enumerate().map(|(at, name)| Entry::new(at, name.clone())).collect();
                let out = Select::new(page_label.clone(), Bind::given(current), &entries)
                    .id_salt("simple_insert_page")
                    .enabled(matches!(d.s("insert").as_str(), "after" | "before"))
                    .show(ui);
                if let Some(next) = out.events.committed().filter(|next| **next != current) {
                    d.fields.insert("page".into(), json!(next));
                }
            });
        });
        Field::new(parent.clone()).id_salt("simple_insert_parent").show(ui, |ui, _| choice(ui, d, "parent", parent.clone(), &parents, true));
    });
    None
}

/// Icons, Pages, Parents, Panel Layout.
fn pages_panel_options(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    use crate::panels::pages::{IconSize, PanelResize};
    let sizes: Vec<(String, String)> = IconSize::ALL.iter().map(|s| (s.key().to_owned(), tr(app, s.label()))).collect();
    let resizes: Vec<(String, String)> = PanelResize::ALL.iter().map(|r| (r.key().to_owned(), tr(app, r.label()))).collect();
    let (icons, pages, parents, layout) = (tr(app, "Icons"), tr(app, "Pages"), tr(app, "Parents"), tr(app, "Panel Layout"));
    let shown = [
        ("iconTransparency", tr(app, "Transparency")),
        ("iconTransition", tr(app, "Page Transitions")),
        ("iconRotated", tr(app, "Rotated Spread View")),
    ];
    let (size, thumbnails, vertically, resize) = (tr(app, "Size:"), tr(app, "Show Thumbnails"), tr(app, "Show Vertically"), tr(app, "Resize:"));
    let layouts = [("pagesOnTop", tr(app, "Pages on Top")), ("parentsOnTop", tr(app, "Parents on Top"))];
    Stack::new().id_salt("simple_pages_panel").fill_width().show(ui, |ui, _| {
        GroupBox::new(icons.clone(), None).id_salt("simple_icons_group").show(ui, |ui, _| {
            for (key, caption) in &shown {
                check(ui, d, key, caption.clone(), true);
            }
        });
        GroupBox::new(pages.clone(), None).id_salt("simple_pages_group").show(ui, |ui, _| {
            Field::new(size.clone()).id_salt("simple_page_size").show(ui, |ui, _| choice(ui, d, "pageSize", size.clone(), &sizes, true));
            // Extra Small pages have no room for a thumbnail.
            let room = d.s("pageSize") != "extraSmall";
            check_in(ui, d, "pagesVertical", vertically.clone(), Some(&pages), true);
            check_in(ui, d, "pageThumbnails", thumbnails.clone(), Some(&pages), room);
        });
        GroupBox::new(parents.clone(), None).id_salt("simple_parents_group").show(ui, |ui, _| {
            Field::new(size.clone()).id_salt("simple_parent_size").show(ui, |ui, _| choice(ui, d, "parentSize", size.clone(), &sizes, true));
            let room = d.s("parentSize") != "extraSmall";
            check_in(ui, d, "parentsVertical", vertically.clone(), Some(&parents), true);
            check_in(ui, d, "parentThumbnails", thumbnails.clone(), Some(&parents), room);
        });
        GroupBox::new(layout.clone(), None).id_salt("simple_layout_group").show(ui, |ui, _| {
            let before = d.s("layout");
            let shown = RadioGroup::new(layout.clone(), Bind::given(before.clone())).id_salt("simple_layout").show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    for (value, caption) in &layouts {
                        Radio::new((*value).to_owned()).label(caption.clone()).show(ui);
                    }
                });
            });
            let mut next = before.clone();
            for event in shown.output.events {
                event.apply(&mut next);
            }
            if next != before {
                d.fields.insert("layout".into(), json!(next));
            }
            Field::new(resize.clone()).id_salt("simple_resize").show(ui, |ui, _| choice(ui, d, "resize", resize.clone(), &resizes, true));
        });
    });
    None
}

/// New Parent / Parent Options: Prefix, Name, Based on Parent, Number of Pages, Page Size and Orientation.
fn parent_options(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let title = tr(app, if d.id == "newParent" { "New Parent" } else { "Parent Options" });
    let (prefix, name, based, pages_label) = (tr(app, "Prefix:"), tr(app, "Name:"), tr(app, "Based on Parent:"), tr(app, "Number of Pages:"));
    let (page_size, width_label, height_label, orientation_label) =
        (tr(app, "Page Size:"), tr(app, "Width:"), tr(app, "Height:"), tr(app, "Orientation:"));
    let mut bases = vec![(String::new(), tr(app, "[None]"))];
    bases.extend(
        d.fields
            .get("bases")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|b| Some((b.get(0)?.as_str()?.to_string(), b.get(1)?.as_str()?.to_string()))),
    );
    let max_pages = designcraft_doc::build::MAX_SPREAD_PAGES as f64;
    let pages_count = d.n("pages").filter(|n| n.is_finite()).unwrap_or(1.0).clamp(1.0, max_pages) as u32;
    let w_opt = crate::dialogs::exact_measure(d, "width");
    let h_opt = crate::dialogs::exact_measure(d, "height");
    let presets: Vec<(String, String)> = designcraft_doc::build::PRESETS.iter().map(|p| (p.name.to_owned(), tr(app, p.name))).collect();
    let current_preset = w_opt
        .zip(h_opt)
        .and_then(|(width, height)| {
            designcraft_doc::build::PRESETS.iter().find(|p| {
                ((p.width - width).abs() < 0.5 && (p.height - height).abs() < 0.5)
                    || ((p.width - height).abs() < 0.5 && (p.height - width).abs() < 0.5)
            })
        })
        .map_or_else(|| tr(app, "Custom"), |p| p.name.to_owned());
    let orientations = crate::dialogs::document_forms::orientation_entries(&app.ui.language);
    let orientation_value = match (w_opt, h_opt) {
        (Some(w), Some(h)) => Mixed::Same(if h >= w { "portrait".to_owned() } else { "landscape".to_owned() }),
        _ => Mixed::Mixed,
    };
    let before = (d.s("prefix"), d.s("name"), d.s("basedOn"), d.fields.get("pages").cloned(), d.s("width"), d.s("height"));
    Stack::new().id_salt("simple_parent_options").fill_width().show(ui, |ui, _| {
        FieldGroup::new(title.clone()).show(ui, |ui, _| {
            Field::new(prefix.clone()).id_salt("simple_parent_prefix").show(ui, |ui, _| text_field(ui, d, "prefix", prefix.clone()));
            Field::new(name.clone()).id_salt("simple_parent_name").show(ui, |ui, _| text_field(ui, d, "name", name.clone()));
            Field::new(based.clone()).id_salt("simple_parent_based").show(ui, |ui, _| choice(ui, d, "basedOn", based.clone(), &bases, true));
            Field::new(pages_label.clone()).id_salt("simple_parent_pages").show(ui, |ui, _| {
                let out = NumberField::new(pages_label.clone(), Bind::given(Some(f64::from(pages_count))))
                    .id_salt("simple_parent_pages_field")
                    .range(1.0..=max_pages)
                    .step(1.0)
                    .step_arrows(StepArrows::Leading)
                    .snap_typed(true)
                    .fixed_decimals(0)
                    .commit_decimals(0)
                    .show(ui);
                if let Some(Some(next)) = out.edit.events.landed().filter(|next| next.is_some_and(f64::is_finite)) {
                    let next = next.clamp(1.0, max_pages) as u32;
                    if next != pages_count {
                        d.fields.insert("pages".into(), json!(next));
                    }
                }
            });
        });
        Stack::new().id_salt("simple_parent_size_box").fill_width().surface(SurfaceKind::Frame).pad(Pad::Regular).show(ui, |ui, _| {
            FieldGroup::new(page_size.clone()).id_salt("simple_parent_size").show(ui, |ui, _| {
                Field::new(page_size.clone()).id_salt("simple_parent_preset").show(ui, |ui, _| {
                    if let Some(next) = crate::dialogs::find_forms::picker(ui, "parent_preset", &page_size, &current_preset, &presets, false)
                        && let Some(p) = designcraft_doc::build::PRESETS.iter().find(|p| p.name == next)
                    {
                        let (pw, ph) = if w_opt.zip(h_opt).is_some_and(|(w, h)| w > h) {
                            (p.width.max(p.height), p.width.min(p.height))
                        } else {
                            (p.width, p.height)
                        };
                        crate::dialogs::set_exact_measure(d, "width", pw);
                        crate::dialogs::set_exact_measure(d, "height", ph);
                    }
                });
                Field::new(width_label.clone()).id_salt("simple_parent_width").show(ui, |ui, _| text_field(ui, d, "width", width_label.clone()));
                Field::new(height_label.clone()).id_salt("simple_parent_height").show(ui, |ui, _| text_field(ui, d, "height", height_label.clone()));
                Field::new(orientation_label.clone()).id_salt("simple_parent_orientation").show(ui, |ui, _| {
                    let out = Segmented::new(orientation_label.clone(), Bind::given(orientation_value.clone()), &orientations)
                        .id_salt("simple_parent_orientation_seg")
                        .enabled(w_opt.is_some() && h_opt.is_some())
                        .show(ui);
                    if out.events.committed().is_some_and(|next| Mixed::Same(next.clone()) != orientation_value)
                        && let (Some(w), Some(h)) = (w_opt, h_opt)
                    {
                        crate::dialogs::set_exact_measure(d, "width", h);
                        crate::dialogs::set_exact_measure(d, "height", w);
                    }
                });
            });
        });
        let after = (d.s("prefix"), d.s("name"), d.s("basedOn"), d.fields.get("pages").cloned(), d.s("width"), d.s("height"));
        if after != before {
            d.fields.remove("status");
            d.announce_status = false;
        }
        if let Some(message) = status(app, d) {
            Text::new(message).tone(Tone::Bad).sizing(Sizing::FillWidth).show(ui);
        }
    });
    None
}

/// Apply Parent to Pages: which parent (including [None]) and which 1-based absolute page range.
fn apply_parent(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let active_id = app.session.active().map(|st| (st.uid, st.identity_epoch));
    let editable = d.document.is_some() && active_id == d.document;
    let bound = d.document.and_then(|(uid, epoch)| app.session.documents().iter().find(|st| st.uid == uid && st.identity_epoch == epoch));
    let (title, apply_label, to_pages, placeholder, pages_help) = (
        tr(app, "Apply Parent to Pages"),
        tr(app, "Apply Parent:"),
        tr(app, "To Pages:"),
        tr(app, "1-5, 8"),
        tr(app, "Absolute page positions (not section labels), e.g. 1-5, 8 or all"),
    );
    let mut parents = vec![(String::new(), tr(app, "[None]"))];
    if let Some(st) = bound {
        parents.extend(st.doc.parents.iter().map(|p| (p.id.0.to_string(), p.parent.as_ref().map(|i| i.label()).unwrap_or_default())));
    }
    let parent_before = crate::dialogs::apply_parent_selected(d);
    let pages_before = crate::dialogs::apply_parent_pages_text(d);
    Stack::new().id_salt("simple_apply_parent").fill_width().show(ui, |ui, _| {
        FieldGroup::new(title.clone()).show(ui, |ui, _| {
            Field::new(apply_label.clone()).id_salt("simple_apply_parent_pick").show(ui, |ui, _| {
                let current = crate::dialogs::apply_parent_selected(d);
                let entries: Vec<Entry<String>> = parents.iter().map(|(value, caption)| Entry::new(value.clone(), caption.clone())).collect();
                let out = Select::new(apply_label.clone(), Bind::given(current.clone()), &entries)
                    .id_salt(("simple_select", "parent"))
                    .enabled(editable)
                    .show(ui);
                if editable && let Some(next) = out.events.committed().filter(|next| **next != current) {
                    d.fields.insert("parent".into(), json!(next));
                }
            });
            Field::new(to_pages.clone()).id_salt("simple_apply_parent_pages").help(Help::Text(pages_help.clone().into())).show(ui, |ui, _| {
                let current = crate::dialogs::apply_parent_pages_text(d);
                let mut text = current.clone();
                let out = TextField::new(to_pages.clone(), Bind::given(text.clone()))
                    .id_salt(("simple_text", "pages"))
                    .limit(None::<usize>)
                    .placeholder(placeholder.clone())
                    .enabled(editable)
                    .show(ui);
                for event in out.events {
                    event.apply(&mut text);
                }
                if editable && text != current {
                    d.fields.insert("pages".into(), Value::String(text));
                }
            });
        });
        if crate::dialogs::apply_parent_selected(d) != parent_before || crate::dialogs::apply_parent_pages_text(d) != pages_before {
            d.fields.remove("status");
            d.announce_status = false;
        }
        if let Some(message) = status(app, d) {
            Text::new(message).tone(Tone::Bad).sizing(Sizing::FillWidth).show(ui);
        }
    });
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use designcraft_geom::{Unit, format_measure};
    use egui::{Event, Key, Modifiers, PointerButton, accesskit::Role, vec2};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };

    type Window = Harness<'static, DesignApp>;

    fn app_of(pages: u32) -> DesignApp {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = "en".to_owned();
        app.run("file.new", json!({"pages": pages, "facingPages": false})).unwrap();
        app
    }

    /// The app's dialog host with the framework installed, as the desktop shell runs it: the dialog in `app.ui.dialog`
    /// shows in the framework's modal.
    fn open(mut app: DesignApp) -> Window {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(920.0, 1000.0)).build_ui_state(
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

    /// Clicks the first control of `role` named `label` (the Pages panel's two Size menus share a name).
    fn click(h: &mut Window, role: Role, label: &str) {
        let at = h.query_all_by_role_and_label(role, label).next().unwrap_or_else(|| panic!("no {role:?} named {label}")).rect().center();
        click_at(h, at);
    }

    /// Clicks `role`/`label` and returns all live-region announcements emitted during the click and following 3 settle frames.
    fn click_announcements(h: &mut Window, role: Role, label: &str) -> Vec<String> {
        let _ = craft_ui::runtime::frame::take_output(&h.ctx);
        let at = h.query_all_by_role_and_label(role, label).next().unwrap_or_else(|| panic!("no {role:?} named {label}")).rect().center();
        let mut out = Vec::new();
        event(h, Event::PointerMoved(at));
        out.extend(craft_ui::runtime::frame::take_output(&h.ctx).announcements);
        for pressed in [true, false] {
            event(h, Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            out.extend(craft_ui::runtime::frame::take_output(&h.ctx).announcements);
        }
        for _ in 0..3 {
            steps(h, 1);
            out.extend(craft_ui::runtime::frame::take_output(&h.ctx).announcements);
        }
        out
    }

    /// Chooses `option` in the menu named `label`: opens it, then clicks the listed entry.
    fn pick(h: &mut Window, label: &str, option: &str) {
        click(h, Role::ComboBox, label);
        let at = h.get_by_label(option).rect().center();
        click_at(h, at);
    }

    /// Types `text` over what the field named `label` of `role` holds, by real pointer and key events.
    fn type_into(h: &mut Window, role: Role, label: &str, text: &str) {
        click(h, role, label);
        assert!(h.get_by_role_and_label(role, label).is_focused(), "a click focuses {label}");
        for pressed in [true, false] {
            event(h, Event::Key { key: Key::A, physical_key: None, pressed, repeat: false, modifiers: Modifiers::COMMAND });
        }
        event(h, Event::ModifiersChanged(Modifiers::NONE));
        if text.is_empty() {
            key(h, Key::Backspace);
        } else {
            event(h, Event::Text(text.into()));
        }
        steps(h, 3);
    }

    /// Whether the first control of `role` named `label` is disabled.
    fn disabled(h: &Window, role: Role, label: &str) -> bool {
        h.query_all_by_role_and_label(role, label).next().unwrap_or_else(|| panic!("no {role:?} named {label}")).accesskit_node().is_disabled()
    }

    fn dialog(h: &Window) -> &Dialog {
        h.state().ui.dialog.as_ref().expect("the dialog is open")
    }

    fn shows(h: &Window, label: &str) -> bool {
        h.query_all_by_label(label).next().is_some()
    }

    fn journal(h: &Window, command: &str) -> Vec<Value> {
        h.state().session.journal.iter().filter(|(id, _)| id == command).map(|(_, params)| params.clone()).collect()
    }

    fn pages(h: &Window) -> usize {
        h.state().session.active().unwrap().doc.page_count()
    }

    #[test]
    fn every_simple_dialog_has_a_framework_form() {
        for id in [
            "alert",
            "closeDocument",
            "deletePages",
            "updateLink",
            "newWorkspace",
            "frameSize",
            "goToRow",
            "goToPage",
            "insertPages",
            "applyParent",
            "pagesPanelOptions",
            "newParent",
            "parentOptions",
        ] {
            assert!(super::super::form(id).is_some(), "{id} is registered with the host");
        }
        assert_eq!(super::super::form("closeDocument").unwrap().extra, &[("Don't Save", "discard")]);
    }

    #[test]
    fn an_alert_has_only_ok_and_shows_its_message() {
        let mut app = app_of(1);
        app.ui.dialog = Some(Dialog::new("alert", json!({"title": "Import Warnings", "file": "book.indd", "message": "One font was replaced."})));
        let mut h = open(app);
        assert!(shows(&h, "One font was replaced.") && shows(&h, "book.indd"));
        assert!(h.query_by_role_and_label(Role::Button, "Cancel").is_none(), "an alert only has OK");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
    }

    /// Successor, under the framework host, of `import_warning_show_selects_the_frame_it_is_about`.
    #[test]
    fn an_import_warning_offers_show_only_where_it_names_a_frame_and_show_selects_it() {
        let mut app = app_of(1);
        let f = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text"})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let lines = json!([
            {"text": "a table of 2 rows was read as 1", "item": null},
            {"text": "story 30892: text orientation of its frames is not known", "item": f["id"]},
        ]);
        app.ui.dialog = Some(Dialog::new("alert", json!({"title": "Import Warnings", "file": "book.indd", "message": "", "lines": lines})));
        let mut h = open(app);
        assert_eq!(h.query_all_by_role_and_label(Role::Button, "Show").count(), 1);
        assert!(shows(&h, "a table of 2 rows was read as 1"));
        click(&mut h, Role::Button, "Show");
        assert!(h.state().ui.dialog.is_none(), "Show closes the warnings");
        assert_eq!(h.state().session.doc().unwrap().selection.items, vec![designcraft_doc::ItemId(f["id"].as_u64().unwrap())]);
    }

    fn unsaved() -> DesignApp {
        let mut app = app_of(1);
        app.run("frame.create", json!({"rect": [36, 36, 136, 136]})).unwrap();
        assert!(app.session.documents()[0].is_dirty());
        crate::menus::close_document(&mut app, None);
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("closeDocument"));
        app
    }

    #[test]
    fn unsaved_changes_dont_save_discards_the_document_and_cancel_keeps_it() {
        let mut h = open(unsaved());
        assert!(shows(&h, &format!("“{}” has changes that are not saved. Save them before closing?", dialog(&h).s("title"))));
        click(&mut h, Role::Button, "Don't Save");
        assert!(h.state().ui.dialog.is_none());
        assert!(h.state().session.documents().is_empty(), "Don't Save closes the document without saving");

        let mut h = open(unsaved());
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(h.state().session.documents().len(), 1);
        assert!(h.state().session.documents()[0].is_dirty(), "Cancel changes nothing");

        // One Escape cancels, as the footer's Cancel does.
        let mut h = open(unsaved());
        key(&mut h, Key::Escape);
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(h.state().session.documents().len(), 1);
    }

    /// Save on a document that has no file asks for a path; with no picker answering, the save is cancelled and the
    /// document stays open (as `a_cancelled_save_keeps_the_document_open` has it for the native window).
    #[test]
    fn unsaved_changes_save_that_is_cancelled_keeps_the_document_open() {
        let mut h = open(unsaved());
        click(&mut h, Role::Button, "Save");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(h.state().session.documents().len(), 1);
        assert!(h.state().session.documents()[0].is_dirty());
    }

    fn with_object_on_page_two() -> DesignApp {
        let mut app = app_of(3);
        app.run("frame.create", json!({"spread": 1, "rect": [72, 72, 200, 200]})).unwrap();
        crate::dialogs::delete_pages(&mut app, vec![1]).unwrap();
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("deletePages"));
        app
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn book_outside_folder_modal_cancels_or_accepts_the_actual_update() {
        let dir = tempfile::tempdir().unwrap();
        let inside = dir.path().join("book");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let chapter = outside.join("chapter.designcraft");
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = "en".to_owned();
        app.run("book.new", json!({"path": inside.join("Book.dcbook").to_string_lossy()})).unwrap();
        // A chapter before it, so the outside one has to move from page 1 to page 3: an update that changes nothing writes nothing.
        let first = inside.join("first.designcraft");
        app.run("file.new", json!({"pages": 2})).unwrap();
        app.run("file.saveAs", json!({"path": first.to_string_lossy()})).unwrap();
        app.run("book.add", json!({"path": first.to_string_lossy()})).unwrap();
        app.run("file.close", json!({})).unwrap();
        app.run("file.new", json!({})).unwrap();
        app.run("file.saveAs", json!({"path": chapter.to_string_lossy()})).unwrap();
        app.run("book.add", json!({"path": chapter.to_string_lossy()})).unwrap();
        app.run("file.close", json!({})).unwrap();
        let before = std::fs::read(&chapter).unwrap();
        assert!(app.run("book.paginate", json!({})).is_err(), "without consent the engine refuses");
        assert_eq!(std::fs::read(&chapter).unwrap(), before);
        crate::panels::library::update_book(&mut app, "book.paginate");
        let mut h = open(app);
        // The dialog shows the real path, which differs from the temp dir's where that is a link (macOS's /var).
        let shown = std::fs::canonicalize(&chapter).unwrap();
        assert!(shows(&h, &shown.to_string_lossy()), "the actual outside path is shown");
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(std::fs::read(&chapter).unwrap(), before, "Cancel never writes");
        crate::panels::library::update_book(h.state_mut(), "book.paginate");
        steps(&mut h, 3);
        click(&mut h, Role::Button, "Update Anyway");
        assert!(h.state().ui.dialog.is_none());
        assert_ne!(std::fs::read(&chapter).unwrap(), before, "accepting performs the update");
    }

    #[test]
    fn delete_pages_ok_deletes_once_and_remembers_dont_show_again() {
        let mut h = open(with_object_on_page_two());
        assert!(shows(&h, "The affected page contains objects. Delete the page anyway?"));
        click(&mut h, Role::CheckBox, "Don't show again");
        assert!(dialog(&h).b("dontShowAgain"));
        assert_eq!(pages(&h), 3, "the check box only edits the draft");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(pages(&h), 2);
        assert!(h.state().ui.skip_delete_pages_warning);
        assert_eq!(journal(&h, "layout.pages.delete"), vec![json!({"pages": [1]})]);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(pages(&h), 3, "one undo step brings the page back");
    }

    #[test]
    fn delete_pages_cancel_deletes_nothing_and_asks_again_next_time() {
        let mut h = open(with_object_on_page_two());
        click(&mut h, Role::CheckBox, "Don't show again");
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(pages(&h), 3);
        assert!(!h.state().ui.skip_delete_pages_warning, "Cancel does not keep the check");
        assert!(journal(&h, "layout.pages.delete").is_empty());
    }

    fn linked_text(dir: &std::path::Path) -> (DesignApp, std::path::PathBuf, u64) {
        let path = dir.join("note.txt");
        std::fs::write(&path, "One").unwrap();
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = "en".to_owned();
        app.session.execute("file.new", &json!({})).unwrap();
        let r = app.session.execute("file.place", &json!({"path": path.to_string_lossy(), "link": true, "rect": [72, 72, 300, 200]})).unwrap();
        let story = r["story"].as_u64().unwrap();
        // Edited in the layout: updating asks first.
        app.session.execute("story.setText", &json!({"story": story, "text": "Mine"})).unwrap();
        std::fs::write(&path, "Three").unwrap();
        crate::panels::properties::update_links(&mut app, json!({"story": story}));
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("updateLink"));
        (app, path, story)
    }

    #[test]
    fn update_link_update_replaces_the_edits_and_cancel_keeps_them() {
        let dir = tempfile::tempdir().unwrap();
        let text = |h: &Window, story: u64| h.state().session.doc().unwrap().doc.story(designcraft_doc::StoryId(story)).unwrap().text.clone();
        let (app, _, story) = linked_text(dir.path());
        let mut h = open(app);
        assert!(shows(&h, "“note.txt” has been edited in this layout. Updating replaces those edits with the text from the file."));
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(text(&h, story), "Mine");

        let (app, _, story) = linked_text(dir.path());
        let mut h = open(app);
        click(&mut h, Role::Button, "Update");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(text(&h, story), "Three");
    }

    fn workspace_dialog() -> DesignApp {
        let mut app = app_of(1);
        app.run("window.newWorkspace", json!({})).unwrap();
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("newWorkspace"));
        app
    }

    #[test]
    fn new_workspace_saves_the_name_and_what_it_captures() {
        let mut h = open(workspace_dialog());
        type_into(&mut h, Role::TextInput, "Name:", "Mine");
        assert_eq!(dialog(&h).s("name"), "Mine");
        click(&mut h, Role::CheckBox, "Menu Customization");
        assert!(!dialog(&h).b("menuCustomization") && dialog(&h).b("panelLocations"));
        assert!(h.state().ui.custom_workspaces.is_empty(), "the draft saves nothing until OK");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let saved = &h.state().ui.custom_workspaces;
        assert_eq!(saved.len(), 1);
        assert_eq!((saved[0].name.as_str(), saved[0].keep_panels, saved[0].hidden_menu_items.is_none()), ("Mine", false, true));
        assert_eq!(h.state().ui.workspace, "Mine");
    }

    #[test]
    fn new_workspace_without_a_name_asks_again_and_cancel_saves_nothing() {
        let mut h = open(workspace_dialog());
        click(&mut h, Role::Button, "OK");
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("newWorkspace"), "no name: the command asks again");
        assert!(h.state().ui.custom_workspaces.is_empty());
        type_into(&mut h, Role::TextInput, "Name:", "Never saved");
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().ui.dialog.is_none());
        assert!(h.state().ui.custom_workspaces.is_empty());
    }

    #[test]
    fn rectangle_reads_each_field_in_its_own_ruler_unit() {
        let mut app = app_of(1);
        app.run("document.preferences", json!({"horizontalUnits": "inches", "verticalUnits": "millimeters"})).unwrap();
        app.session.ui_requests.push(designcraft_engine::UiRequest::Dialog {
            id: "frameSize".into(),
            params: json!({"spread": 0, "shape": "rectangle", "content": "graphic", "x": 36.0, "y": 36.0, "width": 72.0, "height": 72.0}),
        });
        app.after_engine();
        let before = app.session.doc().unwrap().doc.clone();
        let mut h = open(app);
        assert_eq!(dialog(&h).s("width"), format_measure(72.0, Unit::Inches));
        type_into(&mut h, Role::TextInput, "Width", "2");
        key(&mut h, Key::Tab);
        type_into(&mut h, Role::TextInput, "Height", "50");
        key(&mut h, Key::Tab);
        // Each field keeps the measure it committed, in the unit it shows: a bare 2 in the width is 2 inches, a bare 50 in
        // the height is 50 millimetres.
        let (shown_w, shown_h) = (dialog(&h).m_in("width", Unit::Inches), dialog(&h).m_in("height", Unit::Millimeters));
        assert!(shown_w.is_some_and(|w| (w - 144.0).abs() < 0.01), "the width reads in inches: {shown_w:?}");
        assert!(shown_h.is_some_and(|mm| (mm - 50.0 / 25.4 * 72.0).abs() < 0.01), "the height reads in millimetres: {shown_h:?}");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let after = &h.state().session.doc().unwrap().doc;
        let added: Vec<_> = after.spreads[0].items.iter().filter(|i| !before.spreads[0].items.iter().any(|b| b.id == i.id)).collect();
        assert_eq!(added.len(), 1, "one frame");
        let b = added[0].bounds();
        assert!((b.width() - 144.0).abs() < 0.01 && (b.height() - 50.0 / 25.4 * 72.0).abs() < 0.01, "2 in by 50 mm: {b:?}");
    }

    /// The Rectangle dialog a frame-tool click opens, over a one-page document in the ruler unit the app opens in.
    fn frame_size_dialog_app() -> DesignApp {
        let mut app = app_of(1);
        app.session.ui_requests.push(designcraft_engine::UiRequest::Dialog {
            id: "frameSize".into(),
            params: json!({"spread": 0, "shape": "rectangle", "content": "graphic", "x": 36.0, "y": 36.0, "width": 72.0, "height": 72.0}),
        });
        app.after_engine();
        app
    }

    /// The Width and Height of the Rectangle dialog are measures, as every other measurement field of the app is: a draft
    /// that does not read as one keeps OK disabled (the framework's rule for a form dialog's draft,
    /// `crates/ui-panels/src/dialog/modal.rs`) and is never a default rectangle, and a draft that reads as one still makes
    /// the frame it names.
    #[test]
    fn rectangle_ok_waits_while_a_size_does_not_parse() {
        let mut h = open(frame_size_dialog_app());
        let items = |h: &Window| h.state().session.doc().unwrap().doc.spreads[0].items.len();
        let before = items(&h);
        let width = dialog(&h).s("width");
        type_into(&mut h, Role::TextInput, "Width", "abc");
        assert!(disabled(&h, Role::Button, "OK"), "OK waits while `abc` is no width");
        click(&mut h, Role::Button, "OK");
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("frameSize"), "a refused draft keeps the dialog open");
        assert_eq!(items(&h), before, "no frame is made for `abc`");
        assert_eq!(dialog(&h).s("width"), width, "the refused draft leaves the width it was given");
        // A press on a disabled button leaves the focus where it was, so `abc` stays in Width until the user leaves it.
        assert!(disabled(&h, Role::Button, "OK"), "OK still waits while `abc` stays in Width");
        key(&mut h, Key::Tab);
        assert!(!disabled(&h, Role::Button, "OK"), "leaving `abc` puts the width back, so OK answers again");
        // A draft that reads as a measure is the measure in points, in the unit the dialog showed, and OK makes the frame
        // it names.
        let ids: Vec<_> = h.state().session.doc().unwrap().doc.spreads[0].items.iter().map(|i| i.id).collect();
        let unit = dialog(&h).unit;
        type_into(&mut h, Role::TextInput, "Width", "2in");
        key(&mut h, Key::Tab);
        type_into(&mut h, Role::TextInput, "Height", "1in");
        key(&mut h, Key::Tab);
        assert_eq!((dialog(&h).s("width"), dialog(&h).s("height")), (format_measure(144.0, unit), format_measure(72.0, unit)));
        assert!(!disabled(&h, Role::Button, "OK"), "two sizes that read as measures answer OK");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let after = &h.state().session.doc().unwrap().doc;
        let added: Vec<_> = after.spreads[0].items.iter().filter(|i| !ids.contains(&i.id)).collect();
        assert_eq!(added.len(), 1, "one frame");
        let b = added[0].bounds();
        assert!((b.width() - 144.0).abs() < 0.01 && (b.height() - 72.0).abs() < 0.01, "2 in by 1 in: {b:?}");
    }

    fn table_app() -> DesignApp {
        let mut app = app_of(2);
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1400.0, 900.0)));
        let a = app.run("frame.create", json!({"rect": [72, 72, 400, 200], "content": "text", "text": ""})).unwrap();
        let b = app.run("frame.create", json!({"spread": 1, "rect": [72, 72, 400, 600], "content": "unassigned"})).unwrap();
        app.run("text.thread", json!({"from": a["id"], "to": b["id"]})).unwrap();
        app.run("text.select", json!({"story": a["story"], "anchor": 0, "focus": 0})).unwrap();
        app.run("table.insert", json!({"rows": 20, "cols": 2, "headerRows": 1})).unwrap();
        for row in 0..21 {
            app.run("table.setRowHeight", json!({"row": row, "height": 20, "mode": "exactly"})).unwrap();
        }
        app.run("table.select", json!({"rows": [2, 2]})).unwrap();
        crate::canvas::go_to_page(&mut app, 0);
        crate::menus::activate(&mut app, "table.goToRow", &Value::Null);
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("goToRow"));
        app
    }

    /// Successor, under the framework host, of the native Go to Row checks: the dialog opens on the selected row, a
    /// row that is not a whole number keeps it open with the reason, and OK goes to the row and its page.
    #[test]
    fn go_to_row_keeps_a_refused_row_open_with_the_reason_and_then_goes_to_the_row() {
        let mut h = open(table_app());
        assert_eq!((dialog(&h).s("section"), dialog(&h).s("row")), ("body".to_string(), "2".to_string()));
        assert!(h.query_by_role_and_label(Role::ComboBox, "Section").is_some(), "a table with a header row offers the section menu");
        type_into(&mut h, Role::TextInput, "Row", "x");
        click(&mut h, Role::Button, "OK");
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("goToRow"));
        let reason = dialog(&h).s("status");
        assert!(!reason.is_empty());
        assert!(shows(&h, &reason), "the reason shows in the dialog");
        assert_eq!(crate::canvas::current_page(h.state()), Some(0), "the view stays");
        type_into(&mut h, Role::TextInput, "Row", "20");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let range = h.state().session.active().unwrap().selection.cells.unwrap().range;
        assert_eq!((range.r0, range.r1, range.c0, range.c1), (20, 20, 0, 1));
        assert_eq!(crate::canvas::current_page(h.state()), Some(1), "the view goes to the page that shows the row");
    }

    #[test]
    fn go_to_row_section_menu_picks_the_header_rows() {
        let mut h = open(table_app());
        pick(&mut h, "Section", "Header Rows");
        assert_eq!(dialog(&h).s("section"), "header");
        type_into(&mut h, Role::TextInput, "Row", "1");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let range = h.state().session.active().unwrap().selection.cells.unwrap().range;
        assert_eq!((range.r0, range.r1), (0, 0), "the first header row");
    }

    #[test]
    fn go_to_page_goes_to_the_typed_page_and_cancel_stays() {
        let mut app = app_of(4);
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1400.0, 900.0)));
        crate::canvas::go_to_page(&mut app, 0);
        app.ui.dialog = Some(Dialog::new("goToPage", json!({})));
        let mut h = open(app);
        assert_eq!(dialog(&h).s("page"), "1");
        type_into(&mut h, Role::TextInput, "Page", "3");
        click(&mut h, Role::Button, "Cancel");
        assert_eq!(crate::canvas::current_page(h.state()), Some(0), "Cancel does not go");
        // A name that is neither a page nor a parent keeps the dialog open and says so.
        h.state_mut().ui.dialog = Some(Dialog::new("goToPage", json!({})));
        steps(&mut h, 3);
        type_into(&mut h, Role::TextInput, "Page", "x");
        click(&mut h, Role::Button, "OK");
        assert!(shows(&h, "No page or parent \"x\""));
        assert_eq!(crate::canvas::current_page(h.state()), Some(0));
        h.state_mut().ui.dialog = Some(Dialog::new("goToPage", json!({})));
        steps(&mut h, 3);
        type_into(&mut h, Role::TextInput, "Page", "3");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(crate::canvas::current_page(h.state()), Some(2));
    }

    /// Go to Page… opened from the menu on a document whose view is on 0-based page `at`.
    fn go_to_page_dialog(mut app: DesignApp, at: usize) -> Window {
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1400.0, 900.0)));
        crate::canvas::go_to_page(&mut app, at);
        app.run("view.goToPage", json!({})).unwrap();
        open(app)
    }

    fn reopen_go_to_page(h: &mut Window) {
        h.state_mut().run("view.goToPage", json!({})).unwrap();
        steps(h, 3);
    }

    /// Opens the list with the arrow at the field's end, and picks its entry `at`.
    fn pick_page(h: &mut Window, at: usize) {
        let field = h.get_by_role_and_label(Role::TextInput, "Page").rect();
        click_at(h, field.right_center() - vec2(8.0, 0.0));
        steps(h, 3);
        let at = h.query_all_by_role(Role::ListBoxOption).nth(at).expect("the entry is listed").rect().center();
        click_at(h, at);
        steps(h, 3);
    }

    #[test]
    fn go_to_page_opens_at_what_is_in_view_and_a_pick_waits_for_ok() {
        let mut h = go_to_page_dialog(app_of(4), 1);
        let editing = |h: &Window| h.state().session.active().unwrap().editing_parents;
        assert_eq!(dialog(&h).s("page"), "2", "the page in view");
        // The parents follow the four pages.
        pick_page(&mut h, 4);
        assert_eq!(dialog(&h).s("page"), "A-Parent");
        assert!(!editing(&h), "a pick only fills the field");
        // What is typed next replaces the pick, and one Enter goes there.
        event(&mut h, Event::Text("3".into()));
        steps(&mut h, 3);
        assert_eq!(dialog(&h).s("page"), "3");
        key(&mut h, Key::Enter);
        assert_eq!((editing(&h), crate::canvas::current_page(h.state())), (false, Some(2)));

        reopen_go_to_page(&mut h);
        pick_page(&mut h, 4);
        click(&mut h, Role::Button, "Cancel");
        assert!(!editing(&h), "Cancel does not go");
        reopen_go_to_page(&mut h);
        pick_page(&mut h, 4);
        click(&mut h, Role::Button, "OK");
        assert!(editing(&h));

        reopen_go_to_page(&mut h);
        assert_eq!(dialog(&h).s("page"), "A-Parent", "the parent in view");
        pick_page(&mut h, 0);
        click(&mut h, Role::Button, "OK");
        assert_eq!((editing(&h), crate::canvas::current_page(h.state())), (false, Some(0)), "a page leaves the parents");
    }

    /// In a document with more pages than the list has room for, the list opens where the field's page is.
    #[test]
    fn go_to_page_opens_its_list_at_the_page_in_the_field() {
        let mut h = go_to_page_dialog(app_of(80), 59);
        let field = h.get_by_role_and_label(Role::TextInput, "Page").rect();
        click_at(&mut h, field.right_center() - vec2(8.0, 0.0));
        steps(&mut h, 6);
        let height = |page: &str| {
            let row = h.query_all_by_role(Role::ListBoxOption).find(|row| row.accesskit_node().label().as_deref() == Some(page));
            // A row that is scrolled out of the list has no height.
            row.map_or(0.0, |row| row.rect().height())
        };
        assert!(height("60") > 0.0, "the field's page is in view");
        assert!(height("1") <= 0.0, "the list is too long to show every page");
    }

    #[test]
    fn go_to_page_steps_and_picks_by_keyboard() {
        let mut h = go_to_page_dialog(app_of(4), 1);
        let listed = |h: &Window| h.query_all_by_role(Role::ListBoxOption).count();
        let open_list = |h: &mut Window| {
            for pressed in [true, false] {
                event(h, Event::Key { key: Key::ArrowDown, physical_key: None, pressed, repeat: false, modifiers: Modifiers::ALT });
            }
            event(h, Event::ModifiersChanged(Modifiers::NONE));
            steps(h, 3);
        };
        key(&mut h, Key::ArrowDown);
        assert_eq!(dialog(&h).s("page"), "3");
        key(&mut h, Key::ArrowUp);
        key(&mut h, Key::ArrowUp);
        key(&mut h, Key::ArrowUp);
        assert_eq!(dialog(&h).s("page"), "1", "it stops at the first page");
        open_list(&mut h);
        assert_eq!(listed(&h), 5);
        // Escape closes the list, not the dialog.
        key(&mut h, Key::Escape);
        assert_eq!((listed(&h), h.state().ui.dialog.is_some()), (0, true));
        open_list(&mut h);
        key(&mut h, Key::ArrowDown);
        key(&mut h, Key::Enter);
        assert_eq!(dialog(&h).s("page"), "2", "Enter in the list picks");
        assert_eq!(listed(&h), 0);
        key(&mut h, Key::Enter);
        assert_eq!(crate::canvas::current_page(h.state()), Some(1));
        assert!(h.state().ui.dialog.is_none());
    }

    /// Two sections that both count from 1: every entry of the list leads to its own page.
    #[test]
    fn go_to_page_tells_pages_of_the_same_name_apart() {
        let mut app = app_of(4);
        app.run("layout.section", json!({"page": 3, "startNumber": 1})).unwrap();
        assert_eq!(app.session.page_label(0), app.session.page_label(2));
        let mut h = go_to_page_dialog(app, 2);
        click(&mut h, Role::Button, "OK");
        assert_eq!(crate::canvas::current_page(h.state()), Some(2), "the page it opened at");
        let mut shown = std::collections::HashSet::new();
        for at in [3, 0, 2] {
            reopen_go_to_page(&mut h);
            pick_page(&mut h, at);
            assert!(shown.insert(dialog(&h).s("page")), "the field tells the pages apart");
            click(&mut h, Role::Button, "OK");
            assert_eq!(crate::canvas::current_page(h.state()), Some(at));
        }
    }

    /// A page and a parent of the same name, and pages whose names differ by a space alone: a pick goes to what was picked.
    #[test]
    fn go_to_page_goes_to_the_entry_picked_whatever_its_name_reads_as() {
        let mut app = app_of(6);
        for (page, prefix) in [(3, "A-"), (5, " A-")] {
            app.run("layout.section", json!({"page": page, "startNumber": 1, "prefix": prefix, "includePrefix": true})).unwrap();
        }
        app.run("layout.parents.new", json!({"prefix": "A", "name": "1"})).unwrap();
        app.run("layout.parents.edit", json!({"on": false})).unwrap();
        let names = crate::canvas::page_box(&app).unwrap().names;
        let twin = names.iter().rposition(|name| name == "A-1").expect("the parent has the page's name");
        assert_eq!((names[2].as_str(), names[4].as_str()), ("A-1", " A-1"));
        assert!(twin >= 6);
        let mut h = go_to_page_dialog(app, 0);
        for at in [2, 4] {
            reopen_go_to_page(&mut h);
            pick_page(&mut h, at);
            click(&mut h, Role::Button, "OK");
            assert_eq!(crate::canvas::current_page(h.state()), Some(at));
        }
        reopen_go_to_page(&mut h);
        pick_page(&mut h, twin);
        click(&mut h, Role::Button, "OK");
        assert!(h.state().session.active().unwrap().editing_parents, "the parent, not the page of its name");
        // Typed anew, the name reads as the page again.
        reopen_go_to_page(&mut h);
        pick_page(&mut h, twin);
        event(&mut h, Event::Text("3".into()));
        steps(&mut h, 3);
        key(&mut h, Key::Backspace);
        event(&mut h, Event::Text("A-1".into()));
        steps(&mut h, 3);
        assert_eq!(dialog(&h).s("page"), "A-1");
        click(&mut h, Role::Button, "OK");
        assert_eq!((h.state().session.active().unwrap().editing_parents, crate::canvas::current_page(h.state())), (false, Some(2)));
    }

    /// What is typed need not be the name in the list: the steps go on from the page it reads as.
    #[test]
    fn go_to_page_steps_on_from_what_is_typed() {
        let mut h = go_to_page_dialog(app_of(6), 0);
        event(&mut h, Event::Text("+3".into()));
        steps(&mut h, 3);
        key(&mut h, Key::ArrowDown);
        assert_eq!(dialog(&h).s("page"), "4");
    }

    /// At Start and At End of Document make spreads of their own next to one that would take the pages.
    #[test]
    fn insert_pages_at_an_end_of_the_document_joins_no_spread() {
        for place in ["At Start of Document", "At End of Document"] {
            let mut app = app_of(3);
            app.run("layout.documentShuffle", json!({"allow": false})).unwrap();
            let spreads = app.session.doc().unwrap().doc.spreads.len();
            crate::dialogs::open_insert_pages(&mut app, 0);
            let mut h = open(app);
            pick(&mut h, "Insert:", place);
            click(&mut h, Role::Button, "OK");
            assert_eq!(h.state().session.doc().unwrap().doc.spreads.len(), spreads + 1, "{place}");
        }
    }

    #[test]
    fn insert_pages_inserts_the_count_where_asked_in_one_undo_step() {
        let mut app = app_of(3);
        // The dialog opens with the parent of the page it opens on, as InDesign's (a new document's pages have the first one).
        let parent = app.session.doc().unwrap().doc.page(0).unwrap().parent.map(|p| p.0);
        assert!(parent.is_some(), "the new document's pages have a parent");
        crate::dialogs::open_insert_pages(&mut app, 0);
        let mut h = open(app);
        assert!(!h.get_by_role_and_label(Role::ComboBox, "Page").accesskit_node().is_disabled(), "After Page takes a page");
        type_into(&mut h, Role::SpinButton, "Pages:", "2");
        key(&mut h, Key::Tab);
        assert_eq!(dialog(&h).n("count"), Some(2.0));
        pick(&mut h, "Insert:", "At End of Document");
        assert_eq!(dialog(&h).s("insert"), "end");
        assert!(h.get_by_role_and_label(Role::ComboBox, "Page").accesskit_node().is_disabled(), "At End needs no page");
        assert_eq!(pages(&h), 3, "the draft changes nothing until OK");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(pages(&h), 5);
        assert_eq!(journal(&h, "layout.pages.insert"), vec![json!({"count": 2, "after": 2, "parent": parent})]);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(pages(&h), 3);
    }

    #[test]
    fn insert_pages_cancel_inserts_nothing() {
        let mut app = app_of(3);
        crate::dialogs::open_insert_pages(&mut app, 1);
        let mut h = open(app);
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(pages(&h), 3);
        assert!(journal(&h, "layout.pages.insert").is_empty());
    }

    #[test]
    fn pages_panel_options_apply_every_choice_to_the_panel() {
        use crate::panels::pages::{IconSize, PanelResize};
        let mut app = app_of(2);
        crate::panels::pages::open_panel_options(&mut app);
        let was = app.ui.pages_panel.clone();
        let mut h = open(app);
        assert_eq!(h.query_all_by_role_and_label(Role::ComboBox, "Size:").count(), 2, "page and parent sizes");
        pick(&mut h, "Size:", "Jumbo");
        assert_eq!(dialog(&h).s("pageSize"), "jumbo");
        click(&mut h, Role::RadioButton, "Pages on Top");
        assert_eq!(dialog(&h).s("layout"), "pagesOnTop");
        let vertical: Vec<_> = h.query_all_by_role_and_label(Role::CheckBox, "Show Vertically").map(|n| n.accesskit_node().description()).collect();
        assert_eq!(vertical, [Some("Pages".to_owned()), Some("Parents".to_owned())], "a screen reader tells the two apart");
        let parents = h.query_all_by_role_and_label(Role::CheckBox, "Show Vertically").nth(1).unwrap().rect().center();
        click_at(&mut h, parents);
        assert_eq!((dialog(&h).b("pagesVertical"), dialog(&h).b("parentsVertical")), (was.pages_vertical, !was.parents_vertical));
        pick(&mut h, "Resize:", "Proportional");
        assert_eq!(h.state().ui.pages_panel, was, "the draft changes nothing until OK");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let o = &h.state().ui.pages_panel;
        assert_eq!(
            (o.page_size, o.pages_on_top, o.parents_vertical, o.resize),
            (IconSize::Jumbo, true, !was.parents_vertical, PanelResize::Proportional)
        );
        assert_eq!((o.parent_size, o.page_thumbnails, o.parent_thumbnails), (was.parent_size, was.page_thumbnails, was.parent_thumbnails));
    }

    #[test]
    fn pages_panel_options_extra_small_pages_have_no_thumbnail_choice() {
        let mut app = app_of(2);
        crate::panels::pages::open_panel_options(&mut app);
        let mut h = open(app);
        let thumbnails = |h: &Window| {
            h.query_all_by_role_and_label(Role::CheckBox, "Show Thumbnails").map(|n| n.accesskit_node().is_disabled()).collect::<Vec<_>>()
        };
        assert_eq!(thumbnails(&h), [false, false]);
        pick(&mut h, "Size:", "Extra Small");
        assert_eq!(dialog(&h).s("pageSize"), "extraSmall");
        assert_eq!(thumbnails(&h), [true, false], "only the pages' choice is out");
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().ui.dialog.is_none());
    }

    fn parent_dialog() -> (DesignApp, designcraft_doc::SpreadId, designcraft_doc::SpreadId) {
        let mut app = app_of(2);
        app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
        let doc = app.session.doc().unwrap().doc.clone();
        let (a, b) = (doc.parents[0].id, doc.parents[1].id);
        crate::panels::pages::open_parent_options(&mut app, &doc, b);
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("parentOptions"));
        (app, a, b)
    }

    #[test]
    fn parent_options_rename_and_rebase_the_parent() {
        let (app, a, b) = parent_dialog();
        let mut h = open(app);
        assert_eq!((dialog(&h).s("prefix"), dialog(&h).s("name")), ("B".to_string(), "Parent".to_string()));
        type_into(&mut h, Role::TextInput, "Prefix:", "CV");
        type_into(&mut h, Role::TextInput, "Name:", "Cover");
        pick(&mut h, "Based on Parent:", "A-Parent");
        assert_eq!(dialog(&h).s("basedOn"), a.0.to_string());
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let doc = &h.state().session.doc().unwrap().doc;
        let info = doc.parents[1].parent.as_ref().unwrap();
        assert_eq!((info.label(), info.based_on), ("CV-Cover".into(), Some(a)));
        assert_eq!(journal(&h, "layout.parents.options"), vec![json!({"parent": b.0, "prefix": "CV", "name": "Cover", "basedOn": a.0})]);
    }

    #[test]
    fn parent_options_a_refused_prefix_keeps_the_dialog_with_what_was_typed_and_why() {
        let (app, _, _) = parent_dialog();
        let mut h = open(app);
        type_into(&mut h, Role::TextInput, "Prefix:", "A");
        click(&mut h, Role::Button, "OK");
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("parentOptions"), "the dialog stays open to be fixed");
        assert_eq!(dialog(&h).s("prefix"), "A");
        let reason = dialog(&h).s("status");
        assert!(!reason.is_empty() && shows(&h, &reason), "the reason shows: {reason:?}");
        let doc = &h.state().session.doc().unwrap().doc;
        assert_eq!(doc.parents[1].parent.as_ref().unwrap().prefix, "B", "nothing changed");
    }

    #[test]
    fn new_parent_dialog_creates_parent_with_pages_preset_and_orientation() {
        let mut app = app_of(2);
        let a = app.session.doc().unwrap().doc.parents[0].id;
        crate::menus::activate(&mut app, "layout.parents.new", &Value::Null);
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("newParent"));
        let mut h = open(app);
        assert_eq!((dialog(&h).s("prefix"), dialog(&h).s("name")), ("B".to_string(), "Parent".to_string()));
        type_into(&mut h, Role::TextInput, "Prefix:", "CV");
        type_into(&mut h, Role::TextInput, "Name:", "Cover");
        pick(&mut h, "Based on Parent:", "A-Parent");
        type_into(&mut h, Role::SpinButton, "Number of Pages:", "3");
        key(&mut h, Key::Tab);
        pick(&mut h, "Page Size:", "A4");
        click(&mut h, Role::RadioButton, "Landscape");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());

        let doc = &h.state().session.doc().unwrap().doc;
        let sp = doc.parents.iter().find(|p| p.parent.as_ref().is_some_and(|i| i.label() == "CV-Cover")).expect("new parent created");
        assert_eq!(sp.parent.as_ref().unwrap().based_on, Some(a));
        assert_eq!(sp.pages.len(), 3);
        let a4 = designcraft_doc::build::PRESETS.iter().find(|p| p.name == "A4").unwrap();
        assert!((sp.pages[0].width - a4.height).abs() < 1e-3 && (sp.pages[0].height - a4.width).abs() < 1e-3);
        assert_eq!(crate::panels::pages::selected_parent(h.state()), Some(sp.id));

        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(h.state().session.doc().unwrap().doc.parents.len(), 1);
    }

    #[test]
    fn parent_options_edits_page_count_size_and_orientation_and_preserves_mixed_sizes() {
        let (app, _, b) = parent_dialog();
        let mut h = open(app);
        type_into(&mut h, Role::SpinButton, "Number of Pages:", "3");
        key(&mut h, Key::Tab);
        pick(&mut h, "Page Size:", "A5");
        click(&mut h, Role::RadioButton, "Landscape");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());

        let a5 = designcraft_doc::build::PRESETS.iter().find(|p| p.name == "A5").unwrap();
        let sp = &h.state().session.doc().unwrap().doc.parents[1];
        assert_eq!(sp.pages.len(), 3);
        assert!((sp.pages[0].width - a5.height).abs() < 1e-3 && (sp.pages[0].height - a5.width).abs() < 1e-3);

        // Give page 0 its own size: reopening Parent Options shows blank/mixed size, and renaming keeps mixed sizes.
        h.state_mut().run("layout.parentPageSize", json!({"parent": b.0, "page": 0, "width": 200.0, "height": 400.0})).unwrap();
        let doc = h.state().session.doc().unwrap().doc.clone();
        crate::panels::pages::open_parent_options(h.state_mut(), &doc, b);
        steps(&mut h, 3);
        assert_eq!((dialog(&h).s("width"), dialog(&h).s("height")), (String::new(), String::new()));
        assert!(h.get_by_role_and_label(Role::RadioButton, "Portrait").accesskit_node().is_disabled());
        type_into(&mut h, Role::TextInput, "Name:", "Mixed");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let sp = &h.state().session.doc().unwrap().doc.parents[1];
        assert_eq!(sp.parent.as_ref().unwrap().name, "Mixed");
        assert_eq!((sp.pages[0].width, sp.pages[0].height), (200.0, 400.0));
        assert!((sp.pages[1].width - a5.height).abs() < 1e-3);

        // Invalid width keeps the dialog open with a status message.
        let doc = h.state().session.doc().unwrap().doc.clone();
        crate::panels::pages::open_parent_options(h.state_mut(), &doc, b);
        steps(&mut h, 3);
        type_into(&mut h, Role::TextInput, "Width:", "nope");
        click(&mut h, Role::Button, "OK");
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("parentOptions"));
        assert!(!dialog(&h).s("status").is_empty());
    }

    #[test]
    fn parent_dialogs_refuse_switched_document_and_keep_draft() {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = "en".to_owned();
        app.run("file.new", json!({"pages": 2, "facingPages": true})).unwrap();
        let a_doc1 = app.session.doc().unwrap().doc.parents[0].id;
        let doc1 = app.session.doc().unwrap().doc.clone();
        crate::panels::pages::open_parent_options(&mut app, &doc1, a_doc1);
        let mut h = open(app);
        type_into(&mut h, Role::SpinButton, "Number of Pages:", "1");
        key(&mut h, Key::Tab);

        // Activate a second document with the same document-local parent ID and an item on page 1.
        h.state_mut().run("file.new", json!({"pages": 2, "facingPages": true})).unwrap();
        let doc2_item =
            h.state_mut().run("frame.create", json!({"spread": {"kind": "parent", "index": 0}, "rect": [660, 40, 820, 120]})).unwrap()["id"]
                .as_u64()
                .unwrap();
        assert_eq!(h.state().session.doc().unwrap().doc.parents[0].id, a_doc1);

        click(&mut h, Role::Button, "OK");
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("parentOptions"), "draft stays open on switched document");
        assert!(!dialog(&h).s("status").is_empty());
        let d2 = &h.state().session.doc().unwrap().doc;
        assert_eq!(d2.parents[0].pages.len(), 2, "other document's parent was not shrunk");
        assert!(d2.item(designcraft_doc::ItemId(doc2_item)).is_some(), "other document's parent item was not deleted");

        // New Parent dialog also refuses confirmation after switching documents.
        h.state_mut().ui.dialog = None;
        h.state_mut().run("file.activate", json!({"index": 0})).unwrap();
        crate::menus::activate(h.state_mut(), "layout.parents.new", &Value::Null);
        steps(&mut h, 3);
        type_into(&mut h, Role::TextInput, "Name:", "Cover");
        h.state_mut().run("file.activate", json!({"index": 1})).unwrap();
        click(&mut h, Role::Button, "OK");
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("newParent"), "newParent draft stays open on switched document");
        assert_eq!(dialog(&h).s("name"), "Cover");
        assert!(!dialog(&h).s("status").is_empty());
        assert_eq!(h.state().session.doc().unwrap().doc.parents.len(), 1, "no parent created in the other document");
    }

    #[test]
    fn parent_dialog_without_units_field_formats_orientation_in_document_units() {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = "en".to_owned();
        app.run("file.new", json!({"pages": 1, "units": "inches"})).unwrap();
        app.ui.dialog = Some(crate::dialogs::parent_dialog(
            &app,
            "newParent",
            json!({"prefix": "B", "name": "Cover", "pages": 1, "width": "8.5 in", "height": "11 in"}),
        ));
        let mut h = open(app);
        click(&mut h, Role::RadioButton, "Landscape");
        assert_eq!(dialog(&h).s("width"), "11 in");
        assert_eq!(dialog(&h).s("height"), "8.5 in");
    }

    #[test]
    fn parent_dialogs_opened_by_the_control_interface_store_what_they_show() {
        let mut app = app_of(2);
        app.ui.dialog = Some(crate::dialogs::parent_dialog(&app, "newParent", json!({"prefix": "B", "name": "X"})));
        let d = app.ui.dialog.clone().unwrap();
        assert!(d.n("pages").is_some_and(|n| (1.0..=10.0).contains(&n)), "stored page count");
        assert!(crate::dialogs::exact_measure(&d, "width").is_some() && crate::dialogs::exact_measure(&d, "height").is_some());
        let mut h = open(app);
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none(), "{:?}", h.state().ui.dialog.as_ref().map(|d| d.s("status")));
        assert_eq!(h.state().session.doc().unwrap().doc.parents.len(), 2);

        let mut app = app_of(2);
        app.run("layout.parents.options", json!({"parent": app.session.doc().unwrap().doc.parents[0].id.0, "pages": 3})).unwrap();
        let a = app.session.doc().unwrap().doc.parents[0].id;
        app.ui.dialog = Some(crate::dialogs::parent_dialog(&app, "parentOptions", json!({"parent": a.0})));
        let d = app.ui.dialog.clone().unwrap();
        assert_eq!((d.n("pages"), d.n("pagesShown")), (Some(3.0), Some(3.0)));
        assert!(crate::dialogs::exact_measure(&d, "width").is_some());
    }

    #[test]
    fn parent_dialog_page_count_text_that_is_not_a_number_shows_a_count_in_range() {
        let mut app = app_of(2);
        app.ui.dialog = Some(crate::dialogs::parent_dialog(&app, "newParent", json!({"prefix": "B", "pages": "NaN"})));
        let h = open(app);
        let shown = h.get_by_role_and_label(Role::SpinButton, "Number of Pages:").accesskit_node().numeric_value();
        assert!(shown.is_some_and(|v| (1.0..=10.0).contains(&v)), "{shown:?}");
    }

    #[test]
    fn apply_parent_applies_range_and_none_in_one_undo_step_and_cancel_leaves_document() {
        let mut app = app_of(5);
        app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
        let a = app.session.doc().unwrap().doc.parents[0].id;
        let b = app.session.doc().unwrap().doc.parents[1].id;
        let parents = |h: &Window| {
            let doc = &h.state().session.doc().unwrap().doc;
            (0..5).map(|i| doc.page(i).unwrap().parent).collect::<Vec<_>>()
        };

        // Prefills from page 2's parent (A-Parent) and 1-based page number "2".
        crate::dialogs::open_apply_parent(&mut app, &[1]);
        assert_eq!(app.ui.dialog.as_ref().map(|d| (d.id.as_str(), d.s("pages"), d.s("parent"))), Some(("applyParent", "2".into(), a.0.to_string())));

        // When a parent is selected in the Pages panel, it prefills that parent instead.
        crate::panels::pages::select_parent(&mut app, Some(b));
        crate::dialogs::open_apply_parent(&mut app, &[1]);
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.s("parent")), Some(b.0.to_string()));
        crate::panels::pages::select_parent(&mut app, None);
        crate::dialogs::open_apply_parent(&mut app, &[1]);

        let mut h = open(app);
        assert!(h.query_by_role_and_label(Role::Dialog, "Apply Parent to Pages").is_some());
        assert!(h.query_by_role_and_label(Role::ComboBox, "Apply Parent:").is_some());
        assert!(h.query_by_role_and_label(Role::TextInput, "To Pages:").is_some());
        assert!(shows(&h, "Absolute page positions (not section labels), e.g. 1-5, 8 or all"));

        pick(&mut h, "Apply Parent:", "B-Parent");
        type_into(&mut h, Role::TextInput, "To Pages:", "1-3, 5");
        assert_eq!(parents(&h), [Some(a); 5], "the draft changes nothing until OK");

        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(parents(&h), [Some(b), Some(b), Some(b), Some(a), Some(b)]);
        assert_eq!(journal(&h, "layout.pages.applyParent"), vec![json!({"pages": "1-3, 5", "parent": b.0})]);

        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(parents(&h), [Some(a); 5], "one undo step restores all pages");

        crate::dialogs::open_apply_parent(h.state_mut(), &[0]);
        steps(&mut h, 3);
        pick(&mut h, "Apply Parent:", "[None]");
        type_into(&mut h, Role::TextInput, "To Pages:", "all");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(parents(&h), [None; 5]);

        // Re-opening on a page with no parent keeps [None] instead of falling back to A-Parent.
        crate::panels::pages::select_parent(h.state_mut(), None);
        crate::dialogs::open_apply_parent(h.state_mut(), &[0]);
        steps(&mut h, 3);
        assert_eq!(dialog(&h).s("parent"), "", "page without a parent prefills [None]");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(parents(&h), [None; 5]);

        crate::dialogs::open_apply_parent(h.state_mut(), &[0]);
        steps(&mut h, 3);
        pick(&mut h, "Apply Parent:", "B-Parent");
        type_into(&mut h, Role::TextInput, "To Pages:", "1-2");
        let before = h.state().session.journal.len();
        click(&mut h, Role::Button, "Cancel");
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(h.state().session.journal.len(), before);
        assert_eq!(parents(&h), [None; 5]);
    }

    #[test]
    fn apply_parent_refuses_invalid_or_out_of_range_range_and_keeps_draft() {
        let mut app = app_of(4);
        app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
        let a = app.session.doc().unwrap().doc.parents[0].id;
        crate::dialogs::open_apply_parent(&mut app, &[0]);
        let mut h = open(app);
        pick(&mut h, "Apply Parent:", "B-Parent");

        // Out-of-range keeps the dialog open with what was typed and why, announced once.
        type_into(&mut h, Role::TextInput, "To Pages:", "2-9");
        let announced = click_announcements(&mut h, Role::Button, "OK");
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("applyParent"));
        assert_eq!(dialog(&h).s("pages"), "2-9");
        let reason = dialog(&h).s("status");
        assert!(!reason.is_empty() && shows(&h, &reason), "the reason shows: {reason:?}");
        assert_eq!(announced, vec![reason.clone()], "the refusal is announced once");
        let _ = craft_ui::runtime::frame::take_output(&h.ctx);
        steps(&mut h, 1);
        assert!(craft_ui::runtime::frame::take_output(&h.ctx).announcements.is_empty(), "later renders do not re-announce");
        for i in 0..4 {
            assert_eq!(h.state().session.doc().unwrap().doc.page(i).unwrap().parent, Some(a));
        }

        // Empty range is refused rather than applying to all pages.
        type_into(&mut h, Role::TextInput, "To Pages:", "");
        let empty_announced = click_announcements(&mut h, Role::Button, "OK");
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("applyParent"));
        assert_eq!(dialog(&h).s("pages"), "");
        let empty_reason = dialog(&h).s("status");
        assert!(!empty_reason.is_empty() && shows(&h, &empty_reason), "the reason shows: {empty_reason:?}");
        assert_eq!(empty_announced, vec![empty_reason.clone()], "new refusal is announced once");
        for i in 0..4 {
            assert_eq!(h.state().session.doc().unwrap().doc.page(i).unwrap().parent, Some(a));
        }

        // Editing the range clears the stale error and allows confirming a valid range.
        type_into(&mut h, Role::TextInput, "To Pages:", "2-3");
        assert!(dialog(&h).fields.get("status").is_none(), "editing clears stale error");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let doc = &h.state().session.doc().unwrap().doc;
        let b = doc.parents[1].id;
        assert_eq!(
            (doc.page(0).unwrap().parent, doc.page(1).unwrap().parent, doc.page(2).unwrap().parent, doc.page(3).unwrap().parent),
            (Some(a), Some(b), Some(b), Some(a))
        );
    }

    #[test]
    fn apply_parent_refuses_switched_document_and_keeps_bound_choices() {
        let mut app = app_of(3);
        app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
        let b = app.session.doc().unwrap().doc.parents[1].id;
        crate::dialogs::open_apply_parent(&mut app, &[0]);
        let mut h = open(app);
        pick(&mut h, "Apply Parent:", "[None]");
        type_into(&mut h, Role::TextInput, "To Pages:", "all");

        h.state_mut().run("file.new", json!({"pages": 3, "facingPages": false})).unwrap();
        h.state_mut().run("layout.parents.new", json!({"prefix": "C"})).unwrap();
        let other_a = h.state().session.documents()[1].doc.parents[0].id;
        steps(&mut h, 2);

        assert!(h.get_by_role_and_label(Role::ComboBox, "Apply Parent:").accesskit_node().is_disabled());
        assert!(h.get_by_role_and_label(Role::TextInput, "To Pages:").accesskit_node().is_disabled());
        assert!(!shows(&h, "C-Parent"), "other document parents never show");

        let announced = click_announcements(&mut h, Role::Button, "OK");
        let d = h.state().ui.dialog.as_ref().expect("switched-document confirmation keeps applyParent open");
        assert_eq!((d.id.as_str(), d.s("pages").as_str(), d.s("parent").as_str()), ("applyParent", "all", ""));
        let reason = d.s("status");
        assert!(!reason.is_empty() && shows(&h, &reason), "the reason shows: {reason:?}");
        assert_eq!(announced, vec![reason]);
        for i in 0..3 {
            assert_eq!(h.state().session.documents()[1].doc.page(i).unwrap().parent, Some(other_a));
        }

        h.state_mut().run("file.activate", json!({"index": 0})).unwrap();
        steps(&mut h, 2);
        assert!(!h.get_by_role_and_label(Role::ComboBox, "Apply Parent:").accesskit_node().is_disabled());
        assert!(!h.get_by_role_and_label(Role::TextInput, "To Pages:").accesskit_node().is_disabled());
        pick(&mut h, "Apply Parent:", "B-Parent");
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        for i in 0..3 {
            assert_eq!(h.state().session.documents()[0].doc.page(i).unwrap().parent, Some(b));
            assert_eq!(h.state().session.documents()[1].doc.page(i).unwrap().parent, Some(other_a));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn apply_parent_refuses_reverted_document_and_keeps_draft() {
        let mut app = app_of(3);
        let dir = tempfile::tempdir().unwrap();
        app.run("file.saveAs", json!({"path": dir.path().join("revert.designcraft")})).unwrap();
        let initial_a = app.session.doc().unwrap().doc.parents[0].id;
        app.run("layout.parents.new", json!({"prefix": "B"})).unwrap();
        crate::dialogs::open_apply_parent(&mut app, &[0]);
        let mut h = open(app);
        pick(&mut h, "Apply Parent:", "[None]");
        type_into(&mut h, Role::TextInput, "To Pages:", "all");

        h.state_mut().run("file.revert", json!({})).unwrap();
        steps(&mut h, 2);
        assert!(h.get_by_role_and_label(Role::ComboBox, "Apply Parent:").accesskit_node().is_disabled());
        assert!(h.get_by_role_and_label(Role::TextInput, "To Pages:").accesskit_node().is_disabled());

        let announced = click_announcements(&mut h, Role::Button, "OK");
        let d = h.state().ui.dialog.as_ref().expect("reverted-document confirmation keeps applyParent open");
        assert_eq!((d.id.as_str(), d.s("pages").as_str(), d.s("parent").as_str()), ("applyParent", "all", ""));
        let reason = d.s("status");
        assert!(!reason.is_empty() && shows(&h, &reason), "the reason shows: {reason:?}");
        assert_eq!(announced, vec![reason]);
        for i in 0..3 {
            assert_eq!(h.state().session.doc().unwrap().doc.page(i).unwrap().parent, Some(initial_a));
        }

        // Non-string JSON field values opened via ui.dialog.open match what the form displays when confirmed.
        let non_string = crate::dialogs::apply_parent_dialog(h.state(), json!({"parent": null, "pages": 3}));
        h.state_mut().ui.dialog = Some(non_string);
        steps(&mut h, 3);
        assert_eq!(h.get_by_role_and_label(Role::TextInput, "To Pages:").accesskit_node().value().as_deref(), Some("3"));
        click(&mut h, Role::Button, "OK");
        assert!(h.state().ui.dialog.is_none());
        let doc = &h.state().session.doc().unwrap().doc;
        assert_eq!((doc.page(0).unwrap().parent, doc.page(1).unwrap().parent, doc.page(2).unwrap().parent), (Some(initial_a), Some(initial_a), None));
    }

    /// One Escape cancels each of these dialogs with no command, as InDesign's do.
    #[test]
    fn escape_cancels_each_simple_dialog_without_a_command() {
        let opened: Vec<Box<dyn Fn() -> DesignApp>> = vec![
            Box::new(|| {
                let mut app = app_of(1);
                app.ui.dialog = Some(Dialog::new("alert", json!({"title": "Notice", "message": "Done."})));
                app
            }),
            Box::new(unsaved),
            Box::new(with_object_on_page_two),
            Box::new(workspace_dialog),
            Box::new(|| {
                let mut app = app_of(3);
                crate::dialogs::open_insert_pages(&mut app, 0);
                app
            }),
            Box::new(|| {
                let mut app = app_of(3);
                crate::dialogs::open_apply_parent(&mut app, &[0]);
                app
            }),
            Box::new(|| {
                let mut app = app_of(1);
                crate::panels::pages::open_panel_options(&mut app);
                app
            }),
            Box::new(|| parent_dialog().0),
        ];
        for open_dialog in opened {
            let app = open_dialog();
            let id = app.ui.dialog.as_ref().unwrap().id.clone();
            let (journal_before, pages_before) = (app.session.journal.len(), app.session.doc().map(|s| s.doc.page_count()));
            let mut h = open(app);
            key(&mut h, Key::Escape);
            assert!(h.state().ui.dialog.is_none(), "one Escape closes {id}");
            assert_eq!(h.state().session.journal.len(), journal_before, "{id}: Escape runs no command");
            assert_eq!(h.state().session.doc().map(|s| s.doc.page_count()).ok(), pages_before.ok(), "{id}: the document is unchanged");
        }
    }
}
