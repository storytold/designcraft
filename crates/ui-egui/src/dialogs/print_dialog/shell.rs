//! The Print dialog's window: the printer over a list of sections, each section's rows beside the list and the preview
//! under it, with Print, Done and Cancel at the foot. Its size doesn't depend on the section shown.

use craft_behavior::keyed;
use craft_ui::patterns::form_dialogs::{DialogFields, FormDialog, Param, ParamRows, SectionList};
use craft_ui::runtime::env::Label;
use craft_ui_panels::sections::{DialogRole, FooterButton};
use craft_ui_widgets::buttons::Button;
use craft_ui_widgets::contract::{Bind, Entry, Gap, Props as _, Show as _, ShowContainer as _};
use craft_ui_widgets::form::{Field, FieldGroup};
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::list::ListRow;
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::runtime::focus::{self, FocusTarget, Initial};
use egui::Ui;

use super::host::PRINT_NOW;
use crate::dialogs::framework::in_own_window;
use crate::i18n::tr;

/// The size the window opens at: what the widest section takes beside the list, and the list with the preview under it.
const SIZE: egui::Vec2 = egui::vec2(780.0, 680.0);

/// The least size it can be given. Narrower than the list and a section need, a menu takes the list's place.
const LEAST: egui::Vec2 = egui::vec2(420.0, 360.0);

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
        .shaped(move |dialog| in_own_window(dialog, own, true).overlay(|overlay| overlay.size(SIZE).min_size(LEAST)))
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
                                done.focused |= focus_row(ui, rows.response.id, params, key);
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
fn focus_row(ui: &Ui, rows: egui::Id, params: &[Param], key: &str) -> bool {
    let ctx = ui.ctx();
    control_ids(rows, params, key).into_iter().any(|id| ctx.read_response(id).is_some() && focus::request(ctx, FocusTarget::Id(id)))
}

/// The ids the control of the row `key` can have.
fn control_ids(rows: egui::Id, _params: &[Param], key: &str) -> Vec<egui::Id> {
    let row = rows.with(key);
    vec![row.with("text"), row.with("field"), row]
}
