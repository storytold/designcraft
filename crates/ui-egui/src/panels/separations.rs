//! Window › Output › Separations Preview: the plates the print PDF of the spread nearest the
//! view center puts on film, each ink's percentage under the pointer, one plate, the process
//! plates or all inks, and the areas over an ink limit or printing as rich black.

use craft_prepress::{Alternate, Ink, Process};
use designcraft_engine::separations::{Overlay, RICH_BLACK_START, Sheet};
use serde_json::json;

use crate::DesignApp;
use crate::i18n::tr;
use crate::separations::View;

/// A swatch for an ink's row.
fn ink_color(ink: &Ink) -> egui::Color32 {
    match ink {
        Ink::Process(Process::Cyan) => egui::Color32::from_rgb(0, 174, 239),
        Ink::Process(Process::Magenta) => egui::Color32::from_rgb(236, 0, 140),
        Ink::Process(Process::Yellow) => egui::Color32::from_rgb(255, 242, 0),
        Ink::Process(Process::Black) => egui::Color32::from_rgb(35, 31, 32),
        Ink::Spot(s) => {
            let rgb = match s.alternate {
                Alternate::Lab([l, a, b]) => designcraft_color::cms::lab::lab_to_srgb(designcraft_color::cms::Lab { l, a, b }),
                Alternate::Cmyk([c, m, y, k]) => designcraft_color::Color::Cmyk { c, m, y, k }.to_rgb(),
            };
            let [r, g, b] = rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
            egui::Color32::from_rgb(r, g, b)
        }
    }
}

/// A view button: it stays pressed (the accent fill) while its view is the current one. True when it was clicked.
fn view_button(ui: &mut egui::Ui, view: View, label: &str, on: bool, enabled: bool) -> bool {
    use craft_ui_widgets::buttons::ToggleButton;
    use craft_ui_widgets::contract::{Bind, Props as _, Show as _};

    let button = ToggleButton::new(label.to_owned(), Bind::given(on)).id_salt(("separations-mode", view.name())).enabled(enabled);
    button.show(ui).events.committed().is_some()
}

/// The View selector: the parameters of the view picked, when it isn't the one in effect.
fn view_selector(ui: &mut egui::Ui, lang: &str, current: View, enabled: bool) -> Option<serde_json::Value> {
    use craft_ui_widgets::contract::{Props as _, ShowContainer as _};
    use craft_ui_widgets::layout_components::Row;

    let mut run = None;
    Row::new().id_salt("separations_modes").wrap(true).show(ui, |ui, _| {
        for view in View::ALL {
            if view_button(ui, view, tr(lang, view.label()), view == current, enabled) && view != current {
                run = Some(json!({"view": view.name()}));
            }
        }
    });
    run
}

// SEPARATIONS_PLATE_ADAPTER_BEGIN
/// What a row of the plate list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum PlateRow {
    /// The process plates, without the spots.
    Process,
    All,
    /// The ink of this index.
    Plate(usize),
}

/// A plate action belongs to the real displayed sheet and document incarnation, not an ink ordinal
/// from a previous result. Keep the preview's intentional last-known-sheet display unchanged.
/// `Some` when it was clicked, with whether the command modifier (Cmd, elsewhere Ctrl) was held.
fn ink_plate_button(
    app: &DesignApp,
    ui: &mut egui::Ui,
    sheet: &std::sync::Arc<Sheet>,
    spread: usize,
    row: PlateRow,
    name: &str,
    selected: bool,
) -> Option<bool> {
    let owner = app.session.active().map(|st| (st.uid, st.identity_epoch, st.revision));
    let marks = |sep: &crate::separations::Separations| [sep.ink_limit, sep.rich_black].map(|v| v.map(f32::to_bits));
    let view = app.ui.separations.as_ref().map(|sep| (sep.plate.as_deref(), marks(sep)));
    let id = ui.make_persistent_id(("separations-plate", owner, spread, std::sync::Arc::as_ptr(sheet) as usize, row, name, selected, view));
    let enabled = app.session.active().is_some_and(|st| spread < st.doc.spreads.len()) && app.ui.separations.is_some();
    // A hidden plate's name reads muted.
    let muted = match (row, &app.ui.separations) {
        (PlateRow::Plate(i), Some(sep)) => sheet.shown(sep.plate.as_deref(), &sep.hidden).get(i) == Some(&false),
        _ => false,
    };
    // The composite action and a real spot ink named “All Inks” must not share an action name.
    let lang = &app.ui.language;
    let label = match row {
        PlateRow::Process => format!("{}: {name}", tr(lang, "Show process plates")),
        PlateRow::All => name.to_owned(),
        PlateRow::Plate(_) => format!("{}: {name}", tr(lang, "Plate")),
    };
    use craft_ui_widgets::contract::{Props as _, Show as _};
    let button = craft_ui_widgets::buttons::Button::new(label)
        .painted(name.to_owned())
        .id(id)
        .enabled(enabled)
        .selected(selected)
        .size(craft_theme::ControlSize::Sm)
        .variant(craft_ui_widgets::style::Variant::GHOST)
        .ink(if muted { craft_ui_widgets::style::TextInk::Muted } else { craft_ui_widgets::style::TextInk::Normal })
        .show(ui);
    button.clicked().then_some(button.mods.cmd)
}
// SEPARATIONS_PLATE_ADAPTER_END

/// A plate's eye: pressed while the plate is shown, an open eye then and a crossed-out one while
/// hidden, so the shape carries the state.
fn plate_eye(app: &DesignApp, ui: &mut egui::Ui, spread: usize, name: &str, shown: bool) -> Eye {
    use craft_behavior::IconId;
    use craft_ui_widgets::buttons::ToggleButton;
    use craft_ui_widgets::contract::{Bind, Props as _, Show as _};

    let lang = &app.ui.language;
    let owner = app.session.active().map(|st| (st.uid, st.identity_epoch));
    // Not keyed by the view, so the focus stays on the eye when its press changes the view.
    let id = ui.make_persistent_id(("separations-eye", owner, spread, name));
    let eye = ToggleButton::new(format!("{}: {name}", tr(lang, "Show plate")), Bind::given(shown))
        .id(id)
        .icon(IconId::new("eye_off"))
        .on_icon(IconId::new("eye"))
        .icon_only()
        .tooltip(tr(lang, "Show or hide this plate").to_owned())
        .show(ui);
    Eye {
        name: name.to_owned(),
        shown,
        rect: eye.response.rect.intersect(ui.clip_rect()),
        held: eye.response.is_pointer_button_down_on(),
        clicked: eye.events.committed().is_some(),
    }
}

/// A plate's eye as this frame drew it.
struct Eye {
    name: String,
    shown: bool,
    /// Its part in view, empty when the list is scrolled past it.
    rect: egui::Rect,
    /// The pointer went down on it and is still down, wherever it is now.
    held: bool,
    clicked: bool,
}

/// A press on an eye that may become a drag over others: every eye the pointer passes, the first included, takes the
/// state the first did not have.
pub(crate) struct EyeDrag {
    /// The document and spread it began on.
    owner: (u64, u64, usize),
    first: String,
    show: bool,
    /// The hidden plates at the press.
    hidden: Vec<String>,
    /// The eyes passed, once the pointer reached a second one.
    passed: Vec<String>,
    at: egui::Pos2,
}

/// Whether the segment from `a` to `b` touches `rect`.
fn passes(a: egui::Pos2, b: egui::Pos2, rect: egui::Rect) -> bool {
    let (mut from, mut to) = (0.0_f32, 1.0_f32);
    for (start, end, low, high) in [(a.x, b.x, rect.min.x, rect.max.x), (a.y, b.y, rect.min.y, rect.max.y)] {
        let run = end - start;
        if run == 0.0 {
            if start < low || start > high {
                return false;
            }
            continue;
        }
        let (enter, leave) = ((low - start) / run, (high - start) / run);
        from = from.max(enter.min(leave));
        to = to.min(enter.max(leave));
    }
    from <= to
}

impl EyeDrag {
    /// Moves the pointer to `to`; the hidden plates that follow when it passed another eye.
    fn drag_to(&mut self, to: egui::Pos2, eyes: &[Eye]) -> Option<Vec<String>> {
        let from = std::mem::replace(&mut self.at, to);
        let new: Vec<&Eye> = eyes
            .iter()
            .filter(|e| e.name != self.first && !self.passed.contains(&e.name) && e.rect.is_positive() && passes(from, to, e.rect))
            .collect();
        if new.is_empty() {
            return None;
        }
        if self.passed.is_empty() {
            self.passed.push(self.first.clone());
        }
        self.passed.extend(new.into_iter().map(|e| e.name.clone()));
        let mut hidden = self.hidden.clone();
        hidden.retain(|h| !self.passed.contains(h));
        if !self.show {
            hidden.extend(self.passed.iter().cloned());
        }
        Some(hidden)
    }
}

/// Follows the primary button's press on one of `eyes`: the command for what the pointer did this frame, and whether
/// the press is this drag's, so that no click on an eye counts beside it. A drag that passes a second eye sets every
/// eye it passes; one that passes none and is released on its first eye toggles that eye, however far it moved.
fn drag_eyes(app: &mut DesignApp, ui: &egui::Ui, sheet: &Sheet, spread: usize, eyes: &[Eye]) -> (Option<serde_json::Value>, bool) {
    let stored = app.canvas.separations.eye_drag.take();
    let Some(owner) = app.session.active().map(|st| (st.uid, st.identity_epoch, spread)) else { return (None, false) };
    let (pressed, down, released, origin, at) = ui.input(|i| {
        let p = &i.pointer;
        (p.primary_pressed(), p.primary_down(), p.primary_released(), p.press_origin(), p.interact_pos())
    });
    let held = eyes.iter().find(|e| down && e.held);
    let ends = released && !down;
    // A drag whose release came while the eyes were not drawn is over: it does not go on from there.
    let mut drag = stored.filter(|d| d.owner == owner && !pressed && (held.is_some() || ends));
    if drag.is_none()
        && let (Some(eye), Some(origin), Some(sep)) = (held, origin, &app.ui.separations)
    {
        let hidden = sep.hidden_on(sheet);
        drag = Some(EyeDrag { owner, first: eye.name.clone(), show: !eye.shown, hidden, passed: Vec::new(), at: origin });
    }
    let Some(mut drag) = drag else { return (None, false) };
    let mut run = at.and_then(|at| drag.drag_to(at, eyes)).map(|hidden| json!({"hide": hidden}));
    let mut dragging = !drag.passed.is_empty();
    if !dragging && ends && at.is_some_and(|at| eyes.iter().any(|e| e.name == drag.first && e.rect.contains(at))) {
        run = Some(json!({"toggle": drag.first}));
        dragging = true;
    }
    if held.is_some() {
        app.canvas.separations.eye_drag = Some(drag);
    }
    (run, dragging)
}

/// "3 areas over 300%" or "3 rich black areas" for what `overlay` marks. craft-prepress lists at most
/// [`craft_prepress::MAX_REGIONS`] areas, so that many reads as that many or more.
fn areas_text(lang: &str, overlay: Overlay, count: usize) -> String {
    let (key, percent) = match (overlay, count) {
        (Overlay::None, _) => return String::new(),
        (Overlay::InkLimit(limit), 0) => ("No areas over {limit}%", limit),
        (Overlay::InkLimit(limit), 1) => ("1 area over {limit}%", limit),
        (Overlay::InkLimit(limit), _) => ("{count} areas over {limit}%", limit),
        (Overlay::RichBlack(start), 0) => ("No rich black areas", start),
        (Overlay::RichBlack(start), 1) => ("1 rich black area", start),
        (Overlay::RichBlack(start), _) => ("{count} rich black areas", start),
    };
    let more = if count >= craft_prepress::MAX_REGIONS { "+" } else { "" };
    tr(lang, key).replace("{count}", &format!("{count}{more}")).replace("{limit}", &percent.to_string())
}

/// Whether this run only finds the panel's size: the dock runs the body more than once a frame. Such a run has no pressed
/// eye and other places for the rows, so what outlasts the frame belongs to the run that is drawn.
fn measuring(ui: &egui::Ui) -> bool {
    ui.is_sizing_pass() || craft_ui_widgets::runtime::measure::active(ui.ctx())
}

/// A caption under the controls. A `live` one is announced when it changes away from the focus.
fn note(ui: &mut egui::Ui, text: String, live: bool) {
    use craft_ui_widgets::contract::{Props as _, Show as _, Sizing};
    use craft_ui_widgets::display::{Shade, Text};

    let shown = Text::new(text).role(craft_ui_widgets::style::TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
    if live && !measuring(ui) {
        ui.ctx().accesskit_node_builder(shown.id, |b| b.set_live(egui::accesskit::Live::Polite));
    }
}

/// What the percentage field of a marking view did.
enum Entered {
    Percent(f64),
    /// A number outside the field's range, which changes nothing.
    Refused(String),
}

/// The percentage field of the view that marks areas.
fn mark_field(ui: &mut egui::Ui, lang: &str, overlay: Overlay) -> Option<Entered> {
    use craft_ui_widgets::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
    use craft_ui_widgets::form::Field;
    use craft_ui_widgets::text::NumberField;

    let (salt, label, value, range) = match overlay {
        Overlay::None => return None,
        Overlay::InkLimit(limit) => ("separations_ink_limit", tr(lang, "Ink Limit"), limit, 0.0..=400.0),
        Overlay::RichBlack(start) => ("separations_rich_black", tr(lang, "Black from"), start, RICH_BLACK_START),
    };
    let mut entered = None;
    Field::new(label.to_owned()).id_salt((salt, "field")).sizing(Sizing::Content).show(ui, |ui, _| {
        let out = NumberField::new(label.to_owned(), Bind::given(Some(f64::from(value))))
            .id_salt(salt)
            .unit("%".to_owned())
            .range(range.clone())
            .step(1.0)
            .show(ui);
        if matches!(overlay, Overlay::RichBlack(_)) && out.out_of_range.is_some() {
            let range = tr(lang, "{low} to {high}").replace("{low}", &range.start().to_string()).replace("{high}", &range.end().to_string());
            entered = Some(Entered::Refused(format!("{label}: {range}")));
        } else if let Some(value) = out.edit.events.committed().copied().flatten().filter(|v| v.is_finite()) {
            entered = Some(Entered::Percent(value));
        }
    });
    entered
}

/// The panel's top: the View selector, the view's field with its legend and how many areas it marks. True when a
/// choice ran, which ends the frame's panel.
fn show_view(app: &mut DesignApp, ui: &mut egui::Ui, spread: Option<usize>) -> bool {
    use craft_ui_widgets::contract::{Props as _, ShowContainer as _};
    use craft_ui_widgets::layout_components::Stack;

    let lang = app.ui.language.clone();
    let (view, enabled) = (View::of(&app.ui), app.session.active().is_some());
    let overlay = app.ui.separations.as_ref().map_or(Overlay::None, crate::separations::Separations::overlay);
    let areas = spread.and_then(|si| app.canvas.separations.areas(si, overlay));
    let none_shown = app
        .ui
        .separations
        .as_ref()
        .zip(spread.and_then(|si| app.canvas.separations.sheet(si)))
        .is_some_and(|(sep, sheet)| sheet.as_ref().is_ok_and(|sheet| !sheet.plates.inks.is_empty() && sep.shown(sheet).is_empty()));
    let mut run: Option<serde_json::Value> = None;
    let mut refused = None;
    Stack::new().id_salt("separations").fill_width().show(ui, |ui, _| {
        run = view_selector(ui, &lang, view, enabled);
        let key = if matches!(overlay, Overlay::RichBlack(_)) { "richBlack" } else { "inkLimit" };
        match mark_field(ui, &lang, overlay) {
            Some(Entered::Percent(value)) => run = Some(json!({key: value})),
            Some(Entered::Refused(why)) => refused = Some(why),
            None => {}
        }
        let legend = match overlay {
            Overlay::None => None,
            Overlay::InkLimit(_) => Some("Over the limit: light red is a little over, dark red is far over"),
            Overlay::RichBlack(_) => Some("Blue areas print as rich black"),
        };
        if let Some(legend) = legend {
            note(ui, tr(&lang, legend).to_owned(), false);
        }
        if let Some(count) = areas {
            note(ui, areas_text(&lang, overlay, count), true);
        }
        if none_shown {
            note(ui, tr(&lang, "No plates shown").to_owned(), true);
        }
    });
    if let Some(why) = refused {
        app.status_announced(why);
    }
    let Some(p) = run else { return false };
    if let Err(e) = app.run("view.separations", p) {
        app.status_error("Separations Preview", e);
    }
    true
}

/// The swatches of a row: one square, or the four process inks as one icon.
fn paint_swatches(painter: &egui::Painter, rect: egui::Rect, colors: &[egui::Color32]) {
    let icon = egui::Rect::from_center_size(rect.center(), egui::vec2(12.0, 12.0));
    match colors {
        [color] => {
            painter.rect_filled(icon, 1.0, *color);
        }
        _ => {
            let corners = [icon.left_top(), icon.center_top(), icon.left_center(), icon.center()];
            for (corner, color) in corners.into_iter().zip(colors) {
                painter.rect_filled(egui::Rect::from_min_size(corner, egui::vec2(6.0, 6.0)), 0.0, *color);
            }
        }
    }
}

/// The panel on the framework: the View selector with its view's controls, and a row for each plate (its eye, its
/// swatch, its button and the percentage under the pointer).
fn show_framework(app: &mut DesignApp, ui: &mut egui::Ui) {
    use craft_ui_widgets::contract::{Props as _, ShowContainer as _};
    use craft_ui_widgets::layout_components::Stack;

    let spread = match crate::canvas::current_spread(app) {
        Some(designcraft_doc::SpreadRef::Doc(si)) => Some(si),
        _ => None,
    };
    if show_view(app, ui, spread) {
        return;
    }
    let lang = app.ui.language.clone();
    let on = app.ui.separations.is_some();
    if on && let Some(si) = spread {
        let waits = match app.canvas.separations.sheet(si) {
            None => Some(("separations_wait", tr(&lang, "Separating…").to_owned())),
            Some(Err(e)) => Some(("separations_error", e.clone())),
            Some(Ok(_)) => None,
        };
        match waits {
            Some((salt, text)) => {
                Stack::new().id_salt(salt).fill_width().show(ui, |ui, _| note(ui, text.clone(), false));
            }
            None => show_plates(app, ui, si),
        }
    }
    let foot = if on {
        "Trapping, emulsion, printer's marks and screens are not shown. Check them with a proof."
    } else {
        "Shows the plates the exported PDF prints."
    };
    Stack::new().id_salt("separations_foot").fill_width().show(ui, |ui, _| note(ui, tr(&lang, foot).to_owned(), false));
}

/// The plate list of spread `si`: the process plates, all inks and each plate.
fn show_plates(app: &mut DesignApp, ui: &mut egui::Ui, si: usize) {
    use craft_ui_widgets::contract::{Props as _, Show as _, ShowContainer as _};
    use craft_ui_widgets::display::{Divider, Picture, Shade, Text};
    use craft_ui_widgets::layout_components::{Row, Stack};
    use craft_ui_widgets::list::ThumbAspect;
    use craft_ui_widgets::style::TypeRole;

    let lang = app.ui.language.clone();
    let Some(sep) = app.ui.separations.clone() else { return };
    let Some(Ok(sheet)) = app.canvas.separations.sheet(si) else { return };
    let sheet = sheet.clone();
    // Each ink's percentage under the pointer.
    let k = f64::from(sheet.plates.dpi) / 72.0;
    let coverage = app.canvas.separations.pointer.filter(|(psi, _)| *psi == si).and_then(|(_, p)| {
        let (x, y) = ((p.x - sheet.area.x0) * k, (p.y - sheet.area.y0) * k);
        (x >= 0.0 && y >= 0.0).then(|| sheet.plates.coverage_at(x as u32, y as u32, &[])).flatten()
    });
    let pct = |v: Option<f32>| v.map_or_else(String::new, |v| format!("{v:.0}%"));
    let shown = sheet.shown(sep.plate.as_deref(), &sep.hidden);
    let app_ref: &DesignApp = app;
    // A plate row: its eye (`Some(shown)`; the CMYK and All Inks rows have none), swatches, button and the percentage
    // under the pointer, muted while the plate is hidden. Returns the eye, and the button's click with its modifier.
    let draw = |ui: &mut egui::Ui, row: PlateRow, eye: Option<bool>, selected: bool, colors: &[egui::Color32], name: &str, value: String| {
        let (mut drawn, mut clicked) = (None, None);
        let shade = if eye == Some(false) { Shade::Muted } else { Shade::Normal };
        Row::new().id_salt(("separations_row", row)).fill_width().show(ui, |ui, _| {
            if let Some(on) = eye {
                drawn = Some(plate_eye(app_ref, ui, si, name, on));
            }
            let colors = colors.to_vec();
            Picture::painter("", ThumbAspect::SQUARE, move |cx, rect| paint_swatches(&cx.painter, rect, &colors))
                .id_salt(("separations_swatch", row))
                .show(ui);
            clicked = ink_plate_button(app_ref, ui, &sheet, si, row, name, selected);
            Text::new(value.clone()).role(TypeRole::Caption).shade(shade).show(ui);
        });
        (drawn, clicked)
    };
    let mut pick: Option<serde_json::Value> = None;
    let mut eyes = Vec::new();
    Stack::new().id_salt("separations_plates").fill_width().show(ui, |ui, _| {
        Divider::horizontal().show(ui);
        // Without a spot the process plates are all the plates.
        if sheet.plates.inks.spots().next().is_some() {
            let process = sep.plate.is_none() && sheet.plates.inks.iter().zip(&shown).all(|((_, ink), on)| *on != ink.is_spot());
            let colors: Vec<_> = Process::ALL.into_iter().map(|p| ink_color(&Ink::Process(p))).collect();
            if draw(ui, PlateRow::Process, None, process, &colors, "CMYK", String::new()).1.is_some() {
                pick = Some(json!({"process": true}));
            }
        }
        let all = sep.plate.is_none() && shown.iter().all(|on| *on);
        if draw(ui, PlateRow::All, None, all, &[], tr(&lang, "All Inks"), pct(coverage.as_ref().map(|c| c.total))).1.is_some() {
            pick = Some(json!({"plate": "all"}));
        }
        for (id, ink) in sheet.plates.inks.iter() {
            let selected = sep.plate.as_deref().and_then(|n| sheet.named(n)) == Some(id);
            let on = shown.get(id.index()).copied().unwrap_or(true);
            let value = pct(coverage.as_ref().and_then(|c| c.inks.get(id.index()).copied()));
            let (eye, clicked) = draw(ui, PlateRow::Plate(id.index()), Some(on), selected, &[ink_color(ink)], ink.name(), value);
            // With the modifier the plate stays alone and no plate stays hidden behind it; a plain second click shows
            // every ink again.
            match clicked {
                Some(true) => pick = Some(json!({"plate": ink.name(), "hide": []})),
                Some(false) => pick = Some(json!({"plate": if selected { "all" } else { ink.name() }})),
                None => {}
            }
            eyes.extend(eye);
        }
        for name in &sheet.plates.unseparated {
            note(ui, format!("{name} ({})", tr(&lang, "not separated")), false);
        }
    });
    if measuring(ui) {
        return;
    }
    let (run, dragging) = drag_eyes(app, ui, &sheet, si, &eyes);
    if dragging {
        pick = run;
    } else if let Some(eye) = eyes.iter().find(|e| e.clicked) {
        pick = Some(json!({"toggle": eye.name}));
    }
    if let Some(p) = pick
        && let Err(e) = app.run("view.separations", p)
    {
        app.status_error("Separations Preview", e);
    }
}

const SINGLE_BLACK: &str = "singlePlatesInBlack";
const TRAPS: &str = "traps";

/// The panel menu's rows, by label. Each carries parameters, which tells it from Quick Apply's pick of the same
/// command on the framework's board (`DesignApp::run_fired`).
fn menu_commands() -> [(&'static str, craft_keymap::CommandRef); 5] {
    use craft_keymap::CommandRef;
    let view = |params: serde_json::Value| CommandRef::with_params("view.separations", params);
    [
        ("Show Single Plates In Black", view(json!({SINGLE_BLACK: "toggle"}))),
        ("Show Traps", view(json!({TRAPS: "toggle"}))),
        ("Show All Plates", view(json!({"plate": "all"}))),
        ("Hide All Plates", view(json!({"hide": "all"}))),
        ("Ink Manager…", CommandRef::with_params("app.inkManager", json!({"panel": "separations"}))),
    ]
}

/// The panel menu's rows; Show All Plates shows the key of `view.separationsAll`, which does the same.
pub fn menu_rows(app: &DesignApp) -> Vec<craft_ui_widgets::menu::PanelRow> {
    use craft_ui_widgets::menu::PanelRow;
    let [single, traps, all, none, inks] = menu_commands().map(|(_, command)| command);
    let all = match crate::menus::shortcut_label(app, "view.separationsAll", &serde_json::Value::Null) {
        Some(keys) => PanelRow::Shortcut(all, keys.into()),
        None => PanelRow::Command(all),
    };
    vec![
        PanelRow::Command(single),
        PanelRow::Command(traps),
        PanelRow::Separator,
        all,
        PanelRow::Command(none),
        PanelRow::Separator,
        PanelRow::Command(inks),
    ]
}

/// The definitions of the panel menu's commands for the board, labelled in `lang`; the app runs them.
pub fn menu_defs(lang: &str) -> Vec<craft_keymap::CommandDef> {
    use craft_keymap::{CommandDef, CommandKind, Dispatch, Scope};
    let def = |(label, command): (&str, craft_keymap::CommandRef)| {
        let kind =
            if [SINGLE_BLACK, TRAPS].iter().any(|key| command.params.get(*key).is_some()) { CommandKind::Toggle } else { CommandKind::Command };
        CommandDef::new(command, tr(lang, label), Scope::app()).with_kind(kind).with_dispatch(Dispatch::App)
    };
    menu_commands().map(def).into()
}

/// What the panel menu's rows depend on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuState {
    document: bool,
    on: bool,
    single_black: bool,
    traps: bool,
    /// Why Show Traps can't be turned on, in the interface language.
    no_traps: Option<&'static str>,
}

impl MenuState {
    pub fn of(app: &DesignApp) -> Self {
        MenuState {
            document: app.session.active().is_some(),
            on: app.ui.separations.is_some(),
            single_black: app.ui.separations_single_black,
            traps: app.ui.separations.as_ref().is_some_and(|sep| sep.traps),
            no_traps: (!designcraft_engine::trapping::AVAILABLE).then(|| tr(&app.ui.language, crate::separations::NO_TRAPS)),
        }
    }

    /// Puts the rows' checks and enabled states on the board: showing and hiding plates needs the preview on.
    pub fn set(self, states: &mut craft_ui_widgets::runtime::commands::CommandStates) {
        use craft_ui_widgets::runtime::commands::CommandState;
        let [single, traps, all, none, inks] = menu_commands().map(|(_, command)| command);
        states.set(single, CommandState::new().enabled(self.document).checked(self.single_black));
        let show = CommandState::new().enabled(self.document && self.no_traps.is_none()).checked(self.traps);
        states.set(traps, self.no_traps.into_iter().fold(show, |state, why| state.hint(why)));
        for command in [all, none] {
            states.set(command, CommandState::new().enabled(self.document && self.on));
        }
        states.set(inks, CommandState::new().enabled(self.document));
    }
}

pub fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    show_framework(app, ui);
    // Room under the last row, so the panel does not end at the window's edge.
    ui.add_space(8.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers, PointerButton};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use serde_json::Value;

    struct State {
        app: DesignApp,
        requests: Vec<Value>,
    }

    fn harness(language: &str) -> Harness<'static, State> {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.ui.language = language.to_owned();
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, language);
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(420.0, 140.0)).build_ui_state(
            |ui, state: &mut State| {
                let lang = state.app.ui.language.clone();
                if let Some(params) = view_selector(ui, &lang, View::of(&state.app.ui), true) {
                    state.requests.push(params.clone());
                    state.app.run("view.separations", params).unwrap();
                }
            },
            State { app, requests: Vec::new() },
        );
        h.input_mut().max_texture_side = Some(8192);
        steps(&mut h, 3);
        h
    }

    fn steps(h: &mut Harness<'_, State>, count: usize) {
        for _ in 0..count {
            let mut raw = std::mem::take(h.input_mut());
            let ctx = h.ctx.clone();
            h.state_mut().app.raw_input_hook(&ctx, &mut raw);
            *h.input_mut() = raw;
            h.step();
        }
    }

    fn event(h: &mut Harness<'_, State>, event: Event) {
        h.input_mut().events.push(event);
        steps(h, 1);
    }

    fn key(h: &mut Harness<'_, State>, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
        }
        steps(h, 2);
    }

    fn button_rect(h: &Harness<'_, State>, label: &str) -> egui::Rect {
        let name = tr(&h.state().app.ui.language, label);
        let buttons: Vec<_> = h.query_all_by(|node| node.role() == egui::accesskit::Role::Button && node.label().as_deref() == Some(name)).collect();
        assert_eq!(buttons.len(), 1, "the translated bare mode name identifies one actual Button");
        buttons[0].rect()
    }

    fn assert_focused(h: &Harness<'_, State>, label: &str) {
        let name = tr(&h.state().app.ui.language, label);
        assert!(h.get_by(|node| node.role() == egui::accesskit::Role::Button && node.label().as_deref() == Some(name)).is_focused());
    }

    fn click(h: &mut Harness<'_, State>, label: &str) {
        let pos = button_rect(h, label).center();
        event(h, Event::PointerMoved(pos));
        for pressed in [true, false] {
            event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        }
        steps(h, 2);
    }

    fn assert_requests(h: &Harness<'_, State>, views: &[&str]) {
        let expected: Vec<Value> = views.iter().map(|view| json!({ "view": view })).collect();
        assert_eq!(h.state().requests, expected, "one request per actual view change, with no selected-view or empty-pass replay");
    }

    #[test]
    fn installed_mode_pointer_sequence_preserves_view_only_state_and_ignores_repeated_picks() {
        let mut h = harness("hu");
        let doc = serde_json::to_value(h.state().app.session.active().unwrap().doc.as_ref()).unwrap();
        let undo = h.state().app.session.active().unwrap().history.undo.len();
        let journal = h.state().app.session.journal.len();
        assert_eq!(h.query_all_by(|node| node.role() == egui::accesskit::Role::Button).count(), View::ALL.len());
        assert!(h.state().app.ui.separations.is_none());
        click(&mut h, "Off");
        assert!(h.state().requests.is_empty());
        click(&mut h, "Separations");
        assert_eq!(h.state().app.ui.separations, Some(crate::separations::Separations::default()));
        click(&mut h, "Separations");
        assert_eq!(h.state().requests.len(), 1);
        click(&mut h, "Ink Limit");
        let marks = |h: &Harness<'_, State>| h.state().app.ui.separations.as_ref().map(|sep| (sep.ink_limit.is_some(), sep.rich_black.is_some()));
        assert_eq!(marks(&h), Some((true, false)));
        click(&mut h, "Ink Limit");
        assert_eq!(h.state().requests.len(), 2);
        click(&mut h, "Rich Black");
        assert_eq!(marks(&h), Some((false, true)));
        click(&mut h, "Overprint Preview");
        assert!(marks(&h).is_none() && h.state().app.ui.overprint_preview, "no plates under Overprint Preview");
        click(&mut h, "Off");
        assert!(marks(&h).is_none() && !h.state().app.ui.overprint_preview);
        steps(&mut h, 4);
        assert_requests(&h, &["separations", "inkLimit", "richBlack", "overprint", "off"]);
        assert_eq!(serde_json::to_value(h.state().app.session.active().unwrap().doc.as_ref()).unwrap(), doc, "view modes never mutate the document");
        assert_eq!(h.state().app.session.active().unwrap().history.undo.len(), undo);
        assert_eq!(h.state().app.session.journal.len(), journal, "UI-only view commands do not enter the engine journal");
    }

    #[test]
    fn installed_mode_tab_space_enter_sequence_changes_modes_without_document_history() {
        let mut h = harness("");
        let doc = serde_json::to_value(h.state().app.session.active().unwrap().doc.as_ref()).unwrap();
        let undo = h.state().app.session.active().unwrap().history.undo.len();
        key(&mut h, Key::Tab, Modifiers::NONE);
        assert_focused(&h, "Off");
        key(&mut h, Key::Space, Modifiers::NONE);
        assert!(h.state().requests.is_empty(), "Space on the selected Off action does not send a command");
        key(&mut h, Key::Tab, Modifiers::NONE);
        assert_focused(&h, "Separations");
        key(&mut h, Key::Space, Modifiers::NONE);
        assert_eq!(h.state().app.ui.separations.as_ref().unwrap().ink_limit, None);
        key(&mut h, Key::Space, Modifiers::NONE);
        assert_eq!(h.state().requests.len(), 1);
        key(&mut h, Key::Tab, Modifiers::NONE);
        assert_focused(&h, "Ink Limit");
        key(&mut h, Key::Enter, Modifiers::NONE);
        assert_eq!(h.state().app.ui.separations.as_ref().unwrap().ink_limit, Some(300.0));
        key(&mut h, Key::Enter, Modifiers::NONE);
        assert_eq!(h.state().requests.len(), 2);
        key(&mut h, Key::Tab, Modifiers::SHIFT);
        key(&mut h, Key::Tab, Modifiers::SHIFT);
        assert_focused(&h, "Off");
        key(&mut h, Key::Enter, Modifiers::NONE);
        assert!(h.state().app.ui.separations.is_none());
        steps(&mut h, 4);
        assert_requests(&h, &["separations", "inkLimit", "off"]);
        assert_eq!(serde_json::to_value(h.state().app.session.active().unwrap().doc.as_ref()).unwrap(), doc);
        assert_eq!(h.state().app.session.active().unwrap().history.undo.len(), undo);
    }
}

// SEPARATIONS_PLATE_TESTS_BEGIN
#[cfg(test)]
mod plate_action_tests {
    use super::*;
    use designcraft_doc::{Document, Selection};
    use egui::{Event, Key, Modifiers, PointerButton};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use serde_json::Value;
    use std::sync::Arc;
    type History = Vec<(String, Arc<Document>, Selection)>;
    struct Quiet {
        document: Arc<Document>,
        saved: Arc<Document>,
        undo: History,
        redo: History,
        revision: u64,
        saved_revision: u64,
        epoch: u64,
        uid: u64,
        dirty: bool,
        selection: Selection,
        limit: usize,
        journal: Vec<(String, Value)>,
    }
    fn quiet(app: &DesignApp) -> Quiet {
        let st = app.session.active().unwrap();
        let history = |entries: &[designcraft_engine::HistoryEntry]| -> History {
            entries.iter().map(|entry| (entry.label.clone(), entry.doc.clone(), entry.selection.clone())).collect()
        };
        Quiet {
            document: st.doc.clone(),
            saved: st.saved_doc.clone(),
            undo: history(&st.history.undo),
            redo: history(&st.history.redo),
            revision: st.revision,
            saved_revision: st.saved_revision,
            epoch: st.identity_epoch,
            uid: st.uid,
            dirty: st.is_dirty(),
            selection: st.selection.clone(),
            limit: st.history.limit,
            journal: app.session.journal.clone(),
        }
    }
    fn assert_quiet(app: &DesignApp, before: &Quiet) {
        let now = quiet(app);
        assert!(Arc::ptr_eq(&now.document, &before.document));
        assert_eq!(now.document.as_ref(), before.document.as_ref());
        assert!(Arc::ptr_eq(&now.saved, &before.saved));
        assert_eq!(now.undo, before.undo);
        assert_eq!(now.redo, before.redo);
        assert_eq!(
            (now.revision, now.saved_revision, now.epoch, now.uid, now.dirty, now.limit),
            (before.revision, before.saved_revision, before.epoch, before.uid, before.dirty, before.limit)
        );
        assert_eq!(now.selection, before.selection);
        assert_eq!(now.journal, before.journal);
    }
    fn harness(app: DesignApp) -> Harness<'static, DesignApp> {
        harness_sized(app, egui::vec2(680.0, 780.0))
    }
    fn harness_sized(mut app: DesignApp, size: egui::Vec2) -> Harness<'static, DesignApp> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(size).build_ui_state(
            move |ui, app: &mut DesignApp| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                let _ = craft_ui_widgets::runtime::inspect::record(ui, egui::Id::NULL.with("separations_plate_test_region"), |ui| show(app, ui));
            },
            app,
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 3);
        h
    }
    fn frame(h: &mut Harness<'_, DesignApp>, event: Option<Event>) {
        let mut raw = std::mem::take(h.input_mut());
        if let Some(event) = event {
            raw.events.push(event);
        }
        let ctx = h.ctx.clone();
        h.state_mut().raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    fn idle(h: &mut Harness<'_, DesignApp>, count: usize) {
        for _ in 0..count {
            frame(h, None);
        }
    }
    fn key_event(h: &mut Harness<'_, DesignApp>, key: Key, pressed: bool) {
        frame(h, Some(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }));
    }
    fn key(h: &mut Harness<'_, DesignApp>, key: Key) {
        key_event(h, key, true);
        key_event(h, key, false);
        idle(h, 2);
    }
    fn pointer(h: &mut Harness<'_, DesignApp>, pos: egui::Pos2, pressed: bool) {
        frame(h, Some(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }));
    }
    fn click_at(h: &mut Harness<'_, DesignApp>, pos: egui::Pos2) {
        frame(h, Some(Event::PointerMoved(pos)));
        pointer(h, pos, true);
        pointer(h, pos, false);
        idle(h, 2);
    }
    fn click(h: &mut Harness<'_, DesignApp>, role: egui::accesskit::Role, label: &str) {
        let pos = h.get_by_role_and_label(role, label).rect().center();
        click_at(h, pos);
    }
    fn tab_to(h: &mut Harness<'_, DesignApp>, role: egui::accesskit::Role, label: &str) {
        let stops = h
            .query_all_by(|n| {
                matches!(
                    n.role(),
                    egui::accesskit::Role::Button
                        | egui::accesskit::Role::ComboBox
                        | egui::accesskit::Role::TextInput
                        | egui::accesskit::Role::CheckBox
                        | egui::accesskit::Role::RadioButton
                        | egui::accesskit::Role::SpinButton
                        | egui::accesskit::Role::Slider
                )
            })
            .count();
        for _ in 0..=stops {
            if h.get_by_role_and_label(role, label).is_focused() {
                let target = h.get_by_role_and_label(role, label).accesskit_node().id();
                let focus: Vec<_> = h.query_all_by(|node| node.is_focused()).map(|node| node.accesskit_node().id()).collect();
                assert_eq!(focus, vec![target], "exactly one actual AX focus stop before activation");
                return;
            }
            key(h, Key::Tab);
        }
        panic!("natural Tab did not reach exact {label} within the rendered focus cycle");
    }
    fn sdk(h: &Harness<'_, DesignApp>, component: &str, role: egui::accesskit::Role, label: &str) -> craft_ui_widgets::runtime::inspect::Element {
        let recorded = craft_ui_widgets::runtime::inspect::recorded(&h.ctx, egui::Id::NULL.with("separations_plate_test_region")).unwrap();
        let matches: Vec<_> = recorded
            .elements
            .iter()
            .filter(|e| e.component == component && e.facts.as_ref().and_then(|f| f.name.as_deref()) == Some(label))
            .collect();
        assert_eq!(matches.len(), 1, "one real SDK {component} with complete action name");
        assert_eq!(h.get_all_by_role_and_label(role, label).count(), 1);
        assert!(!matches[0].facts.as_ref().unwrap().disabled);
        matches[0].clone()
    }

    const SPOT: &str = "Gold — complete second spot";
    fn fixture() -> DesignApp {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": 2, "facing": false})).unwrap();
        for (name, rect) in [("Gold", [72, 72, 172, 172]), (SPOT, [220, 72, 320, 172]), ("All Inks", [370, 72, 470, 172])] {
            app.run("swatch.create", json!({"name": name, "spot": true, "color": {"c": 0, "m": 20, "y": 80, "k": 10}})).unwrap();
            let id = app.run("frame.create", json!({"spread": 0, "rect": rect})).unwrap()["id"].clone();
            app.run("object.fill", json!({"swatch": name, "ids": [id]})).unwrap();
        }
        for page in [0, 1] {
            let id = app.run("frame.create", json!({"spread": page, "rect": [72, 240, 172, 340]})).unwrap()["id"].clone();
            app.run("object.fill", json!({"swatch": "C=100 M=0 Y=0 K=0", "ids": [id]})).unwrap();
        }
        centre(&mut app);
        let result = app.run("view.separations", json!({"plate": "all", "inkLimit": null})).unwrap();
        assert!(result.get("error").is_none(), "the genuine print-PDF separation must succeed: {result}");
        assert_eq!(result["spread"], 0);
        let sheet = real_sheet(&app);
        assert!(sheet.ink("Cyan").is_some() && sheet.ink("Gold").is_some() && sheet.ink(SPOT).is_some() && sheet.ink("All Inks").is_some());
        assert!(tint(&sheet, "Gold", 122.0, 122.0) > 245, "the real spot plane actually paints its source square");
        assert_eq!(tint(&sheet, "Gold", 122.0, 290.0), 0, "the real spot plane does not paint the cyan square");
        assert!(tint(&sheet, "Cyan", 122.0, 290.0) > 245);
        app.run("view.nextPage", json!({})).unwrap();
        let second = app.run("view.separations", json!({"plate": "all", "inkLimit": null})).unwrap();
        assert_eq!(second["spread"], 1);
        let second_sheet = real_sheet(&app);
        assert!(second_sheet.ink("Gold").is_none(), "the other real spread has no spot objects");
        assert!(tint(&second_sheet, "Cyan", 122.0, 290.0) > 245, "Cyan really paints the second spread too");
        centre(&mut app);
        app.run("view.separations", json!({"plate": "all", "inkLimit": null})).unwrap();
        app
    }
    fn centre(app: &mut DesignApp) {
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0)));
        app.view_mut().unwrap().zoom = 0.125;
        crate::canvas::go_to_page(app, 0);
    }
    fn real_sheet(app: &DesignApp) -> Arc<designcraft_engine::separations::Sheet> {
        app.canvas
            .separations
            .sheet(
                crate::canvas::current_spread(app).and_then(|s| if let designcraft_doc::SpreadRef::Doc(si) = s { Some(si) } else { None }).unwrap(),
            )
            .unwrap()
            .as_ref()
            .unwrap()
            .clone()
    }
    fn tint(sheet: &designcraft_engine::separations::Sheet, ink: &str, x: f64, y: f64) -> u8 {
        let scale = f64::from(sheet.plates.dpi) / 72.0;
        sheet.plates.tint(sheet.ink(ink).unwrap(), ((x - sheet.area.x0) * scale) as u32, ((y - sheet.area.y0) * scale) as u32).unwrap()
    }
    fn plate_name(app: &DesignApp, ink: &str) -> String {
        format!("{}: {ink}", tr(&app.ui.language, "Plate"))
    }
    fn assert_view(app: &DesignApp, plate: Option<&str>, limit: Option<f32>) {
        let actual = app.ui.separations.as_ref().expect("preview remains on");
        assert_eq!((actual.plate.as_deref(), actual.ink_limit), (plate, limit));
        if let Some(name) = plate {
            assert!(real_sheet(app).ink(name).is_some(), "the selected name denotes a genuine displayed plate");
        }
    }
    fn change_owner(app: &mut DesignApp, change: &str) {
        match change {
            "switch" => {
                app.run("file.new", json!({"pages": 2, "facing": false})).unwrap();
                centre(app);
            }
            "replace" => {
                let old = app.session.active().unwrap();
                let uid = old.uid;
                let epoch = old.identity_epoch;
                let mut replacement = designcraft_engine::DocState::new(old.doc.as_ref().clone(), None);
                replacement.uid = uid;
                assert_ne!(replacement.identity_epoch, epoch);
                *app.session.active_mut().unwrap() = replacement;
                centre(app);
            }
            "page" => {
                app.run("view.nextPage", json!({})).unwrap();
                assert_eq!(crate::canvas::current_spread(app), Some(designcraft_doc::SpreadRef::Doc(1)));
            }
            "sheet" => {
                app.ui.pdf_export.compress_images = !app.ui.pdf_export.compress_images;
            }
            "alias" => {
                app.run("ink.options", json!({"ink": "Gold", "alias": SPOT})).unwrap();
            }
            "close" => {
                app.session.execute("file.close", &json!({"force": true})).unwrap();
                assert!(app.session.active().is_none());
                return;
            }
            "off" => {
                app.run("view.separations", json!({"plate": null, "inkLimit": null})).unwrap();
                assert!(app.ui.separations.is_none());
                return;
            }
            _ => panic!("unknown case {change:?}"),
        }
        let result = app.run("view.separations", json!({"plate": "all", "inkLimit": null})).unwrap();
        assert!(result.get("error").is_none(), "the replacement target must use a genuine computed sheet: {result}");
    }

    #[test]
    fn ui_separations_real_process_and_spot_plate_pointer_actions_toggle_and_keep_document_history_saved_state_unchanged() {
        let mut h = harness(fixture());
        let before = quiet(h.state());
        for ink in ["Cyan", "Gold", SPOT, "All Inks"] {
            let label = plate_name(h.state(), ink);
            sdk(&h, "Button", egui::accesskit::Role::Button, &label);
            click(&mut h, egui::accesskit::Role::Button, &label);
            assert_view(h.state(), Some(ink), None);
            assert_quiet(h.state(), &before);
            click(&mut h, egui::accesskit::Role::Button, &label);
            assert_view(h.state(), None, None);
            assert_quiet(h.state(), &before);
        }
        sdk(&h, "Button", egui::accesskit::Role::Button, "All Inks");
        for _ in 0..2 {
            click(&mut h, egui::accesskit::Role::Button, "All Inks");
            assert_view(h.state(), None, None);
        }
        assert_eq!(
            h.get_all_by_role_and_label(egui::accesskit::Role::Button, "All Inks").count(),
            1,
            "composite and an actual same-named spot have distinct full action names"
        );
        assert_eq!(h.get_all_by_role_and_label(egui::accesskit::Role::Button, "Plate: All Inks").count(), 1);
        idle(&mut h, 3);
        assert_quiet(h.state(), &before);
    }
    /// PRE-005: a plate's eye takes the keyboard, and hiding a plate is view state only.
    #[test]
    fn ui_separations_eye_by_tab_and_space_hides_its_plate_without_editing_the_document() {
        use egui::accesskit::{Role, Toggled};
        let mut h = harness(fixture());
        let before = quiet(h.state());
        let view = h.state().ui.separations.clone();
        let prefix = format!("{}: ", tr(&h.state().ui.language, "Show plate"));
        let eyes = h.query_all_by(|n| n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with(&prefix))).count();
        assert_eq!(eyes, real_sheet(h.state()).plates.inks.len(), "one eye per plate and none on the All Inks row");
        let eye = format!("{prefix}Gold");
        let toggled = |h: &Harness<'_, DesignApp>| h.get_by_role_and_label(Role::Button, &eye).accesskit_node().toggled();
        assert_eq!(toggled(&h), Some(Toggled::True));
        tab_to(&mut h, Role::Button, &eye);
        key(&mut h, Key::Space);
        let now = h.state().ui.separations.clone().expect("preview remains on");
        assert_ne!(Some(&now), view.as_ref(), "the view the canvas texture is keyed by changed");
        let sheet = real_sheet(h.state());
        assert!(!now.shows("Gold", Some(&sheet)) && now.shows("Cyan", Some(&sheet)) && now.shows(SPOT, Some(&sheet)), "{now:?}");
        assert_eq!(toggled(&h), Some(Toggled::False));
        assert!(h.get_by_role_and_label(Role::Button, &eye).is_focused(), "focus stays on the eye");
        assert_quiet(h.state(), &before);

        // Gold picked, then an eye pressed on a spread that prints no Gold: that spread showed every
        // plate, and the press hides the one plate it names.
        let app = h.state_mut();
        app.run("view.separations", json!({"plate": "Gold"})).unwrap();
        app.run("view.nextPage", json!({})).unwrap();
        app.run("view.separations", json!({"toggle": "Cyan"})).unwrap();
        let other = crate::separations::current_sheet(app).unwrap();
        assert!(other.ink("Gold").is_none(), "{:?}", other.inks());
        let now = app.ui.separations.clone().expect("preview remains on");
        assert!(now.plate.is_none() && !now.shows("Cyan", Some(&other)) && now.shows("Magenta", Some(&other)), "{now:?}");
    }
    /// Moves to `to` in one frame with the button as it is.
    fn move_to(h: &mut Harness<'_, DesignApp>, to: egui::Pos2) {
        frame(h, Some(Event::PointerMoved(to)));
        idle(h, 1);
    }
    /// PRE-006: a drag across the eyes gives every eye it passes, however fast, the state the first did not have;
    /// going back over them changes nothing, and its release is no click.
    #[test]
    fn ui_separations_a_drag_across_the_eyes_sets_every_eye_it_passes() {
        use egui::accesskit::Role;
        let mut h = harness(fixture());
        let before = quiet(h.state());
        let eye = |h: &Harness<'_, DesignApp>, ink: &str| {
            h.get_by_role_and_label(Role::Button, &format!("{}: {ink}", tr(&h.state().ui.language, "Show plate"))).rect().center()
        };
        let hidden = |h: &Harness<'_, DesignApp>| {
            let mut hidden = h.state().ui.separations.as_ref().expect("preview remains on").hidden.clone();
            hidden.sort();
            hidden
        };
        let (cyan, black, gold) = (eye(&h, "Cyan"), eye(&h, "Black"), eye(&h, "Gold"));
        move_to(&mut h, cyan);
        pointer(&mut h, cyan, true);
        assert!(hidden(&h).is_empty(), "a press alone hides nothing");
        move_to(&mut h, black);
        assert_eq!(hidden(&h), ["Black", "Cyan", "Magenta", "Yellow"], "before the release");
        move_to(&mut h, cyan);
        pointer(&mut h, cyan, false);
        idle(&mut h, 2);
        assert_eq!(hidden(&h), ["Black", "Cyan", "Magenta", "Yellow"]);
        // From a hidden eye: the eyes passed show, one already shown stays so.
        move_to(&mut h, black);
        pointer(&mut h, black, true);
        move_to(&mut h, gold);
        pointer(&mut h, gold, false);
        idle(&mut h, 2);
        assert_eq!(hidden(&h), ["Cyan", "Magenta", "Yellow"]);
        click_at(&mut h, cyan);
        assert_eq!(hidden(&h), ["Magenta", "Yellow"], "a press and release on one eye toggles it");
        assert_quiet(h.state(), &before);

        // A panel that ends between Magenta and Yellow: dragging on past its edge leaves the plates out of view alone.
        let end = eye(&h, "Magenta").y.midpoint(eye(&h, "Yellow").y);
        let mut h = harness_sized(fixture(), egui::vec2(680.0, end));
        move_to(&mut h, cyan);
        pointer(&mut h, cyan, true);
        move_to(&mut h, gold);
        pointer(&mut h, gold, false);
        assert_eq!(hidden(&h), ["Cyan", "Magenta"]);
    }
    /// PRE-009, PRE-010: the CMYK row shows the process plates alone; a click with the command modifier isolates a
    /// plate and keeps it isolated, where a plain second click shows every ink again.
    #[test]
    fn ui_separations_the_cmyk_row_hides_the_spots_and_a_modifier_click_isolates() {
        use egui::accesskit::Role;
        let mut h = harness(fixture());
        let before = quiet(h.state());
        let shown = |h: &Harness<'_, DesignApp>| h.state().ui.separations.as_ref().unwrap().shown(&real_sheet(h.state()));
        let process = format!("{}: CMYK", tr(&h.state().ui.language, "Show process plates"));
        click(&mut h, Role::Button, &process);
        assert_eq!(shown(&h), ["Cyan", "Magenta", "Yellow", "Black"]);
        let command_click = |h: &mut Harness<'_, DesignApp>, ink: &str| {
            let label = plate_name(h.state(), ink);
            let pos = h.get_by_role_and_label(Role::Button, &label).rect().center();
            let modifiers = Modifiers::COMMAND;
            for event in [
                Event::PointerMoved(pos),
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers },
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers },
            ] {
                h.input_mut().events.push(egui::Event::ModifiersChanged(modifiers));
                frame(h, Some(event));
            }
            h.input_mut().events.push(egui::Event::ModifiersChanged(Modifiers::NONE));
            idle(h, 2);
        };
        for ink in ["Magenta", "Magenta", "Cyan"] {
            command_click(&mut h, ink);
            assert_eq!(shown(&h), [ink]);
            assert!(h.state().ui.separations.as_ref().unwrap().hidden.is_empty());
        }
        let label = plate_name(h.state(), "Cyan");
        click(&mut h, Role::Button, &label);
        assert_eq!(shown(&h).len(), real_sheet(h.state()).plates.inks.len());
        assert_quiet(h.state(), &before);
    }
    #[test]
    fn ui_separations_plate_natural_tab_space_enter_uses_full_names_and_preserves_actual_ink_limit() {
        let mut app = fixture();
        app.run("view.separations", json!({"inkLimit": 275})).unwrap();
        let mut h = harness(app);
        let before = quiet(h.state());
        for (ink, key_value) in [(SPOT, Key::Space), ("Cyan", Key::Enter)] {
            let label = plate_name(h.state(), ink);
            tab_to(&mut h, egui::accesskit::Role::Button, &label);
            assert_quiet(h.state(), &before);
            key(&mut h, key_value);
            assert_view(h.state(), Some(ink), Some(275.0));
            assert_quiet(h.state(), &before);
            tab_to(&mut h, egui::accesskit::Role::Button, &label);
            key(&mut h, key_value);
            assert_view(h.state(), None, Some(275.0));
            assert_quiet(h.state(), &before);
        }
        let all = tr(&h.state().ui.language, "All Inks").to_owned();
        tab_to(&mut h, egui::accesskit::Role::Button, &all);
        key(&mut h, Key::Enter);
        assert_view(h.state(), None, Some(275.0));
        assert_quiet(h.state(), &before);
    }
    #[test]
    fn ui_separations_held_plate_pointer_drops_changed_document_spread_sheet_alias_or_absence_and_fresh_input_recovers() {
        for change in ["switch", "replace", "page", "sheet", "alias", "close", "off"] {
            let mut h = harness(fixture());
            let label = plate_name(h.state(), "Cyan");
            let pos = h.get_by_role_and_label(egui::accesskit::Role::Button, &label).rect().center();
            let old_sheet = real_sheet(h.state());
            frame(&mut h, Some(Event::PointerMoved(pos)));
            pointer(&mut h, pos, true);
            change_owner(h.state_mut(), change);
            if change == "sheet" {
                assert!(
                    !Arc::ptr_eq(&old_sheet, &real_sheet(h.state())),
                    "the changed print setting really recomputed the cached result without a fake sheet"
                );
            }
            let before = h.state().session.active().map(|_| quiet(h.state()));
            let view = h.state().ui.separations.clone();
            idle(&mut h, 2);
            pointer(&mut h, pos, false);
            idle(&mut h, 2);
            assert_eq!(h.state().ui.separations, view, "old sheet/owner press cannot retarget after {change}");
            if let Some(before) = &before {
                assert_quiet(h.state(), before);
            }
            if h.state().session.active().is_none() {
                h.state_mut().run("file.new", json!({})).unwrap();
                centre(h.state_mut());
            }
            h.state_mut().run("view.separations", json!({"plate": "all", "inkLimit": null})).unwrap();
            idle(&mut h, 2);
            let fresh = quiet(h.state());
            let label = plate_name(h.state(), "Cyan");
            click(&mut h, egui::accesskit::Role::Button, &label);
            assert_view(h.state(), Some("Cyan"), None);
            assert_quiet(h.state(), &fresh);
        }
    }
    #[test]
    fn ui_separations_held_space_cannot_activate_replaced_plate_owner_and_fresh_natural_keyboard_recovers() {
        for change in ["switch", "replace", "page", "sheet"] {
            let mut h = harness(fixture());
            let label = plate_name(h.state(), "Cyan");
            tab_to(&mut h, egui::accesskit::Role::Button, &label);
            key_event(&mut h, Key::Space, true);
            change_owner(h.state_mut(), change);
            let before = quiet(h.state());
            idle(&mut h, 2);
            key_event(&mut h, Key::Space, false);
            idle(&mut h, 2);
            assert_view(h.state(), None, None);
            assert_quiet(h.state(), &before);
            let label = plate_name(h.state(), "Cyan");
            tab_to(&mut h, egui::accesskit::Role::Button, &label);
            key(&mut h, Key::Space);
            assert_view(h.state(), Some("Cyan"), None);
            assert_quiet(h.state(), &before);
        }
    }
    #[test]
    fn ui_separations_plate_off_and_no_document_remain_real_and_nonediting() {
        let empty = harness(DesignApp::new(designcraft_engine::Session::new(), crate::Services::default()));
        assert!(empty.state().session.active().is_none());
        assert_eq!(empty.query_all_by(|node| node.role() == egui::accesskit::Role::Button && node.label().as_deref() == Some("All Inks")).count(), 0);
        let mut app = fixture();
        app.run("view.separations", json!({"plate": null, "inkLimit": null})).unwrap();
        let mut off = harness(app);
        let before = quiet(off.state());
        assert_eq!(
            off.query_all_by(|node| node.role() == egui::accesskit::Role::Button && node.label().as_deref() == Some("Plate: Cyan")).count(),
            0
        );
        idle(&mut off, 2);
        assert_quiet(off.state(), &before);
    }
    #[test]
    fn ui_separations_localized_plate_action_keeps_complete_actual_ink_name_and_unedited_domain() {
        let mut app = fixture();
        app.ui.language = "hu".to_owned();
        let mut h = harness(app);
        let before = quiet(h.state());
        let label = plate_name(h.state(), SPOT);
        assert!(label.ends_with(SPOT));
        sdk(&h, "Button", egui::accesskit::Role::Button, &label);
        tab_to(&mut h, egui::accesskit::Role::Button, &label);
        key(&mut h, Key::Enter);
        assert_view(h.state(), Some(SPOT), None);
        assert_quiet(h.state(), &before);
        let all = tr(&h.state().ui.language, "All Inks").to_owned();
        click(&mut h, egui::accesskit::Role::Button, &all);
        assert_view(h.state(), None, None);
        assert_quiet(h.state(), &before);
    }

    fn window_frame(h: &mut Harness<'_, crate::test_window::Window>, event: Option<Event>) {
        let mut raw = std::mem::take(h.input_mut());
        if let Some(event) = event {
            raw.events.push(event);
        }
        let ctx = h.ctx.clone();
        h.state_mut().app.raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    /// The app's window with the panel put in its place by the commands of `place`, every plate shown and the sheet settled.
    fn window_with_panel(place: &[(&str, Value)]) -> Harness<'static, crate::test_window::Window> {
        let mut h = crate::test_window::open(fixture(), egui::vec2(1400.0, 1000.0));
        let ctx = h.ctx.clone();
        h.state_mut().app.install_framework(&ctx);
        for (command, params) in place {
            h.state_mut().app.run(command, params.clone()).unwrap();
        }
        h.state_mut().app.run("view.firstPage", json!({})).unwrap();
        h.state_mut().app.run("view.separations", json!({"plate": "all", "inkLimit": null})).unwrap();
        for _ in 0..3 {
            window_frame(&mut h, None);
        }
        // The canvas separates on a background thread and may send a newer sheet while the view settles (its resolution
        // follows the view). A plate button is bound to the sheet it was drawn for, so a press that a newer sheet
        // interrupts is not a click: wait until the sheet has stopped changing, however loaded the machine is.
        let mut stable = 0;
        let mut last = None;
        for _ in 0..3000 {
            let now = match crate::canvas::current_spread(&h.state().app) {
                Some(designcraft_doc::SpreadRef::Doc(si)) => match h.state().app.canvas.separations.sheet(si) {
                    Some(Ok(sheet)) => Some(std::sync::Arc::as_ptr(sheet) as usize),
                    _ => None,
                },
                _ => None,
            };
            stable = if now.is_some() && now == last { stable + 1 } else { 0 };
            last = now;
            if stable >= 40 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            window_frame(&mut h, None);
        }
        assert!(stable >= 40, "the separated sheet settled");
        h
    }

    #[test]
    fn ui_separations_whole_app_parent_opens_real_preview_and_selects_actual_spot_without_document_edit() {
        // Tall enough for every plate row: in a docked group the rows past its height are scrolled out of the pointer's reach.
        let window = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(320.0, 700.0));
        let float = json!({"panel": "separations", "x": window.min.x, "y": window.min.y, "width": window.width(), "height": window.height()});
        let mut h = window_with_panel(&[("window.panel.float", float)]);
        let label = plate_name(&h.state().app, SPOT);
        assert_eq!(h.get_all_by_role_and_label(egui::accesskit::Role::Button, &label).count(), 1);
        let before = quiet(&h.state().app);
        let pos = h.get_by_role_and_label(egui::accesskit::Role::Button, &label).rect().center();
        assert!(window.contains(pos), "the row is in view: {pos:?}");
        window_frame(&mut h, Some(Event::PointerMoved(pos)));
        for pressed in [true, false] {
            window_frame(&mut h, Some(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }));
        }
        for _ in 0..2 {
            window_frame(&mut h, None);
        }
        assert_view(&h.state().app, Some(SPOT), None);
        assert_quiet(&h.state().app, &before);
    }

    /// PRE-006 in the dock, which runs the panel's body more than once a frame: a drag of any number of moves closes each
    /// eye it passes once, and one that stays inside its first eye toggles that eye once, as a click does.
    #[test]
    fn ui_separations_a_slow_drag_over_the_docked_eyes_closes_them_once_and_one_inside_an_eye_toggles_it() {
        let panel = json!({"panel": "separations"});
        let mut h = window_with_panel(&[
            ("window.panel", panel.clone()),
            ("window.panel.move", json!({"panel": "separations", "anchor": "properties"})),
            ("window.panel.activate", panel),
        ]);
        let eye = |h: &Harness<'_, crate::test_window::Window>, ink: &str| {
            let label = format!("{}: {ink}", tr(&h.state().app.ui.language, "Show plate"));
            h.get_by_role_and_label(egui::accesskit::Role::Button, &label).rect()
        };
        let hidden = |h: &Harness<'_, crate::test_window::Window>| {
            let mut hidden = h.state().app.ui.separations.as_ref().expect("preview remains on").hidden.clone();
            hidden.sort();
            hidden
        };
        // Presses at `from`, goes to `to` in `moves` frames and releases there; the number of hidden plates after each move.
        let drag = |h: &mut Harness<'_, crate::test_window::Window>, from: egui::Pos2, to: egui::Pos2, moves: u8| {
            let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            window_frame(h, Some(Event::PointerMoved(from)));
            window_frame(h, Some(button(from, true)));
            let mut counts = Vec::new();
            for step in 1..=moves {
                window_frame(h, Some(Event::PointerMoved(from.lerp(to, f32::from(step) / f32::from(moves)))));
                counts.push(hidden(h).len());
            }
            window_frame(h, Some(button(to, false)));
            for _ in 0..2 {
                window_frame(h, None);
            }
            counts
        };
        let before = quiet(&h.state().app);
        let (cyan, black) = (eye(&h, "Cyan"), eye(&h, "Black"));
        for moves in [7, 8] {
            let counts = drag(&mut h, cyan.center(), black.center(), moves);
            assert!(counts.is_sorted(), "no eye opens again on the way, {moves} moves: {counts:?}");
            assert_eq!(hidden(&h), ["Black", "Cyan", "Magenta", "Yellow"], "{moves} moves");
            h.state_mut().app.run("view.separations", json!({"plate": "all"})).unwrap();
            window_frame(&mut h, None);
            assert!(hidden(&h).is_empty());
        }
        let inside = cyan.shrink(2.0);
        assert!(inside.width() > h.ctx.options(|options| options.input_options.max_click_dist), "too far for a click: {inside:?}");
        drag(&mut h, inside.left_center(), inside.right_center(), 3);
        assert_eq!(hidden(&h), ["Cyan"], "released on the eye it began on");
        drag(&mut h, cyan.center(), cyan.center(), 1);
        assert!(hidden(&h).is_empty(), "a click still toggles once");
        drag(&mut h, cyan.center(), egui::pos2(cyan.center().x, cyan.min.y - 4.0), 3);
        assert!(hidden(&h).is_empty(), "released off the eye, over no other");
        assert_quiet(&h.state().app, &before);
    }
    /// A press whose release came while the eyes were not drawn is over: the way the pointer went since hides nothing.
    #[test]
    fn ui_separations_a_drag_released_while_the_preview_is_off_does_not_go_on_when_it_is_back() {
        let mut h = harness(fixture());
        let eye = |h: &Harness<'_, DesignApp>, ink: &str| {
            h.get_by_role_and_label(egui::accesskit::Role::Button, &format!("{}: {ink}", tr(&h.state().ui.language, "Show plate"))).rect().center()
        };
        let (cyan, black) = (eye(&h, "Cyan"), eye(&h, "Black"));
        move_to(&mut h, cyan);
        pointer(&mut h, cyan, true);
        h.state_mut().run("view.separations", json!({"view": "off"})).unwrap();
        move_to(&mut h, black);
        pointer(&mut h, black, false);
        h.state_mut().run("view.separations", json!({"view": "separations"})).unwrap();
        idle(&mut h, 2);
        assert!(h.state().ui.separations.as_ref().expect("preview is back on").hidden.is_empty());
    }
}
// SEPARATIONS_PLATE_TESTS_END
