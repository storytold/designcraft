//! The Table panel: row and column counts, row height and its rule, column width, cell text alignment and rotation,
//! cell insets, and under More, moving the row or column — for the table at the text insertion point or the selected
//! cells. Table and cell styles have their own panels; merge, insert, delete and the table's options are in the Table
//! menu.

use serde_json::Value;

use crate::DesignApp;

/// A choice belongs to the actual inclusive cell range, never the row's ordinal or current focus.
/// Revision and ordered catalog binding also discard open/held input after edits or reordering.
fn table_control_identity(app: &DesignApp, ui: &egui::Ui, info: &Value, key: &str, choices: &[(String, String)], current: &str) -> (egui::Id, bool) {
    let owner = app.session.active().map(|st| (st.uid, st.identity_epoch, st.revision));
    let story = info["story"].as_u64();
    let table = info["table"].as_u64();
    let range = [info["range"]["r0"].as_u64(), info["range"]["r1"].as_u64(), info["range"]["c0"].as_u64(), info["range"]["c1"].as_u64()];
    let valid = app.session.active().is_some_and(|st| {
        let (Some(story), Some(table), [Some(r0), Some(r1), Some(c0), Some(c1)]) = (story, table, range) else { return false };
        st.doc
            .story(designcraft_doc::StoryId(story))
            .and_then(|story| story.find_table(table))
            .is_some_and(|table| r0 <= r1 && c0 <= c1 && r1 < table.rows.len() as u64 && c1 < table.columns.len() as u64)
    });
    (ui.make_persistent_id(("table-choice-control", owner, story, table, range, key, choices, current)), valid)
}

/// A choice control of the panel (the row height rule): what it is called and how wide it is, and the key, choices and current value its
/// identity is made of.
#[derive(Clone, Copy)]
struct TableChoice<'a> {
    key: &'a str,
    label: &'a str,
    choices: &'a [(String, String)],
    current: &'a str,
    width: f32,
    /// Hover text, which also describes the control to assistive technology.
    tooltip: Option<&'a str>,
}

fn table_committed_choice(app: &DesignApp, ui: &mut egui::Ui, info: &Value, control: &TableChoice<'_>) -> Option<String> {
    use craft_ui_widgets::contract::{Bind, Entry, Props as _, Show as _};
    let TableChoice { key, label, choices, current, width, tooltip } = *control;
    let (id, valid) = table_control_identity(app, ui, info, key, choices, current);
    let entries: Vec<_> = choices.iter().map(|(value, label)| Entry::new(value.clone(), label.clone())).collect();
    // An orphaned current name is only a placeholder, not an invented enabled catalog entry.
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, crate::widgets::FIELD_H), egui::Sense::hover());
    let mut select = craft_ui_widgets::pickers::Select::new(label.to_owned(), Bind::given(current.to_owned()), &entries)
        .id(id)
        .enabled(valid && !entries.is_empty())
        .size(craft_theme::ControlSize::Sm)
        .placeholder(current.to_owned());
    if let Some(tip) = tooltip {
        select = select.tooltip(tip.to_owned());
    }
    select.show_at(ui, rect).events.committed().cloned().filter(|value| choices.iter().any(|(actual, _)| actual == value))
}

/// The Table panel on the craft framework.
pub fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::show(app, ui);
}

/// The Table panel's controls: the commands and payloads, run once the panel is drawn. Every control's id carries
/// the table's identity (document uid and epoch, story and table), so a press held
/// over one table's control never acts on another's.
mod framework {
    use super::{TableChoice, table_committed_choice};
    use crate::DesignApp;
    use crate::framework_transform::{Number, Quantity, STEP_W, icon_number, icon_tip, icon_toggle, number_field};
    use crate::panels::properties::{block, place, sub};
    use crate::panels::table_counts::{Axis, set_track_count};
    use crate::panels::table_read;
    use crate::widgets::{FIELD_H, full_width};
    use craft_ui_widgets::buttons::Button;
    use craft_ui_widgets::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
    use craft_ui_widgets::controls::disclosure::Disclosure;
    use craft_ui_widgets::display::{Divider, Elide, Shade, Text};
    use craft_ui_widgets::layout_components::{Row, Stack};
    use craft_ui_widgets::style::TypeRole;
    use craft_ui_widgets::text::link_toggle;
    use designcraft_geom::Unit;
    use egui::Ui;
    use serde_json::{Value, json};
    use std::sync::Arc;

    type Identity = (Option<u64>, Option<u64>, Option<u64>, Option<u64>);

    /// The width an icon and its gap take before the field it names.
    const ICON_W: f32 = 24.0;
    /// The side of a field's icon.
    const ICON: f32 = 19.0;
    /// The room between the two columns.
    const COL_GAP: f32 = 10.0;
    /// From the top of one line of fields to the next.
    const ROW: f32 = FIELD_H + 5.0;
    /// The room between two groups of controls.
    const GROUP_GAP: f32 = craft_theme::scale::Space::S6.px();
    /// The least field width at which the longest values ("15p0", "At Least", "0.1389 in", a four-digit count) still
    /// show whole beside the step arrows or the list button.
    const FIELD_MIN: f32 = 80.0;
    const TOGGLE_W: f32 = 23.0;
    const TOGGLE_H: f32 = 21.0;
    const TOGGLE_STEP: f32 = 25.0;
    const LINK_W: f32 = 22.0;

    /// The vertical justification toggles: value, icon and name.
    const VERTICAL_JUSTIFICATIONS: [(&str, &str, &str); 4] = [
        ("top", "vjust-top", "Align Top"),
        ("center", "vjust-center", "Align Center"),
        ("bottom", "vjust-bottom", "Align Bottom"),
        ("justify", "vjust-justify", "Justify Vertically"),
    ];

    /// The text rotation toggles: clockwise degrees, icon and name.
    const ROTATIONS: [(f64, &str, &str); 4] = [
        (0.0, "text-rotate-0", "Rotate Text 0°"),
        (90.0, "text-rotate-90", "Rotate Text 90°"),
        (180.0, "text-rotate-180", "Rotate Text 180°"),
        (270.0, "text-rotate-270", "Rotate Text 270°"),
    ];

    /// The inset fields in Tab order: index in `[top, left, bottom, right]`, side, icon, name, and their cell in the
    /// two-column grid (top and bottom in the first column, left and right in the second).
    const INSET_FIELDS: [(usize, &str, &str, &str, usize); 4] = [
        (0, "top", "margin-top", "Top Inset", 0),
        (2, "bottom", "margin-bottom", "Bottom Inset", 2),
        (1, "left", "margin-inside", "Left Inset", 1),
        (3, "right", "margin-outside", "Right Inset", 3),
    ];

    /// Where the panel's fields go at the width of the `Ui` it is drawn in, as the Character panel lays out its fields:
    /// two columns, each an icon slot then a field, split evenly across the panel; one column, in the same order, when
    /// a field would get narrower than [`FIELD_MIN`].
    #[derive(Clone, Copy)]
    struct Grid {
        /// The width of a column: its icon slot and field.
        col: f32,
        /// Whether the fields go two to a line.
        two: bool,
        field_w: f32,
    }

    impl Grid {
        fn of(ui: &Ui) -> Self {
            let col = (full_width(ui) - COL_GAP) / 2.0;
            let two = col - ICON_W >= FIELD_MIN;
            let field_w = if two { col - ICON_W } else { (ui.available_width() - ICON_W).clamp(40.0, 160.0) };
            Grid { col, two, field_w }
        }

        /// The left edge of the second column; the first's when the fields go one to a line.
        fn second(self) -> f32 {
            if self.two { self.col + COL_GAP } else { 0.0 }
        }

        /// The lines `n` cells take.
        fn lines(self, n: usize) -> f32 {
            (if self.two { n.div_ceil(2) } else { n }) as f32
        }

        /// The `k`th cell in reading order, in the block `b`: its icon's rect and its field's rect.
        fn cell(self, b: egui::Rect, k: usize) -> (egui::Rect, egui::Rect) {
            let (line, right) = if self.two { (k / 2, k % 2 == 1) } else { (k, false) };
            let x = if right { self.second() } else { 0.0 };
            let y = line as f32 * ROW;
            (sub(b, x, y + 1.0, ICON, ICON), sub(b, x + ICON_W, y, self.field_w, FIELD_H))
        }
    }

    /// A command to run after the pass, and whether a refusal shows in the status line as the Table panel's.
    type Commands = Vec<(String, Value, bool)>;

    fn identity(app: &DesignApp, info: &Value) -> Identity {
        (app.session.active().map(|st| st.uid), app.session.active().map(|st| st.identity_epoch), info["story"].as_u64(), info["table"].as_u64())
    }

    fn caption(ui: &mut Ui, text: String) {
        Text::new(text).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
    }

    fn button(ui: &mut Ui, identity: Identity, key: &str, label: String, (enabled, selected): (bool, bool), tooltip: Option<String>) -> bool {
        // A button in its on state shows as the selected choice: the tinted accent a current row has.
        let on = craft_ui_widgets::style::Variant::look(craft_theme::variant::Emphasis::Soft, craft_theme::variant::Tone::Accent);
        let mut button = Button::new(label).id_salt(("table-action", identity, key)).enabled(enabled).selected(selected);
        if selected {
            button = button.variant(on);
        }
        match tooltip {
            Some(tooltip) => button.tooltip(tooltip).show(ui).clicked(),
            None => button.show(ui).clicked(),
        }
    }

    pub(super) fn show(app: &mut DesignApp, ui: &mut Ui) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        // With no table at the insertion point, the panel keeps its layout with every control disabled and blank.
        // The table without its cells, and the target cells' options, where values that differ across the target are
        // null and show as mixed.
        let ctx = ui.ctx().clone();
        let (target, info, opts) = match (table_read::table(app, &ctx), table_read::cell_options(app, &ctx)) {
            (Some(info), Some(opts)) => (true, info, opts),
            _ => (false, Arc::new(Value::Null), Arc::new(Value::Null)),
        };
        let identity = identity(app, &info);
        let unit = app.session.active().map(|d| d.doc.settings.horizontal_units).unwrap_or(Unit::Picas);
        let (nr, nc) = (info["rows"].as_array().map_or(0, Vec::len), info["columns"].as_array().map_or(0, Vec::len));
        let range = info["range"].clone();
        let (r0, c0) = (range["r0"].as_u64().unwrap_or(0) as usize, range["c0"].as_u64().unwrap_or(0) as usize);
        let sid = info["story"].clone();
        let tid = info["table"].clone();
        let mut commands = Commands::new();
        // A committed Rows or Columns field: the axis, the current count and the wanted one.
        let mut counts: Vec<(Axis, usize, usize)> = Vec::new();
        let mut create = false;
        let mut run = |id: &str, params: Value, report: bool| commands.push((id.to_owned(), params, report));
        let mixed = tr("Mixed");
        let fid = |key: &str| egui::Id::unique(("table-panel-field", identity, key));
        Stack::new().id_salt(("table-panel", identity)).fill_width().show(ui, |ui, _| {
            if !target {
                Text::new(tr("Place the insertion point in a table, or create one.")).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
                create = button(ui, identity, "create", tr("Create Table…"), (true, false), None);
                ui.add_space(GROUP_GAP);
            }
            Stack::new().id_salt(("table-panel-controls", identity)).enabled(target).fill_width().show(ui, |ui, _| {
                let grid = Grid::of(ui);
                // Rows and columns, then the row height's rule and value, then the column width: cells 0 to 4 of the grid.
                // Typing a count adds tracks after the last or deletes them from the end.
                let b = block(ui, grid.lines(5) * ROW);
                let rows_label = tr("Rows");
                let columns = crate::i18n::tr_context(&lang, "Columns", "table").to_owned();
                for (k, (label, icon, n, key, axis)) in
                    [(&rows_label, "table-rows", nr, "rows", Axis::Rows), (&columns, "table-columns", nc, "columns", Axis::Columns)]
                        .into_iter()
                        .enumerate()
                {
                    let (icon_at, field_at) = grid.cell(b, k);
                    let field = Number::new(label, target.then_some(n as f64), Quantity::Plain { decimals: 0 }).revert_refused().steps_outside();
                    let Some(Some(v)) = icon_number(ui, icon_at, field_at, fid(key), icon, field) else {
                        continue;
                    };
                    counts.push((axis, n, v.round().max(1.0) as usize));
                }
                // Row height: the rule with the row height's icon, then the value in the next cell's field place. The rule's
                // box starts where the fields' boxes do, after their step halves.
                let row_label = tr("Row Height");
                let (icon_at, rule_at) = grid.cell(b, 2);
                let rule_at = egui::Rect::from_min_max(rule_at.min + egui::vec2(STEP_W, 0.0), rule_at.max);
                icon_tip(ui, icon_at, "row-height", &row_label, target);
                let modes: Vec<_> =
                    [("At Least", "atLeast"), ("Exactly", "exactly")].into_iter().map(|(label, mode)| (mode.to_owned(), tr(label))).collect();
                let rule_label = tr("Row Height Rule");
                let choice = TableChoice {
                    key: "row-height-mode",
                    label: &rule_label,
                    choices: &modes,
                    current: match (target, opts["rowMode"].as_str()) {
                        (false, _) => "",
                        (true, Some("exactly")) => "exactly",
                        (true, Some(_)) => "atLeast",
                        (true, None) => &mixed,
                    },
                    width: rule_at.width(),
                    tooltip: Some(&rule_label),
                };
                if let Some(mode) = place(ui, rule_at, |ui| table_committed_choice(app, ui, &info, &choice)) {
                    run("table.setRowHeight", json!({"mode": mode}), false);
                }
                let field =
                    Number::new(&row_label, opts["rowHeight"].as_f64(), Quantity::Length(unit)).range(0.0, 15552.0).revert_refused().steps_outside();
                if let Some(Some(h)) = number_field(ui, Some(grid.cell(b, 3).1), fid("row-height"), field) {
                    run("table.setRowHeight", json!({"height": h}), false);
                }
                let width_label = tr("Column Width");
                let field = Number::new(&width_label, opts["columnWidth"].as_f64(), Quantity::Length(unit))
                    .range(0.0, 15552.0)
                    .revert_refused()
                    .steps_outside();
                let (icon_at, field_at) = grid.cell(b, 4);
                if let Some(Some(w)) = icon_number(ui, icon_at, field_at, fid("column-width"), "column-width", field) {
                    run("table.setColumnWidth", json!({"width": w}), false);
                }
                Divider::horizontal().show(ui);
                // Cell text: vertical justification from the first column's edge, rotation from the second's (on the next
                // line when the fields go one to a line).
                let b = block(ui, grid.lines(2) * ROW);
                for (k, (vj, icon, tip)) in VERTICAL_JUSTIFICATIONS.into_iter().enumerate() {
                    if icon_toggle(ui, sub(b, k as f32 * TOGGLE_STEP, 0.0, TOGGLE_W, TOGGLE_H), fid(vj), icon, &tr(tip), opts["vj"] == vj) {
                        run("table.setCell", json!({"vj": vj}), false);
                    }
                }
                let turned = opts["rotation"].as_f64();
                let (rotation_x, rotation_y) = if grid.two { (grid.second(), 0.0) } else { (0.0, ROW) };
                for (k, (deg, icon, tip)) in ROTATIONS.into_iter().enumerate() {
                    let at = sub(b, rotation_x + k as f32 * TOGGLE_STEP, rotation_y, TOGGLE_W, TOGGLE_H);
                    if icon_toggle(ui, at, fid(icon), icon, &tr(tip), turned.is_some_and(|turned| (turned - deg).abs() < 0.5)) {
                        run("table.setCell", json!({"rotation": deg}), false);
                    }
                }
                ui.add_space(GROUP_GAP);
                // Cell insets: top and bottom in the first column, left and right in the second, the link on the line
                // under them.
                // Top, left, bottom, right; a side that differs across the target cells is mixed.
                let insets: Vec<Option<f64>> = opts["insets"].as_array().map(|a| a.iter().map(Value::as_f64).collect()).unwrap_or_default();
                let lines = grid.lines(4);
                let b = block(ui, (lines + 1.0) * ROW);
                let even = insets.first().copied().flatten().is_some_and(|first| insets.iter().all(|v| v.is_some_and(|v| (v - first).abs() < 1e-9)));
                let link_id = egui::Id::unique(("table-inset-linked", identity, range.to_string()));
                let linked = target && ui.data(|d| d.get_temp::<bool>(link_id)).unwrap_or(even);
                for (n, (i, side, icon, tip, k)) in INSET_FIELDS.into_iter().enumerate() {
                    let label = tr(tip);
                    let field = Number::new(&label, insets.get(i).copied().flatten(), Quantity::Length(unit))
                        .range(0.0, 1000.0)
                        .revert_refused()
                        .steps_outside();
                    let (icon_at, field_at) = grid.cell(b, if grid.two { k } else { n });
                    if let Some(Some(v)) = icon_number(ui, icon_at, field_at, fid(icon), icon, field) {
                        // Linked, all four sides take the value; else only this side changes, so the target cells keep
                        // their other sides where they differ.
                        let insets = if linked { json!(v.max(0.0)) } else { json!({ (side): v.max(0.0) }) };
                        run("table.setCell", json!({"insets": insets}), false);
                    }
                }
                let tip = tr("Make all settings the same");
                let link_at = sub(b, 0.0, lines * ROW, LINK_W, FIELD_H);
                if let Some(on) =
                    link_toggle(tip.clone(), Bind::given(linked)).id(fid("inset-link")).tooltip(tip).show_at(ui, link_at).events.committed().copied()
                {
                    ui.data_mut(|d| d.insert_temp(link_id, on));
                }
                ui.add_space(GROUP_GAP);
                // More: the controls with no home outside this panel, closed until opened; it stays open across tables.
                let open_id = egui::Id::unique("table-panel-more");
                let open = target && ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
                let b = block(ui, FIELD_H);
                let more = tr("More");
                if let Some(on) = Disclosure::new(Bind::given(open))
                    .id(fid("more"))
                    .label(more.clone())
                    .show_at(ui, sub(b, 0.0, 0.0, ICON, FIELD_H))
                    .events
                    .committed()
                    .copied()
                {
                    ui.data_mut(|d| d.insert_temp(open_id, on));
                }
                // The title in the label shade, as the Character panel's disclosures have it; the disabled shade while
                // there is no table.
                Text::new(more.clone()).elide(Elide::End).show_at(ui, sub(b, ICON_W, 0.0, b.width() - ICON_W, FIELD_H));
                if !open {
                    return;
                }
                // Move the target row / column (InDesign drags them).
                for (salt, moves) in [
                    ("move-row", [("Row ↑", "table.moveRow", r0, r0.saturating_sub(1), r0 > 0), ("Row ↓", "table.moveRow", r0, r0 + 1, r0 + 1 < nr)]),
                    (
                        "move-column",
                        [("Col ←", "table.moveColumn", c0, c0.saturating_sub(1), c0 > 0), ("Col →", "table.moveColumn", c0, c0 + 1, c0 + 1 < nc)],
                    ),
                ] {
                    Row::new().id_salt(salt).show(ui, |ui, _| {
                        caption(ui, tr("Move"));
                        for (label, id, from, to, ok) in moves {
                            if button(ui, identity, label, tr(label), (ok, false), None) {
                                run(id, json!({"from": from, "to": to}), true);
                            }
                        }
                    });
                }
                if button(ui, identity, "table-options", tr("Table Options…"), (true, false), None) {
                    run("app.tableOptionsDialog", json!({}), true);
                }
            });
        });
        if create {
            let _ = app.run("app.insertTableDialog", json!({}));
        }
        if !target {
            return;
        }
        for (id, params, report) in commands {
            if let Err(e) = app.run(&id, params)
                && report
            {
                app.status_error("Table", e);
            }
        }
        for (axis, current, wanted) in counts {
            set_track_count(app, &sid, &tid, axis, current, wanted);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod installed_action_tests {
    use super::*;
    use crate::panels::table_counts::{Axis, set_track_count};
    use craft_ui_widgets::runtime::inspect::{Element, Recorded};
    use egui::{Event, Key, Modifiers, PointerButton};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::json;
    use std::sync::Arc;

    struct State {
        app: DesignApp,
        recorded: Option<Arc<Recorded>>,
    }

    fn text_app() -> DesignApp {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let frame = app.run("frame.create", json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
        app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 0})).unwrap();
        app
    }

    fn table_app() -> (DesignApp, Value) {
        let mut app = text_app();
        let made = app.run("table.insert", json!({"rows": 3, "cols": 2})).unwrap();
        for (r, c, text) in [(0, 0, "first"), (1, 0, "second"), (2, 0, "third"), (0, 1, "other")] {
            app.run("table.setCell", json!({"row": r, "col": c, "text": text})).unwrap();
        }
        select(&mut app, &made, [0, 0], [0, 0]);
        (app, made)
    }

    fn select(app: &mut DesignApp, made: &Value, rows: [usize; 2], cols: [usize; 2]) {
        app.run("table.select", json!({"story": made["story"], "table": made["table"], "rows": rows, "cols": cols})).unwrap();
    }

    fn table(app: &DesignApp, made: &Value) -> designcraft_doc::Table {
        let story = designcraft_doc::StoryId(made["story"].as_u64().unwrap());
        let id = made["table"].as_u64().unwrap();
        (**app.session.active().unwrap().doc.story(story).unwrap().tables.get(&id).unwrap()).clone()
    }

    fn harness(app: DesignApp) -> Harness<'static, State> {
        harness_at(app, 640.0)
    }

    /// A harness `width` wide.
    fn harness_at(mut app: DesignApp, width: f32) -> Harness<'static, State> {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, "");
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(width, 1000.0)).build_ui_state(
            |ui, state: &mut State| {
                let region = ui.scope_id();
                let (_, recorded) = craft_ui_widgets::runtime::inspect::record(ui, region, |ui| show(&mut state.app, ui));
                if recorded.is_some() {
                    state.recorded = recorded;
                }
            },
            State { app, recorded: None },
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

    fn key(h: &mut Harness<'_, State>, key: Key) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        }
        steps(h, 2);
    }

    fn click_at(h: &mut Harness<'_, State>, pos: egui::Pos2) {
        event(h, Event::PointerMoved(pos));
        for pressed in [true, false] {
            event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        }
        steps(h, 2);
    }

    fn element(h: &Harness<'_, State>, component: &str, label: &str) -> Element {
        let name = crate::i18n::tr(&h.state().app.ui.language, label);
        let found: Vec<_> = h
            .state()
            .recorded
            .as_ref()
            .unwrap()
            .elements
            .iter()
            .filter(|element| element.component == component && element.facts.as_ref().is_some_and(|facts| facts.name.as_deref() == Some(name)))
            .cloned()
            .collect();
        assert_eq!(found.len(), 1, "one actual {component} named {name}");
        found[0].clone()
    }

    fn click(h: &mut Harness<'_, State>, component: &str, label: &str) {
        let target = element(h, component, label);
        let rect = h.state().recorded.as_ref().unwrap().hits.iter().find(|hit| hit.owner == target.id).map_or(target.rect, |hit| hit.rect);
        click_at(h, rect.center());
    }

    fn tab_to(h: &mut Harness<'_, State>, component: &str, label: &str) {
        // Bound traversal by this rendered fixture's actual stops, including retained legacy fields.
        let native = h.state().recorded.as_ref().unwrap().elements.iter().filter(|element| element.stop.is_some()).count();
        let legacy = h.query_all_by(|node| matches!(node.role(), egui::accesskit::Role::TextInput | egui::accesskit::Role::ComboBox)).count();
        let role = if component == "Checkbox" { egui::accesskit::Role::CheckBox } else { egui::accesskit::Role::Button };
        let name = crate::i18n::tr(&h.state().app.ui.language, label).to_owned();
        for _ in 0..=native + legacy {
            if h.query_by(|node| node.role() == role && node.label().as_deref() == Some(name.as_str())).is_some_and(|node| node.is_focused()) {
                return;
            }
            key(h, Key::Tab);
        }
        panic!("natural Tab did not reach {name} in one rendered focus cycle");
    }

    /// Opens the panel's More section, where the row and column moves are.
    fn open_more(h: &mut Harness<'_, State>) {
        press(h, "More");
    }

    /// Clicks the button named `label` (translated) in the accessibility tree.
    fn press(h: &mut Harness<'_, State>, label: &str) {
        let name = crate::i18n::tr(&h.state().app.ui.language, label).to_owned();
        let pos = h.get_by_role_and_label(egui::accesskit::Role::Button, &name).rect().center();
        click_at(h, pos);
    }

    fn calls(h: &Harness<'_, State>, from: usize, id: &str) -> Vec<Value> {
        h.state().app.session.journal[from..].iter().filter(|(command, _)| command == id).map(|(_, params)| params.clone()).collect()
    }

    fn undo_len(h: &Harness<'_, State>) -> usize {
        h.state().app.session.active().unwrap().history.undo.len()
    }

    fn undo_once(h: &mut Harness<'_, State>) {
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        steps(h, 2);
    }

    /// The panel's named controls: its fields and select, its toggles, the inset link and More.
    const FIELDS: [&str; 9] =
        ["Rows", "Columns", "Row Height Rule", "Row Height", "Column Width", "Top Inset", "Bottom Inset", "Left Inset", "Right Inset"];
    const TOGGLES: [&str; 10] = [
        "Align Top",
        "Align Center",
        "Align Bottom",
        "Justify Vertically",
        "Rotate Text 0°",
        "Rotate Text 90°",
        "Rotate Text 180°",
        "Rotate Text 270°",
        "Make all settings the same",
        "More",
    ];

    /// The accessibility node of the control named `label` (translated), not the step arrows or the icon beside it.
    fn control<'h>(h: &'h Harness<'_, State>, label: &str) -> egui_kittest::Node<'h> {
        use egui::accesskit::Role;
        let name = crate::i18n::tr(&h.state().app.ui.language, label).to_owned();
        let shown = name.clone();
        let roles = [Role::SpinButton, Role::TextInput, Role::ComboBox, Role::Button, Role::CheckBox, Role::Switch];
        h.query_all_by(move |n| roles.contains(&n.role()) && n.label().as_deref() == Some(name.as_str()))
            .next()
            .unwrap_or_else(|| panic!("no control named {shown}"))
    }

    /// The box of the control named `label`: its node, with the step halves a measure field draws beside its text.
    fn control_box(h: &Harness<'_, State>, label: &str) -> egui::Rect {
        let name = crate::i18n::tr(&h.state().app.ui.language, label).to_owned();
        let steps = [format!("Increase {name}"), format!("Decrease {name}")];
        h.query_all_by(|n| n.role() == egui::accesskit::Role::Button && n.label().is_some_and(|l| steps.contains(&l)))
            .fold(control(h, label).rect(), |r, n| r.union(n.rect()))
    }

    /// At the narrowest dock, the default one and a wide one, the fields sit on one grid: each column's fields share
    /// their left edge and width, the two columns' fields are as wide, nothing overlaps or runs past the panel, every
    /// value has room beside its arrows or list button, and a wider panel gives wider fields.
    #[test]
    fn the_fields_share_a_grid_that_follows_the_panel_width() {
        let mut field_widths = Vec::new();
        // The least width of a docked panel, the dock's default column width and a wide dock, in picas, whose length
        // fields are the app's own text fields, and once in inches, whose length fields are the framework's.
        for (width, units) in [(220.0, "picas"), (260.0, "picas"), (420.0, "picas"), (260.0, "inches")] {
            let (mut app, _) = table_app();
            app.run("document.preferences", json!({"horizontalUnits": units})).unwrap();
            let h = harness_at(app, width);
            let rect = |label: &str| control_box(&h, label);
            // Each field with its step halves fills its cell: the cells of a column share their left edge and all cells
            // are as wide.
            let first = ["Rows", "Column Width", "Top Inset", "Bottom Inset"].map(rect);
            let second = ["Columns", "Row Height", "Left Inset", "Right Inset"].map(rect);
            for column in [&first[..], &second[..]] {
                for r in column {
                    assert!((r.left() - column[0].left()).abs() < 0.5, "{width}: a field leaves its column's edge: {r:?} vs {:?}", column[0]);
                }
            }
            for r in first.iter().chain(&second) {
                assert!((r.width() - first[0].width()).abs() < 0.5, "{width}: field widths differ: {r:?} vs {:?}", first[0]);
            }
            // The boxes inside them, after the step halves, and the rule select's box line up and are as wide.
            let boxes = |labels: &[&str]| -> Vec<(String, egui::Rect)> { labels.iter().map(|l| (l.to_string(), control(&h, l).rect())).collect() };
            let columns = [
                boxes(&["Rows", "Row Height Rule", "Column Width", "Top Inset", "Bottom Inset"]),
                boxes(&["Columns", "Row Height", "Left Inset", "Right Inset"]),
            ];
            let base = columns[0][0].1;
            for column in &columns {
                for (label, r) in column {
                    assert!(
                        (r.left() - column[0].1.left()).abs() < 0.5,
                        "{width}: {label}'s box leaves its column's edge: {r:?} vs {:?}",
                        column[0].1
                    );
                    assert!((r.width() - base.width()).abs() < 0.5, "{width}: {label}'s box is not as wide as the others: {r:?} vs {base:?}");
                }
            }
            assert!(
                (second[0].left() - first[0].left()).abs() < 0.5 || second[0].left() > first[0].right(),
                "{width}: the second column is beside the first or under it: {:?}, {:?}",
                first[0],
                second[0]
            );
            // The More disclosure starts at the panel's content edge; the content keeps the same margin at the right.
            let margin = rect("More").left();
            let named: Vec<(&str, egui::Rect)> = FIELDS.iter().chain(&TOGGLES).map(|label| (*label, rect(label))).collect();
            for (i, (a, ra)) in named.iter().enumerate() {
                assert!(ra.left() >= margin - 0.5 && ra.right() <= width - margin + 0.5, "{width}: {a} runs past the panel: {ra:?}");
                for (b, rb) in &named[i + 1..] {
                    assert!(!ra.intersects(*rb), "{width}: {a} overlaps {b}");
                }
            }
            let font = egui::TextStyle::Body.resolve(&h.ctx.global_style());
            for label in FIELDS {
                let node = control(&h, label);
                let text = node.value().unwrap_or_default();
                let text_w = h.ctx.fonts_mut(|f| f.layout_no_wrap(text.clone(), font.clone(), egui::Color32::WHITE).size().x);
                assert!(node.rect().width() >= text_w + crate::widgets::FIELD_H, "{width}: {label} is too narrow for {text:?}");
            }
            if units == "picas" {
                field_widths.push(first[0].width());
            }
        }
        assert!(field_widths[2] > field_widths[1], "a wider panel gives wider fields: {field_widths:?}");
    }

    /// With a frame selected by the Selection tool there is no table to edit: the panel keeps its controls, each
    /// disabled and blank, under the hint and Create Table…. At the narrowest dock the hint wraps inside the panel.
    #[test]
    fn with_a_frame_selected_every_control_shows_disabled_and_blank() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let frame = app.run("frame.create", json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
        app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 0})).unwrap();
        app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
        app.run("selection.set", json!({"ids": [frame["id"]]})).unwrap();
        let width = 220.0;
        let mut h = harness_at(app, width);
        let hint = h.get_by_label(crate::i18n::tr(&h.state().app.ui.language, "Place the insertion point in a table, or create one.")).rect();
        let margin = control_box(&h, "More").left();
        assert!(hint.left() >= margin - 0.5 && hint.right() <= width - margin + 0.5, "the hint runs past the panel: {hint:?}");
        let font = egui::TextStyle::Body.resolve(&h.ctx.global_style());
        let line = h.ctx.fonts_mut(|f| f.layout_no_wrap("Place".into(), font, egui::Color32::WHITE).size().y);
        assert!(hint.height() > 1.5 * line, "the hint wraps to more lines, not cut to one: {hint:?}");
        assert!(!control(&h, "Create Table…").accesskit_node().is_disabled());
        for label in FIELDS.iter().chain(&TOGGLES) {
            let node = control(&h, label);
            assert!(node.accesskit_node().is_disabled(), "{label} is disabled");
            assert!(node.value().is_none_or(|v| v.trim().is_empty()), "{label} is blank: {:?}", node.value());
            assert_ne!(node.accesskit_node().toggled(), Some(egui::accesskit::Toggled::True), "{label} is not on");
        }
        // Pressing them (and a field's step halves) changes nothing.
        let doc = h.state().app.session.active().unwrap().doc.clone();
        let journal = h.state().app.session.journal.len();
        let presses: Vec<egui::Pos2> = FIELDS
            .iter()
            .chain(&TOGGLES)
            .map(|label| control_box(&h, label))
            .flat_map(|r| [r.center(), r.left_center() + egui::vec2(4.0, 0.0)])
            .collect();
        for pos in presses {
            click_at(&mut h, pos);
        }
        assert_eq!(h.state().app.session.journal.len(), journal, "no command ran");
        assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &doc));
    }

    #[test]
    fn installed_empty_table_panel_opens_create_without_editing_with_or_without_text() {
        let mut h = harness(text_app());
        let before = h.state().app.session.active().unwrap().doc.clone();
        let undo = undo_len(&h);
        let journal = h.state().app.session.journal.len();
        tab_to(&mut h, "Button", "Create Table…");
        key(&mut h, Key::Enter);
        assert_eq!(h.state().app.ui.dialog.as_ref().unwrap().id, "insertTable");
        assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
        assert_eq!(undo_len(&h), undo);
        assert!(calls(&h, journal, "table.insert").is_empty(), "opening is not creating a table");

        let mut app = text_app();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let before = h.state().app.session.active().unwrap().doc.clone();
        let undo = undo_len(&h);
        click(&mut h, "Button", "Create Table…");
        let dialog = h.state().app.ui.dialog.as_ref().expect("without a text insertion point it opens Create Table");
        assert_eq!(dialog.fields.get("create"), Some(&json!(true)));
        assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &before));
        assert_eq!(undo_len(&h), undo);
    }

    #[test]
    fn installed_boundary_moves_are_inert_and_eligible_pointer_and_keyboard_moves_target_one_table() {
        let (mut app, made) = table_app();
        let other_frame = app.run("frame.create", json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
        app.run("text.select", json!({"story": other_frame["story"], "anchor": 0, "focus": 0})).unwrap();
        let other = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
        select(&mut app, &made, [0, 0], [0, 0]);
        let untouched = table(&app, &other);
        let mut h = harness(app);
        open_more(&mut h);
        let before = table(&h.state().app, &made);
        let doc = h.state().app.session.active().unwrap().doc.clone();
        let revision = h.state().app.session.active().unwrap().revision;
        let undo = undo_len(&h);
        let journal = h.state().app.session.journal.len();
        for label in ["Row ↑", "Col ←"] {
            assert!(element(&h, "Button", label).facts.as_ref().unwrap().disabled);
            click(&mut h, "Button", label);
        }
        assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &doc));
        assert_eq!(h.state().app.session.active().unwrap().revision, revision);
        assert_eq!(undo_len(&h), undo);
        assert!(calls(&h, journal, "table.moveRow").is_empty());
        assert!(calls(&h, journal, "table.moveColumn").is_empty());
        click(&mut h, "Button", "Row ↓");
        assert_eq!(table(&h.state().app, &made).cell(0, 0).unwrap().text.text, "second");
        assert_eq!(calls(&h, journal, "table.moveRow"), [json!({"from": 0, "to": 1})]);
        assert_eq!(undo_len(&h), undo + 1);
        steps(&mut h, 3);
        assert_eq!(calls(&h, journal, "table.moveRow").len(), 1);
        assert_eq!(table(&h.state().app, &other), untouched);
        undo_once(&mut h);
        assert_eq!(table(&h.state().app, &made), before);
        tab_to(&mut h, "Button", "Col →");
        key(&mut h, Key::Space);
        assert_eq!(calls(&h, journal, "table.moveColumn"), [json!({"from": 0, "to": 1})]);
        assert_eq!(table(&h.state().app, &made).cell(0, 0).unwrap().text.text, "other");
        assert_eq!(table(&h.state().app, &other), untouched);
        undo_once(&mut h);
        assert_eq!(table(&h.state().app, &made), before);
        h.state_mut().app.run("table.select", json!({"story": made["story"], "table": made["table"], "rows": [2, 2], "cols": [1, 1]})).unwrap();
        steps(&mut h, 2);
        assert!(element(&h, "Button", "Row ↓").facts.as_ref().unwrap().disabled);
        assert!(element(&h, "Button", "Col →").facts.as_ref().unwrap().disabled);
    }

    /// A frame that changes neither the document nor the selection asks the engine nothing about a large table. Each
    /// table query composes the story through the session's composition cache, so a query shows as a composition in
    /// an emptied cache.
    #[test]
    fn an_unchanged_frame_asks_nothing_about_a_large_table() {
        let mut app = text_app();
        let made = app.run("table.insert", json!({"rows": 500, "cols": 3})).unwrap();
        let grow = json!({"story": made["story"], "table": made["table"], "rows": [499, 499], "where": "below", "count": 1000});
        app.run("table.insertRow", grow).unwrap();
        select(&mut app, &made, [0, 0], [0, 0]);
        let mut h = harness(app);
        h.state_mut().app.session.cache = Arc::new(designcraft_compose::Cache::new());
        steps(&mut h, 2);
        let app = &h.state().app;
        let story = designcraft_doc::StoryId(made["story"].as_u64().unwrap());
        assert!(app.session.cache.composed_for(&app.session.active().unwrap().doc, story).is_none(), "the frames ran a table query");
    }

    /// Rows past the table's limit add nothing: the final size is checked first.
    #[test]
    fn growing_past_the_row_limit_adds_no_rows() {
        let mut app = text_app();
        let made = app.run("table.insert", json!({"rows": 500, "cols": 1})).unwrap();
        for _ in 0..8 {
            let last = table(&app, &made).nrows() - 1;
            app.run(
                "table.insertRow",
                json!({"story": made["story"], "table": made["table"], "rows": [last, last], "where": "below", "count": 1000}),
            )
            .unwrap();
        }
        let before = table(&app, &made).nrows();
        set_track_count(&mut app, &made["story"], &made["table"], Axis::Rows, before, designcraft_doc::MAX_TABLE_ROWS + 100);
        assert_eq!(table(&app, &made).nrows(), before, "no step was added");
        assert!(app.ui.status.contains(&designcraft_doc::MAX_TABLE_ROWS.to_string()), "the limit is on the status line: {}", app.ui.status);
    }

    #[test]
    fn growing_a_nested_table_past_the_row_limit_adds_no_rows() {
        let mut app = text_app();
        app.run("table.insert", json!({"rows": 1, "cols": 1})).unwrap();
        // The caret is in the new table's cell, so this table nests there.
        app.run("table.insert", json!({"rows": 500, "cols": 1})).unwrap();
        let got = app.run("table.get", json!({})).unwrap();
        let (sid, tid) = (got["story"].clone(), got["table"].clone());
        let nested = |app: &DesignApp| {
            let st = app.session.active().unwrap();
            st.doc.story(designcraft_doc::StoryId(sid.as_u64().unwrap())).unwrap().find_table(tid.as_u64().unwrap()).unwrap().nrows()
        };
        for _ in 0..8 {
            let last = nested(&app) - 1;
            app.run("table.insertRow", json!({"story": sid, "table": tid, "rows": [last, last], "where": "below", "count": 1000})).unwrap();
        }
        let before = nested(&app);
        set_track_count(&mut app, &sid, &tid, Axis::Rows, before, designcraft_doc::MAX_TABLE_ROWS + 100);
        assert_eq!(nested(&app), before, "no step was added");
        assert!(app.ui.status.contains(&designcraft_doc::MAX_TABLE_ROWS.to_string()), "the limit is on the status line: {}", app.ui.status);
    }

    #[test]
    fn growing_rows_by_more_than_a_thousand_is_one_undo() {
        let mut app = text_app();
        let made = app.run("table.insert", json!({"rows": 2, "cols": 1})).unwrap();
        set_track_count(&mut app, &made["story"], &made["table"], Axis::Rows, 2, 1502);
        assert!(table(&app, &made).nrows() > 1000, "the rows were added: {}", app.ui.status);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(table(&app, &made).nrows(), 2, "one Undo takes back the whole growth");
    }

    /// A larger Columns count adds columns after the last one in reading order, whichever way the table runs.
    #[test]
    fn growing_columns_of_a_right_to_left_table_adds_them_after_the_last() {
        let mut app = text_app();
        let made = app.run("table.insert", json!({"rows": 1, "cols": 2})).unwrap();
        let (story, id) = (made["story"].clone(), made["table"].clone());
        app.run("table.options", json!({"story": story, "table": id, "direction": "rightToLeft"})).unwrap();
        for col in 0..2 {
            app.run("table.setCell", json!({"story": story, "table": id, "row": 0, "col": col, "text": format!("c{col}")})).unwrap();
        }
        set_track_count(&mut app, &story, &id, Axis::Columns, 2, 3);
        let t = table(&app, &made);
        let texts: Vec<String> = (0..t.ncols()).map(|c| t.cell(0, c).map(|c| c.text.text.to_string()).unwrap_or_default()).collect();
        assert_eq!(texts.len(), 3, "a column was added: {}", app.ui.status);
        assert_eq!(texts[..2], ["c0", "c1"], "the existing columns keep their order, the new one comes last: {texts:?}");
    }

    #[test]
    fn installed_cell_alignment_preserves_repeated_selection_command_policy_and_localized_names() {
        let (mut app, made) = table_app();
        app.ui.language = "de".into();
        select(&mut app, &made, [0, 1], [0, 1]);
        let mut h = harness(app);
        let before = table(&h.state().app, &made);
        let journal = h.state().app.session.journal.len();
        press(&mut h, "Align Bottom");
        assert_eq!(calls(&h, journal, "table.setCell"), [json!({"vj": "bottom"})]);
        let after = table(&h.state().app, &made);
        assert_ne!(after.cell(0, 0).unwrap().vj, before.cell(0, 0).unwrap().vj);
        assert_eq!(after.cell(0, 0).unwrap().vj, after.cell(1, 1).unwrap().vj);
        press(&mut h, "Align Bottom");
        assert_eq!(calls(&h, journal, "table.setCell").len(), 2, "unlike direction, existing cell alignment dispatches a repeated pick");
    }

    /// Over cells whose insets differ, a side that differs is blank and takes no step, and the link starts off. Turning
    /// the link on changes nothing by itself; the next edit gives every side of every target cell its value.
    #[test]
    fn mixed_insets_take_no_step_until_an_edit_through_the_link_sets_them_all() {
        let (app, made) = table_app();
        let mut h = harness(app);
        let insets = |h: &Harness<'_, State>| [(0, 0), (0, 1)].map(|(r, c)| table(&h.state().app, &made).cell(r, c).unwrap().insets);
        h.state_mut().app.run("table.setCell", json!({"row": 0, "col": 1, "insets": {"top": 9.0, "left": 6.0}})).unwrap();
        select(&mut h.state_mut().app, &made, [0, 0], [0, 1]);
        steps(&mut h, 2);
        let before = insets(&h);
        assert_ne!(before[0][0], before[1][0], "the tops differ");
        assert!(control(&h, "Top Inset").value().is_none_or(|v| v.trim().is_empty()), "a mixed top is blank");

        let journal = h.state().app.session.journal.len();
        press(&mut h, "Increase Top Inset");
        assert!(calls(&h, journal, "table.setCell").is_empty(), "a blank value takes no step: {:?}", insets(&h));
        assert_eq!(insets(&h), before);

        press(&mut h, "Make all settings the same");
        assert!(calls(&h, journal, "table.setCell").is_empty(), "turning the link on edits nothing");
        assert_eq!(insets(&h), before);
        // The bottoms are the same in both cells, so the bottom steps, and linked, its value goes to every side.
        assert_eq!(before[0][2], before[1][2]);
        press(&mut h, "Increase Bottom Inset");
        let after = insets(&h);
        let value = after[0][0];
        assert!(value > before[0][2], "the step raises the bottom: {after:?}");
        assert!(after.iter().flatten().all(|v| *v == value), "linked, every side of both cells takes the value: {after:?}");
    }

    #[test]
    fn installed_linked_insets_change_together_unlinked_one_side_and_rotation_turns_the_cells() {
        let (app, made) = table_app();
        let mut h = harness(app);
        let inset = |h: &Harness<'_, State>| table(&h.state().app, &made).cell(0, 0).unwrap().insets;
        let before = inset(&h);
        press(&mut h, "Increase Top Inset");
        let linked = inset(&h);
        assert!(linked[0] > before[0], "the step raises the top inset");
        assert!(linked.iter().all(|v| *v == linked[0]), "linked, one edit sets all four: {linked:?}");
        // Over two cells with the same top whose left sides differ the link starts off: only the top changes, each cell
        // keeps its own left.
        let second = json!({"row": 0, "col": 1, "insets": {"top": linked[0], "left": linked[1] + 6.0}});
        h.state_mut().app.run("table.setCell", second).unwrap();
        select(&mut h.state_mut().app, &made, [0, 0], [0, 1]);
        steps(&mut h, 2);
        let other = |h: &Harness<'_, State>| table(&h.state().app, &made).cell(0, 1).unwrap().insets;
        let other_before = other(&h);
        press(&mut h, "Increase Top Inset");
        let (unlinked, other_after) = (inset(&h), other(&h));
        assert!(unlinked[0] > linked[0] && other_after[0] > other_before[0], "the top rises in both cells");
        assert_eq!(unlinked[1..], linked[1..], "unlinked, the other sides keep theirs");
        assert_eq!(other_after[1..], other_before[1..], "the second cell keeps its own left side");

        let journal = h.state().app.session.journal.len();
        press(&mut h, "Rotate Text 90°");
        assert_eq!(calls(&h, journal, "table.setCell"), [json!({"rotation": 90.0})]);
        assert_ne!(table(&h.state().app, &made).cell(0, 0).unwrap().rotation, 0.0);
    }

    #[test]
    fn installed_press_does_not_cross_table_identity_or_a_new_disabled_boundary() {
        let (mut app, first) = table_app();
        let frame = app.run("frame.create", json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
        app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 0})).unwrap();
        let second = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
        app.run("table.setCell", json!({"row": 0, "col": 0, "text": "B first"})).unwrap();
        app.run("table.setCell", json!({"row": 1, "col": 0, "text": "B second"})).unwrap();
        select(&mut app, &first, [0, 0], [0, 0]);
        let mut h = harness(app);
        open_more(&mut h);
        let first_before = table(&h.state().app, &first);
        let second_before = table(&h.state().app, &second);
        let journal = h.state().app.session.journal.len();
        let undo = undo_len(&h);
        let first_control = element(&h, "Button", "Row ↓");
        let pos = first_control.rect.center();
        event(&mut h, Event::PointerMoved(pos));
        event(&mut h, Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        select(&mut h.state_mut().app, &second, [0, 0], [0, 0]);
        steps(&mut h, 2);
        assert_ne!(element(&h, "Button", "Row ↓").id, first_control.id);
        event(&mut h, Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        steps(&mut h, 2);
        assert!(calls(&h, journal, "table.moveRow").is_empty(), "release has no authority in the new table");
        assert_eq!(undo_len(&h), undo);
        assert_eq!(table(&h.state().app, &first), first_before);
        assert_eq!(table(&h.state().app, &second), second_before);

        let pos = element(&h, "Button", "Row ↓").rect.center();
        event(&mut h, Event::PointerMoved(pos));
        event(&mut h, Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        select(&mut h.state_mut().app, &second, [1, 1], [0, 0]);
        steps(&mut h, 2);
        assert!(element(&h, "Button", "Row ↓").facts.as_ref().unwrap().disabled);
        event(&mut h, Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        steps(&mut h, 2);
        assert!(calls(&h, journal, "table.moveRow").is_empty(), "an enabled press cannot survive a disabled release");
        assert_eq!(undo_len(&h), undo);
        assert_eq!(table(&h.state().app, &second), second_before);
        select(&mut h.state_mut().app, &second, [0, 0], [0, 0]);
        steps(&mut h, 2);
        click(&mut h, "Button", "Row ↓");
        assert_eq!(calls(&h, journal, "table.moveRow"), [json!({"from": 0, "to": 1})]);
        assert_eq!(table(&h.state().app, &second).cell(0, 0).unwrap().text.text, "B second");
        assert_eq!(table(&h.state().app, &first), first_before);
        assert_eq!(undo_len(&h), undo + 1);
    }
}

// TABLE_STYLE_TESTS_BEGIN
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod style_control_tests {
    use super::*;
    use designcraft_doc::{Document, Selection, StoryId, Table};
    use egui::{Event, Key, Modifiers, PointerButton};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use serde_json::json;
    use std::sync::Arc;

    const TABLE_STYLE: &str = "Editorial table — complete second style";
    const CELL_STYLE: &str = "Editorial cell — complete second style";

    fn add_table(app: &mut DesignApp) -> Value {
        let frame = app.run("frame.create", json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
        app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 0})).unwrap();
        app.run("table.insert", json!({"rows": 3, "cols": 3})).unwrap()
    }
    fn select(app: &mut DesignApp, made: &Value, rows: [usize; 2], cols: [usize; 2]) {
        app.run("table.select", json!({"story": made["story"], "table": made["table"], "rows": rows, "cols": cols})).unwrap();
    }
    fn fixture() -> (DesignApp, Value, Value) {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let made = add_table(&mut app);
        app.run("table.setCell", json!({"row": 1, "col": 1, "insets": [2, 3, 4, 5], "vj": "bottom", "text": "real source cell"})).unwrap();
        let other = add_table(&mut app);
        app.run("style.table.create", json!({"name": "Editorial table", "spaceBefore": 3})).unwrap();
        app.run("style.table.create", json!({"name": TABLE_STYLE, "spaceBefore": 17})).unwrap();
        app.run("style.cell.create", json!({"name": "Editorial cell", "insets": [3, 3, 3, 3]})).unwrap();
        app.run("style.cell.create", json!({"name": CELL_STYLE, "insets": [7, 8, 9, 10], "vj": "center"})).unwrap();
        select(&mut app, &made, [1, 2], [1, 2]);
        (app, made, other)
    }
    fn table(app: &DesignApp, made: &Value) -> Table {
        (**app
            .session
            .active()
            .unwrap()
            .doc
            .story(StoryId(made["story"].as_u64().unwrap()))
            .unwrap()
            .tables
            .get(&made["table"].as_u64().unwrap())
            .unwrap())
        .clone()
    }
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
    }
    fn assert_one_edit(app: &DesignApp, before: &Quiet) {
        let st = app.session.active().unwrap();
        assert_eq!(st.history.undo.len(), before.undo.len() + 1);
        assert!(st.history.redo.is_empty());
        assert!(Arc::ptr_eq(&st.saved_doc, &before.saved));
        assert_eq!((st.uid, st.identity_epoch, st.saved_revision, st.history.limit), (before.uid, before.epoch, before.saved_revision, before.limit));
        assert_eq!(st.selection, before.selection);
        assert!(st.is_dirty());
    }
    fn harness(mut app: DesignApp) -> Harness<'static, DesignApp> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(680.0, 1100.0)).build_ui_state(
            move |ui, app: &mut DesignApp| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &app.ui.language);
                    crate::theme::apply(ui.ctx(), &crate::theme::default_tokens());
                    ready = true;
                    return;
                }
                let _ = craft_ui_widgets::runtime::inspect::record(ui, egui::Id::NULL.with("table_style_test_region"), |ui| show(app, ui));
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
        let recorded = craft_ui_widgets::runtime::inspect::recorded(&h.ctx, egui::Id::NULL.with("table_style_test_region")).unwrap();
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
    fn calls(app: &DesignApp, from: usize, command: &str) -> Vec<Value> {
        app.session.journal[from..].iter().filter(|(id, _)| id == command).map(|(_, params)| params.clone()).collect()
    }
    fn undo(h: &mut Harness<'_, DesignApp>, before: &Quiet) {
        h.state_mut().run("edit.undo", json!({})).unwrap();
        idle(h, 2);
        let st = h.state().session.active().unwrap();
        assert_eq!(st.doc.as_ref(), before.document.as_ref(), "one actual Undo restores the complete document/catalog/table state");
        assert!(Arc::ptr_eq(&st.saved_doc, &before.saved));
        assert_eq!(st.history.undo.len(), before.undo.len());
    }

    fn table_before(before: &Quiet, made: &Value) -> Table {
        (**before.document.story(StoryId(made["story"].as_u64().unwrap())).unwrap().tables.get(&made["table"].as_u64().unwrap()).unwrap()).clone()
    }

    #[test]
    fn ui_table_row_mode_commits_without_height_changes_preview_edits_or_other_table_mutation() {
        for keyboard in [false, true] {
            let (app, made, other) = fixture();
            let untouched = table(&app, &other);
            let mut h = harness(app);
            sdk(&h, "Select", egui::accesskit::Role::ComboBox, "Row Height Rule");
            let before = quiet(h.state());
            let journal = h.state().session.journal.len();
            if keyboard {
                tab_to(&mut h, egui::accesskit::Role::ComboBox, "Row Height Rule");
                key(&mut h, Key::Enter);
                key(&mut h, Key::End);
                assert_quiet(h.state(), &before);
                assert!(calls(h.state(), journal, "table.setRowHeight").is_empty());
                key(&mut h, Key::Escape);
                assert_quiet(h.state(), &before);
                key(&mut h, Key::Enter);
                key(&mut h, Key::End);
                key(&mut h, Key::Enter);
            } else {
                click(&mut h, egui::accesskit::Role::ComboBox, "Row Height Rule");
                click(&mut h, egui::accesskit::Role::ListBoxOption, "Exactly");
            }
            assert_eq!(calls(h.state(), journal, "table.setRowHeight"), [json!({"mode": "exactly"})]);
            let mut expected = table_before(&before, &made);
            for row in &mut expected.rows[1..=2] {
                row.mode = designcraft_doc::RowHeightMode::Exactly;
            }
            assert_eq!(table(h.state(), &made), expected, "only selected row modes change; all heights/cells/columns stay byte-equivalent");
            assert_eq!(table(h.state(), &other), untouched);
            assert_one_edit(h.state(), &before);
            let exact = quiet(h.state());
            click(&mut h, egui::accesskit::Role::ComboBox, "Row Height Rule");
            click(&mut h, egui::accesskit::Role::ListBoxOption, "At Least");
            assert_eq!(calls(h.state(), journal, "table.setRowHeight"), [json!({"mode": "exactly"}), json!({"mode": "atLeast"})]);
            assert_eq!(table(h.state(), &made), table_before(&before, &made), "returning to At Least still changes no height");
            assert_one_edit(h.state(), &exact);
            undo(&mut h, &exact);
            undo(&mut h, &before);
        }
    }

    // TABLE_RESELECT_TESTS_END
}
// TABLE_STYLE_TESTS_END
