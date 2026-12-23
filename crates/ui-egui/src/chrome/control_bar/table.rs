//! The Control bar in table mode: counts, size, cell text, insets, and stroke and fill, for the cell range of the
//! selection. Every control runs the Table panel's command with the panel's value keys, plus the explicit target read
//! back this frame (`story`, `table`, `rows`, `cols`), so a selection change between the read and the commit cannot
//! retarget the edit.

use super::framework::{group, id};
use crate::DesignApp;
use crate::framework_transform::{self as kit, Number, Quantity};
use crate::object_control::HEIGHT;
use crate::object_control::framework::{cell, chip, separator};
use crate::panels::cell_stroke::{self, Edges, StrokeOwner};
use crate::panels::table_counts::{Axis, set_track_count};
use crate::panels::table_read;
use crate::widgets::{FIELD_H, NumKind};
use craft_ui_widgets::contract::{Bind, Props as _, Show as _};
use egui::{Rect, Ui, vec2};
use serde_json::{Value, json};
use std::sync::Arc;

/// The vertical justification toggles: value, icon and name, as the Table panel's.
const VERTICAL_JUSTIFICATIONS: [(&str, &str, &str); 4] = [
    ("top", "vjust-top", "Align Top"),
    ("center", "vjust-center", "Align Center"),
    ("bottom", "vjust-bottom", "Align Bottom"),
    ("justify", "vjust-justify", "Justify Vertically"),
];

/// The text rotation toggles: clockwise degrees, icon and name, as the Table panel's.
const ROTATIONS: [(f64, &str, &str); 4] = [
    (0.0, "text-rotate-0", "Rotate Text 0°"),
    (90.0, "text-rotate-90", "Rotate Text 90°"),
    (180.0, "text-rotate-180", "Rotate Text 180°"),
    (270.0, "text-rotate-270", "Rotate Text 270°"),
];

/// The inset fields in focus order: index in `[top, left, bottom, right]`, side name, icon, name, column and row.
const INSET_FIELDS: [(usize, &str, &str, &str, usize, usize); 4] = [
    (0, "top", "margin-top", "Top Inset", 0, 0),
    (2, "bottom", "margin-bottom", "Bottom Inset", 0, 1),
    (1, "left", "margin-inside", "Left Inset", 1, 0),
    (3, "right", "margin-outside", "Right Inset", 1, 1),
];

/// The edge choice the Stroke panel keeps (`cell_stroke::panel`); the bar's proxy edits the same one.
const EDGES_KEY: &str = "cell_stroke_edges";

/// Whether the inset link is on: session state of the bar, off until turned on.
const INSET_LINK_KEY: &str = "control_bar_table_inset_link";

/// Group widths and the places in them.
const COUNTS_W: f32 = 120.0;
const SIZE_W: f32 = 250.0;
const RULE_W: f32 = 92.0;
const SIZE_FIELD_X: f32 = RULE_W + 6.0;
const TEXT_W: f32 = 120.0;
const TOGGLE_W: f32 = 24.0;
const TOGGLE_STEP: f32 = 26.0;
const INSETS_W: f32 = 250.0;
const INSET_W: f32 = 112.0;
const LINK_X: f32 = INSET_W + 4.0;
const LINK_W: f32 = 20.0;
const INSET_RIGHT_X: f32 = INSETS_W - INSET_W;
const STROKE_W: f32 = 276.0;
const PROXY: f32 = HEIGHT;
const STROKE_X: f32 = PROXY + 8.0;
const WEIGHT_W: f32 = 102.0;
const TYPE_X: f32 = STROKE_X + WEIGHT_W + 4.0;
const CHIP_W: f32 = 30.0;
const ICON_W: f32 = 22.0;

/// Where a field and its icon go in a group: `x` in row `row`, `width` for both, editable while `enabled`.
#[derive(Clone, Copy)]
struct Slot {
    x: f32,
    row: usize,
    width: f32,
    enabled: bool,
}

/// The icon `artwork` and the number field `n` after it in `slot` of `group`: the value it committed this pass.
fn icon_field(ui: &mut Ui, group: Rect, slot: Slot, control: egui::Id, artwork: &'static str, n: Number<'_>) -> Option<f64> {
    cell(ui, group, slot.x, slot.row, slot.width, slot.enabled, |ui, at| {
        let icon_at = Rect::from_min_size(at.min + vec2(0.0, 1.5), vec2(18.0, 18.0));
        let field_at = Rect::from_min_size(at.min + vec2(ICON_W, 0.0), vec2(slot.width - ICON_W, at.height()));
        kit::icon_number(ui, icon_at, field_at, control, artwork, n.revert_refused()).flatten()
    })
}

/// Whether `new` is a change from the shown `old`, as the field writes the two (a blank field takes any value).
fn changes(old: Option<f64>, new: f64, kind: NumKind<'_>) -> bool {
    old.is_none_or(|old| kind.format(old) != kind.format(new))
}

/// `value` with the target keys `keys` of `target` added.
fn targeted(target: &Value, keys: &[&str], mut value: Value) -> Value {
    for key in keys {
        value[*key] = target[*key].clone();
    }
    value
}

/// Groups 2-6 of the table mode (counts, size, text, insets, stroke and fill), each after a separator but the first.
/// Draws nothing when the table can't be read.
pub(super) fn show(app: &mut DesignApp, ui: &mut Ui, ctx: crate::selection_context::TableContext) {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    let Some(info) = table_read::table(app, ui.ctx()) else { return };
    if info["table"].as_u64() != Some(ctx.table) {
        return;
    }
    let Some(opts) = table_read::cell_options(app, ui.ctx()) else { return };
    let edges_key = egui::Id::unique(EDGES_KEY);
    let mut edges: Edges = ui.data(|d| d.get_temp(edges_key)).unwrap_or([true; 6]);
    let any_edge = edges.iter().any(|on| *on);
    let stroke = table_read::per_state(app, ui.ctx(), ("table.getCellStroke", edges), |app| Arc::new(cell_stroke::current(app, &edges)));
    // Graphic cells have no text rotation: the rotation buttons wait for a text cell in the range.
    let owners = table_read::per_state(app, ui.ctx(), "control-bar-owners", |app| {
        let span = |key: &str| info["range"][key].as_u64().unwrap_or(0) as usize;
        let range = designcraft_doc::CellRange { r0: span("r0"), c0: span("c0"), r1: span("r1"), c1: span("c1") };
        app.session
            .active()
            .and_then(|st| st.doc.story(designcraft_doc::StoryId(info["story"].as_u64().unwrap_or(0))))
            .and_then(|story| story.find_table(ctx.table))
            .map_or(0, |t| t.selected_owners(range).len())
    });
    let Some(st) = app.session.active() else { return };
    let (h_unit, v_unit) = (st.doc.settings.horizontal_units, st.doc.settings.vertical_units);
    let identity = (st.uid, st.identity_epoch, info["story"].as_u64(), info["table"].as_u64());
    let range = &info["range"];
    let span = |key: &str| range[key].as_u64().unwrap_or(0) as usize;
    let (r0, r1, c0, c1) = (span("r0"), span("r1"), span("c0"), span("c1"));
    let ranged = (identity, [r0, r1, c0, c1]);
    let target = json!({"story": info["story"], "table": info["table"], "rows": [r0, r1], "cols": [c0, c1]});
    let (sid, tid) = (info["story"].clone(), info["table"].clone());
    let row_count = info["rows"].as_array().map_or(0, Vec::len);
    let col_count = info["columns"].as_array().map_or(0, Vec::len);
    let graphic = opts["graphicCells"].as_u64().unwrap_or(0) as usize;
    let rotatable = graphic == 0 || graphic < owners;

    let view: &DesignApp = app;
    let mut commands: Vec<(&'static str, Value)> = Vec::new();
    let mut recount: Option<(Axis, usize, usize)> = None;
    let row_keys = ["story", "table", "rows"];
    let col_keys = ["story", "table", "cols"];
    let cell_keys = ["story", "table", "rows", "cols"];

    // Rows and columns: a larger count adds tracks after the last, a smaller one deletes them from the end.
    group(ui, "table_counts", COUNTS_W, |ui, rect| {
        let rows_label = tr("Rows");
        let columns_label = crate::i18n::tr_context(&lang, "Columns", "table").to_owned();
        let fields = [
            (&rows_label, "table-rows", row_count, Axis::Rows, designcraft_doc::MAX_TABLE_ROWS),
            (&columns_label, "table-columns", col_count, Axis::Columns, designcraft_doc::MAX_TABLE_COLS),
        ];
        for (row, (label, icon, count, axis, max)) in fields.into_iter().enumerate() {
            let n = Number::new(label, Some(count as f64), Quantity::Plain { decimals: 0 }).range(1.0, max as f64).step(1.0);
            let slot = Slot { x: 0.0, row, width: COUNTS_W, enabled: true };
            if let Some(v) = icon_field(ui, rect, slot, id(("table", identity, icon)), icon, n) {
                let wanted = v.round().max(1.0) as usize;
                if wanted != count {
                    recount = Some((axis, count, wanted));
                }
            }
        }
    });
    separator(ui);

    // Row height rule and value for the rows of the range, column width for its columns.
    group(ui, "table_size", SIZE_W, |ui, rect| {
        let rule_label = tr("Row Height Rule");
        let modes: Vec<(String, String)> =
            [("atLeast", "At Least"), ("exactly", "Exactly")].into_iter().map(|(mode, label)| (mode.to_owned(), tr(label))).collect();
        let mode = opts["rowMode"].as_str().map(str::to_owned);
        let mixed = tr("Mixed");
        let placeholder = mode.is_none().then_some(mixed.as_str());
        let picked = cell(ui, rect, 0.0, 0, RULE_W, true, |ui, at| {
            kit::choice(ui, Some(at), id(("table", ranged, "row_mode")), &rule_label, mode.clone(), &modes, placeholder)
        });
        if let Some(picked) = picked.filter(|picked| mode.as_ref() != Some(picked)) {
            commands.push(("table.setRowHeight", targeted(&target, &row_keys, json!({"mode": picked}))));
        }
        let height_label = tr("Row Height");
        let height = opts["rowHeight"].as_f64();
        let n = Number::new(&height_label, height, Quantity::Length(v_unit)).range(0.0, 10000.0);
        let slot = Slot { x: SIZE_FIELD_X, row: 0, width: SIZE_W - SIZE_FIELD_X, enabled: true };
        if let Some(v) = icon_field(ui, rect, slot, id(("table", ranged, "row_height")), "row-height", n)
            && changes(height, v, NumKind::Measure(v_unit))
        {
            commands.push(("table.setRowHeight", targeted(&target, &row_keys, json!({"height": v}))));
        }
        let width_label = tr("Column Width");
        let width = opts["columnWidth"].as_f64();
        let n = Number::new(&width_label, width, Quantity::Length(h_unit)).range(3.0, 10000.0);
        let slot = Slot { x: SIZE_FIELD_X, row: 1, width: SIZE_W - SIZE_FIELD_X, enabled: true };
        if let Some(v) = icon_field(ui, rect, slot, id(("table", ranged, "column_width")), "column-width", n)
            && changes(width, v, NumKind::Measure(h_unit))
        {
            commands.push(("table.setColumnWidth", targeted(&target, &col_keys, json!({"width": v}))));
        }
    });
    separator(ui);

    // Cell text: vertical justification on the first row, rotation on the second; none pressed while mixed.
    group(ui, "table_text", TEXT_W, |ui, rect| {
        let vj = opts["vj"].as_str();
        for (k, (value, icon, tip)) in VERTICAL_JUSTIFICATIONS.into_iter().enumerate() {
            let on = vj == Some(value);
            let label = tr(tip);
            let x = k as f32 * TOGGLE_STEP;
            let clicked = cell(ui, rect, x, 0, TOGGLE_W, true, |ui, at| kit::icon_toggle(ui, at, id(("table", ranged, icon)), icon, &label, on));
            if clicked && !on {
                commands.push(("table.setCell", targeted(&target, &cell_keys, json!({"vj": value}))));
            }
        }
        let turned = opts["rotation"].as_f64();
        for (k, (deg, icon, tip)) in ROTATIONS.into_iter().enumerate() {
            let on = turned.is_some_and(|turned| (turned - deg).abs() < 0.5);
            let label = tr(tip);
            let x = k as f32 * TOGGLE_STEP;
            let clicked = cell(ui, rect, x, 1, TOGGLE_W, rotatable, |ui, at| kit::icon_toggle(ui, at, id(("table", ranged, icon)), icon, &label, on));
            if clicked && !on && rotatable {
                commands.push(("table.setCell", targeted(&target, &cell_keys, json!({"rotation": deg}))));
            }
        }
    });
    separator(ui);

    // Insets: top and bottom on the left, left and right on the right, the link between them.
    group(ui, "table_insets", INSETS_W, |ui, rect| {
        let link_key = egui::Id::unique(INSET_LINK_KEY);
        let linked = ui.data(|d| d.get_temp::<bool>(link_key)).unwrap_or(false);
        let insets: [Option<f64>; 4] = std::array::from_fn(|i| opts["insets"][i].as_f64());
        for (index, side, icon, tip, column, row) in INSET_FIELDS {
            let unit = if index % 2 == 0 { v_unit } else { h_unit };
            let label = tr(tip);
            let n = Number::new(&label, insets[index], Quantity::Length(unit)).range(0.0, 8640.0);
            let x = if column == 0 { 0.0 } else { INSET_RIGHT_X };
            let slot = Slot { x, row, width: INSET_W, enabled: true };
            let Some(v) = icon_field(ui, rect, slot, id(("table", ranged, icon)), icon, n) else { continue };
            let kind = NumKind::Measure(unit);
            if linked {
                if insets.iter().any(|old| changes(*old, v, kind)) {
                    commands.push(("table.setCell", targeted(&target, &cell_keys, json!({"insets": v}))));
                }
            } else if changes(insets[index], v, kind) {
                commands.push(("table.setCell", targeted(&target, &cell_keys, json!({"insets": {side: v}}))));
            }
        }
        let tip = tr("Make all settings the same");
        let at = Rect::from_min_size(rect.min + vec2(LINK_X, (HEIGHT - FIELD_H) / 2.0), vec2(LINK_W, FIELD_H));
        let toggled = crate::panels::properties::place(ui, at, |ui| {
            craft_ui_widgets::runtime::env::with_env(
                ui,
                |env| env.size = Some(craft_theme::ControlSize::Sm),
                |ui| {
                    craft_ui_widgets::text::link_toggle(tip.clone(), Bind::given(linked))
                        .id(id(("table", identity, "inset_link")))
                        .tooltip(tip.clone())
                        .show_at(ui, at)
                        .events
                        .committed()
                        .copied()
                },
            )
        });
        if let Some(on) = toggled {
            ui.data_mut(|d| d.insert_temp(link_key, on));
        }
    });
    separator(ui);

    // Stroke and fill: the edge proxy shared with the Stroke panel, weight and type, then the stroke and fill chips.
    // The captions take what their translations need: the group grows past its usual width instead of pushing the Fill
    // chip out of it.
    let stroke_label = tr("Stroke");
    let fill_label = tr("Fill");
    let stroke_caption_w = kit::caption_width(ui, &stroke_label);
    let fill_caption_w = kit::caption_width(ui, &fill_label);
    let stroke_chip_x = STROKE_X + stroke_caption_w + 4.0;
    let fill_x = stroke_chip_x + CHIP_W + 12.0;
    let fill_chip_x = fill_x + fill_caption_w + 4.0;
    let stroke_w = STROKE_W.max(fill_chip_x + CHIP_W);
    group(ui, "table_stroke_fill", stroke_w, |ui, rect| {
        // The proxy fills the bar's two rows.
        let proxy_at = Rect::from_min_size(rect.min, vec2(PROXY, PROXY));
        let names = cell_stroke::framework::EDGE_LABELS.map(|label| crate::i18n::tr(&lang, label).to_owned());
        let chosen = crate::panels::properties::place(ui, proxy_at, |ui| {
            cell_stroke::framework::EdgeProxy::new(tr("Cell edges"), Bind::given(edges), names)
                .id(id(("table", identity, "edges")))
                .tooltip(tr(cell_stroke::PROXY_HELP))
                // The lines are positions in the table, not reading order: the left line stays on the left.
                .ltr_axis()
                .show_at(ui, proxy_at)
                .events
                .committed()
                .copied()
        });
        if let Some(next) = chosen.filter(|next| *next != edges) {
            edges = next;
            ui.data_mut(|d| d.insert_temp(edges_key, next));
        }
        let shown = |key: &str| if any_edge { stroke[key].clone() } else { Value::Null };
        let edge_names = cell_stroke::edges_param(&edges);
        let weight_label = tr("Weight");
        let weight = shown("weight").as_f64();
        let n = Number::new(&weight_label, weight, Quantity::Points).presets(cell_stroke::WEIGHTS).range(0.0, 1000.0).enabled(any_edge);
        let slot = Slot { x: STROKE_X, row: 0, width: WEIGHT_W, enabled: any_edge };
        if let Some(v) = icon_field(ui, rect, slot, id(("table", ranged, "stroke_weight")), "panel-stroke", n)
            && any_edge
            && changes(weight, v, NumKind::Points { decimals: 3 })
        {
            commands.push(("table.setCell", targeted(&target, &cell_keys, json!({"stroke": {"weight": v, "edges": edge_names}}))));
        }
        // The Type select reads the chosen edges from `edges`; `table.getCellStroke` gives only their count.
        let mut kinds = if any_edge { (*stroke).clone() } else { json!({}) };
        kinds["edges"] = edge_names.clone();
        let picked = cell(ui, rect, TYPE_X, 0, STROKE_W - TYPE_X, any_edge, |ui, at| {
            cell_stroke::type_select(view, ui, "control_bar_table", &kinds, &lang, Some(at), StrokeOwner::Cells(None))
        });
        // Picking plain Dashed again restores its weight-scaled dashes, so only that pick of the shown type runs.
        let shown_type = |kind: &Value| *kind == kinds["type"] || (kind.as_str() != Some("dashed") && kinds["type"]["kind"] == *kind);
        if let Some(kind) = picked.filter(|kind| any_edge && !shown_type(kind)) {
            commands.push(("table.setCell", targeted(&target, &cell_keys, json!({"stroke": {"type": kind, "edges": edge_names}}))));
        }
        cell(ui, rect, STROKE_X, 1, stroke_caption_w, any_edge, |ui, at| kit::caption(ui, Some(at), &stroke_label));
        let color = shown("color");
        let picked = cell(ui, rect, stroke_chip_x, 1, CHIP_W, any_edge, |ui, at| {
            chip(view, ui, at, id(("table", ranged, "stroke_color")), true, color.as_str(), &stroke_label)
        });
        if let Some(name) = picked.filter(|_| any_edge) {
            commands.push(("table.setCell", targeted(&target, &cell_keys, json!({"stroke": {"color": name, "edges": edge_names}}))));
        }
        cell(ui, rect, fill_x, 1, fill_caption_w, true, |ui, at| kit::caption(ui, Some(at), &fill_label));
        // A cell with no fill reads `[None]`; only fills that differ read null and show the blank chip.
        let fill = opts["fill"].as_str();
        let picked =
            cell(ui, rect, fill_chip_x, 1, CHIP_W, true, |ui, at| chip(view, ui, at, id(("table", ranged, "fill")), false, fill, &fill_label));
        if let Some(name) = picked {
            commands.push(("table.setCell", targeted(&target, &cell_keys, json!({"fill": name}))));
        }
    });

    for (command, params) in commands {
        if let Err(e) = app.run(command, params) {
            app.status_error("Table", e);
        }
    }
    if let Some((axis, current, wanted)) = recount {
        set_track_count(app, &sid, &tid, axis, current, wanted);
    }
}

/// The table mode through real pointer and key input on the shipping Control bar.
#[cfg(test)]
mod tests {
    use crate::DesignApp;
    use crate::panels::cell_stroke::Edges;
    use crate::panels::table_counts::{Axis, set_track_count};
    use crate::theme::Tokens;
    use designcraft_doc::{StoryId, Table};
    use egui::accesskit::{Role, Toggled};
    use egui::{Event, Key, Modifiers, PointerButton, Rect, vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::{Value, json};

    struct Rig {
        app: DesignApp,
        bar: Option<Rect>,
    }

    const FIELDS: &[Role] = &[Role::SpinButton, Role::TextInput];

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
    fn click_at(h: &mut Harness<'_, Rig>, pos: egui::Pos2) {
        for pressed in [true, false] {
            event(h, Event::PointerMoved(pos));
            event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        }
        idle(h, 3);
    }
    fn type_text(h: &mut Harness<'_, Rig>, text: &str) {
        event(h, Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND });
        event(h, Event::Key { key: Key::A, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::COMMAND });
        event(h, Event::Text(text.into()));
        for pressed in [true, false] {
            event(h, Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        }
        idle(h, 3);
    }

    /// A text frame holding a `rows` × `cols` table whose first column reads `r0`, `r1`, …, its first cell selected.
    fn table_app(rows: usize, cols: usize) -> (DesignApp, Value) {
        let mut session = designcraft_engine::Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let frame = session.execute("frame.create", &json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
        session.execute("text.select", &json!({"story": frame["story"], "anchor": 0, "focus": 0})).unwrap();
        let made = session.execute("table.insert", &json!({"rows": rows, "cols": cols})).unwrap();
        for r in 0..rows {
            let text = format!("r{r}");
            session.execute("table.setCell", &json!({"story": made["story"], "table": made["table"], "row": r, "col": 0, "text": text})).unwrap();
        }
        session.execute("table.select", &json!({"story": made["story"], "table": made["table"], "rows": [0, 0], "cols": [0, 0]})).unwrap();
        (DesignApp::new_for_panel_tests(session, crate::Services::default()), made)
    }

    /// The Control bar alone, on a context with the framework installed, at a window wide enough for every group.
    fn harness(mut app: DesignApp) -> Harness<'static, Rig> {
        app.run("window.workspace", json!({"name": "Advanced"})).unwrap();
        assert!(app.ui.control_bar);
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(2400.0, 700.0)).build_ui_state(
            move |ui, state: &mut Rig| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &state.app.ui.language);
                    crate::theme::apply(ui.ctx(), &Tokens::for_brightness(state.app.ui.brightness));
                    ready = true;
                    return;
                }
                let parent = ui.scope_id().with("control_bar");
                crate::chrome::control_bar(&mut state.app, ui);
                state.bar = egui::containers::panel::PanelState::load(ui.ctx(), parent).map(|panel| panel.outer_rect);
            },
            Rig { app, bar: None },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 4);
        h
    }

    fn select(h: &mut Harness<'_, Rig>, made: &Value, rows: [usize; 2], cols: [usize; 2]) {
        h.state_mut().app.run("table.select", json!({"story": made["story"], "table": made["table"], "rows": rows, "cols": cols})).unwrap();
        idle(h, 3);
    }

    fn table(h: &Harness<'_, Rig>, made: &Value) -> Table {
        let st = h.state().app.session.active().unwrap();
        st.doc.story(StoryId(made["story"].as_u64().unwrap())).unwrap().find_table(made["table"].as_u64().unwrap()).unwrap().clone()
    }

    fn undo_depth(h: &Harness<'_, Rig>) -> usize {
        h.state().app.session.active().unwrap().history.undo.len()
    }

    /// The first control named `label` with one of `roles` in the Control bar.
    fn node<'h>(h: &'h Harness<'_, Rig>, label: &'h str, roles: &[Role]) -> egui_kittest::Node<'h> {
        let bar = h.state().bar.expect("the shipping top panel persisted its rect");
        h.query_all_by_label(label)
            .find(|n| roles.contains(&n.accesskit_node().role()) && bar.contains(n.rect().center()))
            .unwrap_or_else(|| panic!("no {label:?} ({roles:?}) in the Control bar"))
    }

    /// The text the field named `label` shows; empty when it is blank.
    fn value(h: &Harness<'_, Rig>, label: &str) -> String {
        node(h, label, FIELDS).accesskit_node().value().unwrap_or_default().to_owned()
    }

    fn on(h: &Harness<'_, Rig>, label: &str, role: Role) -> bool {
        node(h, label, &[role]).accesskit_node().toggled() == Some(Toggled::True)
    }

    /// Types `text` into the field named `label` and commits it with Enter: the commands that ran.
    fn commit(h: &mut Harness<'_, Rig>, label: &str, text: &str) -> Vec<(String, Value)> {
        let at = node(h, label, FIELDS).rect().center();
        click_at(h, at);
        let start = h.state().app.session.journal.len();
        type_text(h, text);
        h.state().app.session.journal[start..].to_vec()
    }

    fn texts(t: &Table) -> Vec<String> {
        (0..t.nrows()).map(|r| t.cell(r, 0).map(|c| c.text.text.to_string()).unwrap_or_default()).collect()
    }

    #[test]
    fn rows_and_columns_fields_run_the_panels_grow_and_shrink() {
        let (app, made) = table_app(3, 2);
        let mut h = harness(app);
        let (mut panel, panel_made) = table_app(3, 2);
        let before = undo_depth(&h);

        let ran = commit(&mut h, "Rows", "5");
        let start = panel.session.journal.len();
        set_track_count(&mut panel, &panel_made["story"], &panel_made["table"], Axis::Rows, 3, 5);
        assert_eq!(ran, panel.session.journal[start..].to_vec(), "the bar runs the panel's growth");
        let grown = texts(&table(&h, &made));
        assert_eq!(grown.len(), 5);
        assert_eq!(grown[..3], ["r0", "r1", "r2"], "the new rows come after the last: {grown:?}");
        assert_eq!(undo_depth(&h), before + 1, "one undo step");

        let ran = commit(&mut h, "Rows", "2");
        let start = panel.session.journal.len();
        set_track_count(&mut panel, &panel_made["story"], &panel_made["table"], Axis::Rows, 5, 2);
        assert_eq!(ran, panel.session.journal[start..].to_vec(), "the bar runs the panel's shrink");
        assert_eq!(texts(&table(&h, &made)), ["r0", "r1"], "the trailing rows went");
        assert_eq!(undo_depth(&h), before + 2);

        // Thirty columns of ten thousand rows is past the table's cell limit.
        let (app, made) = table_app(3, 30);
        let mut h = harness(app);
        let before = undo_depth(&h);
        commit(&mut h, "Rows", "10000");
        assert_eq!(table(&h, &made).nrows(), 3, "the count is unchanged");
        assert_eq!(undo_depth(&h), before, "no undo step");
        let status = h.state().app.ui.status.clone();
        assert!(status.starts_with("Table:"), "the status line names the table: {status}");
        assert_eq!(value(&h, "Rows"), "3", "the field shows the real count");
    }

    #[test]
    fn mixed_values_show_blank_and_edit_all_targets() {
        let (app, made) = table_app(3, 2);
        let mut h = harness(app);
        let (story, id) = (made["story"].clone(), made["table"].clone());
        let app = &mut h.state_mut().app;
        app.run("table.setRowHeight", json!({"story": story, "table": id, "rows": [1, 1], "height": 30})).unwrap();
        app.run("table.setCell", json!({"story": story, "table": id, "rows": [0, 0], "cols": [0, 0], "insets": {"left": 9}})).unwrap();
        app.run("table.setCell", json!({"story": story, "table": id, "rows": [0, 0], "cols": [0, 0], "vj": "center"})).unwrap();
        app.run("table.setCell", json!({"story": story, "table": id, "rows": [0, 0], "cols": [0, 0], "rotation": 90})).unwrap();
        select(&mut h, &made, [0, 1], [0, 1]);

        assert!(value(&h, "Row Height").is_empty(), "differing row heights show blank");
        assert!(value(&h, "Left Inset").is_empty(), "one differing side shows blank");
        assert!(!value(&h, "Top Inset").is_empty(), "a shared side shows its value");
        for label in ["Align Top", "Align Center", "Align Bottom", "Justify Vertically"] {
            assert!(!on(&h, label, Role::Button), "{label} is not pressed over mixed alignment");
        }
        for label in ["Rotate Text 0°", "Rotate Text 90°", "Rotate Text 180°", "Rotate Text 270°"] {
            assert!(!on(&h, label, Role::Button), "{label} is not pressed over mixed rotation");
        }

        let insets = |h: &Harness<'_, Rig>| [(0, 0), (0, 1), (1, 0), (1, 1)].map(|(r, c)| table(h, &made).cell(r, c).unwrap().insets);
        let unstepped = insets(&h);
        let step = node(&h, "Increase Left Inset", &[Role::Button]).rect().center();
        click_at(&mut h, step);
        assert_eq!(insets(&h), unstepped, "a blank side takes no step");

        let outside = table(&h, &made);
        commit(&mut h, "Row Height", "33pt");
        let t = table(&h, &made);
        assert_eq!([t.rows[0].height, t.rows[1].height], [33.0, 33.0], "every row of the range");
        assert_eq!(t.rows[2].height, outside.rows[2].height, "not the row outside it");

        let before = table(&h, &made);
        commit(&mut h, "Right Inset", "7pt");
        let after = table(&h, &made);
        for (r, c) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            let (was, now) = (before.cell(r, c).unwrap().insets, after.cell(r, c).unwrap().insets);
            assert_eq!(now[3], 7.0, "right inset of ({r}, {c})");
            assert_eq!(now[..3], was[..3], "the other sides of ({r}, {c}) keep theirs");
        }
        assert_eq!(after.cell(2, 0).unwrap().insets, before.cell(2, 0).unwrap().insets, "cells outside the range keep theirs");

        let link = node(&h, "Make all settings the same", &[Role::Button, Role::CheckBox, Role::Switch]).rect().center();
        click_at(&mut h, link);
        commit(&mut h, "Top Inset", "5pt");
        let linked = table(&h, &made);
        for (r, c) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            assert_eq!(linked.cell(r, c).unwrap().insets, [5.0; 4], "the link sets all four sides of ({r}, {c})");
        }
        assert_eq!(linked.cell(2, 1).unwrap().insets, before.cell(2, 1).unwrap().insets);
    }

    #[test]
    fn stroke_changes_reach_only_the_chosen_edges_and_the_stroke_panel_follows() {
        let (app, made) = table_app(2, 2);
        let mut h = harness(app);
        select(&mut h, &made, [0, 1], [0, 1]);
        // The Stroke panel's edge choice, as the panel stores it.
        let key = egui::Id::unique("cell_stroke_edges");
        let top: Edges = [true, false, false, false, false, false];
        h.ctx.data_mut(|d| d.insert_temp(key, top));
        idle(&mut h, 3);
        assert!(on(&h, "Top", Role::CheckBox) && !on(&h, "Bottom", Role::CheckBox), "the bar's proxy shows the panel's choice");

        let before = table(&h, &made);
        commit(&mut h, "Weight", "4pt");
        let after = table(&h, &made);
        for (r, c) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            for side in 0..4 {
                let now = after.cell(r, c).unwrap().strokes[side].weight;
                if r == 0 && side == 0 {
                    assert_eq!(now, 4.0, "top edge of ({r}, {c})");
                } else {
                    assert_eq!(now, before.cell(r, c).unwrap().strokes[side].weight, "side {side} of ({r}, {c}) is not chosen");
                }
            }
        }

        // Half a second apart, so the proxy does not take this click as the second of a double-click.
        idle(&mut h, 30);
        let bottom = node(&h, "Bottom", &[Role::CheckBox]).rect().center();
        click_at(&mut h, bottom);
        let shared = h.ctx.data(|d| d.get_temp::<Edges>(key));
        assert_eq!(shared, Some([true, true, false, false, false, false]), "the Stroke panel reads the bar's choice");
    }

    /// The bar's proxy fills its two rows, and a click on each of its lines toggles that line alone, the inner
    /// horizontal included.
    #[test]
    fn proxy_click_on_each_line_toggles_that_line_alone() {
        let (app, made) = table_app(2, 2);
        let mut h = harness(app);
        select(&mut h, &made, [0, 1], [0, 1]);
        let key = egui::Id::unique("cell_stroke_edges");
        let proxy = node(&h, "Cell edges", &[Role::Group]).rect();
        let weight = node(&h, "Weight", FIELDS).rect();
        assert!(proxy.top() <= weight.top() && proxy.height() > 2.0 * weight.height(), "the proxy spans both rows");
        let mut expected: Edges = [true; 6];
        for (line, points) in crate::panels::cell_stroke::line_test_points(proxy) {
            for p in points {
                // Half a second after the click before, so this one is not its double-click.
                idle(&mut h, 30);
                click_at(&mut h, p);
                expected[line] = !expected[line];
                assert_eq!(h.ctx.data(|d| d.get_temp::<Edges>(key)), Some(expected), "a click at {p:?} toggles line {line} alone");
            }
        }
    }

    /// Text that is no number runs nothing, and Enter puts the field's value back (spec Behaviour 23).
    #[test]
    fn refused_text_runs_nothing_and_the_field_shows_its_value_again() {
        let (app, _) = table_app(3, 2);
        let mut h = harness(app);
        let before = undo_depth(&h);
        let ran = commit(&mut h, "Rows", "x");
        assert!(ran.is_empty(), "nothing runs: {ran:?}");
        assert_eq!(undo_depth(&h), before, "no undo step");
        assert_eq!(value(&h, "Rows"), "3", "the field shows the real count again");

        // A length in picas is the app's own measure field, not the framework's number field: the same rule holds.
        let doc = h.state_mut().app.session.active_mut().unwrap();
        std::sync::Arc::make_mut(&mut doc.doc).settings.vertical_units = designcraft_geom::Unit::Picas;
        idle(&mut h, 3);
        let shown = value(&h, "Row Height");
        assert!(!shown.is_empty(), "one cell shows its row height");
        let ran = commit(&mut h, "Row Height", "abc");
        assert!(ran.is_empty(), "nothing runs: {ran:?}");
        assert_eq!(undo_depth(&h), before, "no undo step");
        assert_eq!(value(&h, "Row Height"), shown, "the field shows the row height again");
        assert!(node(&h, "Row Height", FIELDS).is_focused(), "the field keeps the keyboard");
    }

    /// The keyboard a refused Enter gives back is taken again on the very next pass only: a field that is not drawn
    /// then (the bar changed mode) does not take the keyboard when it comes back later.
    #[test]
    fn a_refused_enter_does_not_take_the_keyboard_back_once_the_field_was_away() {
        let (app, made) = table_app(3, 2);
        let mut h = harness(app);
        let doc = h.state_mut().app.session.active_mut().unwrap();
        std::sync::Arc::make_mut(&mut doc.doc).settings.vertical_units = designcraft_geom::Unit::Picas;
        idle(&mut h, 3);
        let field = node(&h, "Row Height", FIELDS).rect().center();
        click_at(&mut h, field);
        event(&mut h, Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND });
        event(&mut h, Event::Text("abc".into()));
        event(&mut h, Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
        // The pass after Enter shows the Page tool's controls, so the Row Height field is not drawn.
        h.state_mut().app.session.set_tool("page");
        idle(&mut h, 3);
        h.state_mut().app.session.set_tool("type");
        select(&mut h, &made, [0, 0], [0, 0]);
        idle(&mut h, 3);
        assert!(!node(&h, "Row Height", FIELDS).is_focused(), "the field did not take the keyboard on its return");
    }

    #[test]
    fn a_committed_field_is_one_undo_step_and_an_equal_value_is_none() {
        let (app, made) = table_app(3, 2);
        let mut h = harness(app);
        let before = undo_depth(&h);
        let ran = commit(&mut h, "Column Width", "100pt");
        let expected = json!({"width": 100.0, "story": made["story"], "table": made["table"], "cols": [0, 0]});
        assert_eq!(ran, [("table.setColumnWidth".to_owned(), expected)], "the panel's value key and the explicit target");
        assert_eq!(undo_depth(&h), before + 1, "one undo step");
        let ran = commit(&mut h, "Column Width", "100pt");
        assert!(ran.is_empty(), "the shown value runs nothing: {ran:?}");
        assert_eq!(undo_depth(&h), before + 1);
    }
}
