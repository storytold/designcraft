//! The Print dialog's window: the printer over a list of sections, each section's rows beside the list and the preview
//! under it, with Print, Done and Cancel at the foot. Its size doesn't depend on the section shown.

use std::any::TypeId;

use craft_behavior::{PartKey, keyed};
use craft_ui::patterns::form_dialogs::{DialogFields, FormDialog, Param, ParamKind, ParamRows, SectionList};
use craft_ui::runtime::env::Label;
use craft_ui::text::RangeAlert;
use craft_ui_panels::sections::{DialogRole, FooterButton};
use craft_ui_widgets::buttons::Button;
use craft_ui_widgets::choice::RadioGroup;
use craft_ui_widgets::contract::{Bind, Component, Entry, Gap, Props as _, Show as _, ShowContainer as _, TooltipSpec};
use craft_ui_widgets::form::{Field, FieldGroup};
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::list::ListRow;
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::runtime::focus::{self, FocusTarget, Initial};
use craft_ui_widgets::text::NumberField;
use egui::Ui;

use super::Clamped;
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
    /// The rows that replaced a number typed out of their range.
    pub(super) clamped: &'a [Clamped],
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
    /// The row that was left with a number out of its range, which holds the nearest one in it now.
    pub(super) out_of_range: Option<(String, RangeAlert)>,
    /// The rows of [`Shown::clamped`] whose control has the keyboard.
    pub(super) entered: Vec<String>,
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
            // The body also runs to be measured: only the last run counts, but a number out of range is told once.
            done = Done { out_of_range: done.out_of_range.take(), ..Done::default() };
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
                            if let Some(alert) = rows.out_of_range.take()
                                && let Some(key) = row_out_of_range(ui, rows.response.id, params, values, &alert)
                            {
                                done.out_of_range = Some((key, alert));
                            }
                            let has_keyboard = |key: &str| keyboard_in(ui, rows.response.id, params, values, key, egui::Memory::has_focus);
                            done.entered = shown.clamped.iter().map(|row| row.key.clone()).filter(|key| has_keyboard(key)).collect();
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
            let mut refresh = Button::new(text("Refresh")).enabled(!shown.searching).id_salt("refresh");
            if shown.searching {
                // With a reason it keeps the focus while the search it started runs, and the next Enter prints nothing.
                refresh = refresh.tooltip(TooltipSpec::new(text("Refresh")).disabled_text(text("Finding printers…")));
            }
            done.refresh |= refresh.show(ui).clicked();
            if craft_print::HAS_DRIVER_SETTINGS_DIALOG {
                done.setup |= Button::new(text("Setup…")).id_salt("setup").show(ui).clicked();
            }
        });
    });
}

/// The row among `params`, shown under `rows`, that raised `alert`, which doesn't name it: the one of its range. Among several,
/// it is one that holds the number kept, and among those the one the keyboard left in this pass or, on Enter or a click elsewhere, is still in. A
/// row with one open end, or with a unit that scales its numbers, isn't found: give the match those cases before you add one.
fn row_out_of_range(ui: &Ui, rows: egui::Id, params: &[Param], values: &DialogFields, alert: &RangeAlert) -> Option<String> {
    let ends = (Some(*alert.range.start()), Some(*alert.range.end()));
    let of_range = params.iter().filter(|param| match param.kind {
        ParamKind::Int { min, max, .. } => (min.map(|n| n as f64), max.map(|n| n as f64)) == ends,
        ParamKind::Number { min, max, .. } => (min, max) == ends,
        _ => false,
    });
    let likeness = |param: &&Param| {
        let [had, has] =
            [egui::Memory::had_focus_last_frame, egui::Memory::has_focus].map(|asked| keyboard_in(ui, rows, params, values, &param.key, asked));
        let kept = values.number(&param.key) == Some(alert.kept);
        (kept, had && !has, had || has)
    };
    // The first of equals.
    let row = of_range.rev().max_by_key(likeness)?;
    Some(row.key.clone())
}

/// Whether `asked` is true of the control of the row `key` or of the text in it, which has the keyboard in a number row.
fn keyboard_in(ui: &Ui, rows: egui::Id, params: &[Param], values: &DialogFields, key: &str, asked: fn(&egui::Memory, egui::Id) -> bool) -> bool {
    let text = |id| craft_ui::runtime::memory::sub(id, ("text", PartKey::new("text")));
    let ids = control_ids(rows, params, values, key);
    ui.memory(|memory| ids.into_iter().any(|id| asked(memory, id) || asked(memory, text(id))))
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
        // A whole number stands in a row with its unit; any other number and a menu have no name of their own; a check box is the
        // row, which comes last, as every row can be found.
        let number = named(row_body(shown.with(first_of::<Row>())), "field");
        let [other_number, menu] = [first_of::<NumberField<'static>>(), first_of::<Select<'static, String>>()].map(|first| shown.with(first));
        [named(shown, "text"), named(shown, "field"), number, other_number, menu, row]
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
