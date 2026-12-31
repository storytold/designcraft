//! The craft UI framework pieces the Properties panel and its small panels share: the runtime's install, the app's
//! own artwork and lettering as framework glyphs, the number, length, choice, swatch and font fields their rows are
//! made of, and Properties › Transform's X/Y/W/H rows.
//!
//! A length is kept in points and shown in the document's ruler unit. Where the framework names that unit, the field
//! is its `NumberField` over the unit (its own range, step and keys); where it does not — picas, which it writes as
//! decimal picas instead of the app's `1p6`, and ciceros, agates, Q, Ha and pixels, which it has no kind for — the
//! field is the framework's `TextField` over the app's own spelling of a measure ([`MeasureCodec`]), so the person
//! sees and types exactly what the rest of the app writes and nothing is converted behind their back. Either way
//! a commit (Enter, Tab, focus loss, a step key on a number field) is one engine command and one undo step; live
//! updates are not applied, so the document does not move while a value is being typed.
//!
//! The framework's runtime must be installed on the context once, outside a pass, before its first one
//! ([`install_with`], called from the shell's creation context).

use crate::DesignApp;
use crate::panels::SelInfo;
use craft_behavior::{Codec, Mixed, NotAValue};
use craft_theme::Srgba;
use craft_ui_widgets::buttons::{Button, ButtonOutput, IconButton, ToggleButton};
use craft_ui_widgets::choice::Checkbox;
use craft_ui_widgets::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Trigger};
use craft_ui_widgets::display::{Divider, Icon, Text};
use craft_ui_widgets::menu::{Menu, MenuItem};
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::primitives::{Glyph, IconSpec};
use craft_ui_widgets::runtime::env::{LengthUnits, UnitKind};
use craft_ui_widgets::style::{GlyphRole, UiTokens, Variant};
use craft_ui_widgets::text::{NumberField, NumberPick, StepArrows, TextField};
use designcraft_geom::Unit;
use designcraft_geom::units::{format_measure, parse_measure};
use egui::{Rect, pos2, vec2};
use serde_json::{Map, Value, json};
use std::ops::RangeInclusive;

/// Installs the framework's runtime on `ctx`, once, before its first pass.
///
/// It refuses to install inside a pass ([`craft_ui_widgets::InstallError::DuringPass`]), so a host calls this
/// where it made the context: the desktop shell's eframe creation context, or a test's own context. A
/// second call on the same context is not an error.
#[cfg(test)]
pub(crate) fn install(ctx: &egui::Context) {
    install_with(ctx, craft_host::target::WindowChrome::Native, craft_host::target::Backend::default());
}

/// [`install`] for a main window whose frame is `chrome`: the app's own title bar (`Integrated`, decorations off) or the bar
/// under the macOS traffic lights (`Inset`). The shell's title bar draws and moves the window by it.
pub(crate) fn install_with(ctx: &egui::Context, chrome: craft_host::target::WindowChrome, backend: craft_host::target::Backend) {
    use craft_host::target::{ShellInfo, WindowChrome, WindowInfo, WindowKind};
    use craft_window_sdk::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};
    crate::icons::register();
    // The running platform's window services, so floating dock panels open OS windows of their own where it allows.
    let shell = ShellInfo::default().backend(backend).window(WindowInfo::new(WindowKind::Main).chrome(chrome));
    // A test draws the menu bar in the window, as on every OS but macOS: there the framework leaves the bar to the screen's
    // (the app's `native_menu`), and a window of a test would show none.
    #[cfg(test)]
    let shell = {
        let caps = shell.caps.difference(craft_host::target::Caps::NATIVE_MENU_BAR);
        shell.caps(caps)
    };
    #[cfg(not(test))]
    let system = std::sync::Arc::new(craft_window_sdk::system::SystemWindows);
    // Tests press buttons and keys through egui events alone, so the OS's own button and Cmd state says nothing about
    // them: on macOS it reports the button up mid-drag, and the runtime's lost-release recovery ends the drag.
    #[cfg(test)]
    let system = std::sync::Arc::new(SyntheticInput);
    let mut spec = craft_ui_widgets::InstallSpec::new(shell, system);
    if chrome == WindowChrome::Integrated {
        // Without an installed frame decision, `WindowHost::frame()` gives an integrated frame an empty caption
        // layout, hiding Minimize, Maximize/Restore and Close on Windows (#3826).
        let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
        let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft_window_sdk::Layout::default() });
        spec = spec.frame(Decision { frame, overridden: None, desktop });
    }
    match craft_ui_widgets::install(ctx, spec) {
        Ok(()) | Err(craft_ui_widgets::InstallError::AlreadyInstalled) => crate::panel_docking::note_runtime(ctx),
        Err(error) => log::warn!("the craft UI runtime was not installed; the interface takes no input: {error}"),
    }
}

/// The running platform's window services for a test, except that the mouse buttons and Cmd held are unknown, as on a
/// platform that doesn't tell: the test's own events are the only input. A test of the runtime's recovery from a release
/// the window never received sets a known state with the framework's `FakeSystem` instead.
#[cfg(test)]
struct SyntheticInput;

#[cfg(test)]
impl craft_window_sdk::system::WindowSystem for SyntheticInput {
    fn desktop_pointer(&self) -> Option<[f32; 2]> {
        craft_window_sdk::system::WindowSystem::desktop_pointer(&craft_window_sdk::system::SystemWindows)
    }

    fn buttons_held(&self) -> Option<craft_window_sdk::system::HeldButtons> {
        None
    }

    fn discard_marked_text(&self) -> bool {
        craft_window_sdk::system::WindowSystem::discard_marked_text(&craft_window_sdk::system::SystemWindows)
    }

    fn command_held(&self) -> Option<bool> {
        None
    }

    fn monitors(&self) -> Vec<craft_behavior::Monitor> {
        craft_window_sdk::system::WindowSystem::monitors(&craft_window_sdk::system::SystemWindows)
    }
}

/// An icon button at `at` showing the app's artwork `icon` at the small icon side (`crate::icons::small_button_at`),
/// named and tipped `label`, in its on look while `selected`: whether it was clicked this pass.
pub(crate) fn icon_button(ui: &mut egui::Ui, at: Rect, id: egui::Id, icon: &'static str, label: &str, selected: bool) -> bool {
    IconButton::new(IconSpec::svg(crate::icons::id(icon)))
        .id(id)
        .label(label.to_owned())
        .tooltip(label.to_owned())
        .selected(selected)
        .glyphs(GlyphRole::Tool)
        .show_at(ui, crate::icons::small_button_at(ui, at))
        .clicked()
}

/// The app's artwork `icon` in the small icon square inside `at` (`crate::icons::small_square`), named `label` (its
/// tooltip) when it has one.
pub(crate) fn icon(ui: &mut egui::Ui, at: Rect, icon: &'static str, label: Option<&str>, enabled: bool) {
    let shown = Icon::new(IconSpec::svg(crate::icons::id(icon))).enabled(enabled);
    let at = crate::icons::small_square(ui, at);
    match label {
        Some(label) => shown.label(label.to_owned()).show_at(ui, at),
        None => shown.show_at(ui, at),
    };
}

/// The app's artwork `icon` in the small icon square inside `at` beside a field: `tip` is its tooltip, and the field it
/// stands beside carries the name, so the icon is not a second accessible node of the same name.
pub(crate) fn icon_tip(ui: &mut egui::Ui, at: Rect, icon: &'static str, tip: &str, enabled: bool) {
    let at = crate::icons::small_square(ui, at);
    Icon::new(IconSpec::svg(crate::icons::id(icon))).enabled(enabled).tooltip(tip.to_owned()).show_at(ui, at);
}

/// The `•••` button at the end of its own row under a panel section, with the id `id`: whether it was clicked this
/// pass. `expanded` is whether the extras it shows in place are shown, which assistive technology reads; `None`
/// for a button that opens a panel instead, which is no disclosure.
pub(crate) fn more_options(ui: &mut egui::Ui, language: &str, id: egui::Id, expanded: Option<bool>) -> bool {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), egui::Sense::hover());
    let at = Rect::from_min_max(pos2(row.max.x - 26.0, row.min.y), pos2(row.max.x - 4.0, row.max.y));
    let label = crate::i18n::tr(language, "More Options");
    let mut button = IconButton::new(IconSpec::svg(crate::icons::id("more"))).id(id).label(label.to_owned()).tooltip(label.to_owned());
    if let Some(expanded) = expanded {
        button = button.expanded(expanded);
    }
    button.show_at(ui, at).clicked()
}

/// A few letters as a framework glyph (`TT`, `T¹`), for a button whose face the app has always lettered; `struck`
/// draws a line through them (Strikethrough's face, which a combining stroke does not draw in every font).
#[derive(craft_ui::contract::MemoProps)]
pub(crate) struct Letters {
    pub(crate) text: &'static str,
    pub(crate) struck: bool,
}

impl Glyph for Letters {
    fn paint(&self, painter: &egui::Painter, _tokens: &UiTokens, rect: Rect, color: egui::Color32, _mirrored: bool) {
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, self.text, egui::FontId::proportional(13.0), color);
        if self.struck {
            let c = rect.center();
            painter.line_segment([c + vec2(-6.0, 0.5), c + vec2(6.0, 0.5)], egui::Stroke::new(1.2, color));
        }
    }
}

/// A toggle button at `at` lettered `letters`, named and tipped `label`, pressed while `on`: whether it was clicked
/// this pass. Assistive technology reads its pressed state.
pub(crate) fn letters_button(ui: &mut egui::Ui, at: Rect, id: egui::Id, letters: Letters, label: &str, on: bool) -> bool {
    toggle_icon(ui, at, id, IconSpec::glyph(&letters), GlyphRole::Control, label, on)
}

/// A toggle button at `at` showing the app's artwork `icon` at the small icon side (`crate::icons::small_button_at`),
/// named and tipped `label`, pressed while `on`: whether it was clicked this pass. For a button with a state (Align to Baseline Grid, an alignment, a list); a button that only
/// acts is an [`icon_button`]. Assistive technology reads its pressed state.
pub(crate) fn icon_toggle(ui: &mut egui::Ui, at: Rect, id: egui::Id, icon: &'static str, label: &str, on: bool) -> bool {
    let at = crate::icons::small_button_at(ui, at);
    toggle_icon(ui, at, id, IconSpec::svg(crate::icons::id(icon)), GlyphRole::Tool, label, on)
}

/// A toggle button showing `icon` at the side `glyphs` gives it: whether it was clicked (either way) this pass.
fn toggle_icon(ui: &mut egui::Ui, at: Rect, id: egui::Id, icon: IconSpec<'_>, glyphs: GlyphRole, label: &str, on: bool) -> bool {
    ToggleButton::new(label.to_owned(), Bind::given(on))
        .id(id)
        .icon(icon)
        .icon_only()
        .glyphs(glyphs)
        .tooltip(label.to_owned())
        .show_at(ui, at)
        .events
        .committed()
        .is_some()
}

/// What a number field counts and how it reads typed text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Quantity {
    /// A length in points shown in this document unit.
    Length(Unit),
    /// A length in points shown in points (type size, leading, stroke weight); any length spelling reads.
    Points,
    /// A percentage.
    Percent,
    /// An angle in degrees.
    Degrees,
    /// A plain number written with at most `decimals` decimals (a count, tracking in 1/1000 em).
    Plain { decimals: usize },
}

/// A number field: its name, value, quantity and limits.
pub(crate) struct Number<'a> {
    label: &'a str,
    value: Option<f64>,
    quantity: Quantity,
    range: Option<RangeInclusive<f64>>,
    step: Option<f64>,
    presets: &'a [f64],
    ignore: Option<&'a str>,
    enabled: bool,
    derived: bool,
    edit_target: Option<egui::Id>,
    revert_refused: bool,
    steps_outside: bool,
}

/// The presets row that empties a field that may be unset (`Number::ignore`).
const IGNORE: u32 = 0;

impl<'a> Number<'a> {
    /// A field named `label` over `value` (`None` shows the blank), counting `quantity`.
    pub(crate) fn new(label: &'a str, value: Option<f64>, quantity: Quantity) -> Self {
        Number {
            label,
            value,
            quantity,
            range: None,
            step: None,
            presets: &[],
            ignore: None,
            enabled: true,
            derived: false,
            edit_target: None,
            revert_refused: false,
            steps_outside: false,
        }
    }

    /// The range a committed value stays in (in points for a length).
    pub(crate) fn range(mut self, min: f64, max: f64) -> Self {
        self.range = Some(min..=max);
        self
    }

    /// One arrow press or wheel notch, in the shown unit.
    pub(crate) fn step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }

    /// The values the presets list offers.
    pub(crate) fn presets(mut self, presets: &'a [f64]) -> Self {
        self.presets = presets;
        self
    }

    /// The value may be unset: the presets list offers `word` first, and picking it or emptying the field unsets it.
    pub(crate) fn ignore(mut self, word: &'a str) -> Self {
        self.ignore = Some(word);
        self
    }

    /// Whether the person may edit it.
    pub(crate) fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// The owner of an unfinished edit, independent of the displayed value.
    pub(crate) fn edit_target(mut self, owner: Option<egui::Id>) -> Self {
        self.edit_target = owner;
        self
    }

    /// Whether the value is derived (automatic leading): it shows in parentheses until the person types a value.
    pub(crate) fn derived(mut self, on: bool) -> Self {
        self.derived = on;
        self
    }

    /// Enter over text that is no number puts the value back instead of keeping the text, and the field keeps the
    /// keyboard, in every unit.
    pub(crate) fn revert_refused(mut self) -> Self {
        self.revert_refused = true;
        self
    }

    /// A placed field draws its up and down step halves before its box, as a measure field always does, so the boxes
    /// and arrows of a column of fields line up whatever kind each is. A half steps once from the value as it is (ten
    /// times with Shift), as a measure field's halves do: by the field's step, else the unit's step for a length and 1
    /// for anything else. A blank value takes no step.
    pub(crate) fn steps_outside(mut self) -> Self {
        self.steps_outside = true;
        self
    }
}

/// A text field over the app's own spelling of a length in `unit`, at `at` or in the flow: the value it committed
/// (points), `Some(None)` when it was emptied. A field left as it shows its value commits nothing: reading the shown
/// text back would round the value (13Q is 9.2126 pt, shown as 9.213). Up and Down Arrow step the value by the unit's
/// step (1 pt, 1/16 in, 1 mm; one point in picas), Shift by ten steps, as the app's spinners did.
#[allow(clippy::too_many_arguments)]
fn measure_text(
    ui: &mut egui::Ui,
    at: Option<Rect>,
    id: egui::Id,
    label: &str,
    value: Option<f64>,
    unit: Unit,
    enabled: bool,
    derived: bool,
    revert_refused: bool,
) -> Option<Option<f64>> {
    let mut stepped = if enabled { measure_step(ui, id, unit) } else { None };
    // A placed field has the up and down step halves at its start, as the app's spinners had; the framework's text
    // field has none of its own.
    let at = at.map(|at| {
        let halves = Rect::from_min_size(at.min, vec2(STEP_W, at.height()));
        if let Some(by) = step_halves(ui, halves, id, label, crate::widgets::NumKind::Measure(unit).step(), enabled) {
            stepped = Some(by);
        }
        Rect::from_min_max(egui::pos2(halves.max.x, at.min.y), at.max)
    });
    let codec = MeasureCodec { unit, derived };
    let field = TextField::with_codec(label.to_owned(), Bind::given(value), codec).id(id).enabled(enabled);
    // Read before the field takes the key: a refused Enter is no submit, and the field consumes it.
    let enter = revert_refused && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let out = match at {
        Some(at) => field.show_at(ui, at),
        None => field.show(ui),
    };
    // The framework's text field has no way to drop refused text on Enter, only when focus leaves it: Enter over text
    // that is no length (the field holds unparsed text, which only the focused field can) gives the focus up for one
    // pass, so the field puts its value back, then takes it again on the next pass. A field not drawn on that pass
    // (the panel changed) takes nothing back later. Screen readers announce the field again when it takes focus back.
    let refocus = id.with("refocus-after-refused");
    let pass = ui.ctx().cumulative_pass_nr();
    if let Some((part, given_up)) = ui.data(|d| d.get_temp::<(egui::Id, u64)>(refocus)) {
        ui.data_mut(|d| d.remove::<(egui::Id, u64)>(refocus));
        if given_up + 1 == pass {
            ui.memory_mut(|m| m.request_focus(part));
        }
    } else if enter
        && out.unparsed
        && let Some(part) = ui.memory(|m| m.focused())
    {
        ui.memory_mut(|m| m.surrender_focus(part));
        ui.data_mut(|d| d.insert_temp(refocus, (part, pass)));
        ui.ctx().request_repaint();
    }
    // A blank value (mixed, or none yet) takes no step.
    if let Some(by) = stepped
        && let Some(v) = value
    {
        return Some(Some(v + by));
    }
    out.events.committed().copied().filter(|v| match (v, value) {
        (Some(v), Some(old)) => v.is_finite() && format_measure(*v, unit) != format_measure(old, unit),
        (Some(v), None) => v.is_finite(),
        // An emptied field: a value that may be unset (`Number::ignore`) is cleared.
        (None, old) => old.is_some(),
    })
}

/// The width of a measure field's step halves.
pub(crate) const STEP_W: f32 = 14.0;

/// Where [`crate::DesignApp::ui`] leaves the interface language for the step halves, which have no `app`.
pub(crate) fn language_id() -> egui::Id {
    egui::Id::unique("designcraft_language")
}

/// The accessible name of a step half of the field named `label`: "Increase Width".
pub(crate) fn step_name(ui: &egui::Ui, up: bool, label: &str) -> String {
    let lang: String = ui.data(|d| d.get_temp(language_id())).unwrap_or_default();
    crate::i18n::tr(&lang, if up { "Increase {name}" } else { "Decrease {name}" }).replace("{name}", label)
}

/// The up and down halves at `at` that step the field `id` named `label` by `step`: the change a click asked for this
/// pass (ten steps with Shift). They are no Tab stops: the field's own Up and Down Arrow step it.
fn step_halves(ui: &mut egui::Ui, at: Rect, id: egui::Id, label: &str, step: f64, enabled: bool) -> Option<f64> {
    let mid = at.center().y;
    let mut by = None;
    for (up, half) in [(true, Rect::from_min_max(at.min, egui::pos2(at.max.x, mid))), (false, Rect::from_min_max(egui::pos2(at.min.x, mid), at.max))]
    {
        let name = step_name(ui, up, label);
        let glyph = StepChevron(up);
        let clicked = IconButton::new(IconSpec::glyph(&glyph))
            .id(id.with(("step", up)))
            .label(name)
            .focusable(false)
            .variant(Variant::GHOST)
            .enabled(enabled)
            .show_at(ui, half)
            .clicked();
        if clicked {
            let times = if ui.input(|input| input.modifiers.shift) { 10.0 } else { 1.0 };
            by = Some(if up { step } else { -step } * times);
        }
    }
    by
}

/// The up and down step halves of a measure text field shown in the flow, before the field: a strip as tall as a field,
/// named for `label`. The step a click asked for this pass, in points (the unit's step, ten with Shift). The framework's
/// text field has no step arrows of its own; a dialog's measure field shows these in a row with it.
pub(crate) fn measure_steps(ui: &mut egui::Ui, id: egui::Id, label: &str, unit: Unit, enabled: bool) -> Option<f64> {
    let height = ui.spacing().interact_size.y.max(crate::widgets::FIELD_H);
    let (at, _) = ui.allocate_exact_size(vec2(STEP_W, height), egui::Sense::hover());
    step_halves(ui, at, id, label, crate::widgets::NumKind::Measure(unit).step(), enabled)
}

/// The chevron of a step half: up, or down.
#[derive(craft_ui::contract::MemoProps)]
struct StepChevron(bool);

impl Glyph for StepChevron {
    fn paint(&self, painter: &egui::Painter, _tokens: &UiTokens, rect: Rect, color: egui::Color32, _mirrored: bool) {
        let c = rect.center();
        let (w, h) = (3.5_f32.min(rect.width() / 2.0 - 1.0), 2.0_f32.min(rect.height() / 2.0 - 1.0));
        let (tip, ends) = if self.0 { (c.y - h, c.y + h) } else { (c.y + h, c.y - h) };
        let stroke = egui::Stroke::new(1.0, color);
        painter.line_segment([egui::pos2(c.x - w, ends), egui::pos2(c.x, tip)], stroke);
        painter.line_segment([egui::pos2(c.x, tip), egui::pos2(c.x + w, ends)], stroke);
    }
}

/// The step an Up or Down Arrow pressed in the measure field `id` asks for this pass, in points: the unit's step, ten
/// with Shift, down for Down. The field has the keyboard (as of the last pass), so the keys are its: they are taken
/// before it runs, and the canvas does not nudge the selection with them.
fn measure_step(ui: &mut egui::Ui, id: egui::Id, unit: Unit) -> Option<f64> {
    if !craft_ui_widgets::runtime::focus::has(ui.ctx(), id) {
        return None;
    }
    let step = crate::widgets::NumKind::Measure(unit).step();
    ui.input_mut(|input| {
        let mut by = 0.0;
        for (key, sign) in [(egui::Key::ArrowUp, 1.0), (egui::Key::ArrowDown, -1.0)] {
            for (modifiers, times) in [(egui::Modifiers::SHIFT, 10.0), (egui::Modifiers::NONE, 1.0)] {
                while input.consume_key(modifiers, key) {
                    by += sign * times * step;
                }
            }
        }
        (by != 0.0).then_some(by)
    })
}

/// The number field `n` at `at` (or in the flow when `None`), with the id `id`: `Some(Some(v))` when it committed
/// `v`, `Some(None)` when a field that may be unset (`Number::ignore`) was emptied or its Ignore row picked.
pub(crate) fn number_field(ui: &mut egui::Ui, at: Option<Rect>, id: egui::Id, n: Number<'_>) -> Option<Option<f64>> {
    let Number { label, value, quantity, range, step, presets, ignore, enabled, derived, edit_target, revert_refused, steps_outside } = n;
    let clamp = |v: f64| range.as_ref().map_or(v, |r| v.clamp(*r.start(), *r.end()));
    // A length the framework's field cannot spell in the app's way: a unit it has no kind for, or points, where the app
    // reads every unit it knows ("13Q", "5mm", "2H") and the framework's length field has no kind for Q or H. A points
    // field with presets (a type size's list) stays the framework's number field, to keep its list and step keys.
    let spelled = match quantity {
        Quantity::Length(unit) if unit_kind(unit).is_none() => Some(unit),
        Quantity::Points if presets.is_empty() => Some(Unit::Points),
        _ => None,
    };
    if let Some(unit) = spelled {
        return match measure_text(ui, at, edit_target.map_or(id, |owner| id.with(owner)), label, value, unit, enabled, derived, revert_refused)? {
            Some(v) => Some(Some(clamp(v))),
            None => ignore.map(|_| None),
        };
    }
    let rows: Vec<Entry<NumberPick>> = ignore
        .map(|word| Entry::new(NumberPick::Choice(IGNORE), word.to_owned()))
        .into_iter()
        .chain(presets.iter().map(|&v| Entry::new(NumberPick::Number(v), preset_label(quantity, v))))
        .collect();
    let field = match quantity {
        Quantity::Length(unit) => {
            let shown = unit_kind(unit).unwrap_or(UnitKind::Points);
            NumberField::length(label.to_owned(), Bind::given(value), LengthUnits::new(UnitKind::Points, shown, 72.0))
                .step(crate::widgets::NumKind::Measure(unit).step() / unit.points())
        }
        Quantity::Points => NumberField::length(label.to_owned(), Bind::given(value), LengthUnits::new(UnitKind::Points, UnitKind::Points, 72.0)),
        Quantity::Percent => NumberField::new(label.to_owned(), Bind::given(value)).unit_kind(UnitKind::Percent),
        Quantity::Degrees => NumberField::new(label.to_owned(), Bind::given(value)).unit_kind(UnitKind::Degrees),
        Quantity::Plain { decimals } => NumberField::new(label.to_owned(), Bind::given(value)).commit_decimals(decimals),
    };
    // The up and down step halves at the field's start, as the app's spinners had: inside its box, or before it.
    let mut stepped = None;
    let at = match at {
        Some(at) if steps_outside => {
            let halves = Rect::from_min_size(at.min, vec2(STEP_W, at.height()));
            // The value is in points for a length, whose step is in the shown unit.
            let by = match quantity {
                Quantity::Length(unit) => step.map_or(crate::widgets::NumKind::Measure(unit).step(), |s| s * unit.points()),
                _ => step.unwrap_or(1.0),
            };
            stepped = step_halves(ui, halves, id, label, by, enabled);
            Some(Rect::from_min_max(egui::pos2(halves.max.x, at.min.y), at.max))
        }
        at => at,
    };
    let arrows = if steps_outside && at.is_some() { StepArrows::Hidden } else { StepArrows::Leading };
    let mut field = field.id(id).enabled(enabled).derived(derived).step_arrows(arrows);
    if let Some(owner) = edit_target {
        field = field.edit_target(owner);
    }
    if let Some(range) = range.clone() {
        field = field.range(range);
    }
    if let Some(step) = step {
        field = field.step(step);
    }
    if !rows.is_empty() {
        field = field.presets(&rows);
    }
    if revert_refused {
        field = field.cancel_rejected_submit();
    }
    let out = match at {
        Some(at) => field.show_at(ui, at),
        None => field.show(ui),
    };
    // A step half pressed in the pass that commits typed text steps from that text.
    let committed = out.edit.events.committed().copied();
    if let Some(by) = stepped
        && let Some(v) = committed.flatten().filter(|v| v.is_finite()).or(value)
    {
        return Some(Some(clamp(v + by)));
    }
    match (committed, out.preset) {
        (_, Some(NumberPick::Choice(IGNORE))) if ignore.is_some() => Some(None),
        (Some(Some(v)), _) if v.is_finite() => Some(Some(v)),
        (Some(None), _) if ignore.is_some() => Some(None),
        (_, Some(NumberPick::Number(v))) => Some(Some(clamp(v))),
        _ => None,
    }
}

/// How a presets row writes `v`: as the field writes it.
fn preset_label(quantity: Quantity, v: f64) -> String {
    match quantity {
        Quantity::Length(unit) => format_measure(v, unit),
        Quantity::Points => crate::widgets::NumKind::Points { decimals: 3 }.format(v),
        Quantity::Percent => crate::widgets::NumKind::Number { suffix: "%", decimals: 2 }.format(v),
        Quantity::Degrees => crate::widgets::NumKind::Number { suffix: "°", decimals: 2 }.format(v),
        Quantity::Plain { decimals } => crate::widgets::NumKind::Number { suffix: "", decimals }.format(v),
    }
}

/// A number field after its icon, as the panels lay a field out: the icon at `icon_at` (the field's label is its
/// tooltip) and the field at `field_at`. What the field did, as [`number_field`].
pub(crate) fn icon_number(
    ui: &mut egui::Ui,
    icon_at: Rect,
    field_at: Rect,
    id: egui::Id,
    artwork: &'static str,
    n: Number<'_>,
) -> Option<Option<f64>> {
    // The icon shows the field's name as its tooltip but is not a second accessible node of that name: the field
    // itself is named.
    icon_tip(ui, icon_at, artwork, n.label, n.enabled);
    number_field(ui, Some(field_at), id, n)
}

/// A select at `at` (or in the flow) named `label`, over `choices` (value and shown label), showing `current`
/// (`None` for none of them, with `placeholder` when given): the value picked this pass.
pub(crate) fn choice<T: craft_behavior::Value>(
    ui: &mut egui::Ui,
    at: Option<Rect>,
    id: egui::Id,
    label: &str,
    current: Option<T>,
    choices: &[(T, String)],
    placeholder: Option<&str>,
) -> Option<T> {
    let entries: Vec<Entry<T>> = choices.iter().map(|(value, shown)| Entry::new(value.clone(), shown.clone())).collect();
    select(ui, at, id, Picker { label, current, entries: &entries, placeholder }, false)
}

/// What a select over `entries` shows: its name, the current value (`None` for none of them) and the text it shows
/// then.
struct Picker<'e, 'a, T> {
    label: &'a str,
    current: Option<T>,
    entries: &'e [Entry<T>],
    placeholder: Option<&'a str>,
}

/// The select `picker` at `at` (or in the flow); `searchable` puts a filter field over a long list. The value
/// picked this pass.
fn select<T: craft_behavior::Value>(ui: &mut egui::Ui, at: Option<Rect>, id: egui::Id, picker: Picker<'_, '_, T>, searchable: bool) -> Option<T> {
    let Picker { label, current, entries, placeholder } = picker;
    let held = current.map_or(Mixed::Mixed, Mixed::Same);
    let mut field = Select::new(label.to_owned(), Bind::given(held), entries).id(id);
    if let Some(placeholder) = placeholder {
        field = field.placeholder(placeholder.to_owned());
    }
    if searchable {
        field = field.searchable();
    }
    let out = match at {
        Some(at) => field.show_at(ui, at),
        None => field.show(ui),
    };
    out.events.committed().cloned()
}

/// A swatch's colour as a framework icon: its colour, a gradient's first stop, or the empty swatch for None.
pub(crate) fn swatch_icon(doc: &designcraft_doc::Document, name: &str) -> IconSpec<'static> {
    let (color, gradient) = crate::widgets::swatch_colors(doc, name, 1.0);
    match color.or(gradient.map(|(first, _)| first)) {
        Some(c) => IconSpec::swatch(Srgba::rgb(f32::from(c.r()) / 255.0, f32::from(c.g()) / 255.0, f32::from(c.b()) / 255.0)),
        None => IconSpec::empty_swatch(),
    }
}

/// A select of the document's swatches, each with its colour, at `at` (or in the flow), named `label`, showing
/// `current` (`placeholder` when it is none of them): the swatch picked this pass.
pub(crate) fn swatch_select(
    ui: &mut egui::Ui,
    at: Option<Rect>,
    id: egui::Id,
    label: &str,
    doc: &designcraft_doc::Document,
    current: Option<&str>,
    placeholder: Option<&str>,
) -> Option<String> {
    let entries: Vec<Entry<String>> =
        doc.swatches.iter().map(|sw| Entry::new(sw.name.clone(), sw.name.clone()).icon(swatch_icon(doc, &sw.name))).collect();
    let current = current.filter(|c| doc.swatches.iter().any(|sw| sw.name == *c)).map(str::to_owned);
    select(ui, at, id, Picker { label, current, entries: &entries, placeholder }, false)
}

/// The font style select of `family` at `at` (or in the flow), showing `current` (a style with axis settings shows
/// its axes, as the native field does): the style picked this pass. The styles come from the app's fonts.
pub(crate) fn font_style_select(app: &DesignApp, ui: &mut egui::Ui, at: Option<Rect>, id: egui::Id, family: &str, current: &str) -> Option<String> {
    font_style_select_in(app, ui, at, id, &crate::panels::fonts(app), crate::panels::font_scope(app), family, current)
}

/// [`font_style_select`] over `fonts`, the font database (in document scope `scope`) the styles are read from.
///
/// The styles are listed without loading the font while the select is closed: a catalogued variable font shows its Regular
/// style until the select is opened. Opening it (a click, or Enter or Space on it) loads the font once, which finds its
/// named instances, and the list then holds them until it is closed: a family whose font file has gone is not tried again
/// every frame of the open list, but opening the list again (or drawing the select again after it was hidden for a frame,
/// or in another scope) tries again.
#[allow(clippy::too_many_arguments)]
pub(crate) fn font_style_select_in(
    app: &DesignApp,
    ui: &mut egui::Ui,
    at: Option<Rect>,
    id: egui::Id,
    fonts: &designcraft_fonts::ScopedFonts<'_>,
    scope: u32,
    family: &str,
    current: &str,
) -> Option<String> {
    /// The styles read when the list was opened: the family and scope they are of, the last frame the select was drawn in, whether
    /// the list is open, and the styles.
    #[derive(Clone)]
    struct Opened {
        family: String,
        scope: u32,
        frame: u64,
        open: bool,
        styles: Vec<String>,
    }
    let key = id.with(("font_style_opened", scope));
    let frame = ui.ctx().cumulative_frame_nr();
    // What the last pass left: still valid while the select was drawn in the frame before this one, for this family.
    let held = ui
        .data(|data| data.get_temp::<Opened>(key))
        .filter(|o| o.open && o.family == family && o.scope == scope && o.frame.saturating_add(1) >= frame);
    let styles = held.as_ref().map_or_else(|| fonts.styles(family), |o| o.styles.clone());
    let entries: Vec<Entry<String>> = styles.iter().map(|s| Entry::new(s.clone(), s.clone())).collect();
    let label = crate::i18n::tr(&app.ui.language, "Font Style");
    let selected = styles.iter().find(|s| *s == current).cloned();
    let field = Select::new(label.to_owned(), Bind::given(selected.map_or(Mixed::Mixed, Mixed::Same)), &entries)
        .id(id)
        .placeholder(crate::panels::style_shown(current));
    let out = match at {
        Some(at) => field.show_at(ui, at),
        None => field.show(ui),
    };
    let picked = out.events.committed().cloned();
    // Its list is open while a popup layer of the last frame hangs from the select. Opening it loads the font, which finds the
    // named instances, once; the list then keeps what that found until it is closed.
    let ctx = ui.ctx().clone();
    let open = picked.is_none()
        && craft_ui_widgets::runtime::overlay::top(&ctx)
            .and_then(|top| craft_ui_widgets::runtime::overlay::entry(&ctx, top))
            .is_some_and(|entry| !entry.rank.is_modal() && entry.anchor.is_some_and(|anchor| anchor.intersects(out.response.rect)));
    if open {
        let styles = match held {
            Some(held) => held.styles,
            None => {
                let _ = fonts.face(family, current);
                fonts.styles(family)
            }
        };
        ui.data_mut(|data| data.insert_temp(key, Opened { family: family.to_owned(), scope, frame, open: true, styles }));
    } else {
        ui.data_mut(|data| data.remove::<Opened>(key));
    }
    picked
}

/// A check box at `at` (or in the flow) labelled `label`, its label shown after the box: its new value when it was
/// toggled this pass.
pub(crate) fn check(ui: &mut egui::Ui, at: Option<Rect>, id: egui::Id, label: &str, value: bool, enabled: bool) -> Option<bool> {
    let field = Checkbox::new(Bind::given(value)).id(id).label(label.to_owned()).enabled(enabled);
    let out = match at {
        // A check box shows its label after the box only in the flow (`show_at` draws the box alone), so a placed one
        // is shown in a flow of its own over `at`.
        Some(at) => {
            let layout = egui::Layout::left_to_right(egui::Align::Center);
            ui.scope_builder(egui::UiBuilder::new().max_rect(at).layout(layout), |ui| field.show(ui)).inner
        }
        None => field.show(ui),
    };
    out.events.committed().copied().filter(|v| *v != value)
}

/// The width a push button labelled `label` takes to show its whole label, padding included.
pub(crate) fn button_width(ui: &egui::Ui, label: &str) -> f32 {
    Button::new(label.to_owned()).measure_in(ui, craft_behavior::Proposal::Ideal).x.ceil()
}

/// A push button at `at` (or in the flow) labelled `label`.
pub(crate) fn button(ui: &mut egui::Ui, at: Option<Rect>, id: egui::Id, label: &str, enabled: bool) -> ButtonOutput {
    let field = Button::new(label.to_owned()).id(id).enabled(enabled);
    match at {
        Some(at) => field.show_at(ui, at),
        None => field.show(ui),
    }
}

/// The width [`caption`] takes to show the whole of `text`.
pub(crate) fn caption_width(ui: &egui::Ui, text: &str) -> f32 {
    Text::new(text.to_owned()).measure_in(ui, craft_behavior::Proposal::Ideal).x.ceil()
}

/// Text in the panel's caption look at `at` (or in the flow).
pub(crate) fn caption(ui: &mut egui::Ui, at: Option<Rect>, text: &str) {
    let text = Text::new(text.to_owned());
    match at {
        Some(at) => text.show_at(ui, at),
        None => text.show(ui),
    };
}

/// A menu row: its label, whether it shows checked (`None` for a command row), and whether it can run.
pub(crate) struct MenuRow<'a, K> {
    pub(crate) key: K,
    pub(crate) label: &'a str,
    pub(crate) checked: Option<bool>,
    pub(crate) enabled: bool,
    /// The shortcut text the row shows at its end.
    pub(crate) shortcut: Option<String>,
}

/// The menu `label` opened by a click on `opener`, its rows in groups set off by dividers: the key of the row run
/// this pass.
pub(crate) fn menu<K: Clone>(ui: &mut egui::Ui, id: egui::Id, label: &str, opener: &ButtonOutput, groups: &[Vec<MenuRow<'_, K>>]) -> Option<K> {
    Menu::new(label.to_owned())
        .id(id)
        .opened_by(opener, Trigger::Click)
        .show(ui, |ui, _| {
            let mut ran = None;
            for (g, rows) in groups.iter().enumerate() {
                if g > 0 {
                    Divider::horizontal().show(ui);
                }
                for (r, row) in rows.iter().enumerate() {
                    let mut item = MenuItem::new(row.label.to_owned()).id(id.with(("row", g, r))).enabled(row.enabled);
                    if let Some(on) = row.checked {
                        item = item.check(on);
                    }
                    if let Some(shortcut) = &row.shortcut {
                        item = item.shortcut(shortcut.clone());
                    }
                    if item.show(ui).ran {
                        ran = Some(row.key.clone());
                    }
                }
            }
            ran
        })
        .inner
        .flatten()
}

/// The framework's unit for a document unit, or `None` when its number field cannot show it as the app does.
pub(crate) fn unit_kind(unit: Unit) -> Option<UnitKind> {
    Some(match unit {
        Unit::Points => UnitKind::Points,
        Unit::Inches | Unit::InchesDecimal => UnitKind::Inches,
        Unit::Millimeters => UnitKind::Millimetres,
        Unit::Centimeters => UnitKind::Centimetres,
        // Picas: the framework shows and reads decimal picas ("1.5 pica") and refuses the app's `1p6`. A cicero (12
        // didot points), an agate, Q, Ha and pixels have no kind in the framework. These fields are text fields over
        // the app's own measure spelling instead.
        Unit::Picas | Unit::Ciceros | Unit::Agates | Unit::Pixels | Unit::Q | Unit::Ha => return None,
    })
}

/// A length in points as the app writes and reads it in a document unit: `format_measure` and `parse_measure`, the
/// spelling of every measurement field of the app (`3p6`, `2c4`, `12 pt + 1p`). Empty text is no value.
#[derive(Clone)]
pub(crate) struct MeasureCodec {
    unit: Unit,
    /// The value is derived (automatic leading): it shows in parentheses, as "(14.4 pt)".
    derived: bool,
}

impl MeasureCodec {
    /// The codec of a length shown in `unit` as the app writes it.
    pub(crate) fn new(unit: Unit) -> Self {
        Self { unit, derived: false }
    }
}

impl Codec for MeasureCodec {
    type Value = Option<f64>;

    fn format(&self, value: &Option<f64>) -> String {
        let shown = value.filter(|v| v.is_finite()).map(|v| format_measure(v, self.unit)).unwrap_or_default();
        if self.derived && !shown.is_empty() { format!("({shown})") } else { shown }
    }

    fn parse(&self, text: &str, _start: &Option<f64>) -> Result<Option<f64>, NotAValue> {
        // An emptied field is no value: the caller unsets a value that may be unset and keeps any other.
        if text.trim().is_empty() {
            return Ok(None);
        }
        let text = text.trim().trim_start_matches('(').trim_end_matches(')');
        parse_measure(text, self.unit).map(Some).map_err(|_| NotAValue)
    }
}

/// What a length field edits: a value in points, the document unit it is shown in, and the range a value stays in.
pub(crate) struct Length {
    /// The value, in points; `None` for no value (several guides).
    pub(crate) value: Option<f64>,
    /// The document unit the field shows.
    pub(crate) unit: Unit,
    /// The range a committed value stays in, in points.
    pub(crate) range: Option<RangeInclusive<f64>>,
}

/// One length field at `at`, named `label`: what it committed this pass (points), and the rect of its text part as
/// the framework laid it out (the element whose node is the spin button or the text input; the component's box for
/// anything else), for the tests and the control channel.
pub(crate) fn length_field(ui: &mut egui::Ui, at: Rect, id: egui::Id, label: &str, length: Length, enabled: bool) -> (Option<f64>, Rect) {
    length_field_for_target(ui, at, id, label, length, enabled, None)
}

pub(crate) fn length_field_for_target(
    ui: &mut egui::Ui,
    at: Rect,
    id: egui::Id,
    label: &str,
    length: Length,
    enabled: bool,
    target: Option<egui::Id>,
) -> (Option<f64>, Rect) {
    let Length { value, unit, range } = length;
    let (committed, recorded) = craft_ui_widgets::runtime::inspect::record(ui, id.with("record"), |ui| match unit_kind(unit) {
        Some(shown) => {
            // The arrow and wheel step the native field had (1 pt, 1/16 in, 1 mm), in the shown unit the framework
            // steps in.
            let step = crate::widgets::NumKind::Measure(unit).step() / unit.points();
            let mut field = NumberField::length(label.to_owned(), Bind::given(value), LengthUnits::new(UnitKind::Points, shown, 72.0))
                .id(id)
                .step(step)
                .step_arrows(StepArrows::Leading)
                .enabled(enabled);
            if let Some(range) = range.clone() {
                field = field.range(range);
            }
            if let Some(target) = target {
                field = field.edit_target(target);
            }
            field.show_at(ui, at).edit.events.committed().copied().flatten()
        }
        // TextField has no edit-target property in this pin. Give the text field and its step buttons a target-scoped ID.
        None => measure_text(ui, Some(at), target.map_or(id, |target| id.with(target)), label, value, unit, enabled, false, false)
            .flatten()
            .map(|v| range.as_ref().map_or(v, |range| v.clamp(*range.start(), *range.end()))),
    });
    let mut rect = at;
    if let Some(recorded) = recorded {
        rect = recorded.elements.first().map_or(at, |element| element.rect);
        for element in &recorded.elements {
            let Some(facts) = &element.facts else { continue };
            if facts.role == "SpinButton" || facts.role == "TextInput" {
                rect = recorded.hits.iter().find(|hit| hit.owner == element.id && hit.part == element.part).map_or(element.rect, |hit| hit.rect);
                break;
            }
        }
    }
    (committed.filter(|v| v.is_finite()), rect)
}

/// Object fields keep same-target drafts through value changes, never across documents, objects, or direct selection.
pub(crate) fn object_edit_target(app: &DesignApp) -> Option<egui::Id> {
    app.session.active().map(|st| {
        let sel = &st.selection;
        egui::Id::unique((st.uid, st.identity_epoch, &sel.items, sel.content, &sel.anchors, &sel.wrap_anchors))
    })
}

/// Text fields keep a draft only while the same text stays selected: a new selection, caret, story, frame or table
/// cell drops an unfinished edit instead of committing it to the new target.
pub(crate) fn text_edit_target(app: &DesignApp) -> Option<egui::Id> {
    app.session.active().map(|st| {
        let sel = &st.selection;
        egui::Id::unique(("text-edit", st.uid, st.identity_epoch, &sel.items, format!("{:?}{:?}", sel.text, sel.cells)))
    })
}

/// Guide fields are tied to the guide's document incarnation and the locator used by `guide.move`, not its position.
pub(crate) fn guide_edit_target(app: &DesignApp, guide: crate::panels::GuideField) -> Option<egui::Id> {
    app.session.active().map(|st| egui::Id::unique(("guide-edit", st.uid, st.identity_epoch, guide.guide, guide.row())))
}

/// The four transform fields of the panel's block `block` and their captions, reporting what one of them committed as
/// the params of `transform.set` (`{x?, y?, width?, height?}`, in points, about the reference point `rp`). Empty when
/// no field committed this pass. A locked selection's fields are disabled: `transform.set` itself moves a locked
/// frame, so the disabled field is the guard.
pub(crate) fn rows(app: &mut DesignApp, ui: &mut egui::Ui, block: Rect, i: &SelInfo, rp: u8, constrain: bool) -> Map<String, Value> {
    let mut set = Map::new();
    let target = object_edit_target(app);
    let unit = crate::panels::properties::units(app);
    let r = i.page_rect;
    let (fx, fy) = ((rp % 3) as f64 / 2.0, (rp / 3) as f64 / 2.0);
    let values = [("x", r.x0 + r.width() * fx), ("y", r.y0 + r.height() * fy), ("width", r.width()), ("height", r.height())];
    let grid =
        [[("x", "X:", 40.0, 18.0, 59.0), ("width", "W:", 120.0, 19.0, 140.0)], [("y", "Y:", 40.0, 18.0, 59.0), ("height", "H:", 120.0, 19.0, 140.0)]];
    app.framework_fields.clear();
    for (row, cells) in grid.into_iter().enumerate() {
        let yy = row as f32 * 25.0;
        for (key, caption, cx, cw, x) in cells {
            Text::new(caption).show_at(ui, crate::panels::properties::sub(block, cx, yy, cw, crate::widgets::FIELD_H));
            let value = values.iter().find(|(k, _)| *k == key).map_or(0.0, |(_, v)| *v);
            let at = Rect::from_min_size(block.min + vec2(x, yy), vec2(54.0, crate::widgets::FIELD_H));
            let label = crate::i18n::tr(&app.ui.language, caption.trim_end_matches(':')).to_owned();
            let id = ui.scope_id().with(("framework-transform", key));
            let (committed, rect) = length_field_for_target(ui, at, id, &label, Length { value: Some(value), unit, range: None }, !i.locked, target);
            app.framework_fields.push((key.to_string(), rect));
            let Some(committed) = committed else { continue };
            set.insert(key.into(), json!(committed));
            // Constrain proportions: the other side follows by the same ratio, as the native link does.
            if constrain && matches!(key, "width" | "height") {
                let (other, from) = if key == "width" { ("height", r.height()) } else { ("width", r.width()) };
                if from > 1e-9 && value > 0.0 {
                    set.insert(other.into(), json!(from * (committed / value)));
                }
            }
        }
    }
    set
}

/// The rects of the transform fields from the last pass, for the control channel's `ui.inspect`.
pub(crate) fn inspect(app: &DesignApp) -> Value {
    Value::Object(
        app.framework_fields.iter().map(|(key, rect)| (key.clone(), json!([rect.left(), rect.top(), rect.width(), rect.height()]))).collect(),
    )
}

#[cfg(test)]
mod synthetic_input_tests {
    use super::*;
    use craft_window_sdk::system::{SystemWindows, WindowSystem};

    /// The test windows' platform tells nothing about the mouse buttons or Cmd, and passes the rest through to the
    /// running platform's services.
    #[test]
    fn synthetic_input_reports_no_buttons_or_command_and_forwards_the_rest() {
        let system = SyntheticInput;
        assert_eq!(system.buttons_held(), None, "a test's drags are its own events, never the OS's buttons");
        assert_eq!(system.command_held(), None);
        assert_eq!(system.desktop_pointer(), SystemWindows.desktop_pointer());
        assert_eq!(system.monitors(), SystemWindows.monitors());
        // The input method's answer is the running platform's; asked, never compared (it touches AppKit on the Mac).
        let _ = system.discard_marked_text();
    }
}
