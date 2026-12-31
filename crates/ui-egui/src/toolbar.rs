//! The Tools panel (left): single or double column, tool groups with flyouts, fill/stroke proxy,
//! screen mode buttons.

use designcraft_tools::TOOL_GROUPS;
use serde_json::{Value, json};

use crate::DesignApp;

/// Draws the adaptive Tools panel with localized tool flyouts, fill/stroke controls and
/// screen-mode buttons; flyout rows accommodate translated labels and their shortcuts.
pub fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::show(app, ui);
}

/// The View Options flyout's labels, by position (separators keep theirs empty).
const VIEW_OPTIONS: [&str; 8] = ["Frame Edges", "Rulers", "", "Guides", "Smart Guides", "Baseline Grid", "", "Hidden Characters"];

/// The Object › Transform command a double-clicked tool opens (the Selection tool opens Move).
fn transform_dialog_of(tool: &str) -> Option<&'static str> {
    match tool {
        "selection" => Some("transform.move"),
        "rotate" => Some("transform.rotate"),
        "scale" => Some("transform.scale"),
        "shear" => Some("transform.shear"),
        _ => None,
    }
}

/// The View command a double-clicked navigation tool runs, as in InDesign: Zoom shows the document at Actual Size, Hand
/// fits the spread in the window.
fn view_command_of(tool: &str) -> Option<&'static str> {
    match tool {
        "zoom" => Some("view.actualSize"),
        "hand" => Some("view.fitSpread"),
        _ => None,
    }
}

/// D and Shift+X act on text when colour edits do ([`crate::panels::colors_affect_text`]) or a
/// text selection is kept, also the one that started a drag across cells: they have no cell route.
fn color_keys_affect_text(app: &DesignApp) -> bool {
    crate::panels::colors_affect_text(app) || app.session.active().is_some_and(|st| st.selection.text.is_some())
}

/// Default Fill and Stroke (D): text gets a black fill and no stroke, objects no fill and a black
/// stroke (see [`color_keys_affect_text`]).
pub(crate) fn default_fill_stroke(app: &mut DesignApp) -> Result<Value, String> {
    if color_keys_affect_text(app) {
        let attrs = json!({"fill": "[Black]", "fillTint": 1.0, "stroke": "[None]", "strokeTint": 1.0});
        return app.run("type.char", json!({ "attrs": attrs }));
    }
    app.run("object.defaultFillStroke", json!({}))
}

/// Swap Fill and Stroke (Shift+X): the text's fill and stroke, or each selected object's, trade
/// places, tints included.
pub(crate) fn swap_fill_stroke(app: &mut DesignApp) -> Result<Value, String> {
    if color_keys_affect_text(app) { app.run("type.swapFillStroke", json!({})) } else { app.run("object.swapFillStroke", json!({})) }
}

/// Fill/Stroke toggle (X): brings the other of fill and stroke to the front of the proxy.
pub(crate) fn toggle_fill_stroke(app: &mut DesignApp) -> Result<Value, String> {
    app.ui.stroke_front = !app.ui.stroke_front;
    Ok(json!({"strokeFront": app.ui.stroke_front}))
}

/// Apply Color (,): the colour applied last ([Black] at first) to the fill or stroke in front.
pub(crate) fn apply_color(app: &mut DesignApp) -> Result<Value, String> {
    let sw = app.ui.last_color.clone().filter(|s| app.session.active().is_some_and(|d| d.doc.swatch(s).is_some()));
    crate::panels::apply_swatch(app, app.ui.stroke_front, sw.as_deref().unwrap_or("[Black]"), None)
}

/// Apply Gradient (.): the gradient applied last, else the document's first gradient swatch, else
/// a new white-to-black gradient (InDesign's default), on the fill or stroke in front.
pub(crate) fn apply_gradient(app: &mut DesignApp) -> Result<Value, String> {
    let st = app.session.active().ok_or("no document")?;
    let known = app
        .ui
        .last_gradient
        .clone()
        .filter(|s| designcraft_color::swatch::resolve_gradient(&st.doc.swatches, s).is_some())
        .or_else(|| st.doc.swatches.iter().find(|w| matches!(w.value, designcraft_color::SwatchValue::Gradient { .. })).map(|w| w.name.clone()));
    let stroke = app.ui.stroke_front;
    if let Some(sw) = known {
        return crate::panels::apply_swatch(app, stroke, &sw, None);
    }
    if crate::panels::colors_affect_text(app) {
        return Err("no gradient to apply yet: make one in the Gradient panel".into());
    }
    let stops = json!([{"location": 0, "color": "#ffffff"}, {"location": 100, "color": "#000000"}]);
    let r = app.run("object.gradient", json!({"stops": stops, "target": if stroke { "stroke" } else { "fill" }}))?;
    if let Some(sw) = r["swatch"].as_str() {
        app.ui.last_gradient = Some(sw.to_string());
    }
    Ok(r)
}

/// Apply None (/): to the fill or the stroke, whichever is in front of the proxy, of the text or
/// the objects.
pub(crate) fn apply_none(app: &mut DesignApp) -> Result<Value, String> {
    crate::panels::apply_swatch(app, app.ui.stroke_front, "[None]", None)
}

/// The tools as framework commands, for the board in the language `lang`: each tool's own keymap command
/// (`keys::tool`), its translated label, its artwork's name and the bindings `keymap` (the app's, with the user's
/// overrides) gives it. Each def says the app runs its keys itself (`Dispatch::App`): the Tools rail's tooltips and
/// flyout rows show the chords while the app's keymap stays the one dispatcher of every key, and the board matches none
/// of them. One catalog per language, built again with a new generation when the keymap's platform or the user's
/// overrides change, so a rebound tool shows its new chord. `None` when the board refuses the rows (a repeated id).
pub(crate) fn tool_catalog(lang: &str, keymap: &craft_keymap::Keymap) -> Option<craft_ui_widgets::runtime::commands::AppCatalog> {
    use craft_ui::runtime::commands::Dispatch;
    use craft_ui_widgets::runtime::commands::AppCatalog;
    use std::hash::{Hash as _, Hasher as _};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, PoisonError};
    /// Each language's catalog, with the hash of the platform and overrides it was built under.
    static CATALOGS: Mutex<Vec<(String, u64, AppCatalog)>> = Mutex::new(Vec::new());
    /// A new generation for every catalog built, below `quick_apply_catalog`'s, which count from 1 << 32.
    static GENERATION: AtomicU64 = AtomicU64::new(1);
    // The keymap's bindings follow its platform (the web build learns it on the first frame) and the user's overrides.
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    keymap.platform().hash(&mut hasher);
    keymap.overrides().iter().for_each(|entry| entry.hash(&mut hasher));
    let overrides = hasher.finish();
    let mut catalogs = CATALOGS.lock().unwrap_or_else(PoisonError::into_inner);
    let held = catalogs.iter().position(|(code, _, _)| code == lang);
    if let Some((_, _, catalog)) = held.and_then(|at| catalogs.get(at)).filter(|(_, hash, _)| *hash == overrides) {
        return Some(catalog.clone());
    }
    let defs: Vec<craft_keymap::CommandDef> = crate::keys::catalog()
        .iter()
        .filter_map(|def| {
            let tool = crate::keys::tool_of(&def.command)?;
            let icon = TOOL_GROUPS.iter().flat_map(|g| g.iter()).find(|t| t.id == tool).and_then(|t| crate::icons::registered(t.icon));
            let mut def = def.clone();
            def.defaults = keymap.bindings(&def.command);
            def.label = crate::i18n::tr(lang, &def.label).to_owned();
            if let Some(icon) = icon {
                def = def.with_icon(icon);
            }
            Some(def.with_dispatch(Dispatch::App))
        })
        .chain(crate::panels::special_characters::view_defs(lang))
        .chain(crate::panels::separations::menu_defs(lang))
        .chain([crate::panels::properties::paragraph_menu::menu_command_def(lang), crate::panels::trap_presets::menu_command_def(lang)])
        .chain(crate::panels::preflight::menu_defs(lang))
        .collect();
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
    let catalog = match AppCatalog::new(defs, generation) {
        Ok(catalog) => catalog,
        // The board refuses a repeated id; with none, the frame has no app catalog and the rail resolves no tool.
        Err(error) => {
            log::warn!("the tool commands are not on the framework's board: {error}");
            return None;
        }
    };
    let entry = (lang.to_owned(), overrides, catalog.clone());
    match held.and_then(|at| catalogs.get_mut(at)) {
        Some(slot) => *slot = entry,
        None => catalogs.push(entry),
    }
    Some(catalog)
}

/// The Tools panel on the framework: the tool rail with its slots and flyouts, and under it, in the rail's footer, the
/// fill and stroke pair, Formatting affects container or text, the apply buttons, View Options and the Screen Mode.
/// The same commands, tool state and dialogs as the native panel.
mod framework {
    use super::{VIEW_OPTIONS, transform_dialog_of, view_command_of};
    use crate::DesignApp;
    use crate::framework_transform::{self as kit, MenuRow};
    use crate::theme::Tokens;
    use craft_behavior::Mixed;
    use craft_color_ui::ui::{Paint, PairWell, SwatchPair, Well};
    use craft_theme::{ControlSize, Srgba};
    use craft_ui_panels::docking::{DockGrid, DockSizes};
    use craft_ui_panels::rails::{LastUsed, RailDensity, RailFooter, RailTool, ToolRail, ToolSlot};
    use craft_ui_widgets::buttons::{ButtonOutput, IconButton};
    use craft_ui_widgets::contract::{Bind, Pad, Props as _, Show as _, ShowContainer as _, Tracked, Trigger};
    use craft_ui_widgets::display::Divider;
    use craft_ui_widgets::layout::RowAlign;
    use craft_ui_widgets::layout_components::{Row, Stack};
    use craft_ui_widgets::menu::{Menu, MenuItem};
    use craft_ui_widgets::primitives::{Glyph, IconSpec};
    use craft_ui_widgets::style::{GlyphRole, UiTokens};
    use designcraft_tools::{SPLIT_IN_TWO_COLUMNS, TOOL_GROUPS, ToolInfo};
    use egui::{Color32, Rect, Ui, vec2};
    use serde_json::{Value, json};
    use std::sync::OnceLock;

    /// Every tool in the panel's order: a tool's place here is its id on the rail.
    fn tools() -> &'static [&'static ToolInfo] {
        static ALL: OnceLock<Vec<&'static ToolInfo>> = OnceLock::new();
        ALL.get_or_init(|| TOOL_GROUPS.iter().flat_map(|group| group.iter()).collect())
    }

    /// The rail's slots in `columns` columns: a slot per tool group (its current tool shown, the others in its
    /// flyout), or, in two columns, a slot per tool of a group InDesign lays out tool by tool. An empty group ends the
    /// group of slots before it.
    fn slots(columns: usize) -> Vec<ToolSlot<u8>> {
        let all = tools();
        let tool = |info: &ToolInfo| {
            let at = all.iter().position(|t| t.id == info.id).unwrap_or(0);
            // The app's own icon, boxed for the rail's `size.icon.lg` glyph: the framework's icon sets have no InDesign
            // tool drawings.
            RailTool::new(at as u8, crate::keys::tool(info.id)).icon(IconSpec::svg(crate::icons::boxed_id(info.icon)))
        };
        let mut slots: Vec<ToolSlot<u8>> = Vec::new();
        for (gi, group) in TOOL_GROUPS.iter().enumerate() {
            let Some(first) = group.first() else {
                if let Some(last) = slots.last_mut() {
                    last.group_end = true;
                }
                continue;
            };
            let id = |k: usize| (gi * 16 + k) as u32;
            if columns == 2 && SPLIT_IN_TWO_COLUMNS.contains(&first.id) {
                slots.extend(group.iter().enumerate().map(|(k, info)| ToolSlot::new(id(k), vec![tool(info)])));
            } else {
                slots.push(ToolSlot::new(id(0), group.iter().map(tool).collect()));
            }
        }
        slots
    }

    thread_local! {
        /// The slots in one and in two columns, kept so the rail's memoized grid replays while they stay the same.
        static SLOTS: [Tracked<Vec<ToolSlot<u8>>>; 2] = [Tracked::new(slots(1)), Tracked::new(slots(2))];
        /// The tool each slot showed last: none, so a slot shows its current tool, else its first, as the native
        /// panel does.
        static LAST_USED: Tracked<LastUsed<u8>> = Tracked::new(LastUsed::default());
    }

    /// The Tools panel: one column unless the preference or a window too short for one asks for two.
    pub(super) fn show(app: &mut DesignApp, ui: &mut Ui) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        let all = tools();
        let current = all.iter().position(|t| t.id == app.session.tool_id()).map_or(u8::MAX, |at| at as u8);
        // A held activation belongs to this document incarnation and ordered selection: a new target is a new rail.
        let target =
            app.session.active().map(|st| format!("{:?}", (st.uid, st.identity_epoch, &st.selection.items, &st.selection.text, &st.selection.cells)));
        // A held activation also belongs to one layout of the rail: a reflow to another column count is a new rail, so a
        // press held across it is retired rather than activating at its slot's new place.
        let rail_id = |cols: usize| egui::Id::unique(("tools-rail", &target, cols));
        let toggle_h = 24.0;
        // The panel is filled and edged as main's were: without a frame the window's background showed through the rail
        // as a black strip, with the tools touching the window's edge.
        let t = Tokens::get(ui.ctx());
        let frame = egui::Frame::NONE.fill(t.panel).stroke(egui::Stroke::new(1.0, t.divider));
        SLOTS.with(|slots| {
            LAST_USED.with(|last| {
                let sizes = DockSizes::of_scope(ui);
                // InDesign's tools are a control high (the native panel's 24 pt buttons), denser than the rail's regular
                // step: the dense grid sizes the panel's columns as the dense rail lays them out.
                let grid = |cols: usize| DockGrid::rail(slots[cols - 1].len()).density(RailDensity::Dense).resolved(&sizes);
                // The rail in `cols` columns. The grid centres its buttons in the column's padding already, so the rail
                // takes no padding of its own: its footer gets the column's whole width, which the Fill and Stroke pair
                // (wider than a dense button) needs to show whole in one column, as the native panel's did.
                let rail = |cols: usize| {
                    ToolRail::new(tr("Tools"), &slots[cols - 1], &current, last).id(rail_id(cols)).density(RailDensity::Dense).pad(Pad::None)
                };
                // A single column that doesn't fit the window's height becomes two, without changing the preference.
                let crowded = !app.ui.tools_double_column && {
                    let width = grid(1).width(1);
                    let tall = rail(1).measure_rail(ui, width, |ui, at| footer(app, ui, at)).y;
                    tall > ui.available_height() - toggle_h
                };
                let cols = if app.ui.tools_double_column || crowded { 2 } else { 1 };
                // egui keeps the room of the panel's separator line in the frame's outer margin on its inner edge (the
                // noninteractive stroke's width, rounded: `Panel::resolve_frame`), so the panel is that much wider than the
                // rail's grid: the rail takes as many columns as the width it gets holds, and at two columns less a point it
                // laid out one.
                let separator = ui.style().visuals.widgets.noninteractive.bg_stroke.width.round();
                // The frame is filled and edged, so its insets come off the room the rail's grid gets: add them back.
                let frame_room = frame.total_margin().sum().x;
                let width = grid(cols).width(cols as u16) + separator + frame_room;
                egui::Panel::left("tools").exact_size(width).resizable(false).frame(frame).show(ui, |ui| {
                    Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                        let icon = if cols == 1 { "double-chevron-right" } else { "double-chevron-left" };
                        let label = tr("Toggle double column");
                        let toggled = IconButton::new(IconSpec::svg(crate::icons::id(icon)))
                            .id(egui::Id::unique("tools-double-column"))
                            .label(label.clone())
                            .tooltip(label)
                            .size(ControlSize::Sm)
                            .glyphs(GlyphRole::Tool)
                            .enabled(!crowded)
                            .show(ui)
                            .clicked();
                        if toggled {
                            app.ui.tools_double_column = !app.ui.tools_double_column;
                        }
                    });
                    let out = rail(cols).show_rail(ui, |ui, at| footer(app, ui, at));
                    if let Some(at) = out.select {
                        app.select_tool(all[usize::from(at)].id);
                    }
                    // A double click: Polygon Settings for a polygon tool, a transform tool's Object › Transform dialog,
                    // Actual Size for the Zoom tool and Fit Spread in Window for the Hand tool.
                    if let Some(at) = out.double_clicked {
                        let id = all[usize::from(at)].id;
                        if let Some(cmd) = view_command_of(id) {
                            crate::menus::activate(app, cmd, &Value::Null);
                        }
                        if matches!(id, "polygon" | "polygonFrame") {
                            let cur = app.session.execute("tool.polygonSettings", &json!({})).unwrap_or_default();
                            app.ui.dialog = Some(crate::dialogs::Dialog::new("polygonSettings", cur));
                        }
                        if let Some(cmd) = transform_dialog_of(id) {
                            crate::menus::activate(app, cmd, &Value::Null);
                        }
                    }
                });
            });
        });
    }

    /// What an apply button paints: the colour applied last, a gradient, or None.
    #[derive(craft_ui::contract::MemoProps)]
    struct Apply {
        kind: u8,
        /// The colour applied last, `[r, g, b]`, when there is one.
        last: bool,
        r: u8,
        g: u8,
        b: u8,
    }

    impl Glyph for Apply {
        fn paint(&self, painter: &egui::Painter, _: &UiTokens, rect: Rect, _: Color32, _: bool) {
            let chip = Rect::from_center_size(rect.center(), vec2(13.0, 13.0));
            match self.kind {
                0 => {
                    painter.rect_filled(chip, 0.0, if self.last { Color32::from_rgb(self.r, self.g, self.b) } else { Color32::BLACK });
                }
                1 => crate::widgets::paint_chip(painter, chip, None, Some((Color32::WHITE, Color32::BLACK))),
                _ => crate::widgets::paint_chip(painter, chip, None, None),
            }
        }
    }

    /// The menu `label` a right click on `opener` opens, of `rows` (label and key): the key of the row run this pass.
    fn context_menu<K: Clone>(ui: &mut Ui, id: egui::Id, label: &str, opener: &ButtonOutput, rows: &[(String, K)]) -> Option<K> {
        Menu::new(label.to_owned())
            .id(id)
            .opened_by(opener, Trigger::Context)
            .show(ui, |ui, _| {
                let mut ran = None;
                for (k, (label, key)) in rows.iter().enumerate() {
                    if MenuItem::new(label.clone()).id(id.with(k)).show(ui).ran {
                        ran = Some(key.clone());
                    }
                }
                ran
            })
            .inner
            .flatten()
    }

    /// An icon button of the panel's artwork `icon` at the small icon side (`crate::icons::small_side`), named and tipped
    /// `label`, on while `on`.
    fn button(ui: &mut Ui, key: &str, icon: &'static str, label: &str, on: bool) -> ButtonOutput {
        IconButton::new(IconSpec::svg(crate::icons::id(icon)))
            .id(egui::Id::unique(("tools-footer", key)))
            .label(label.to_owned())
            .tooltip(label.to_owned())
            .selected(on)
            .size(ControlSize::Sm)
            .glyphs(GlyphRole::Tool)
            .show(ui)
    }

    /// What a well shows for swatch `name`: no paint for the None swatch, else its colour (see [`well_color`]).
    fn paint_of(doc: Option<&designcraft_doc::Document>, name: &str) -> Paint {
        if name == designcraft_color::swatch::NONE { Paint::None } else { Paint::Solid(well_color(doc, name)) }
    }

    /// The colour a swatch shows on a well: its colour, a gradient's first stop, or clear for None.
    fn well_color(doc: Option<&designcraft_doc::Document>, name: &str) -> Srgba {
        let (color, gradient) = doc.map_or((None, None), |d| crate::widgets::swatch_colors(d, name, 1.0));
        color
            .or(gradient.map(|(first, _)| first))
            .map_or(Srgba::new(0.0, 0.0, 0.0, 0.0), |c| Srgba::rgb(f32::from(c.r()) / 255.0, f32::from(c.g()) / 255.0, f32::from(c.b()) / 255.0))
    }

    /// The area under the tools (InDesign 2026 §3 group 5).
    fn footer(app: &mut DesignApp, ui: &mut Ui, at: RailFooter) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        let target = crate::panels::color_target(app);
        let doc = app.session.active().map(|d| d.doc.clone());
        let stroke_front = app.ui.stroke_front;
        let text_mode = crate::panels::colors_affect_text(app) || app.ui.formatting_affects_text;
        let (fill_sw, stroke_sw) = match &target {
            Some((fill, _, stroke, _)) => (fill.clone(), stroke.clone()),
            // Nothing selected: the colours new shapes are drawn with.
            None => doc.as_ref().map_or(("[None]".to_string(), "[Black]".to_string()), |d| {
                (d.settings.new_object.fill.clone(), d.settings.new_object.stroke.clone())
            }),
        };
        Stack::new().fill_width().show(ui, |ui, _| {
            // The Fill and Stroke proxy with Default Fill and Stroke and Swap over it; a click brings a box to the
            // front, a double click opens the Color Picker for it.
            let active = if stroke_front { Well::Secondary } else { Well::Primary };
            // The rail has no padding (see `show`): the footer's members sit at the middle of the column, under the
            // buttons, and the pair, wider than a dense button, keeps its whole width inside the column.
            Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                let wells = [
                    // A None swatch shows the "no colour" face, as the native panel's red slash did.
                    PairWell::paint(tr("Fill (X)"), Mixed::Same(paint_of(doc.as_deref(), &fill_sw))),
                    PairWell::paint(tr("Stroke (X)"), Mixed::Same(paint_of(doc.as_deref(), &stroke_sw))).ring(true),
                ];
                let pair = SwatchPair::new(tr("Fill and Stroke"), wells, Bind::given(active))
                    .id(egui::Id::unique("tools-fill-stroke"))
                    .default_button(tr("Default Fill and Stroke (D)"))
                    .swap_button(tr("Swap Fill and Stroke (Shift+X)"))
                    .popover(false)
                    .show(ui);
                if pair.defaults {
                    let _ = app.run("color.defaultFillStroke", json!({}));
                }
                if pair.swap {
                    let _ = app.run("color.swapFillStroke", json!({}));
                }
                if pair.activated {
                    app.ui.stroke_front = pair.active == Well::Secondary;
                }
                if let Some(well) = pair.double_clicked {
                    let stroke = well == Well::Secondary;
                    let current = if stroke { &stroke_sw } else { &fill_sw };
                    let mut fields = crate::panels::swatches::picker_fields(doc.as_ref().and_then(|d| d.resolve_color(current, 1.0)), stroke);
                    fields["text"] = json!(crate::panels::colors_affect_text(app));
                    if crate::panels::colors_affect_cells(app) {
                        fields["cells"] = json!(true);
                        fields["edges"] = crate::panels::cell_stroke_edges(app);
                    }
                    // A stroke with no edge chosen in the Stroke panel has nothing to edit.
                    let no_edge = stroke && crate::panels::colors_affect_cells(app) && crate::panels::chosen_cell_stroke_edges(app).is_err();
                    if !no_edge {
                        app.ui.dialog = Some(crate::dialogs::Dialog::new("colorPicker", fields));
                    }
                }
            });
            // Formatting affects container / text: side by side in two columns; in one, the two buttons don't fit the
            // rail's width beside each other (the second was clipped off the rail and took no pointer), so they stack.
            let mut formatting = |ui: &mut Ui| {
                for (k, (icon, tip)) in
                    [("format-container", "Formatting affects container (J)"), ("format-text", "Formatting affects text (J)")].into_iter().enumerate()
                {
                    if button(ui, icon, icon, &tr(tip), text_mode == (k == 1)).clicked() {
                        let _ = app.run("app.formattingAffectsText", json!({"on": k == 1}));
                    }
                }
            };
            Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                if at.columns > 1 {
                    Row::new().show(ui, |ui, _| formatting(ui));
                } else {
                    Stack::new().show(ui, |ui, _| formatting(ui));
                }
            });
            // Apply Color / Apply Gradient / Apply None: three buttons in two columns, as InDesign lays them out; one
            // with the kind in front, and a menu of the three, in one column.
            let front_sw = if stroke_front { &stroke_sw } else { &fill_sw };
            let front_kind = match doc.as_ref() {
                Some(_) if front_sw == designcraft_color::swatch::NONE => 2,
                Some(d) if designcraft_color::swatch::resolve_gradient(&d.swatches, front_sw).is_some() => 1,
                _ => 0,
            };
            let applies: [(&str, &str); 3] =
                [("Apply Color (,)", "color.applyColor"), ("Apply Gradient (.)", "color.applyGradient"), ("Apply None (/)", "color.applyNone")];
            let last_color = app.ui.last_color.as_deref().and_then(|sw| doc.as_ref().and_then(|d| crate::widgets::swatch_colors(d, sw, 1.0).0));
            let glyph = |kind: u8| {
                let c = last_color.unwrap_or(Color32::BLACK);
                Apply { kind, last: last_color.is_some(), r: c.r(), g: c.g(), b: c.b() }
            };
            let mut run = None;
            if at.columns > 1 {
                Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                    for (k, (tip, id)) in applies.into_iter().enumerate() {
                        let face = glyph(k as u8);
                        let label = tr(tip);
                        let out = IconButton::new(IconSpec::glyph(&face))
                            .id(egui::Id::unique(("tools-apply", k)))
                            .label(label.clone())
                            .tooltip(label)
                            .selected(k == front_kind)
                            .size(ControlSize::Sm)
                            .show(ui);
                        if out.clicked() {
                            run = Some(id);
                        }
                    }
                });
            } else {
                let (tip, id) = applies[front_kind];
                let face = glyph(front_kind as u8);
                let label = tr(tip);
                Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                    let out = IconButton::new(IconSpec::glyph(&face))
                        .id(egui::Id::unique("tools-apply"))
                        .label(label.clone())
                        .tooltip(label.clone())
                        .size(ControlSize::Sm)
                        .show(ui);
                    if out.clicked() {
                        run = Some(id);
                    }
                    let rows: Vec<(String, &str)> = applies.iter().map(|(tip, id)| (tr(tip), *id)).collect();
                    run = context_menu(ui, egui::Id::unique("tools-apply-menu"), &label, &out, &rows).or(run);
                });
            }
            if let Some(id) = run {
                let _ = app.run(id, json!({}));
            }
            Divider::horizontal().show(ui);
            // View Options: Frame Edges, Rulers, Guides, Smart Guides, Baseline Grid, Hidden Characters, each checked
            // when shown.
            let label = tr("View Options");
            let ids = ["view.frameEdges", "view.rulers", "-", "view.guides", "view.smartGuides", "view.baselineGrid", "-", "view.hiddenCharacters"];
            let labels: Vec<String> = VIEW_OPTIONS.iter().map(|l| tr(l)).collect();
            let mut groups: Vec<Vec<MenuRow<'_, &str>>> = vec![Vec::new()];
            for (k, id) in ids.into_iter().enumerate() {
                if id == "-" {
                    groups.push(Vec::new());
                    continue;
                }
                let checked = crate::menus::checked(app, id, &Value::Null).unwrap_or(false);
                let shortcut = crate::menus::shortcut_label(app, id, &Value::Null).filter(|s| !s.is_empty());
                if let Some(group) = groups.last_mut() {
                    group.push(MenuRow { key: id, label: &labels[k], checked: Some(checked), enabled: true, shortcut });
                }
            }
            Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                let opener = button(ui, "view-options", "view-options", &label, false);
                if let Some(id) = kit::menu(ui, egui::Id::unique("tools-view-options"), &label, &opener, &groups) {
                    let _ = app.run(id, json!({}));
                }
            });
            Divider::horizontal().show(ui);
            // Screen Mode: Normal and Preview (with Bleed, Slug and Presentation) side by side in two columns, as
            // InDesign's; one button with the five in its menu in one column.
            let mode = app.ui.screen_mode;
            let modes = [("Preview", "preview"), ("Bleed", "bleed"), ("Slug", "slug"), ("Presentation", "presentation")];
            let mut screen = None;
            if at.columns > 1 {
                let normal = mode == crate::ScreenMode::Normal;
                Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                    if button(ui, "screen-normal", "screen-normal", &tr("Normal"), normal).clicked() {
                        screen = Some("normal");
                    }
                    let other = format!("{} (W)", tr("Preview"));
                    let out = button(ui, "screen-mode", "screen-preview", &other, !normal);
                    if out.clicked() {
                        screen = Some("preview");
                    }
                    let rows: Vec<(String, &str)> = modes.iter().map(|(l, m)| (tr(l), *m)).collect();
                    screen = context_menu(ui, egui::Id::unique("tools-screen-menu"), &other, &out, &rows).or(screen);
                });
            } else {
                let preview = mode == crate::ScreenMode::Preview;
                let label = tr(if preview { "Preview (W)" } else { "Normal (W)" });
                Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                    let out = button(ui, "screen-mode", if preview { "screen-preview" } else { "screen-normal" }, &label, true);
                    if out.clicked() {
                        let _ = app.run("view.togglePreview", json!({}));
                    }
                    let rows: Vec<(String, &str)> = std::iter::once(("Normal", "normal")).chain(modes).map(|(l, m)| (tr(l), m)).collect();
                    screen = context_menu(ui, egui::Id::unique("tools-screen-menu"), &label, &out, &rows);
                });
            }
            if let Some(mode) = screen {
                let _ = app.run("view.screenMode", json!({"mode": mode}));
            }
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod successor_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod text_color_tests {
    use super::*;
    use designcraft_doc::{ItemId, StoryId};

    #[test]
    fn integration_color_swap_preserves_each_run_and_frame() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let mut frames = vec![];
        let mut stories = vec![];
        for text in ["abcd", "efgh"] {
            let f = app.run("frame.create", json!({"rect":[36,36,300,200],"content":"text","text":text})).unwrap();
            frames.push(f["id"].clone());
            stories.push(f["story"].as_u64().unwrap());
        }
        let pairs = [("[Paper]", "[Black]", 0.2, 0.8), ("[Black]", "[Paper]", 0.4, 0.6)];
        for (i, sid) in stories.iter().enumerate() {
            for j in 0..2 {
                let (fill, stroke, ft, st) = pairs[(i + j) % 2];
                app.run("text.select", json!({"story":sid,"anchor":j*2,"focus":j*2+2})).unwrap();
                app.run("type.char", json!({"fill":fill,"stroke":stroke,"fillTint":ft,"strokeTint":st})).unwrap();
            }
        }
        app.run("selection.set", json!({"ids":frames})).unwrap();
        app.run("app.formattingAffectsText", json!({"on":true})).unwrap();
        let before = serde_json::to_value(app.session.doc().unwrap().doc.as_ref()).unwrap();
        let n = app.session.doc().unwrap().history.undo.len();
        swap_fill_stroke(&mut app).unwrap();
        assert_eq!(app.session.doc().unwrap().history.undo.len(), n + 1);
        for (i, sid) in stories.iter().enumerate() {
            let story = app.session.doc().unwrap().doc.story(StoryId(*sid)).unwrap();
            for j in 0..2 {
                let (fill, stroke, ft, st) = pairs[(i + j) % 2];
                let a = &story.format_after(j * 2).over;
                assert_eq!((a.fill.as_deref(), a.stroke.as_deref(), a.fill_tint, a.stroke_tint), (Some(stroke), Some(fill), Some(st), Some(ft)));
            }
        }
        let swapped = serde_json::to_value(app.session.doc().unwrap().doc.as_ref()).unwrap();
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(serde_json::to_value(app.session.doc().unwrap().doc.as_ref()).unwrap(), before);
        app.run("edit.redo", json!({})).unwrap();
        assert_eq!(serde_json::to_value(app.session.doc().unwrap().doc.as_ref()).unwrap(), swapped);
    }

    #[test]
    fn integration_color_toolbar_picker_targets_selected_frame_text() {
        use egui_kittest::kittest::Queryable;
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect":[36,36,300,200],"content":"text","text":"hello"})).unwrap();
        app.run("selection.set", json!({"ids":[f["id"]]})).unwrap();
        app.run("app.formattingAffectsText", json!({"on":true})).unwrap();
        let before = app.session.doc().unwrap().doc.item(ItemId(f["id"].as_u64().unwrap())).unwrap().fill.clone();
        let mut h = crate::test_window::builder().with_size(egui::vec2(1400.0, 900.0)).with_step_dt(0.001).build_ui_state(
            |ui, app: &mut DesignApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
        h.run_steps(6);
        let at = h.get_by_label("Fill (X)").rect().center();
        h.hover_at(at);
        h.step();
        for pressed in [true, false, true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
            h.step();
        }
        h.run_steps(3);
        let d = h.state().ui.dialog.clone().unwrap();
        assert_eq!(d.id, "colorPicker");
        assert_eq!(d.fields["text"], true);
        h.state_mut().run("object.color", json!({"color":"#123456","target":"fill","text":d.fields["text"]})).unwrap();
        let doc = &h.state().session.doc().unwrap().doc;
        assert_eq!(doc.item(ItemId(f["id"].as_u64().unwrap())).unwrap().fill, before);
        assert!(doc.story(StoryId(f["story"].as_u64().unwrap())).unwrap().format_after(0).over.fill.is_some());
    }
}

#[cfg(test)]
mod line_workflow_tests {
    use super::*;
    use craft_ui_widgets::runtime::inspect::{Element, Recorded, record};
    use designcraft_doc::{Document, Item, ItemId, Shape};
    use designcraft_geom::Point;
    use egui::{Event, Key, Modifiers, PointerButton, Rect, UiBuilder, vec2};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use std::{collections::HashSet, sync::Arc};

    struct Rig {
        app: DesignApp,
        controls: Option<Arc<Recorded>>,
        parent: Option<Rect>,
        enabled: bool,
        sizing: bool,
        anchor: u64,
    }
    type Mark = (Arc<Document>, String, (usize, usize));

    fn step(h: &mut Harness<'_, Rig>) {
        let mut raw = std::mem::take(h.input_mut());
        let ctx = h.ctx.clone();
        h.state_mut().app.raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    fn idle(h: &mut Harness<'_, Rig>, count: usize) {
        for _ in 0..count {
            step(h);
        }
    }
    fn event(h: &mut Harness<'_, Rig>, event: Event) {
        h.input_mut().events.push(event);
        step(h);
    }
    fn key(h: &mut Harness<'_, Rig>, key: Key) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        }
        idle(h, 2);
    }
    fn pointer(h: &mut Harness<'_, Rig>, pos: egui::Pos2, pressed: bool) {
        event(h, Event::PointerMoved(pos));
        event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    fn click(h: &mut Harness<'_, Rig>, pos: egui::Pos2) {
        pointer(h, pos, true);
        pointer(h, pos, false);
        idle(h, 2);
    }
    fn fixture() -> (DesignApp, u64) {
        let mut session = designcraft_engine::Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let anchor = session.execute("frame.create", &json!({"rect":[80,80,160,150],"content":"unassigned"})).unwrap()["id"].as_u64().unwrap();
        session.execute("frame.create", &json!({"rect":[10,10,30,30]})).unwrap();
        session.execute("edit.undo", &json!({})).unwrap();
        session.execute("selection.set", &json!({"ids":[anchor]})).unwrap();
        let app = DesignApp::new_for_panel_tests(session, crate::Services::default());
        (app, anchor)
    }
    fn harness(mut app: DesignApp, anchor: u64, size: egui::Vec2) -> Harness<'static, Rig> {
        app.run("window.workspace", json!({"name":"Advanced"})).unwrap();
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut h = Harness::builder().with_context(ctx).with_size(size).build_ui_state(
            |ui, state: &mut Rig| {
                let ctx = ui.ctx().clone();
                state.app.logic(&ctx);
                let builder = if state.sizing { UiBuilder::new().sizing_pass() } else { UiBuilder::new() };
                ui.scope_builder(builder, |ui| {
                    ui.add_enabled_ui(state.enabled, |ui| {
                        let parent_id = ui.scope_id().with("tools");
                        // The full shipping UI owns setup, fonts/theme, shortcuts, toolbar, panels, Canvas and dialogs.
                        let controls = record(ui, egui::Id::unique("line-tool-full-application"), |ui| state.app.ui(ui)).1;
                        state.controls = controls;
                        state.parent = egui::containers::panel::PanelState::load(ui.ctx(), parent_id).map(|panel| panel.outer_rect);
                    });
                });
            },
            Rig { app, controls: None, parent: None, enabled: true, sizing: false, anchor },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 6);
        h
    }
    fn ordinary() -> Harness<'static, Rig> {
        let (app, anchor) = fixture();
        harness(app, anchor, vec2(1800.0, 1000.0))
    }

    fn mark(h: &Harness<'_, Rig>) -> Mark {
        let st = h.state().app.session.active().unwrap();
        (
            st.doc.clone(),
            format!("{:?}", (st.uid, st.identity_epoch, &st.selection.items, &st.selection.text, &st.selection.cells)),
            (st.history.undo.len(), st.history.redo.len()),
        )
    }
    fn unchanged(h: &Harness<'_, Rig>, before: &Mark) {
        assert_eq!(mark(h), *before, "document, incarnation, complete selection and both real history stacks remain unchanged");
    }
    fn item(h: &Harness<'_, Rig>, id: u64) -> Item {
        h.state().app.session.active().unwrap().doc.item(ItemId(id)).unwrap().clone()
    }
    fn label(h: &Harness<'_, Rig>) -> String {
        let app = &h.state().app;
        let name = crate::i18n::tr(&app.ui.language, "Line Tool");
        // The Tools rail names a tool by its command's label alone; the chord the app's keymap gives it shows beside it
        // (the board's shown-only chords) and is not part of the name.
        name.to_string()
    }
    /// The installed rail's button of the tool named `name`.
    fn rail_elements(h: &Harness<'_, Rig>, name: &str) -> Vec<Element> {
        h.state()
            .controls
            .as_ref()
            .into_iter()
            .flat_map(|r| &r.elements)
            .filter(|e| e.component.contains("FlyoutButton") && e.part.is_none() && e.facts.as_ref().is_some_and(|f| f.name.as_deref() == Some(name)))
            .cloned()
            .collect()
    }
    fn line_elements(h: &Harness<'_, Rig>) -> Vec<Element> {
        // Installed, the standalone Line slot is a button of the framework's Tools rail (a FlyoutButton with one tool).
        rail_elements(h, &label(h))
    }
    fn native(h: &Harness<'_, Rig>) -> Element {
        let mut elements = line_elements(h);
        let buttons: Vec<(String, Option<String>)> = h
            .state()
            .controls
            .as_ref()
            .into_iter()
            .flat_map(|r| &r.elements)
            .filter(|e| e.component.contains("FlyoutButton") || e.component.contains("Rail"))
            .map(|e| (e.component.to_string(), e.facts.as_ref().and_then(|f| f.name.clone())))
            .collect();
        assert_eq!(elements.len(), 1, "exactly the standalone Line slot is the installed rail's Line button; recorded rail parts: {buttons:?}");
        let element = elements.remove(0);
        assert_eq!(element.facts.as_ref().unwrap().role, format!("{:?}", egui::accesskit::Role::Button));
        element
    }
    fn line_rect(h: &Harness<'_, Rig>) -> Rect {
        // The rich tooltip has the same text, but it is a Label, never this Button.
        let rect = h.get_by_role_and_label(egui::accesskit::Role::Button, &label(h)).rect();
        let element = native(h);
        assert!(
            rect.expand(0.5).contains_rect(element.rect) && element.rect.expand(0.5).contains_rect(rect),
            "the unique named Button is the actual recorded Line cell, not tooltip text"
        );
        let controls = h.state().controls.as_ref().unwrap();
        assert!(
            controls.hits.iter().any(|hit| hit.owner == element.id && hit.part.is_none() && hit.rect.contains(rect.center())),
            "the named Button has the installed Line control's physical hit owner"
        );
        rect
    }
    fn choose_line(h: &mut Harness<'_, Rig>) {
        let start = h.state().app.session.journal.len();
        let before = mark(h);
        let pos = line_rect(h).center();
        click(h, pos);
        assert_eq!(&h.state().app.session.journal[start..], &[("tool.select".to_owned(), json!({"tool":"line"}))]);
        assert_eq!(h.state().app.session.tool_id(), "line");
        unchanged(h, &before);
    }
    fn tab_to_line(h: &mut Harness<'_, Rig>) {
        // Tab on the page is the app's: it hides the panels (InDesign), and the canvas holds the keyboard while
        // nothing else does. Traversal starts where a person starts it, from a click in the Control panel's X field.
        let x = h.query_all_by_role_and_label(egui::accesskit::Role::TextInput, "X").next().expect("the Control panel's X field").rect().center();
        click(h, x);
        let mut visited = HashSet::new();
        loop {
            let named = h.query_all_by_role_and_label(egui::accesskit::Role::Button, &label(h)).next().map(|n| n.is_focused());
            let Some(focused_line) = named else {
                let buttons: Vec<String> =
                    h.query_all_by_role(egui::accesskit::Role::Button).filter_map(|n| n.accesskit_node().label()).take(80).collect();
                panic!("no {:?} button; the buttons: {buttons:?}", label(h));
            };
            if focused_line {
                assert_eq!(h.ctx.memory(|m| m.focused()), Some(native(h).id));
                return;
            }
            let focused = h.ctx.memory(|m| m.focused());
            assert!(visited.insert(focused), "natural Tab traversal reaches the real Line slot without forced focus");
            // The installed rail's buttons are one roving group, as a toolbar's are: Tab reaches the group, and the
            // arrow keys move between its buttons.
            let in_rail =
                h.state().controls.as_ref().is_some_and(|r| r.elements.iter().any(|e| e.component.contains("FlyoutButton") && Some(e.id) == focused));
            key(h, if in_rail { Key::ArrowDown } else { Key::Tab });
        }
    }
    fn canvas_point(h: &Harness<'_, Rig>, x: f64, y: f64) -> egui::Pos2 {
        let st = h.state().app.session.active().unwrap();
        let layout = h.state().app.session.layout();
        let (spread_to_canvas, _) = crate::canvas::item_canvas_xf(&st.doc, &layout, ItemId(h.state().anchor)).unwrap();
        let xf = crate::canvas::Xf::new(h.state().app.canvas_rect.unwrap(), h.state().app.view().unwrap());
        let pos = xf.to_screen(spread_to_canvas * Point::new(x, y));
        assert!(h.state().app.canvas_rect.unwrap().shrink(5.0).contains(pos), "the gesture really lands inside the live Canvas");
        pos
    }
    fn begin_line(h: &mut Harness<'_, Rig>, a: [f64; 2], b: [f64; 2]) -> egui::Pos2 {
        let from = canvas_point(h, a[0], a[1]);
        let to = canvas_point(h, b[0], b[1]);
        pointer(h, from, true);
        for fraction in [0.25, 0.5, 0.75, 1.0] {
            event(h, Event::PointerMoved(from + (to - from) * fraction));
        }
        assert!(h.state().app.session.tool_busy(), "a real FrameTool line gesture, not a click-size dialog or direct create command");
        assert!(h.state().app.session.active().unwrap().interaction.is_some());
        to
    }
    fn draw_line(h: &mut Harness<'_, Rig>) -> u64 {
        let before = mark(h);
        let untouched = item(h, h.state().anchor);
        let start = h.state().app.session.journal.len();
        let to = begin_line(h, [250.0, 300.0], [370.0, 365.0]);
        assert_eq!(mark(h).2, before.2, "previews add no independent Undo entries");
        pointer(h, to, false);
        idle(h, 3);
        let commands = &h.state().app.session.journal[start..];
        assert_eq!(commands.len(), 1, "a genuine multi-pass Canvas drag journals only its committed line");
        assert_eq!(commands[0].0, "line.create");
        for (name, expected) in [("a", [250.0, 300.0]), ("b", [370.0, 365.0])] {
            for (axis, expected) in expected.into_iter().enumerate() {
                assert!((commands[0].1[name][axis].as_f64().unwrap() - expected).abs() < 1e-3);
            }
        }
        let st = h.state().app.session.active().unwrap();
        assert_eq!(st.selection.items.len(), 1);
        let id = st.selection.items[0].0;
        assert_ne!(id, h.state().anchor);
        let line = item(h, id);
        assert_eq!(line.shape, Shape::GraphicLine);
        assert!((line.bounds().width() - 120.0).abs() < 1e-3 && (line.bounds().height() - 65.0).abs() < 1e-3);
        assert_eq!(item(h, h.state().anchor), untouched);
        assert_eq!(h.state().app.session.tool_id(), "line", "creation retains the chosen tool for subsequent drawing");
        assert!(st.interaction.is_none() && !h.state().app.session.tool_busy());
        assert_eq!(mark(h).2, (before.2.0 + 1, 0));
        id
    }

    #[test]
    fn installed_line_real_canvas_creation_retains_selection_and_has_independent_undo_redo() {
        let mut h = ordinary();
        choose_line(&mut h);
        let before = mark(&h);
        let id = draw_line(&mut h);
        let after = mark(&h);
        let created = item(&h, id);
        idle(&mut h, 4);
        unchanged(&h, &after);
        h.state_mut().app.ui.tools_double_column = true;
        idle(&mut h, 3);
        unchanged(&h, &after);
        assert_eq!(h.state().app.session.tool_id(), "line");
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 3);
        assert_eq!(mark(&h).0, before.0);
        assert_eq!(mark(&h).1, before.1);
        assert_eq!(mark(&h).2, (before.2.0, 1));
        assert!(h.state().app.session.active().unwrap().doc.item(ItemId(id)).is_none());
        assert_eq!(h.state().app.session.tool_id(), "line", "Undo belongs to creation, not palette selection");
        h.state_mut().app.run("edit.redo", json!({})).unwrap();
        idle(&mut h, 3);
        unchanged(&h, &after);
        assert_eq!(item(&h, id), created);
    }

    #[test]
    fn installed_line_genuine_escape_and_second_gesture_release_leave_the_gesture_alone() {
        // Line's current key handler returns no actions. Do not invent a cancellation policy: Escape (press and
        // repeat) during a real second gesture changes nothing, and the ordinary release still commits that gesture.
        let (mut saved, anchor) = fixture();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("LineEscapeParity.designcraft");
        saved.run("file.saveAs", json!({"path":path})).unwrap();
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.open", json!({"path":path})).unwrap();
        app.run("selection.set", json!({"ids":[anchor]})).unwrap();
        let mut h = harness(app, anchor, vec2(1800.0, 1000.0));
        choose_line(&mut h);
        let id = draw_line(&mut h);
        let first = item(&h, id);
        let committed = mark(&h);
        let start = h.state().app.session.journal.len();
        // Probe: the second gesture starts above the first line. The Contextual Task Bar (`taskbar::show`) hangs 14 to 50
        // screen points under the selected first line (bottom at y 365), so at a fitted zoom of about 26% to 90% a press at
        // 270,420 lands on the bar, not on the Canvas, and starts no gesture.
        let to = begin_line(&mut h, [270.0, 200.0], [390.0, 245.0]);
        assert_ne!(mark(&h).0, committed.0, "the second real gesture has a document preview");
        let during = mark(&h);
        let busy = h.state().app.session.tool_busy();
        let selection = format!("{:?}", h.state().app.session.active().unwrap().selection);
        for (a, b) in [(true, false), (false, false)] {
            event(&mut h, Event::Key { key: Key::Escape, physical_key: None, pressed: a, repeat: b, modifiers: Modifiers::NONE });
            assert_eq!(mark(&h), during, "Escape leaves the document, selection and history as the gesture had them");
            let state = h.state().app.session.active().unwrap();
            assert!(state.interaction.is_some());
            assert_eq!(format!("{:?}", state.selection), selection);
            assert_eq!(h.state().app.session.tool_busy(), busy);
            assert_eq!(h.state().app.session.tool_id(), "line");
        }
        pointer(&mut h, to, false);
        idle(&mut h, 3);
        assert_eq!(mark(&h).2, (committed.2.0 + 1, 0), "the ordinary release after Escape commits the second line");
        let commands = &h.state().app.session.journal[start..];
        assert_eq!(commands.len(), 1, "the release after Escape journals only the committed line");
        assert_eq!(commands[0].0, "line.create");
        assert_eq!(item(&h, id), first, "the first committed line is unchanged");
        let after = mark(&h).0;
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 2);
        assert_eq!(mark(&h).0, committed.0);
        assert_eq!(mark(&h).2, (committed.2.0, 1));
        h.state_mut().app.run("edit.redo", json!({})).unwrap();
        idle(&mut h, 2);
        assert_eq!(mark(&h).0, after);
        assert_eq!(mark(&h).2, (committed.2.0 + 1, 0));
    }

    #[test]
    fn installed_line_actual_save_open_preserves_the_created_document_and_line_artwork_data() {
        let mut h = ordinary();
        choose_line(&mut h);
        let id = draw_line(&mut h);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("LineWorkflow.designcraft");
        let history = mark(&h).2;
        h.state_mut().app.run("file.saveAs", json!({"path":path})).unwrap();
        let saved = mark(&h).0;
        let line = item(&h, id);
        assert_eq!(mark(&h).2, history, "saving is separate from the creation Undo assertion");
        let mut reopened = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        reopened.run("file.open", json!({"path":path})).unwrap();
        assert_eq!(reopened.session.active().unwrap().doc, saved, "a real file open reads the actual saved document");
        assert_eq!(reopened.session.active().unwrap().doc.item(ItemId(id)), Some(&line));
        assert_eq!(line.shape, Shape::GraphicLine);
    }

    #[test]
    fn installed_line_real_parent_geometry_idle_and_adaptive_columns_are_preserved() {
        for (double, size) in [(false, vec2(1800.0, 1000.0)), (true, vec2(1800.0, 1000.0)), (false, vec2(1800.0, 600.0))] {
            let (mut app, anchor) = fixture();
            app.ui.tools_double_column = double;
            let mut h = harness(app, anchor, size);
            let before = mark(&h);
            let status = h.state().app.ui.status.clone();
            let element = native(&h);
            let cell = line_rect(&h);
            // The rail lays out its buttons in the framework's rail size, not the native 24 pt: the Line button is the
            // same square as every other slot's.
            let selection = crate::i18n::tr(&h.state().app.ui.language, "Selection Tool").to_string();
            let other = rail_elements(&h, &selection).pop().expect("the Selection Tool's rail button");
            assert_eq!(element.rect.size(), other.rect.size());
            assert_eq!(element.rect.width(), element.rect.height());
            assert!(cell.expand(0.5).contains_rect(element.rect) && element.rect.expand(0.5).contains_rect(cell));
            let parent = h.state().parent.expect("actual shipping left Tools Panel state");
            assert!(parent.expand(0.5).contains_rect(element.rect));
            let hits: Vec<_> = h.state().controls.as_ref().unwrap().hits.iter().filter(|hit| hit.owner == element.id && hit.part.is_none()).collect();
            assert!(!hits.is_empty() && hits.iter().all(|hit| cell.expand(0.5).contains_rect(hit.rect)));
            assert!(hits.iter().any(|hit| hit.rect.contains(cell.center())));
            idle(&mut h, 4);
            unchanged(&h, &before);
            assert_eq!(native(&h).id, element.id);
            assert_eq!(h.state().app.ui.tools_double_column, double, "crowding never rewrites the saved column preference");
            assert_eq!(h.state().app.ui.status, status);
        }
    }

    #[test]
    fn installed_line_natural_space_enter_and_reselect_keep_the_original_one_command_noop_policy() {
        for key_code in [Key::Space, Key::Enter] {
            let mut h = ordinary();
            tab_to_line(&mut h);
            let before = mark(&h);
            for _ in 0..2 {
                let start = h.state().app.session.journal.len();
                key(&mut h, key_code);
                assert_eq!(&h.state().app.session.journal[start..], &[("tool.select".to_owned(), json!({"tool":"line"}))]);
                assert_eq!(h.state().app.session.tool_id(), "line");
                unchanged(&h, &before);
                assert!(h.get_by_role_and_label(egui::accesskit::Role::Button, &label(&h)).is_focused());
                assert_eq!(h.ctx.memory(|m| m.focused()), Some(native(&h).id), "keyboard focus belongs to the recorded physical Line owner");
            }
            choose_line(&mut h);
        }
    }

    #[test]
    fn installed_line_held_pointer_retires_across_selection_targets_and_layout_disappearance() {
        let mut h = ordinary();
        let other = h.state_mut().app.run("frame.create", json!({"rect":[430,90,500,160]})).unwrap()["id"].as_u64().unwrap();
        let anchor = h.state().anchor;
        for selected in [vec![anchor], vec![anchor, other], vec![other, anchor], vec![other], vec![]] {
            idle(&mut h, 2);
            let old = native(&h);
            pointer(&mut h, old.rect.center(), true);
            h.state_mut().app.run("selection.set", json!({"ids":selected})).unwrap();
            idle(&mut h, 2);
            let before = mark(&h);
            let start = h.state().app.session.journal.len();
            assert_ne!(native(&h).id, old.id);
            pointer(&mut h, old.rect.center(), false);
            idle(&mut h, 2);
            unchanged(&h, &before);
            assert_eq!(h.state().app.session.journal.len(), start);
            assert_eq!(h.state().app.session.tool_id(), "selection");
        }
        let old = native(&h);
        pointer(&mut h, old.rect.center(), true);
        h.state_mut().app.ui.hidden_panels = 1;
        idle(&mut h, 2);
        assert!(line_elements(&h).is_empty(), "only this Line route is absent, not necessarily all SDK controls");
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        pointer(&mut h, old.rect.center(), false);
        h.state_mut().app.ui.hidden_panels = 0;
        idle(&mut h, 3);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        choose_line(&mut h);
    }

    #[test]
    fn installed_line_held_pointer_cannot_cross_real_documents_reusing_item_ids() {
        let mut h = ordinary();
        let original = mark(&h);
        let old = native(&h);
        pointer(&mut h, old.rect.center(), true);
        h.state_mut().app.run("file.new", json!({})).unwrap();
        let reused = h.state_mut().app.run("frame.create", json!({"rect":[80,80,160,150]})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(reused, h.state().anchor);
        idle(&mut h, 2);
        assert_ne!(native(&h).id, old.id);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        pointer(&mut h, old.rect.center(), false);
        idle(&mut h, 2);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        assert_eq!(h.state().app.session.tool_id(), "selection");
        h.state_mut().app.session.execute("file.close", &json!({})).unwrap();
        idle(&mut h, 3);
        unchanged(&h, &original);
        choose_line(&mut h);
    }

    #[test]
    fn installed_line_held_pointer_retires_on_real_revert_with_same_uid_and_item_ids() {
        let (mut app, anchor) = fixture();
        let directory = tempfile::tempdir().unwrap();
        app.run("file.saveAs", json!({"path":directory.path().join("LineRevert.designcraft")})).unwrap();
        app.run("transform.move", json!({"dx":7.0,"dy":9.0})).unwrap();
        let mut h = harness(app, anchor, vec2(1800.0, 1000.0));
        let uid = h.state().app.session.active().unwrap().uid;
        let epoch = h.state().app.session.active().unwrap().identity_epoch;
        let old = native(&h);
        pointer(&mut h, old.rect.center(), true);
        h.state_mut().app.session.execute("file.revert", &json!({})).unwrap();
        h.state_mut().app.run("selection.set", json!({"ids":[anchor]})).unwrap();
        idle(&mut h, 3);
        assert_eq!(h.state().app.session.active().unwrap().uid, uid);
        assert_ne!(h.state().app.session.active().unwrap().identity_epoch, epoch);
        assert_ne!(native(&h).id, old.id);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        pointer(&mut h, old.rect.center(), false);
        idle(&mut h, 2);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        choose_line(&mut h);
    }

    #[test]
    fn installed_line_disabled_or_sizing_parent_cannot_commit_held_input_then_recovers() {
        for sizing in [false, true] {
            let mut h = ordinary();
            let old = native(&h);
            pointer(&mut h, old.rect.center(), true);
            h.state_mut().enabled = sizing;
            h.state_mut().sizing = sizing;
            idle(&mut h, 2);
            let before = mark(&h);
            let start = h.state().app.session.journal.len();
            pointer(&mut h, old.rect.center(), false);
            h.state_mut().enabled = true;
            h.state_mut().sizing = false;
            idle(&mut h, 3);
            unchanged(&h, &before);
            assert_eq!(h.state().app.session.journal.len(), start);
            choose_line(&mut h);
        }
    }

    #[test]
    fn installed_line_keeps_tab_hide_panels_backslash_selection_canvas_creation_and_undo() {
        let mut h = ordinary();
        // Bare Tab on the page is the app's Show/Hide Panels shortcut, not traversal of the rail.
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        assert_eq!(h.state().app.ui.hidden_panels, 0);
        assert!(h.state().parent.unwrap().contains_rect(line_rect(&h)));
        key(&mut h, Key::Tab);
        assert_eq!(h.state().app.ui.hidden_panels, 1, "retain the real Tab policy");
        assert!(
            h.query_by_role_and_label(egui::accesskit::Role::Button, &label(&h)).is_none(),
            "the exact Line Button disappears with the Tools panel; it does not change role or caption"
        );
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start, "hiding chrome submits no engine command");
        key(&mut h, Key::Tab);
        assert_eq!(h.state().app.ui.hidden_panels, 0);
        assert!(h.state().parent.unwrap().contains_rect(line_rect(&h)), "the same uniquely named Button returns");
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start, "restoring chrome submits no engine command");

        // The tool shortcut still selects Line through the shipping menu/keymap path.
        let start = h.state().app.session.journal.len();
        key(&mut h, Key::Backslash);
        assert_eq!(&h.state().app.session.journal[start..], &[("tool.select".to_owned(), json!({"tool":"line"}))]);
        assert_eq!(h.state().app.session.tool_id(), "line");
        unchanged(&h, &before);
        choose_line(&mut h);
        let id = draw_line(&mut h);
        let after = mark(&h);
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 2);
        assert_eq!(mark(&h).0, before.0);
        assert!(h.state().app.session.active().unwrap().doc.item(ItemId(id)).is_none());
        h.state_mut().app.run("edit.redo", json!({})).unwrap();
        idle(&mut h, 2);
        unchanged(&h, &after);
    }

    #[test]
    fn installed_line_no_document_retains_the_original_enabled_tool_choice_without_editing() {
        let app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        let mut h = harness(app, 0, vec2(1800.0, 1000.0));
        assert!(h.state().app.session.active().is_none());
        let start = h.state().app.session.journal.len();
        let pos = native(&h).rect.center();
        click(&mut h, pos);
        assert_eq!(h.state().app.session.tool_id(), "line");
        assert!(h.state().app.session.active().is_none());
        assert_eq!(&h.state().app.session.journal[start..], &[("tool.select".to_owned(), json!({"tool":"line"}))]);
    }

    #[test]
    fn installed_line_held_key_release_and_repeat_cannot_follow_a_new_document_target() {
        let mut h = ordinary();
        tab_to_line(&mut h);
        let old = native(&h);
        let start = h.state().app.session.journal.len();
        event(&mut h, Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
        assert_eq!(&h.state().app.session.journal[start..], &[("tool.select".to_owned(), json!({"tool":"line"}))]);
        h.state_mut().app.run("file.new", json!({})).unwrap();
        h.state_mut().app.run("frame.create", json!({"rect":[80,80,160,150]})).unwrap();
        idle(&mut h, 3);
        assert_ne!(native(&h).id, old.id);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        event(&mut h, Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat: true, modifiers: Modifiers::NONE });
        event(&mut h, Event::Key { key: Key::Space, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
        idle(&mut h, 2);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start, "neither a held repeat nor its release activates the replacement slot");
        choose_line(&mut h);
    }

    #[test]
    fn installed_line_held_pointer_cannot_activate_at_its_old_single_column_position_after_reflow() {
        let mut h = ordinary();
        let old = native(&h);
        pointer(&mut h, old.rect.center(), true);
        h.state_mut().app.ui.tools_double_column = true;
        idle(&mut h, 3);
        let moved = native(&h);
        assert!(!moved.rect.contains(old.rect.center()), "the real column reflow moved the Line slot");
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        pointer(&mut h, old.rect.center(), false);
        idle(&mut h, 2);
        unchanged(&h, &before);
        let ran = &h.state().app.session.journal[start..];
        assert!(ran.is_empty(), "the release at the old place ran nothing; it ran {ran:?}, tool {:?}", h.state().app.session.tool_id());
        assert_eq!(h.state().app.session.tool_id(), "selection");
        choose_line(&mut h);
    }
}

/// The Tools panel with the framework installed, in the full application: the tool rail and the area under it run the
/// same commands and open the same dialogs as the native panel's tests in `toolbar/tests.rs` check.
#[cfg(test)]
mod framework_tests {
    use crate::DesignApp;
    use designcraft_tools::TOOL_GROUPS;
    use egui::accesskit::Role;
    use egui::{Event, Modifiers, PointerButton, Rect, vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::{Value, json};

    struct Rig {
        app: DesignApp,
        panel: Option<Rect>,
    }

    fn step(h: &mut Harness<'_, Rig>) {
        let mut raw = std::mem::take(h.input_mut());
        let ctx = h.ctx.clone();
        h.state_mut().app.raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    fn idle(h: &mut Harness<'_, Rig>, frames: usize) {
        for _ in 0..frames {
            step(h);
        }
    }
    fn event(h: &mut Harness<'_, Rig>, event: Event) {
        h.input_mut().events.push(event);
        step(h);
    }
    fn press(h: &mut Harness<'_, Rig>, pos: egui::Pos2, button: PointerButton, modifiers: Modifiers) {
        // The modifiers are held over the click, as a real Alt-click holds them, not only on its events.
        h.input_mut().events.push(Event::ModifiersChanged(modifiers));
        event(h, Event::PointerMoved(pos));
        for pressed in [true, false] {
            event(h, Event::PointerButton { pos, button, pressed, modifiers });
        }
        event(h, Event::ModifiersChanged(Modifiers::NONE));
    }

    fn harness() -> Harness<'static, Rig> {
        let mut session = designcraft_engine::Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let mut app = DesignApp::new_for_panel_tests(session, crate::Services::default());
        app.run("window.workspace", json!({"name": "Advanced"})).unwrap();
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(1800.0, 1000.0)).with_step_dt(0.01).build_ui_state(
            |ui, state: &mut Rig| {
                let ctx = ui.ctx().clone();
                state.app.logic(&ctx);
                let parent = ui.scope_id().with("tools");
                state.app.ui(ui);
                state.panel = egui::containers::panel::PanelState::load(ui.ctx(), parent).map(|panel| panel.outer_rect);
            },
            Rig { app, panel: None },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 6);
        h
    }

    /// The control named `label` with one of `roles` in the Tools panel.
    fn control(h: &Harness<'_, Rig>, label: &str, roles: &[Role]) -> Rect {
        let panel = h.state().panel.expect("the shipping left Tools panel persisted its rect");
        h.query_all_by_label(label)
            .filter(|n| roles.contains(&n.accesskit_node().role()))
            .map(|n| n.rect())
            .find(|r| panel.contains(r.center()))
            .unwrap_or_else(|| panic!("no {label:?} in the Tools panel"))
    }
    fn tr(h: &Harness<'_, Rig>, text: &str) -> String {
        crate::i18n::tr(&h.state().app.ui.language, text).to_owned()
    }
    fn journal_since(h: &Harness<'_, Rig>, start: usize) -> Vec<(String, Value)> {
        h.state().app.session.journal[start..].to_vec()
    }
    const BUTTONS: &[Role] = &[Role::Button];

    #[test]
    fn installed_tools_rail_selects_cycles_with_alt_and_picks_from_a_flyout() {
        let mut h = harness();
        let group = TOOL_GROUPS.iter().find(|g| g.len() > 2).expect("a group of three tools");
        let first = control(&h, &tr(&h, group[0].label), BUTTONS);
        let start = h.state().app.session.journal.len();
        press(&mut h, first.center(), PointerButton::Primary, Modifiers::NONE);
        idle(&mut h, 3);
        assert_eq!(journal_since(&h, start), [("tool.select".to_owned(), json!({"tool": group[0].id}))]);
        // Alt-click cycles the group, as the letter key does.
        let start = h.state().app.session.journal.len();
        press(&mut h, first.center(), PointerButton::Primary, Modifiers::ALT);
        idle(&mut h, 3);
        assert_eq!(journal_since(&h, start), [("tool.select".to_owned(), json!({"tool": group[1].id}))]);
        // A right click opens the group's flyout; a row picks its tool.
        let slot = control(&h, &tr(&h, group[1].label), BUTTONS);
        press(&mut h, slot.center(), PointerButton::Secondary, Modifiers::NONE);
        idle(&mut h, 3);
        let row = h
            .query_all_by_label(&tr(&h, group[2].label))
            .find(|n| n.accesskit_node().role() == Role::MenuItemCheckBox)
            .expect("the flyout lists the group's third tool")
            .rect();
        let start = h.state().app.session.journal.len();
        press(&mut h, row.center(), PointerButton::Primary, Modifiers::NONE);
        idle(&mut h, 3);
        assert_eq!(journal_since(&h, start), [("tool.select".to_owned(), json!({"tool": group[2].id}))]);
        assert_eq!(h.state().app.session.tool_id(), group[2].id);
    }

    #[test]
    fn installed_double_clicking_the_polygon_tool_opens_polygon_settings() {
        let mut h = harness();
        h.state_mut().app.select_tool("polygon");
        idle(&mut h, 3);
        let polygon = control(&h, &tr(&h, "Polygon Tool"), BUTTONS);
        for _ in 0..2 {
            event(&mut h, Event::PointerButton { pos: polygon.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
            event(&mut h, Event::PointerButton { pos: polygon.center(), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        }
        idle(&mut h, 3);
        assert_eq!(h.state().app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("polygonSettings"));
    }

    /// The View zoom of the open document.
    fn zoom_of(h: &Harness<'_, Rig>) -> f64 {
        h.state().app.view().expect("a document is open").zoom
    }

    /// Two quick clicks on the Tools panel button named `label`: a double click, as a person gives a tool icon.
    fn double_click_tool(h: &mut Harness<'_, Rig>, label: &str) {
        let at = control(h, &tr(h, label), BUTTONS).center();
        for _ in 0..2 {
            event(h, Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
            event(h, Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        }
        idle(h, 3);
    }

    #[test]
    fn installed_double_clicking_the_zoom_tool_shows_the_document_at_actual_size() {
        let mut h = harness();
        h.state_mut().app.run("view.zoom", json!({"zoom": 0.5})).unwrap();
        idle(&mut h, 3);
        assert!((zoom_of(&h) - 0.5).abs() < 1e-6, "the test starts zoomed out, at {}", zoom_of(&h));
        // A single click only picks the tool: the view stays where it was.
        let at = control(&h, &tr(&h, "Zoom Tool"), BUTTONS).center();
        press(&mut h, at, PointerButton::Primary, Modifiers::NONE);
        idle(&mut h, 3);
        assert_eq!(h.state().app.session.tool_id(), "zoom");
        assert!((zoom_of(&h) - 0.5).abs() < 1e-6, "a single click on the Zoom tool left the zoom at {}", zoom_of(&h));
        // A double click (from another tool, as a person comes to it) also snaps to 100%. Let egui's multi-click window
        // (0.3 s; 0.01 s a frame here) pass first, so the pair is a double click of its own and not a third click.
        h.state_mut().app.select_tool("selection");
        idle(&mut h, 50);
        double_click_tool(&mut h, "Zoom Tool");
        assert_eq!(h.state().app.session.tool_id(), "zoom", "the double click picks the Zoom tool too");
        assert!((zoom_of(&h) - 1.0).abs() < 1e-6, "double-clicking the Zoom tool should show actual size, got {}", zoom_of(&h));
    }

    #[test]
    fn installed_double_clicking_the_hand_tool_fits_the_spread_in_the_window() {
        let mut h = harness();
        // What View > Fit Spread in Window gives this window.
        h.state_mut().app.run("view.fitSpread", json!({})).unwrap();
        idle(&mut h, 3);
        let fitted = zoom_of(&h);
        h.state_mut().app.run("view.zoom", json!({"zoom": 1.0})).unwrap();
        idle(&mut h, 3);
        assert!((zoom_of(&h) - 1.0).abs() < 1e-6 && (fitted - 1.0).abs() > 1e-3, "the test starts at actual size, off the fit ({fitted})");
        // A single click only picks the tool: the view stays where it was.
        let at = control(&h, &tr(&h, "Hand Tool"), BUTTONS).center();
        press(&mut h, at, PointerButton::Primary, Modifiers::NONE);
        idle(&mut h, 3);
        assert_eq!(h.state().app.session.tool_id(), "hand");
        assert!((zoom_of(&h) - 1.0).abs() < 1e-6, "a single click on the Hand tool left the zoom at {}", zoom_of(&h));
        // A double click (from another tool) fits the spread, as the menu command does, once the multi-click window has
        // passed, so the pair is a double click of its own and not a third click.
        h.state_mut().app.select_tool("selection");
        idle(&mut h, 50);
        double_click_tool(&mut h, "Hand Tool");
        assert_eq!(h.state().app.session.tool_id(), "hand", "the double click picks the Hand tool too");
        assert!((zoom_of(&h) - fitted).abs() < 1e-6, "double-clicking the Hand tool should fit the spread ({fitted}), got {}", zoom_of(&h));
    }

    #[test]
    fn installed_fill_and_stroke_pair_swaps_resets_brings_a_box_forward_and_opens_the_picker() {
        let mut h = harness();
        let id = h.state_mut().app.run("frame.create", json!({"rect": [72, 72, 200, 200]})).unwrap()["id"].as_u64().unwrap();
        h.state_mut().app.run("selection.set", json!({"ids": [id]})).unwrap();
        idle(&mut h, 3);
        let paint = |h: &Harness<'_, Rig>| {
            let item = h.state().app.session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().clone();
            (item.fill.swatch, item.stroke.swatch)
        };
        let before = paint(&h);
        let swap = control(&h, &tr(&h, "Swap Fill and Stroke (Shift+X)"), BUTTONS);
        press(&mut h, swap.center(), PointerButton::Primary, Modifiers::NONE);
        idle(&mut h, 2);
        assert_eq!(paint(&h), (before.1.clone(), before.0.clone()), "the swap button swaps the frame's fill and stroke");
        let reset = control(&h, &tr(&h, "Default Fill and Stroke (D)"), BUTTONS);
        press(&mut h, reset.center(), PointerButton::Primary, Modifiers::NONE);
        idle(&mut h, 2);
        assert_eq!(paint(&h), ("[None]".to_owned(), "[Black]".to_owned()), "the default button gives a frame no fill and a black stroke");
        assert!(!h.state().app.ui.stroke_front);
        // The pair's wells are found by their names, whatever role the framework gives them.
        let well = |h: &Harness<'_, Rig>, label: &str| {
            let panel = h.state().panel.expect("the shipping left Tools panel persisted its rect");
            h.query_all_by_label(label).map(|n| n.rect()).find(|r| panel.contains(r.center())).unwrap_or_else(|| {
                let names: Vec<String> = h
                    .query_all_by_role(Role::Button)
                    .filter(|n| panel.contains(n.rect().center()))
                    .filter_map(|n| n.accesskit_node().label())
                    .collect();
                panic!("no {label:?} in the Tools panel; its buttons: {names:?}")
            })
        };
        let stroke = well(&h, &tr(&h, "Stroke (X)"));
        press(&mut h, stroke.center(), PointerButton::Primary, Modifiers::NONE);
        idle(&mut h, 2);
        assert!(h.state().app.ui.stroke_front, "a click on the stroke box brings it to the front");
        let fill = well(&h, &tr(&h, "Fill (X)"));
        event(&mut h, Event::PointerMoved(fill.center()));
        for pressed in [true, false, true, false] {
            event(&mut h, Event::PointerButton { pos: fill.center(), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        }
        idle(&mut h, 3);
        let d = h.state().app.ui.dialog.clone().expect("a double click opens the Color Picker");
        assert_eq!((d.id.as_str(), d.fields["target"].as_str()), ("colorPicker", Some("fill")));
    }

    #[test]
    fn installed_formatting_and_screen_mode_buttons_run_their_commands() {
        let mut h = harness();
        // Both are the app's own commands, which the engine's journal does not record: their outcome is the app state.
        assert!(!h.state().app.ui.formatting_affects_text);
        let text = control(&h, &tr(&h, "Formatting affects text (J)"), BUTTONS);
        press(&mut h, text.center(), PointerButton::Primary, Modifiers::NONE);
        idle(&mut h, 2);
        assert!(h.state().app.ui.formatting_affects_text, "Formatting affects text is on after a click at {:?} on {text:?}", text.center());
        let mode = control(&h, &tr(&h, "Normal (W)"), BUTTONS);
        press(&mut h, mode.center(), PointerButton::Primary, Modifiers::NONE);
        idle(&mut h, 2);
        assert_eq!(h.state().app.ui.screen_mode, crate::ScreenMode::Preview);
    }
}
