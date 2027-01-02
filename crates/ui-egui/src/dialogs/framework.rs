//! The craft framework's dialog host. A dialog with a framework form (`form`) shows in the framework's own modal
//! `Dialog`: its title bar, its footer buttons in the platform's order, Enter for the accept button and the one-Escape
//! rule (Escape over a field's draft cancels the dialog with it, as in InDesign). The form edits the same `Dialog` draft
//! the native window did, and accepting or cancelling goes through the same `confirm` and `cancel`, so every command,
//! document change and undo step is the existing controller's.
//!
//! Ported dialogs register their form in [`form`]; dialogs without one keep the native window until they are ported.

use super::Dialog;
use crate::DesignApp;
use craft_ui_panels::dialog::ButtonPlace;
use craft_ui_widgets::runtime::focus::Initial;
use egui::Ui;

#[path = "simple_forms.rs"]
mod simple_forms;
#[path = "style_forms.rs"]
pub(crate) mod style_forms;

/// A dialog's framework form.
#[derive(Clone, Copy)]
pub(crate) struct Form {
    /// Draws the form over the draft. `Some(true)` when the form itself accepts (a double-clicked preset, Adjust Layout),
    /// `Some(false)` when it cancels; `None` otherwise.
    pub(crate) show: fn(&mut DesignApp, &mut Ui, &mut Dialog) -> Option<bool>,
    /// The width the dialog asks for, in points.
    pub(crate) width: f32,
    /// Extra footer buttons after accept and cancel: their labels (i18n keys) and the field each sets to `true` before
    /// accepting (Close Document's Don't Save sets `discard`).
    pub(crate) extra: &'static [(&'static str, &'static str)],
    /// Draws the footer's own content before the buttons over the draft (New Document's Preview and status line).
    pub(crate) footer: Option<fn(&mut DesignApp, &mut Ui, &mut Dialog)>,
    /// The dialog opens `width` wide, or as wide as the window lets a dialog be where that is narrower, instead of as
    /// wide as its content (New Document's presets fill what they are given).
    pub(crate) opens_at_width: bool,
    /// Where the buttons stand: the foot by default; `ButtonPlace::Body` for a form whose body keeps their cell with a
    /// `FooterSlot` (the Color Picker's column at the top right).
    pub(crate) button_place: ButtonPlace,
    /// Buttons after the extra ones that act and keep the dialog open: their labels (i18n keys) and the field each sets
    /// to `true` for the form to act on in its next pass (the Color Picker's Add CMYK Swatch).
    pub(crate) actions: &'static [(&'static str, &'static str)],
    /// What takes the keyboard focus when the dialog opens: the framework's default (the first text or number field)
    /// when `None`. `Initial::Keep` leaves it to the form's own widgets (the Color Picker focuses its hex digits).
    pub(crate) initial_focus: Option<Initial>,
    /// The dialog keeps its content size in a window of its own: a short message or a yes/no prompt, which has nothing
    /// that more room would show.
    pub(crate) fixed_size: bool,
    /// Escape keeps what was typed in the focused field: a dialog that asks before it drops changes must see them all.
    pub(crate) escape_keeps_typing: bool,
}

/// A form sets this field to an `action` to accept the dialog by itself, with no click. It counts only in a frame in
/// which the dialog isn't answered or closed, so Escape and Cancel go first.
pub(crate) const AUTO_ANSWER: &str = "autoAnswer";

impl Form {
    pub(crate) const fn new(show: fn(&mut DesignApp, &mut Ui, &mut Dialog) -> Option<bool>) -> Self {
        Form {
            show,
            width: 640.0,
            extra: &[],
            footer: None,
            opens_at_width: false,
            button_place: ButtonPlace::Foot,
            actions: &[],
            initial_focus: None,
            fixed_size: false,
            escape_keeps_typing: false,
        }
    }

    pub(crate) const fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub(crate) const fn extra(mut self, extra: &'static [(&'static str, &'static str)]) -> Self {
        self.extra = extra;
        self
    }

    pub(crate) const fn footer(mut self, footer: fn(&mut DesignApp, &mut Ui, &mut Dialog)) -> Self {
        self.footer = Some(footer);
        self
    }

    pub(crate) const fn opens_at_width(mut self) -> Self {
        self.opens_at_width = true;
        self
    }

    pub(crate) const fn initial_focus(mut self, initial: Initial) -> Self {
        self.initial_focus = Some(initial);
        self
    }

    pub(crate) const fn fixed_size(mut self) -> Self {
        self.fixed_size = true;
        self
    }

    pub(crate) const fn escape_keeps_typing(mut self) -> Self {
        self.escape_keeps_typing = true;
        self
    }
}

/// The captions of a section list, one row each, keyed by position.
struct SectionCaptions(Vec<String>);

impl craft_behavior::DisplayOrder<usize> for SectionCaptions {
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
impl craft_behavior::ItemSource<usize> for SectionCaptions {}

/// The section list of a dialog with pages (Paragraph and Character Style Options, Text Frame Options, the
/// Format Settings of Find/Change, Find/Replace Font's fonts): a navigation list named `label`, one row per section of
/// `sections` (id and caption in the interface language), with the row of `current` highlighted (the first row when
/// `current` is none of them), as tall as its rows (a body that scrolls around it scrolls it). The arrow keys move the
/// highlight. Returns the id of the section picked in this pass when it is another one.
pub(crate) fn section_list(ui: &mut Ui, id_salt: &str, label: String, sections: &[(&str, String)], current: &str) -> Option<String> {
    use craft_behavior::Selection;
    use craft_ui_widgets::contract::{Bind, Props as _, SelectMode, ShowCollection as _, Sizing};
    use craft_ui_widgets::list::{List, ListRow};

    let captions = SectionCaptions(sections.iter().map(|(_, caption)| caption.clone()).collect());
    let at = sections.iter().position(|(id, _)| *id == current).unwrap_or(0);
    let mut selected = Selection::single(at);
    let _ = List::<usize>::new(label)
        .id_salt(("dialog_section_list", id_salt.to_owned()))
        .select(SelectMode::Single)
        .arrows_select(true)
        .allow_empty(false)
        .header(false)
        .natural_height(true)
        .sizing(Sizing::FillWidth)
        .selection(Bind::bound(&mut selected))
        .show_items(ui, &captions, &mut |key, _| ListRow::new(captions.0.get(*key).cloned().unwrap_or_default()));
    // Only a row picked in this pass reports: a `current` the list doesn't have shows the first row without picking it.
    selected.items.first().filter(|picked| **picked != at).and_then(|picked| sections.get(*picked)).map(|(id, _)| (*id).to_owned())
}

/// The share of the window's width a framework dialog may take before its body scrolls (`Overlay::dialog`'s cap).
const DIALOG_WIDTH_SHARE: f32 = 0.8;

/// Whether the app's dialogs open in OS windows of their own: not while something can drive the window from outside,
/// a control channel (`--control`) or agents the person let in, whose `ui.click`, `ui.key` and `ui.screenshot` reach
/// the main window only.
pub(crate) fn own_windows(app: &DesignApp) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    let agents = app.agents().is_some_and(crate::agents::Agents::allowed);
    #[cfg(target_arch = "wasm32")]
    let agents = false;
    app.control_rx.is_none() && !agents
}

/// `dialog` in an OS window of its own when `own` ([`own_windows`]): a window that can leave the main window, where the
/// platform has such windows, and the dialog's layer inside the main window otherwise (the web build, a full-screen
/// window, a maximized one on Wayland). The window opens at the dialog's content size; a `resizable` one can then be
/// enlarged, never made smaller than that. Where the OS draws the window's title bar (macOS), that bar is the dialog's
/// title row; the layer, and a window without a system title bar, show the dialog's own.
pub(crate) fn in_own_window(dialog: craft_ui_panels::dialog::Dialog<'_>, own: bool, resizable: bool) -> craft_ui_panels::dialog::Dialog<'_> {
    use craft_ui::runtime::windows::WindowSpec;
    use craft_ui_widgets::contract::Pad;
    if !own {
        return dialog;
    }
    let dialog = if resizable { dialog.resizable(true) } else { dialog };
    // The framework leaves its title row out only for a mount with an explicit spec. `fills_os_window` also drops the
    // padding around the body, so the dialog's own padding is set again after it.
    dialog.viewport_with(WindowSpec::dialog()).fills_os_window().pad(Pad::Dialog)
}

/// The most a tall form's scrolling body takes of a dialog's height, so the form scrolls inside the dialog's window.
const BODY_HEIGHT: f32 = 440.0;

/// What a dialog's title, footer and padding take of the window's height.
const DIALOG_CHROME_HEIGHT: f32 = 150.0;

/// The most of the main window's height a dialog takes (craft-libs' dialog share), in the window or in its own.
const DIALOG_HEIGHT_SHARE: f32 = 0.9;

/// The height a tall form's body keeps before it scrolls: [`BODY_HEIGHT`], or what a small main window's dialog leaves
/// under its title and footer. The form scrolls in a `Stack` of its own, because the dialog's own body scroll takes no
/// wheel while the dialog is in an OS window of its own; the body stays shorter than that window, so its scroll is the
/// only one.
pub(crate) fn body_room(ui: &Ui) -> f32 {
    (main_window_rect(ui.ctx()).height() * DIALOG_HEIGHT_SHARE - DIALOG_CHROME_HEIGHT).clamp(120.0, BODY_HEIGHT)
}

/// The main window's content rect, which a dialog sizes itself against: a dialog in a window of its own is in another
/// viewport, whose content is the dialog itself.
pub(crate) fn main_window_rect(ctx: &egui::Context) -> egui::Rect {
    ctx.input_for(egui::ViewportId::ROOT, |input| input.content_rect())
}

/// Announces the dialog's status line once it changed (`announce_status`). Called from the dialog's body, so the
/// announcement goes to the live region of the window the dialog is in, which a screen reader follows while the dialog
/// has the focus. A measuring run of the body announces nothing, so the status waits for the run that is shown.
fn announce_status(app: &DesignApp, ui: &Ui, d: &mut Dialog) {
    if ui.is_sizing_pass() || craft_ui_widgets::runtime::measure::active(ui.ctx()) {
        return;
    }
    if std::mem::take(&mut d.announce_status)
        && let Some(raw) = d.fields.get("status").and_then(serde_json::Value::as_str)
        && !raw.is_empty()
    {
        let lang = &app.ui.language;
        // Find/Change's counts are stored as English text with the number filled in, which no catalog key matches.
        let text = if d.id == "findChange" { super::find_forms::find_change_announcement(lang, d) } else { crate::i18n::tr(lang, raw).to_string() };
        craft_ui_widgets::contract::announce(ui.ctx(), text, craft_ui_widgets::contract::Politeness::Polite);
    }
}

/// How many times a dialog has opened in this context, and the dialog the host showed last: its id and the pass.
#[derive(Clone, Default)]
struct Opening {
    count: u64,
    id: String,
    pass: Option<u64>,
}

fn opening_key() -> egui::Id {
    egui::Id::unique("designcraft-framework-dialog-opening")
}

/// The opening of dialog `id` the host shows in this pass. It counts one more when the dialog was not shown in the
/// pass before (it opened, or opened again), or another dialog was. The dialog's id takes it, so each opening starts
/// in the middle of the window: the framework keeps a dialog's placement under its id, and a dialog dragged by its
/// title, closed and opened again would otherwise come back where it was dragged.
pub(super) fn opening(ctx: &egui::Context, id: &str) -> u64 {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| {
        let held = data.get_temp_mut_or_default::<Opening>(opening_key());
        let shown_before = held.id == id && held.pass.is_some_and(|last| last == pass || last + 1 == pass);
        if !shown_before {
            held.count += 1;
            held.id = id.to_owned();
        }
        held.pass = Some(pass);
        held.count
    })
}

/// Forgets the dialog the host showed last, once it closed: the next dialog to show is a new opening, even in the next
/// pass and with the same id.
pub(super) fn closed(ctx: &egui::Context) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Opening>(opening_key()).pass = None);
}

/// The framework form of the dialog `id`, once that dialog is ported.
pub(crate) fn form(id: &str) -> Option<Form> {
    #[allow(clippy::match_single_binding)]
    match id {
        // Ported dialogs: one arm each, `"id" => Some(module::FORM),`.
        "alert" => Some(simple_forms::ALERT),
        "closeDocument" => Some(simple_forms::CLOSE_DOCUMENT),
        "deletePages" => Some(simple_forms::DELETE_PAGES),
        "bookOutsideFolder" => Some(simple_forms::BOOK_OUTSIDE_FOLDER),
        "idmlLoss" => Some(simple_forms::IDML_LOSS),
        "updateLink" => Some(simple_forms::UPDATE_LINK),
        crate::panels::preflight::REPLACE_DIALOG | crate::panels::preflight::REMOVE_DIALOG => Some(simple_forms::PREFLIGHT_EMBEDDED),
        super::link_forms::WARNING => Some(super::link_forms::LINK_WARNING),
        super::link_forms::OUTPUT => Some(super::link_forms::LINK_CHECK_OUTPUT),
        super::relink_forms::EXTENSION => Some(super::relink_forms::RELINK_EXTENSION),
        super::relink_forms::UNLINK_MISSING => Some(super::relink_forms::UNLINK_MISSING_FORM),
        "newWorkspace" => Some(simple_forms::NEW_WORKSPACE),
        "frameSize" => Some(simple_forms::FRAME_SIZE),
        "goToRow" => Some(simple_forms::GO_TO_ROW),
        "goToPage" => Some(simple_forms::GO_TO_PAGE),
        "insertPages" => Some(simple_forms::INSERT_PAGES),
        "applyParent" => Some(simple_forms::APPLY_PARENT),
        "pagesPanelOptions" => Some(simple_forms::PAGES_PANEL_OPTIONS),
        "newParent" => Some(simple_forms::NEW_PARENT),
        "parentOptions" => Some(simple_forms::PARENT_OPTIONS),
        "insertTable" => Some(super::table_forms::INSERT),
        "convertTextToTable" | "convertTableToText" => Some(super::table_forms::CONVERT),
        "createGuides" => Some(super::layout_forms::CREATE_GUIDES),
        "marginsAndColumns" => Some(super::layout_forms::MARGINS_AND_COLUMNS),
        "footnoteOptions" => Some(super::text_forms::FOOTNOTE_OPTIONS),
        "paragraphRules" => Some(super::text_forms::PARAGRAPH_RULES),
        "justification" => Some(super::text_forms::JUSTIFICATION),
        "hyphenation" => Some(super::text_forms::HYPHENATION),
        "insertXref" => Some(super::text_forms::INSERT_XREF),
        "paragraphLocal" => Some(super::paragraph_forms::PARAGRAPH_LOCAL),
        "textFrameOptions" => Some(super::frame_forms::TEXT_FRAME_OPTIONS),
        "fittingOptions" => Some(super::frame_forms::FITTING_OPTIONS),
        "polygonSettings" => Some(super::frame_forms::POLYGON_SETTINGS),
        "qrCode" => Some(super::frame_forms::QR_CODE),
        "layerOptions" => Some(super::frame_forms::LAYER_OPTIONS),
        "pdfExport" => Some(super::export_forms::PDF_EXPORT),
        "epubExport" => Some(super::export_forms::EPUB_EXPORT),
        "exportImages" => Some(super::export_forms::IMAGE_EXPORT),
        super::INTERACTIVE_PDF_EXPORT => Some(super::export_forms::INTERACTIVE_PDF_EXPORT),
        "printBooklet" => Some(super::export_forms::PRINT_BOOKLET),
        "colorSettings" => Some(super::document_forms::COLOR_SETTINGS),
        "assignProfiles" => Some(super::colormgmt_forms::ASSIGN_PROFILES),
        "imageColorSettings" => Some(super::colormgmt_forms::IMAGE_COLOR_SETTINGS),
        "profileAlert" => Some(super::colormgmt_forms::PROFILE_ALERT),
        "documentSetup" => Some(super::document_forms::DOCUMENT_SETUP),
        "adjustLayout" => Some(super::document_forms::ADJUST_LAYOUT),
        "fileInfo" => Some(super::document_forms::FILE_INFO),
        "findChange" => Some(super::find_forms::FIND_CHANGE),
        "findFont" => Some(super::find_forms::FIND_FONT),
        "userDictionary" => Some(super::find_forms::USER_DICTIONARY),
        "menus" => Some(super::import_forms::MENUS),
        "importOptions" => Some(super::import_forms::IMPORT_OPTIONS),
        "spreadsheetImportOptions" => Some(super::import_forms::SPREADSHEET_IMPORT_OPTIONS),
        "contactSheet" => Some(super::import_forms::CONTACT_SHEET),
        "pdfImport" => Some(super::import_forms::PDF_IMPORT),
        crate::effects_dialog::ID => Some(crate::effects_dialog::FORM),
        crate::object_style_dialog::ID => Some(crate::object_style_dialog::FORM),
        "cellOptions" => Some(super::cell_options_form::FORM),
        super::table_forms::TABLE_OPTIONS_ID => Some(super::table_forms::TABLE_OPTIONS),
        super::table_forms::INSERT_ROWS_ID | super::table_forms::INSERT_COLUMNS_ID => Some(super::table_forms::INSERT_TRACKS),
        super::table_sort_form::ID => Some(super::table_sort_form::FORM),
        "colorPicker" => Some(super::color_forms::COLOR_PICKER),
        "swatchOptions" => Some(super::color_forms::SWATCH_OPTIONS),
        "colorGroupOptions" => Some(super::color_forms::COLOR_GROUP_OPTIONS),
        "layerSettings" => Some(super::color_forms::LAYER_SETTINGS),
        "colorTheme" => Some(super::color_forms::COLOR_THEME),
        "paragraphStyleOptions" => Some(style_forms::PARAGRAPH_STYLE_OPTIONS),
        "characterStyleOptions" => Some(style_forms::CHARACTER_STYLE_OPTIONS),
        "deleteParagraphStyle" => Some(style_forms::DELETE_PARAGRAPH_STYLE),
        "deleteCharacterStyle" => Some(style_forms::DELETE_CHARACTER_STYLE),
        "cellStyleOptions" => Some(super::table_style_forms::CELL_STYLE_OPTIONS),
        "tableStyleOptions" => Some(super::table_style_forms::TABLE_STYLE_OPTIONS),
        "deleteCellStyle" => Some(super::table_style_forms::DELETE_CELL_STYLE),
        "deleteTableStyle" => Some(super::table_style_forms::DELETE_TABLE_STYLE),
        "deleteObjectStyle" => Some(style_forms::DELETE_OBJECT_STYLE),
        "loadStyles" => Some(style_forms::LOAD_STYLES),
        style_forms::GROUP_NAME_ID => Some(style_forms::STYLE_GROUP_NAME),
        style_forms::COPY_TO_GROUP_ID => Some(style_forms::COPY_TO_GROUP),
        style_forms::DELETE_GROUP_ID => Some(style_forms::DELETE_STYLE_GROUP),
        "ruby" => Some(style_forms::RUBY),
        super::trap_assign_form::ID => Some(super::trap_assign_form::FORM),
        super::trap_forms::OPTIONS_ID => Some(super::trap_forms::OPTIONS),
        super::trap_forms::DELETE_ID => Some(super::trap_forms::DELETE),
        super::trap_forms::LOAD_ID => Some(super::trap_forms::LOAD),
        super::STEP_AND_REPEAT => Some(super::special_forms::STEP_AND_REPEAT),
        super::CORNER_OPTIONS => Some(super::special_forms::CORNER_OPTIONS),
        super::TOC => Some(super::special_forms::TOC),
        id if super::command_form::is_generic(id) => Some(super::command_form::COMMAND_FORM),
        crate::package_dialog::ID => Some(crate::package_dialog::FORM),
        crate::export_batch_dialog::ID => Some(crate::export_batch_dialog::FORM),
        "newDocument" => Some(crate::new_document::FORM),
        crate::package_dialog::INSTRUCTIONS => Some(crate::package_dialog::INSTRUCTIONS_FORM),
        crate::preflight_profile_dialog::ID => Some(crate::preflight_profile_dialog::FORM),
        crate::preflight_options_dialog::ID => Some(crate::preflight_options_dialog::FORM),
        crate::book_preflight::ID => Some(crate::book_preflight::FORM),
        crate::preflight_output::ALERT => Some(crate::preflight_output::ALERT_FORM),
        crate::preflight_output::ROW_LIMIT => Some(crate::preflight_output::ROW_LIMIT_FORM),
        _ => None,
    }
}

/// Shows the active dialog in the framework's modal, in an OS window of its own where there are such windows, with
/// `form` as its body, then confirms or cancels it as the native window does. `enabled` is the enabled state of the
/// app's Ui the dialog belongs to: a disabled app takes no accept, cancel or edit through its dialog.
pub(crate) fn show(app: &mut DesignApp, ctx: &egui::Context, form: Form, enabled: bool) {
    use craft_ui_panels::dialog::Dialog as FrameworkDialog;
    use craft_ui_panels::sections::{DialogRole, FooterButton};
    use craft_ui_widgets::contract::{Bind, LeastWidth, Props as _, ShowContainer as _};
    use craft_ui_widgets::runtime::overlay::Backdrop;
    use std::cell::RefCell;

    let Some(d) = app.ui.dialog.clone() else { return };
    let dialog_id = d.id.clone();
    let title = super::dialog_title(app, &d);
    let (ok, cancel) = super::footer_labels(app, &d);
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).trim().to_owned();
    let mut buttons = vec![FooterButton::new(tr(&ok), DialogRole::Accept).enabled(enabled).stays_open(true)];
    if super::has_cancel(&d) {
        buttons.push(FooterButton::new(tr(cancel), DialogRole::Cancel).enabled(enabled));
    }
    for (label, _) in form.extra.iter().chain(form.actions) {
        buttons.push(FooterButton::new(tr(label), DialogRole::Other).enabled(enabled).stays_open(true));
    }
    let mut opened = true;
    let mut from_form = None;
    let opening = opening(ctx, &dialog_id);
    // The width the window lets a dialog take: a dialog that asks for more opens this wide, and a wide dialog's least
    // width gives way to it, so the footer's buttons stay in a small window.
    let room = main_window_rect(ctx).width() * DIALOG_WIDTH_SHARE;
    let tokens = craft_ui_widgets::runtime::env::Env::of_root(ctx).tokens.clone();
    // The dialog chrome's own least width is `LeastWidth::Dialog`, which a container cannot drop: in a window too narrow
    // for it, a smaller size role stands in, so the dialog, its footer buttons included, stays inside the window.
    let least = [LeastWidth::WideDialog, LeastWidth::Dialog, LeastWidth::Popup, LeastWidth::DialogButton]
        .into_iter()
        .filter(|least| form.width >= 700.0 || *least != LeastWidth::WideDialog)
        .find(|least| least.points(tokens.tokens()) <= room);
    // The body and the footer content both edit the app and the draft; the dialog runs them one after the other.
    let own = own_windows(app);
    let state = RefCell::new((app, d));
    let cell = &state;
    // The area only gives the dialog a parent: the framework mounts its own modal layer.
    let shown = egui::Area::new(egui::Id::unique(("framework_dialog_host", dialog_id.as_str()))).order(egui::Order::Foreground).show(ctx, |ui| {
        let dialog = FrameworkDialog::new(title)
            .id_salt(("framework_dialog", dialog_id.clone(), opening))
            .opened(Bind::bound(&mut opened))
            .enabled(enabled)
            // No dimmed backdrop: the page behind a dialog is what its settings and colours are judged against.
            .backdrop(Backdrop::None)
            // As the old app's dialogs: a dragged dialog may go past the window's edges, keeping its title strip inside.
            .drag_bounds(craft_ui::contract::overlay::DragBounds::TitleVisible)
            .closable(false)
            .outer_gesture(false)
            .close_on_enter(enabled)
            .escape_keeps_typing(form.escape_keeps_typing)
            .button_place(form.button_place)
            .buttons(buttons);
        let dialog = in_own_window(dialog, own, !form.fixed_size);
        let dialog = match least {
            Some(least) => dialog.least_width(least),
            None => dialog,
        };
        let dialog = match form.initial_focus {
            Some(initial) => dialog.initial_focus(initial),
            None => dialog,
        };
        let dialog = if form.opens_at_width {
            dialog.overlay(|overlay| overlay.min_width(craft_behavior::overlay::MinWidth::Points(form.width.min(room))))
        } else {
            dialog
        };
        let dialog = match form.footer {
            Some(footer) => dialog.footer(move |ui, _| {
                let mut held = cell.borrow_mut();
                let (app, d) = &mut *held;
                footer(app, ui, d);
            }),
            None => dialog,
        };
        dialog
            .show(ui, |ui, _| {
                let mut held = cell.borrow_mut();
                let (app, d) = &mut *held;
                announce_status(app, ui, d);
                // The body can run more than once in a pass (a measuring run), and only the run that saw the click reports it.
                from_form = (form.show)(app, ui, d).or(from_form);
            })
            .output
    });
    let (app, mut d) = state.into_inner();
    let out = shown.inner;
    let picked_after = out.picked.and_then(|picked| picked.checked_sub(if super::has_cancel(&d) { 2 } else { 1 }));
    let picked_extra = picked_after.filter(|at| *at < form.extra.len());
    if let Some((_, field)) = picked_extra.and_then(|at| form.extra.get(at)) {
        d.fields.insert((*field).into(), serde_json::json!(true));
    }
    // An action keeps the dialog open: the form acts on its field in the next pass.
    if let Some((_, field)) = picked_after.and_then(|at| at.checked_sub(form.extra.len())).and_then(|at| form.actions.get(at)) {
        d.fields.insert((*field).into(), serde_json::json!(true));
        ctx.request_repaint();
    }
    let auto = d.fields.remove(AUTO_ANSWER).filter(|_| out.picked.is_none() && out.closed.is_none());
    if let Some(action) = &auto {
        d.fields.insert("action".into(), action.clone());
    }
    app.ui.dialog = Some(d);
    let result = match (out.picked, from_form) {
        _ if !enabled => None,
        (_, Some(result)) => Some(result),
        (Some(0), _) => Some(true),
        (Some(_), _) if picked_extra.is_some() => Some(true),
        _ if out.closed.is_some() => Some(false),
        _ if auto.is_some() => Some(true),
        _ => None,
    };
    match result {
        Some(true) => {
            let _ = super::confirm(app);
        }
        Some(false) => super::cancel(app),
        None => {}
    }
    if app.ui.dialog.is_none() {
        closed(ctx);
    }
}

#[cfg(test)]
mod tests {
    use crate::DesignApp;
    use craft_host::target::Os;
    use std::cell::{Cell, RefCell};

    thread_local! {
        /// The child viewports whose passes ran in the frame, and the events the next child pass gets.
        static CHILDREN: RefCell<(Vec<egui::ViewportId>, Vec<egui::Event>)> = const { RefCell::new((Vec::new(), Vec::new())) };
        /// Whether the next child pass gets a press of the close box of its window's title bar.
        static CLOSE_BOX: Cell<bool> = const { Cell::new(false) };
        /// The texts the last child pass painted, and where.
        static PAINTED: RefCell<Vec<(String, egui::Pos2)>> = const { RefCell::new(Vec::new()) };
    }

    fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
            egui::Shape::Text(text) => out.push((text.galley.text().to_owned(), text.pos)),
            _ => {}
        }
    }

    /// The facts of every window, which each pass gets, as eframe gives them: the dialog's window `child`, once it opened,
    /// is the focused one, as the OS makes a window it opens.
    fn windows(child: Option<egui::ViewportId>) -> egui::ViewportIdMap<egui::ViewportInfo> {
        let main = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 1000.0));
        let mut all = egui::ViewportIdMap::default();
        all.insert(egui::ViewportId::ROOT, egui::ViewportInfo { inner_rect: Some(main), focused: Some(child.is_none()), ..Default::default() });
        if let Some(child) = child {
            let rect = egui::Rect::from_min_size(egui::pos2(200.0, 100.0), egui::vec2(900.0, 800.0));
            all.insert(child, egui::ViewportInfo { inner_rect: Some(rect), outer_rect: Some(rect), focused: Some(true), ..Default::default() });
        }
        all
    }

    /// Runs Paragraph Style Options in a context that embeds viewports or opens OS windows (`embed`), as eframe does on the
    /// web and on the desktop, with the windows of `os`. Returns whether the dialog ran in a window of its own, and whether
    /// it closed on Escape pressed in the window it is in or, with `close_box`, on the close box of its window.
    fn style_options(embed: bool, os: Os, close_box: bool) -> (bool, bool) {
        CHILDREN.with(|c| c.borrow_mut().0.clear());
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.ui.language = "en".to_owned();
        app.run("file.new", serde_json::json!({})).unwrap();
        app.run("style.paragraph.create", serde_json::json!({"name": "Body"})).unwrap();
        crate::dialogs::open_style_options(&mut app, true, "Body");
        let ctx = egui::Context::default();
        let shell = craft_host::target::ShellInfo::default().os(os);
        craft_ui_widgets::install(&ctx, craft_ui_widgets::InstallSpec::new(shell, std::sync::Arc::new(craft_window_sdk::system::SystemWindows)))
            .expect("the runtime is installed once");
        app.install_framework(&ctx);
        ctx.set_embed_viewports(embed);
        // A renderer like eframe's: each child viewport's pass runs inside its parent's, at a size of its own.
        egui::Context::set_immediate_viewport_renderer(|ctx, viewport| {
            let this = viewport.ids.this;
            let events = CHILDREN.with(|c| {
                let mut c = c.borrow_mut();
                c.0.push(this);
                std::mem::take(&mut c.1)
            });
            let rect = egui::Rect::from_min_size(egui::pos2(200.0, 100.0), egui::vec2(900.0, 800.0));
            let mut raw = egui::RawInput { viewport_id: this, screen_rect: Some(rect), max_texture_side: Some(8192), events, ..Default::default() };
            raw.viewports = windows(Some(this));
            if CLOSE_BOX.take()
                && let Some(window) = raw.viewports.get_mut(&this)
            {
                window.events.push(egui::ViewportEvent::Close);
            }
            let mut cb = viewport.viewport_ui_cb;
            let output = ctx.run_ui(raw, |ui| cb(ui));
            let mut painted = Vec::new();
            output.shapes.iter().for_each(|clipped| texts(&clipped.shape, &mut painted));
            PAINTED.set(painted);
            output.drop_without_applying_deltas();
        });
        let frame = |app: &mut DesignApp, time: f64, events: Vec<egui::Event>| {
            let mut raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 1000.0))),
                max_texture_side: Some(8192),
                time: Some(time),
                events,
                ..Default::default()
            };
            raw.viewports = windows(CHILDREN.with(|c| c.borrow().0.first().copied()));
            app.raw_input_hook(&ctx, &mut raw);
            ctx.run_ui(raw, |ui| {
                crate::theme::install_fonts(ui.ctx(), "en");
                crate::dialogs::show(app, ui.ctx());
            })
            .drop_without_applying_deltas();
        };
        for at in 1..8 {
            frame(&mut app, f64::from(at) * 0.05, Vec::new());
        }
        let own_window = CHILDREN.with(|c| !c.borrow().0.is_empty());
        CLOSE_BOX.set(close_box);
        // Escape goes to the window the dialog is in: its own, or the main window.
        let escape: Vec<egui::Event> = [true, false]
            .map(|pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE })
            .into();
        let main_window_keys = if close_box {
            Vec::new()
        } else if own_window {
            CHILDREN.with(|c| c.borrow_mut().1 = escape);
            Vec::new()
        } else {
            escape
        };
        frame(&mut app, 0.4, main_window_keys);
        for at in 9..14 {
            frame(&mut app, f64::from(at) * 0.05, Vec::new());
        }
        (own_window, app.ui.dialog.is_none())
    }

    #[test]
    fn a_dialog_opens_in_a_window_of_its_own_where_there_are_os_windows() {
        let os = craft_host::target::ShellInfo::default().os;
        let (own_window, closed) = style_options(false, os, false);
        assert!(own_window, "Paragraph Style Options runs in a child viewport");
        assert!(closed, "Escape in the dialog's own window cancels it");
        let (own_window, closed) = style_options(true, os, false);
        assert!(!own_window && closed, "where viewports are embedded, the dialog is in the main window and Escape there cancels it");
    }

    /// Where the OS draws the title bar (macOS), the dialog draws no title row of its own under it, its content keeps the
    /// dialog's padding, and the bar's close box cancels the dialog.
    #[test]
    fn a_dialog_under_a_system_title_bar_has_no_title_row_of_its_own() {
        // The title row, and the left edge of the rest.
        let drawn = || {
            let painted = PAINTED.take();
            let titled = painted.iter().any(|(text, _)| text == "Paragraph Style Options");
            let left = painted.iter().filter(|(text, _)| text != "Paragraph Style Options").map(|(_, at)| at.x).fold(f32::INFINITY, f32::min);
            (titled, left)
        };
        let (own_window, closed) = style_options(false, Os::Linux, true);
        assert!(own_window && closed, "the close box cancels the dialog");
        let (titled, left) = drawn();
        assert!(titled, "a window without a system title bar shows the dialog's title row");
        let (own_window, closed) = style_options(false, Os::Mac, true);
        assert!(own_window && closed, "the close box of the system's title bar cancels the dialog");
        let (mac_titled, mac_left) = drawn();
        assert!(!mac_titled, "the system's title bar is the only title row");
        assert!((mac_left - left).abs() < 1.0, "the content keeps its padding: {mac_left} and {left}");
    }
}
