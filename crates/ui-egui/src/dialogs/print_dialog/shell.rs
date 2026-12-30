//! The Print dialog's window: the printer over a list of sections, each section's rows beside the list and the preview
//! under it, with Print, Done and Cancel at the foot. Its size doesn't depend on the section shown.

use std::any::TypeId;

use craft_behavior::keyed;
use craft_ui::patterns::form_dialogs::{DialogFields, FormDialog, Param, ParamRows, SectionList};
use craft_ui::runtime::env::Label;
use craft_ui_panels::sections::{DialogRole, FooterButton};
use craft_ui_widgets::buttons::Button;
use craft_ui_widgets::choice::RadioGroup;
use craft_ui_widgets::contract::{Bind, Component, Entry, Gap, Props as _, Show as _, ShowContainer as _};
use craft_ui_widgets::form::{Field, FieldGroup};
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::list::ListRow;
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::runtime::focus::{self, FocusTarget, Initial};
use egui::Ui;

use super::host::PRINT_NOW;
use crate::dialogs::framework::in_own_window;
use crate::i18n::tr;

/// The size the window opens at and keeps, whatever it shows: the ink list, the widest rows, fits beside the list, and so do
/// the rows of Setup, the longest section but for the Summary. A longer section scrolls beside the list.
pub(super) const SIZE: egui::Vec2 = egui::vec2(640.0, 740.0);

/// The least size it can be given: the list with the preview under it. Narrower than the list and a section need, a menu
/// takes the list's place.
const LEAST: egui::Vec2 = egui::vec2(420.0, 600.0);

/// What the window shows in this pass.
pub(super) struct Shown<'a> {
    pub(super) lang: &'a str,
    /// In an OS window of its own, where there are such windows.
    pub(super) own: bool,
    /// The sections' names and rows, and which one is shown.
    pub(super) sections: &'a [(String, Vec<Param>)],
    pub(super) current: usize,
    /// The rows under the printer.
    pub(super) header: &'a [Param],
    /// The printers' queue names, as the menu shows them.
    pub(super) printers: &'a [Entry<String>],
    pub(super) printer: String,
    /// The printers are being looked up.
    pub(super) searching: bool,
    /// The row whose value the job is refused for, and why.
    pub(super) refused: Option<(String, Label)>,
    /// Moves the keyboard focus into the refused row.
    pub(super) focus_refused: bool,
}

/// What the user did in this pass. The edits of the rows are in the fields.
#[derive(Default)]
pub(super) struct Done {
    pub(super) section: Option<usize>,
    pub(super) printer: Option<String>,
    pub(super) refresh: bool,
    /// The printer's own settings are asked for.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(super) setup: bool,
    /// The action of a row's button.
    pub(super) action: Option<String>,
    pub(super) answer: Option<Answer>,
    /// The focus went to the refused row.
    pub(super) focused: bool,
    /// The height of the window.
    pub(super) height: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Answer {
    Print,
    /// Keep the settings with the document.
    Done,
    Cancel,
}

/// The index of the first button the form gets besides its own two.
const DONE_BUTTON: usize = 2;

/// Shows the window over `fields`, with `preview` under the list.
pub(super) fn show(ui: &mut Ui, shown: &Shown<'_>, fields: &mut DialogFields, mut preview: impl FnMut(&mut Ui)) -> Done {
    let text = |s: &str| tr(shown.lang, s).to_owned();
    let mut done = Done::default();
    let own = shown.own;
    let out = FormDialog::new(text("Print"), Bind::bound(fields))
        .ok_label(text("Print"))
        .accept_stays_open(true)
        .extra_buttons([FooterButton::new(text("Done"), DialogRole::Alternative).stays_open(true)])
        .initial_focus(Initial::Default)
        .automation_key("print")
        // The section scrolls, not the window's whole body, so the list and the preview stay.
        .collection_body(true)
        // Without a size and a way to change it, the window would be as large as the section shown.
        .shaped(move |dialog| in_own_window(dialog, own, true).resizable(true).overlay(|overlay| overlay.size(SIZE).min_size(LEAST)))
        .show(ui, |ui, form, values| {
            // The body also runs to be measured: only the last run counts.
            done = Done::default();
            let mut readable = true;
            Stack::new().fill().show(ui, |ui, _| {
                FieldGroup::new(text("Print")).show(ui, |ui, _| {
                    printer_row(ui, shown, &mut done);
                    if !shown.header.is_empty() {
                        let mut rows = ParamRows::new(text("Print"), shown.header, Bind::bound(&mut *values)).joined(true).show(ui);
                        done.action = done.action.take().or_else(|| rows.action.take());
                    }
                });
                let places: Vec<usize> = (0..shown.sections.len()).collect();
                let source = keyed(&places, |at: &usize| *at);
                let name = |at: usize| Label::from(shown.sections.get(at).map(|(name, _)| name.clone()).unwrap_or_default());
                done.section =
                    SectionList::new(text("Print sections"), &source, shown.current).foot(&mut preview).select_when_narrow(|at| name(*at)).show(
                        ui,
                        |at| ListRow::new(name(*at)),
                        |ui| {
                            let Some((name, params)) = shown.sections.get(shown.current) else { return };
                            let refusals: Vec<(String, Label)> = shown.refused.iter().cloned().collect();
                            let mut rows = ParamRows::new(name.clone(), params, Bind::bound(&mut *values)).field_refusals(&refusals).show(ui);
                            readable &= !rows.unparsed;
                            done.action = done.action.take().or_else(|| rows.action.take());
                            if shown.focus_refused
                                && let Some((key, _)) = &shown.refused
                            {
                                done.focused |= focus_row(ui, rows.response.id, params, values, key);
                            }
                        },
                    );
            });
            // A row that takes Enter for itself asks for Print, which counts where the button does.
            if done.action.as_deref() == Some(PRINT_NOW) {
                done.action = None;
                form.accept();
            }
            readable
        });
    done.height = Some(out.response.rect.height()).filter(|height| *height > 0.0);
    done.answer = match out.picked {
        _ if out.closed.is_some() => Some(Answer::Cancel),
        Some(0) => Some(Answer::Print),
        Some(DONE_BUTTON) => Some(Answer::Done),
        _ => None,
    };
    done
}

/// The menu of printers, which has the keyboard when the dialog opens, and its buttons.
fn printer_row(ui: &mut Ui, shown: &Shown<'_>, done: &mut Done) {
    let text = |s: &str| tr(shown.lang, s).to_owned();
    Field::new(text("Printer")).id_salt("printer").show(ui, |ui, _| {
        Row::new().gap(Gap::Item).show(ui, |ui, _| {
            let menu = Select::new(text("Printer"), Bind::given(shown.printer.clone()), shown.printers).id_salt("queue").default_stop().show(ui);
            done.printer = menu.events.committed().filter(|name| **name != shown.printer).cloned();
            done.refresh |= Button::new(text("Refresh")).enabled(!shown.searching).id_salt("refresh").show(ui).clicked();
            if craft_print::HAS_DRIVER_SETTINGS_DIALOG {
                done.setup |= Button::new(text("Setup…")).id_salt("setup").show(ui).clicked();
            }
        });
    });
}

/// Gives the keyboard focus to the control of the row `key` among `params`, shown under `rows`. False when none is there, or
/// in a run that only measures.
fn focus_row(ui: &Ui, rows: egui::Id, params: &[Param], values: &DialogFields, key: &str) -> bool {
    let ctx = ui.ctx();
    let id = control_ids(rows, params, values, key).into_iter().find(|id| ctx.read_response(*id).is_some());
    id.is_some_and(|id| focus::request(ctx, FocusTarget::Id(id)))
}

/// The ids the control of the row `key` can have. craft-ui doesn't tell the id of a row's control, so this follows how
/// `ParamRows` nests its parts: a row is in the form, in a section, or under the option a radio row is set to.
fn control_ids(rows: egui::Id, params: &[Param], values: &DialogFields, key: &str) -> Vec<egui::Id> {
    let form = body(rows);
    let sections = params.iter().map(|param| body(named(form, (param.key.as_str(), 0_usize))));
    let places: Vec<egui::Id> = std::iter::once(form).chain(sections).collect();
    // Rows beside each other stand in a line, which has its place among the rows, each with its place in the line. A line of
    // check boxes stands in one more part.
    let lines = places.iter().flat_map(|place| {
        (0..params.len()).flat_map(move |line| [*place, body(named(*place, ("check line", line)))].map(|place| row_body(named(place, line))))
    });
    let lines: Vec<egui::Id> = lines.flat_map(|line| (0_usize..3).map(move |at| body(named(line, at)))).collect();
    let options = places.iter().flat_map(|place| {
        params.iter().filter_map(|param| {
            let option = values.text(&param.key)?;
            let radios =
                body(body(named(body(named(*place, param.key.as_str())), param.key.as_str())).with(first_of::<RadioGroup<'static, String>>()));
            Some(body(named(body(radios.with(first_of::<Stack>())), ("under", option))))
        })
    });
    let places: Vec<egui::Id> = places.iter().copied().chain(options).chain(lines).collect();
    let control = |place: &egui::Id| {
        let row = named(*place, key);
        let shown = body(row);
        // A whole number stands in a row with its unit; a menu has no name of its own; a check box is the row.
        let number = named(row_body(shown.with(first_of::<Row>())), "field");
        [named(shown, "text"), named(shown, "field"), number, shown.with(first_of::<Select<'static, String>>()), row]
    };
    places.iter().flat_map(control).collect()
}

/// The scope of what the container `id` shows.
fn body(id: egui::Id) -> egui::Id {
    named(craft_ui::runtime::memory::sub(id, "body"), "child")
}

/// The scope of what the row `id` shows side by side, one deeper than in a stack.
fn row_body(id: egui::Id) -> egui::Id {
    named(body(id), "child")
}

/// The id of what is named `name` in the scope `id`, as craft-ui and egui make it: a name is hashed before it salts the id.
fn named(id: egui::Id, name: impl egui::AsIdSalt) -> egui::Id {
    id.with(egui::IdSalt::new(name))
}

/// What stands for the id of the first `C` in a scope that names none.
fn first_of<C: Component>() -> (TypeId, usize) {
    (TypeId::of::<C::StyleKey>(), 0)
}
