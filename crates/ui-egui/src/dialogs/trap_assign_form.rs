//! Assign Trap Preset: gives a trap preset to all pages of the document or to a typed range, and lists what the pages
//! use. Assign (Enter) runs `trap.assign`, one undo step, and the dialog stays open; Done (Escape) closes it and keeps
//! what was assigned.

use craft_ui_widgets::choice::{Radio, RadioGroup};
use craft_ui_widgets::contract::{
    Bind, Politeness, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing, Validity, announce,
};
use craft_ui_widgets::display::{Shade, Text};
use craft_ui_widgets::form::Field;
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::list::{List, ListRow};
use craft_ui_widgets::runtime::env::Message;
use craft_ui_widgets::runtime::focus::{FocusRequest, Initial};
use craft_ui_widgets::style::TypeRole;
use craft_ui_widgets::text::TextField;
use designcraft_doc::Document;
use designcraft_doc::page_range::{PageNumbering, format_page_ranges};
use designcraft_engine::trapping::{self, DEFAULT, Fault};
use egui::Ui;
use serde_json::{Value, json};

use super::framework::Form;
use super::text_forms::{field, line, pick};
use super::trap_forms::{bound, elsewhere, engine_note, keep_open, kept};
use super::{Dialog, page_numbering_param, typed_page_numbering};
use crate::DesignApp;
use crate::i18n::tr;

/// Assign Trap Preset.
pub(crate) const ID: &str = "trapAssign";
pub(crate) const TITLE: &str = "Assign Trap Preset";
pub(crate) const FORM: Form = Form::new(form).width(440.0).initial_focus(Initial::First);

/// Why the dialog can't open for a document without pages.
pub(crate) const NO_PAGES: &str = "The document has no pages";
/// [`trapping::DEFAULT_UNREADABLE`] as the dialog's sentence.
const DEFAULT_UNREADABLE: &str = "This version can't read the document's own settings for [Default]. Pages that use it get the built-in settings.";
/// The rows the list shows before it scrolls.
const LIST_ROWS: u16 = 8;

/// The draft's fields: the preset, `all` or `range`, the text of the range.
const PRESET: &str = "preset";
const PAGES: &str = "pages";
const RANGE: &str = "range";
/// Why the range was refused, until it is edited.
const REFUSED: &str = "refused";
/// Set for one pass after a refusal: the range field takes the focus and the refusal is announced.
const SHOW_REFUSAL: &str = "showRefusal";
/// The row picked in the list.
const PICKED: &str = "row";

/// Opens the dialog on the active document, with `preset` chosen (`[Default]` without one).
pub(crate) fn open(app: &mut DesignApp, preset: Option<&str>) -> Result<Value, String> {
    let Some(st) = app.session.active() else { return Err("no document open".into()) };
    if st.doc.page_count() == 0 {
        return Err(tr(&app.ui.language, NO_PAGES).to_owned());
    }
    let d = bound(app, ID, json!({PRESET: preset.unwrap_or(DEFAULT), PAGES: "all", RANGE: ""}));
    super::replace_dialog(app, d);
    Ok(Value::Null)
}

/// Consecutive pages that use the same preset.
#[derive(Clone, Debug, PartialEq)]
struct Run {
    /// The pages, as the range field reads them.
    range: String,
    /// The assigned preset, or [`DEFAULT`] for pages without one.
    preset: String,
    assigned: bool,
    fault: Option<Fault>,
}

/// The pages of `doc` in runs that use the same preset, in page order.
fn runs(doc: &Document, numbering: PageNumbering) -> Vec<Run> {
    let mut runs: Vec<(Run, Vec<usize>)> = Vec::new();
    for (abs, _, page) in doc.pages() {
        let assigned = trapping::assigned(page);
        // The preset's own spelling, so pages that spell it differently share a run.
        let preset = match assigned {
            Some(name) => trapping::entry(doc, name).map_or(name, |e| e.name.trim()),
            None => DEFAULT,
        };
        match runs.last_mut() {
            Some((run, pages)) if run.preset == preset => pages.push(abs),
            _ => {
                let fault = trapping::effective(doc, page).fault;
                runs.push((Run { range: String::new(), preset: preset.to_owned(), assigned: assigned.is_some(), fault }, vec![abs]));
            }
        }
    }
    let ranges = format_page_ranges(doc, runs.iter().map(|(_, pages)| pages.as_slice()), numbering);
    runs.into_iter().zip(ranges).map(|((run, _), range)| Run { range, ..run }).collect()
}

/// [`runs`] of the active document, and whether a page uses its `[Default]` while that can't be read.
fn runs_of_active(app: &DesignApp, ctx: &egui::Context) -> std::sync::Arc<(Vec<Run>, bool)> {
    let Some(st) = app.session.active() else { return Default::default() };
    let numbering = typed_page_numbering(app);
    let named = if numbering == PageNumbering::Section { "section" } else { "absolute" };
    kept(ctx, "trap_assign_runs", (st.uid, st.identity_epoch, st.revision, named), || {
        (runs(&st.doc, numbering), st.doc.pages().any(|(_, _, page)| trapping::effective(&st.doc, page).default_unreadable))
    })
}

struct Rows(Vec<String>);

impl craft_behavior::DisplayOrder<usize> for Rows {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        self.0.get(at).map(|text| std::borrow::Cow::Borrowed(text.as_str()))
    }
}

impl craft_behavior::ItemSource<usize> for Rows {}

/// The list of what the pages use; the row picked in this pass.
fn assignments(ui: &mut Ui, lang: &str, runs: &[Run], picked: Option<usize>) -> Option<usize> {
    let rows = Rows(
        runs.iter()
            .map(|run| {
                let text = format!("{}  {}", run.range, run.preset);
                match run.fault {
                    Some(Fault::Missing) => format!("{text} {}", tr(lang, "(missing)")),
                    Some(Fault::Unreadable) => format!("{text} {}", tr(lang, "(can't be read)")),
                    None => text,
                }
            })
            .collect(),
    );
    let mut selection = picked.filter(|at| *at < runs.len()).map_or_else(craft_behavior::Selection::default, craft_behavior::Selection::single);
    let _ = List::<usize>::new(tr(lang, "Trap Assignments").to_owned())
        .id_salt("trap_assignments")
        .select(SelectMode::Single)
        .arrows_select(true)
        .max_rows(LIST_ROWS)
        .sizing(Sizing::FillWidth)
        .selection(Bind::bound(&mut selection))
        .show_items(ui, &rows, &mut |at, _| {
            let row = ListRow::new(rows.0.get(*at).cloned().unwrap_or_default());
            // Quieter, and it says [Default].
            if runs.get(*at).is_some_and(|run| !run.assigned) { row.ink(craft_ui_widgets::list::RowInk::Muted) } else { row }
        });
    selection.items.first().copied().filter(|at| Some(*at) != picked)
}

/// The range field, enabled for Range. A refused range reads as invalid, with the reason under it.
fn range_field(ui: &mut Ui, d: &mut Dialog, lang: &str, take_focus: bool) {
    let label = tr(lang, "Range:").to_owned();
    let refused = d.fields.get(REFUSED).and_then(Value::as_str).map(str::to_owned);
    let now = d.s(RANGE);
    let mut typed = None;
    Field::new(label.clone()).id_salt("trap_assign_range_row").show(ui, |ui, _| {
        let value = Bind::given(now.clone()).check_with(refused.clone(), |refused, _| match refused {
            Some(why) => Validity::Error(Message::new(why.clone())),
            None => Validity::Ok,
        });
        let mut range = TextField::new(label.clone(), value)
            .id_salt("trap_assign_range")
            .placeholder("2-4, 6, 9-10, 12-")
            .limit(None::<usize>)
            .enabled(d.s(PAGES) == "range");
        if take_focus {
            range = range.request_focus(FocusRequest::Take);
        }
        typed = range.show(ui).events.landed().filter(|text| **text != now).cloned().or(typed.take());
    });
    if let Some(text) = typed {
        d.fields.insert(RANGE.into(), json!(text));
        d.fields.remove(REFUSED);
        d.fields.remove(PICKED);
    }
}

fn form(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    if let Some(reason) = elsewhere(app, d) {
        line(ui, &reason);
        return None;
    }
    let lang = app.ui.language.clone();
    let tr = |s: &str| tr(&lang, s).to_owned();
    // A measuring run shows nothing, so the focus and the announcement wait for the run that does.
    let measuring = ui.is_sizing_pass() || craft_ui_widgets::runtime::measure::active(ui.ctx());
    let show_refusal = !measuring && d.fields.remove(SHOW_REFUSAL).is_some();
    if show_refusal {
        announce(ui.ctx(), d.s(REFUSED), Politeness::Polite);
    }
    let presets: Vec<(String, String)> =
        app.session.active().map(|st| trapping::rows(&st.doc).into_iter().map(|r| (r.name.clone(), r.name)).collect()).unwrap_or_default();
    let shown = runs_of_active(app, ui.ctx());
    let (runs, default_unreadable) = &*shown;
    Stack::new().id_salt("trap_assign").fill_width().show(ui, |ui, _| {
        let label = tr("Trap Preset:");
        let now = d.s(PRESET);
        let mut chosen = None;
        field(ui, &label, "trap_assign_preset", |ui| chosen = pick(ui, "trap_assign_preset", &label, &now, &presets, true).or(chosen.take()));
        if let Some(chosen) = chosen {
            d.fields.insert(PRESET.into(), json!(chosen));
            d.fields.remove(PICKED);
        }
        let label = tr("Pages:");
        let now = d.s(PAGES);
        let mut next = None;
        Field::new(label.clone()).id_salt("trap_assign_pages_row").show(ui, |ui, _| {
            let shown = RadioGroup::new(label.clone(), Bind::given(now.clone())).id_salt("trap_assign_pages").show(ui, |ui, _| {
                Row::new().id_salt("trap_assign_pages_choices").show(ui, |ui, _| {
                    for (value, caption) in [("all", "All"), ("range", "Range")] {
                        Radio::new(value.to_owned()).label(tr(caption)).id_salt(("trap_assign_pages", value)).show(ui);
                    }
                });
            });
            next = shown.output.events.landed().filter(|next| **next != now).cloned().or(next.take());
        });
        if let Some(next) = next {
            d.fields.insert(PAGES.into(), json!(next));
            d.fields.remove(REFUSED);
            d.fields.remove(PICKED);
        }
        range_field(ui, d, &lang, show_refusal);
        let picked = d.fields.get(PICKED).and_then(Value::as_u64).and_then(|at| usize::try_from(at).ok());
        if let Some((at, run)) = assignments(ui, &lang, runs, picked).and_then(|at| Some((at, runs.get(at)?))) {
            for (key, value) in [(PRESET, json!(run.preset)), (PAGES, json!("range")), (RANGE, json!(run.range)), (PICKED, json!(at))] {
                d.fields.insert(key.into(), value);
            }
            d.fields.remove(REFUSED);
        }
        if *default_unreadable {
            line(ui, &tr(DEFAULT_UNREADABLE));
        }
        let note = tr("Trapping is applied when separations are printed. It never shows in the editing view.");
        Text::new(note).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
        engine_note(ui, &lang);
        let status = d.s("status");
        if !status.is_empty() {
            line(ui, &status);
        }
    });
    None
}

/// Assign: the dialog stays open and says what it did, or why it did nothing.
pub(crate) fn confirm(app: &mut DesignApp, mut d: Dialog) -> Result<Value, String> {
    if let Some(reason) = elsewhere(app, &d) {
        keep_open(app, d, &reason);
        return Err(reason);
    }
    let preset = d.s(PRESET);
    let mut params = json!({"preset": preset});
    d.fields.remove("status");
    if d.s(PAGES) == "range" {
        let range = d.s(RANGE);
        let named = app.session.active().map(|st| trapping::named_pages(&st.doc, &range, typed_page_numbering(app)));
        if let Some(Err(why)) = named {
            let why = tr(&app.ui.language, &why).to_owned();
            d.fields.insert(REFUSED.into(), json!(why));
            d.fields.insert(SHOW_REFUSAL.into(), json!(true));
            app.ui.dialog = Some(d);
            return Err(why);
        }
        params["pages"] = json!(range);
        params["pageNumbering"] = page_numbering_param(app);
    }
    let done = app.run("trap.assign", params);
    match &done {
        Ok(r) => {
            // The rows are others now.
            d.fields.remove(PICKED);
            d.fields.remove(REFUSED);
            let lang = &app.ui.language;
            let said = match r["pages"].as_array().map_or(0, Vec::len) {
                1 => tr(lang, "Assigned {preset} to 1 page").to_owned(),
                n => tr(lang, "Assigned {preset} to {n} pages").replace("{n}", &n.to_string()),
            };
            let said = said.replace("{preset}", r["preset"].as_str().unwrap_or(&preset));
            keep_open(app, d, &said);
        }
        Err(e) => keep_open(app, d, e),
    }
    done
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod tests {
    use egui::accesskit::Role;
    use egui::{Key, Modifiers};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    use serde_json::{Value, json};

    use crate::DesignApp;
    use crate::dialogs::table_layout_kit as kit;

    fn assigned(h: &mut Harness<'_, DesignApp>) -> Vec<Value> {
        let rows = h.state_mut().run("trap.assignments", json!({})).unwrap();
        rows.as_array().unwrap().iter().map(|r| r["preset"].clone()).collect()
    }

    /// From the keyboard: Enter in the range field assigns and the dialog stays open. A range that can't be read
    /// assigns nothing, marks the field invalid and gives it the focus. Escape closes the dialog and keeps what was assigned.
    #[test]
    fn enter_assigns_the_typed_range_and_escape_keeps_it() {
        let mut app = kit::app(5, false);
        app.run("trap.presetSave", json!({"name": "Coated"})).unwrap();
        super::open(&mut app, Some("Coated")).unwrap();
        let mut h = kit::harness(app);
        kit::steps(&mut h, 3);
        kit::click(&mut h, &[Role::RadioButton], "Range", 0);
        kit::type_into(&mut h, "Range:", 0, "2-3");
        kit::key(&mut h, Key::Enter, Modifiers::NONE);
        kit::steps(&mut h, 3);
        let after = [Value::Null, json!("Coated"), json!("Coated"), Value::Null, Value::Null];
        assert_eq!(assigned(&mut h), after);
        let steps = kit::undo_steps(&h);

        kit::type_into(&mut h, "Range:", 0, "4-2");
        kit::key(&mut h, Key::Enter, Modifiers::NONE);
        kit::steps(&mut h, 3);
        assert_eq!((assigned(&mut h), kit::undo_steps(&h)), (after.to_vec(), steps));
        let invalid = |n: &egui_kittest::Node<'_>| n.accesskit_node().data().invalid().is_some();
        let field = h.query_all_by(|n| n.role() == Role::TextInput && n.label().is_some_and(|l| l == "Range:")).next().unwrap();
        assert!(invalid(&field) && field.is_focused(), "the refused range");

        kit::key(&mut h, Key::Escape, Modifiers::NONE);
        kit::steps(&mut h, 3);
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(assigned(&mut h), after);
    }
}
