//! The Table panel: row/column counts, row height, column width, cell text alignment and insets,
//! merge/unmerge — for the table at the text insertion point or the selected cells.

use serde_json::Value;

use crate::DesignApp;

// TABLE_STYLE_CONTROLS_BEGIN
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
    (ui.make_persistent_id(("table-style-control", owner, story, table, range, key, choices, current)), valid)
}

/// A table style choice's control: what it is called and how wide it is, and the key, choices and current value its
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
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 20.0), egui::Sense::hover());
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

fn table_new_style(app: &DesignApp, ui: &mut egui::Ui, info: &Value, kind: &str, choices: &[(String, String)], current: &str, label: &str) -> bool {
    use craft_ui_widgets::contract::{Props as _, Show as _};
    let (id, valid) = table_control_identity(app, ui, info, &format!("new-{kind}"), choices, current);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
    craft_ui_widgets::buttons::IconButton::new(craft_ui_widgets::primitives::IconSpec::svg(crate::icons::id("plus")))
        .id(id)
        .label(label.to_owned())
        .tooltip(label.to_owned())
        .enabled(valid)
        .size(craft_theme::ControlSize::Sm)
        .show_at(ui, rect)
        .clicked()
}
/// What the style menu next to the New Style button asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StyleAction {
    Edit,
    Duplicate,
    /// Cell styles only: apply the style after resetting the cells' own formatting.
    ApplyClearingOverrides,
    Delete,
}

/// The menu of the current style: its options dialog, a copy of it, for a cell style applying it with the cells' own
/// formatting cleared, and deleting it (with what its users take). The built-in style has neither options, a clearing
/// apply nor a delete. Like the New Style button it belongs to the table it was shown for.
fn table_style_menu(
    app: &DesignApp,
    ui: &mut egui::Ui,
    info: &Value,
    kind: &str,
    choices: &[(String, String)],
    current: &str,
    label: &str,
) -> Option<StyleAction> {
    use craft_ui_widgets::buttons::IconButton;
    use craft_ui_widgets::contract::{PopupKind, Props as _, Show as _, ShowContainer as _, Trigger};
    use craft_ui_widgets::display::Divider;
    use craft_ui_widgets::menu::{Menu, MenuItem};
    use craft_ui_widgets::primitives::IconSpec;

    let (id, valid) = table_control_identity(app, ui, info, &format!("menu-{kind}"), choices, current);
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    let built_in = current == if kind == "cell" { designcraft_doc::NO_CELL_STYLE } else { designcraft_doc::BASIC_TABLE };
    let name = crate::i18n::style_name(&lang, current).to_owned();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
    let opener = IconButton::new(IconSpec::svg(crate::icons::id("menu")))
        .id(id)
        .label(label.to_owned())
        .tooltip(label.to_owned())
        .enabled(valid)
        .size(craft_theme::ControlSize::Sm)
        .popup(PopupKind::Menu)
        .show_at(ui, rect);
    let mut chosen = None;
    let _ = Menu::new(label.to_owned()).id_salt(("table_style_menu", kind, current)).opened_by(&opener.response, Trigger::Click).show(ui, |ui, _| {
        let item =
            |ui: &mut egui::Ui, salt: &str, text: String, enabled: bool| MenuItem::new(text).id_salt(salt.to_owned()).enabled(enabled).show(ui).ran;
        if item(ui, "edit", tr("Edit \"{name}\"…").replace("{name}", &name), !built_in) {
            chosen = Some(StyleAction::Edit);
        }
        if item(ui, "duplicate", tr("Duplicate \"{name}\"").replace("{name}", &name), true) {
            chosen = Some(StyleAction::Duplicate);
        }
        if kind == "cell" && item(ui, "apply-clearing", tr("Apply \"{name}\", Clearing Overrides").replace("{name}", &name), !built_in) {
            chosen = Some(StyleAction::ApplyClearingOverrides);
        }
        Divider::horizontal().show(ui);
        if item(ui, "delete", tr("Delete \"{name}\"…").replace("{name}", &name), !built_in) {
            chosen = Some(StyleAction::Delete);
        }
    });
    chosen
}
// TABLE_STYLE_CONTROLS_END

/// The Table panel on the craft framework.
/// The Rows or Columns field's growth: `count` more rows or columns after track `last` of table `tid` in story `sid`,
/// through `id` (`table.insertRow` or `table.insertColumn`, its track key `key` and side `side`), as one command: one
/// Undo, and a count past the table's limits adds nothing.
fn grow_tracks(app: &mut DesignApp, sid: &Value, tid: &Value, (id, key, side, last, count): (&str, &str, &str, usize, usize)) {
    if let Err(e) = app.run(id, serde_json::json!({"story": sid, "table": tid, (key): [last, last], "where": side, "count": count})) {
        app.status_error("Table", e);
    }
}

pub fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::show(app, ui);
}

/// The Table panel's controls: the commands and payloads, run once the panel is drawn. Every control's id carries
/// the table's identity (document uid and epoch, story and table), so a press held
/// over one table's control never acts on another's.
mod framework {
    use super::{StyleAction, TableChoice, table_committed_choice, table_new_style, table_style_menu};
    use crate::DesignApp;
    use craft_behavior::EditEvent;
    use craft_ui_widgets::buttons::Button;
    use craft_ui_widgets::choice::Checkbox;
    use craft_ui_widgets::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
    use craft_ui_widgets::display::{Divider, Shade, Text};
    use craft_ui_widgets::layout_components::{Row, Stack};
    use craft_ui_widgets::style::TypeRole;
    use craft_ui_widgets::text::{NumberField, TextField};
    use designcraft_geom::{Unit, format_measure, units::parse_measure};
    use egui::Ui;
    use serde_json::{Value, json};

    type Identity = (Option<u64>, Option<u64>, Option<u64>, Option<u64>);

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

    fn check(ui: &mut Ui, identity: Identity, key: &str, label: String, value: bool) -> Option<bool> {
        Checkbox::new(Bind::given(value)).id_salt(("table-option", identity, key)).label(label).show(ui).events.committed().copied()
    }

    /// A whole number (rows, columns, header and footer rows), committed with Enter or when the field is left.
    fn count(ui: &mut Ui, identity: Identity, key: &str, label: String, value: Option<f64>) -> Option<f64> {
        let out = NumberField::new(label, Bind::given(value))
            .id_salt(("table-count", identity, key))
            .step(1.0)
            .fixed_decimals(0)
            .commit_decimals(0)
            .show(ui);
        out.edit.events.committed().copied().flatten().filter(|v| v.is_finite())
    }

    /// A length in points, shown and typed in the document's unit (`3p6`, `2c4`), committed with Enter or when the
    /// field is left; a text that is no measure, or the value it already has, commits nothing.
    fn measure(ui: &mut Ui, identity: Identity, key: &str, label: String, points: Option<f64>, unit: Unit) -> Option<f64> {
        let text = points.filter(|v| v.is_finite()).map(|v| format_measure(v, unit)).unwrap_or_default();
        let out = TextField::new(label, Bind::given(text)).id_salt(("table-measure", identity, key)).limit(None::<usize>).show(ui);
        let Some(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) = out.events.ended() else { return None };
        let value = parse_measure(after, unit).ok().filter(|v| v.is_finite())?;
        points.is_none_or(|before| (before - value).abs() > 1e-9).then_some(value)
    }

    pub(super) fn show(app: &mut DesignApp, ui: &mut Ui) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        let Ok(info) = app.session.execute("table.get", &json!({})) else {
            let identity = identity(app, &Value::Null);
            let mut create = false;
            Stack::new().id_salt(("table-panel", identity)).fill_width().show(ui, |ui, _| {
                Text::new(tr("Place the insertion point in a table, or create one.")).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
                create = button(ui, identity, "create", tr("Create Table…"), (true, false), None);
            });
            if create {
                let _ = app.run("app.insertTableDialog", json!({}));
            }
            return;
        };
        let identity = identity(app, &info);
        let unit = app.session.active().map(|d| d.doc.settings.horizontal_units).unwrap_or(Unit::Picas);
        let rows = info["rows"].as_array().cloned().unwrap_or_default();
        let cols = info["columns"].as_array().cloned().unwrap_or_default();
        let range = info["range"].clone();
        let (r0, c0) = (range["r0"].as_u64().unwrap_or(0) as usize, range["c0"].as_u64().unwrap_or(0) as usize);
        let sid = info["story"].clone();
        let tid = info["table"].clone();
        // The cell at the caret may be covered by a merged cell, which `cells` lists by its owner.
        let covers = |c: &Value, row: usize, col: usize| {
            let (r, k) = (c["row"].as_u64().unwrap_or(0) as usize, c["col"].as_u64().unwrap_or(0) as usize);
            (r..r + c["rowSpan"].as_u64().unwrap_or(1).max(1) as usize).contains(&row)
                && (k..k + c["colSpan"].as_u64().unwrap_or(1).max(1) as usize).contains(&col)
        };
        let cell = info["cells"].as_array().and_then(|cs| cs.iter().find(|c| covers(c, r0, c0))).cloned().unwrap_or(Value::Null);
        let mut commands = Commands::new();
        // Rows or columns the Rows or Columns field adds: the command, its target key and side, the
        // last track and how many.
        let mut grow: Option<(&str, &str, &str, usize, usize)> = None;
        let mut run = |id: &str, params: Value, report: bool| commands.push((id.to_owned(), params, report));
        let mut style_dialogs: Vec<(bool, StyleAction, String)> = Vec::new();
        Stack::new().id_salt(("table-panel", identity)).fill_width().show(ui, |ui, _| {
            Row::new().id_salt("cell-type").wrap(true).show(ui, |ui, _| {
                caption(ui, tr("Cell Type"));
                if button(ui, identity, "graphic-cell", tr("Graphic…"), (true, false), None) {
                    run("app.graphicCell", json!({}), true);
                }
                if button(ui, identity, "text-cell", tr("Text"), (true, false), None) {
                    run("table.textCell", json!({}), false);
                }
            });
            // Move the target row / column (InDesign drags them).
            Row::new().id_salt("move").wrap(true).show(ui, |ui, _| {
                caption(ui, tr("Move"));
                let (nr, nc) = (rows.len(), cols.len());
                for (label, id, from, to, ok) in [
                    ("Row ↑", "table.moveRow", r0, r0.saturating_sub(1), r0 > 0),
                    ("Row ↓", "table.moveRow", r0, r0 + 1, r0 + 1 < nr),
                    ("Col ←", "table.moveColumn", c0, c0.saturating_sub(1), c0 > 0),
                    ("Col →", "table.moveColumn", c0, c0 + 1, c0 + 1 < nc),
                ] {
                    if button(ui, identity, label, tr(label), (ok, false), None) {
                        run(id, json!({"from": from, "to": to}), true);
                    }
                }
            });
            // Table and cell styles: pick to apply, + to save the current look as a new style.
            if let Some(st) = app.session.active() {
                let styles = &st.doc.styles;
                let tnames: Vec<String> = styles.table.iter().map(|s| s.name.clone()).collect();
                let cnames: Vec<String> = styles.cell.iter().map(|s| s.name.clone()).collect();
                let tcur = info["style"].as_str().filter(|s| !s.is_empty()).unwrap_or(designcraft_doc::BASIC_TABLE).to_string();
                let ccur = cell["style"].as_str().filter(|s| !s.is_empty()).unwrap_or(designcraft_doc::NO_CELL_STYLE).to_string();
                for (label, kind, names, cur) in [("Table Style", "table", tnames, tcur), ("Cell Style", "cell", cnames, ccur)] {
                    let choices: Vec<_> = names.into_iter().map(|name| (name.clone(), name)).collect();
                    Row::new().id_salt(("style", kind)).wrap(true).show(ui, |ui, _| {
                        let label = tr(label);
                        caption(ui, label.clone());
                        // Alt (Option) held while a cell style is picked, by click or Enter, clears the cells' own formatting.
                        let hint = tr(if cfg!(target_os = "macos") { "⌥-click clears overrides" } else { "Alt-click clears overrides" });
                        let tooltip = (kind == "cell").then_some(hint.as_str());
                        let choice = TableChoice { key: kind, label: &label, choices: &choices, current: &cur, width: 130.0, tooltip };
                        let target = json!({"story": sid, "table": tid, "rows": [range["r0"], range["r1"]], "cols": [range["c0"], range["c1"]]});
                        let with_name = |name: &str, clear: bool| {
                            let mut params = target.clone();
                            params["name"] = json!(name);
                            if clear {
                                params["clearOverrides"] = json!(true);
                            }
                            params
                        };
                        if let Some(name) = table_committed_choice(app, ui, &info, &choice) {
                            let clear = kind == "cell" && ui.input(|i| i.modifiers.alt);
                            run(&format!("style.{kind}.apply"), with_name(&name, clear), false);
                        }
                        let new_label = tr(if kind == "cell" { "New Cell Style" } else { "New Table Style" });
                        if table_new_style(app, ui, &info, kind, &choices, &cur, &new_label) {
                            if kind == "cell" {
                                run("style.cell.create", json!({"name": "Cell Style 1", "fromSelection": true}), false);
                            } else {
                                run("style.table.create", json!({"name": "Table Style 1"}), false);
                            }
                        }
                        let menu_label = tr(if kind == "cell" { "Cell Style Menu" } else { "Table Style Menu" });
                        if let Some(action) = table_style_menu(app, ui, &info, kind, &choices, &cur, &menu_label) {
                            match action {
                                StyleAction::Duplicate => run(&format!("style.{kind}.duplicate"), json!({"name": cur}), true),
                                StyleAction::ApplyClearingOverrides => run("style.cell.apply", with_name(&cur, true), true),
                                StyleAction::Edit | StyleAction::Delete => style_dialogs.push((kind == "cell", action, cur.clone())),
                            }
                        }
                    });
                }
            }
            Row::new().id_salt("counts").wrap(true).show(ui, |ui, _| {
                // A caption stays beside its field when the row wraps: each pair is a row of its own.
                let rows_pair = Row::new().id_salt("rows-pair").show(ui, |ui, _| {
                    caption(ui, tr("Rows"));
                    count(ui, identity, "rows", tr("Rows"), Some(rows.len() as f64))
                });
                if let Some(v) = rows_pair.inner.flatten() {
                    let n = v.round().max(1.0) as usize;
                    if n > rows.len() {
                        grow = Some(("table.insertRow", "rows", "below", rows.len() - 1, n - rows.len()));
                    } else if n < rows.len() {
                        run("table.deleteRow", json!({"story": sid, "table": tid, "rows": [n, rows.len() - 1]}), false);
                    }
                }
                let columns = crate::i18n::tr_context(&lang, "Columns", "table").to_owned();
                let cols_pair = Row::new().id_salt("columns-pair").show(ui, |ui, _| {
                    caption(ui, columns.clone());
                    count(ui, identity, "columns", columns.clone(), Some(cols.len() as f64))
                });
                if let Some(v) = cols_pair.inner.flatten() {
                    let n = v.round().max(1.0) as usize;
                    if n > cols.len() {
                        grow = Some(("table.insertColumn", "cols", "right", cols.len() - 1, n - cols.len()));
                    } else if n < cols.len() {
                        run("table.deleteColumn", json!({"story": sid, "table": tid, "cols": [n, cols.len() - 1]}), false);
                    }
                }
            });
            let row = rows.get(r0).cloned().unwrap_or(Value::Null);
            let exactly = row["mode"] == "exactly";
            // One line: the caption, the rule and the height stay together (the measure field is narrow).
            Row::new().id_salt("row-height").show(ui, |ui, _| {
                let row_label = tr("Row Height");
                caption(ui, row_label.clone());
                let modes: Vec<_> =
                    [("At Least", "atLeast"), ("Exactly", "exactly")].into_iter().map(|(label, mode)| (mode.to_owned(), tr(label))).collect();
                let choice = TableChoice {
                    key: "row-height-mode",
                    label: &row_label,
                    choices: &modes,
                    current: if exactly { "exactly" } else { "atLeast" },
                    width: 92.0,
                    tooltip: None,
                };
                if let Some(mode) = table_committed_choice(app, ui, &info, &choice) {
                    run("table.setRowHeight", json!({"mode": mode}), false);
                }
                if let Some(h) = measure(ui, identity, "row-height", row_label, row["height"].as_f64(), unit) {
                    run("table.setRowHeight", json!({"height": h}), false);
                }
            });
            Row::new().id_salt("column-width").show(ui, |ui, _| {
                let label = tr("Column Width");
                caption(ui, label.clone());
                if let Some(w) = measure(ui, identity, "column-width", label, cols.get(c0).and_then(|c| c["width"].as_f64()), unit) {
                    run("table.setColumnWidth", json!({"width": w}), false);
                }
            });
            let tip = tr("Equal fixed heights for the selected rows; cell text may become overset.");
            if button(ui, identity, "distribute-rows", tr("Distribute Rows Evenly"), (true, false), Some(tip)) {
                run("table.distributeRows", json!({}), true);
            }
            Divider::horizontal().show(ui);
            caption(ui, tr("Cell Text"));
            Row::new().id_salt("vertical-justification").wrap(true).show(ui, |ui, _| {
                for (label, vj) in [("Top", "top"), ("Center", "center"), ("Bottom", "bottom"), ("Justify", "justify")] {
                    if button(ui, identity, vj, tr(label), (true, cell["vj"] == vj), None) {
                        run("table.setCell", json!({"vj": vj}), false);
                    }
                }
            });
            let insets: Vec<f64> = cell["insets"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_else(|| vec![4.0; 4]);
            for pair in [[0, 1], [2, 3]] {
                Row::new().id_salt(("insets", pair[0])).wrap(true).show(ui, |ui, _| {
                    for i in pair {
                        let label = tr(["Top", "Left", "Bottom", "Right"][i]);
                        let edited = Row::new().id_salt(("inset-pair", i)).show(ui, |ui, _| {
                            caption(ui, label.clone());
                            measure(ui, identity, &format!("inset{i}"), label.clone(), insets.get(i).copied(), unit)
                        });
                        if let Some(v) = edited.inner.flatten() {
                            let mut n = insets.clone();
                            n.resize(4, 4.0);
                            n[i] = v.max(0.0);
                            run("table.setCell", json!({"insets": n}), false);
                        }
                    }
                });
            }
            Divider::horizontal().show(ui);
            for (salt, pair) in [
                ("merge", [("merge", "Merge Cells", "table.merge"), ("unmerge", "Unmerge", "table.unmerge")]),
                ("insert", [("insert-row", "Insert Row", "table.insertRowBelow"), ("insert-column", "Insert Column", "table.insertColumnRight")]),
                ("delete", [("delete-row", "Delete Row", "table.deleteRow"), ("delete-column", "Delete Column", "table.deleteColumn")]),
            ] {
                Row::new().id_salt(salt).wrap(true).show(ui, |ui, _| {
                    for (key, label, command) in pair {
                        if button(ui, identity, key, tr(label), (true, false), None) {
                            run(command, json!({}), false);
                        }
                    }
                });
            }
            Divider::horizontal().show(ui);
            // Column order: right to left puts the first column on the right.
            let rtl = info["options"]["direction"] == "rightToLeft";
            if crate::show_rtl_control(app, rtl) {
                Row::new().id_salt("direction").wrap(true).show(ui, |ui, _| {
                    caption(ui, tr("Direction"));
                    for (on, label, dir) in [(!rtl, "Left to Right", "leftToRight"), (rtl, "Right to Left", "rightToLeft")] {
                        if button(ui, identity, dir, tr(label), (true, on), None) && !on {
                            run("table.options", json!({"direction": dir}), false);
                        }
                    }
                });
            }
            let alt = !info["options"]["altRows"].is_null();
            if let Some(on) = check(ui, identity, "alternating-rows", tr("Alternating Row Fills"), alt) {
                let v =
                    if on { json!({"first": 1, "firstColor": "[Black]", "firstTint": 0.1, "next": 1, "nextColor": "[None]"}) } else { Value::Null };
                run("table.options", json!({"altRows": v}), false);
            }
            let repeat = info["options"]["repeatHeader"].as_bool().unwrap_or(true);
            if let Some(on) = check(ui, identity, "repeat-header", tr("Repeat Header Rows"), repeat) {
                run("table.options", json!({"repeatHeader": on}), false);
            }
            let repeat = info["options"]["repeatFooter"].as_bool().unwrap_or(true);
            if let Some(on) = check(ui, identity, "repeat-footer", tr("Repeat Footer Rows"), repeat) {
                run("table.options", json!({"repeatFooter": on}), false);
            }
            Row::new().id_salt("header-footer").wrap(true).show(ui, |ui, _| {
                for (label, key, option) in [("Header Rows", "header-rows", "headerRows"), ("Footer Rows", "footer-rows", "footerRows")] {
                    let edited = Row::new().id_salt((key, "pair")).show(ui, |ui, _| {
                        caption(ui, tr(label));
                        count(ui, identity, key, tr(label), info[option].as_f64())
                    });
                    if let Some(v) = edited.inner.flatten() {
                        run("table.options", json!({ (option): v.max(0.0) as u64 }), false);
                    }
                }
            });
            if button(ui, identity, "table-options", tr("Table Options…"), (true, false), None) {
                run("app.tableOptionsDialog", json!({}), true);
            }
        });
        for (id, params, report) in commands {
            if let Err(e) = app.run(&id, params)
                && report
            {
                app.status_error("Table", e);
            }
        }
        if let Some(grow) = grow {
            super::grow_tracks(app, &sid, &tid, grow);
        }
        for (cell, action, name) in style_dialogs {
            match action {
                StyleAction::Edit => crate::dialogs::table_style_forms::open_options(app, cell, &name),
                StyleAction::Delete => crate::dialogs::table_style_forms::open_delete(app, cell, &name),
                StyleAction::Duplicate | StyleAction::ApplyClearingOverrides => {}
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod installed_action_tests {
    use super::*;
    use craft_ui_widgets::runtime::inspect::{Element, Recorded};
    use egui::{Event, Key, Modifiers, PointerButton};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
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

    fn harness(mut app: DesignApp) -> Harness<'static, State> {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, "");
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(640.0, 1000.0)).build_ui_state(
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

    #[test]
    fn installed_insert_delete_merge_and_unmerge_keep_command_payloads_and_one_step_undo() {
        for (label, command) in [
            ("Insert Row", "table.insertRowBelow"),
            ("Insert Column", "table.insertColumnRight"),
            ("Delete Row", "table.deleteRow"),
            ("Delete Column", "table.deleteColumn"),
            ("Merge Cells", "table.merge"),
            ("Unmerge", "table.unmerge"),
        ] {
            let (mut app, made) = table_app();
            if matches!(command, "table.merge" | "table.unmerge") {
                select(&mut app, &made, [0, 1], [0, 1]);
            } else {
                select(&mut app, &made, [0, 0], [0, 0]);
            }
            if command == "table.unmerge" {
                app.run("table.merge", json!({})).unwrap();
            }
            let mut h = harness(app);
            let before = table(&h.state().app, &made);
            let undo = undo_len(&h);
            let journal = h.state().app.session.journal.len();
            click(&mut h, "Button", label);
            let after = table(&h.state().app, &made);
            assert_ne!(after, before, "{label} changes the actual table");
            assert_eq!(after.id, before.id);
            assert_eq!(calls(&h, journal, command), [json!({})], "{label}");
            assert_eq!(undo_len(&h), undo + 1, "{label} is one Undo");
            steps(&mut h, 3);
            assert_eq!(calls(&h, journal, command).len(), 1, "idle cannot repeat {label}");
            undo_once(&mut h);
            assert_eq!(table(&h.state().app, &made), before, "Undo restores {label}");
        }
    }

    #[test]
    fn installed_distribution_uses_selected_rows_and_retains_engine_refusal_status() {
        let (mut app, made) = table_app();
        for (row, height) in [(0, 40), (1, 80), (2, 30)] {
            app.run("table.setRowHeight", json!({"row": row, "height": height, "mode": "exactly"})).unwrap();
        }
        select(&mut app, &made, [0, 1], [0, 1]);
        let selected = app.session.active().unwrap().selection.cells;
        let mut h = harness(app);
        let before = table(&h.state().app, &made);
        let undo = undo_len(&h);
        let journal = h.state().app.session.journal.len();
        tab_to(&mut h, "Button", "Distribute Rows Evenly");
        key(&mut h, Key::Enter);
        let after = table(&h.state().app, &made);
        assert_eq!(after.rows.iter().map(|row| row.height).collect::<Vec<_>>(), [60.0, 60.0, 30.0]);
        assert_eq!(after.cells, before.cells);
        assert_eq!(h.state().app.session.active().unwrap().selection.cells, selected);
        assert_eq!(calls(&h, journal, "table.distributeRows"), [json!({})]);
        assert_eq!(undo_len(&h), undo + 1);
        undo_once(&mut h);
        assert_eq!(table(&h.state().app, &made), before);
        h.state_mut().app.run("table.merge", json!({"rows": [0, 1], "cols": [0, 0]})).unwrap();
        steps(&mut h, 2);
        let refused = table(&h.state().app, &made);
        let undo = undo_len(&h);
        let status = h.state().app.ui.status.clone();
        click(&mut h, "Button", "Distribute Rows Evenly");
        assert_eq!(table(&h.state().app, &made), refused);
        assert_eq!(undo_len(&h), undo);
        assert_ne!(h.state().app.ui.status, status, "the existing merged-row refusal is shown");
    }

    /// Rows past the table's limit add nothing: the final size is checked before the first step of 1000.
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
        let grow = ("table.insertRow", "rows", "below", before - 1, designcraft_doc::MAX_TABLE_ROWS + 100 - before);
        super::grow_tracks(&mut app, &made["story"], &made["table"], grow);
        assert_eq!(table(&app, &made).nrows(), before, "no step was added");
        assert!(app.ui.status.contains(&designcraft_doc::MAX_TABLE_ROWS.to_string()), "the limit is on the status line: {}", app.ui.status);
    }

    /// A table nested in a cell gets the same up-front check: the panel names it by its root story.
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
        let grow = ("table.insertRow", "rows", "below", before - 1, designcraft_doc::MAX_TABLE_ROWS + 100 - before);
        super::grow_tracks(&mut app, &sid, &tid, grow);
        assert_eq!(nested(&app), before, "no step was added");
        assert!(app.ui.status.contains(&designcraft_doc::MAX_TABLE_ROWS.to_string()), "the limit is on the status line: {}", app.ui.status);
    }

    /// A Rows count past one command's old step of 1000 is one Undo, like any other count.
    #[test]
    fn growing_rows_by_more_than_a_thousand_is_one_undo() {
        let mut app = text_app();
        let made = app.run("table.insert", json!({"rows": 2, "cols": 1})).unwrap();
        super::grow_tracks(&mut app, &made["story"], &made["table"], ("table.insertRow", "rows", "below", 1, 1500));
        assert!(table(&app, &made).nrows() > 1000, "the rows were added: {}", app.ui.status);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(table(&app, &made).nrows(), 2, "one Undo takes back the whole growth");
    }

    /// The original main journey, with installed framework input and observable table state.
    #[test]
    fn table_panel_direction_follows_show_right_to_left_features() {
        let (mut app, _) = table_app();
        app.run("prefs.set", json!({"rtlFeatures": false})).unwrap();
        let mut h = harness(app);
        assert!(h.query_by_label("Right to Left").is_none(), "hidden while the preference is off");
        h.state_mut().app.run("prefs.set", json!({"rtlFeatures": true})).unwrap();
        steps(&mut h, 3);
        click(&mut h, "Button", "Right to Left");
        assert_eq!(h.state_mut().app.run("table.get", json!({})).unwrap()["options"]["direction"], "rightToLeft");
        h.state_mut().app.run("prefs.set", json!({"rtlFeatures": false})).unwrap();
        steps(&mut h, 3);
        let _ = h.get_by_label("Right to Left");
    }

    #[test]
    fn installed_direction_noop_and_option_toggles_keep_identity_payloads_and_undo() {
        let (mut app, made) = table_app();
        app.run("prefs.set", json!({"rtlFeatures": true})).unwrap();
        let mut h = harness(app);
        let before = table(&h.state().app, &made);
        let doc = h.state().app.session.active().unwrap().doc.clone();
        let undo = undo_len(&h);
        let journal = h.state().app.session.journal.len();
        let direction_id = element(&h, "Button", "Left to Right").id;
        click(&mut h, "Button", "Left to Right");
        assert!(calls(&h, journal, "table.options").is_empty());
        assert!(Arc::ptr_eq(&h.state().app.session.active().unwrap().doc, &doc));
        assert_eq!(undo_len(&h), undo);
        tab_to(&mut h, "Button", "Right to Left");
        key(&mut h, Key::Enter);
        assert_eq!(calls(&h, journal, "table.options"), [json!({"direction": "rightToLeft"})]);
        assert_eq!(undo_len(&h), undo + 1);
        assert_eq!(element(&h, "Button", "Left to Right").id, direction_id);
        undo_once(&mut h);
        assert_eq!(table(&h.state().app, &made), before);

        let journal = h.state().app.session.journal.len();
        click(&mut h, "Checkbox", "Alternating Row Fills");
        let alt = json!({"first": 1, "firstColor": "[Black]", "firstTint": 0.1, "next": 1, "nextColor": "[None]"});
        assert_eq!(calls(&h, journal, "table.options"), [json!({"altRows": alt})]);
        assert!(table(&h.state().app, &made).options.alt_rows.is_some());
        assert_eq!(undo_len(&h), undo + 1);
        click(&mut h, "Checkbox", "Alternating Row Fills");
        assert_eq!(calls(&h, journal, "table.options")[1], json!({"altRows": null}));
        assert!(table(&h.state().app, &made).options.alt_rows.is_none());
        let journal = h.state().app.session.journal.len();
        let repeat = table(&h.state().app, &made).options.repeat_header;
        tab_to(&mut h, "Checkbox", "Repeat Header Rows");
        key(&mut h, Key::Space);
        assert_eq!(calls(&h, journal, "table.options"), [json!({"repeatHeader": !repeat})]);
        assert_eq!(table(&h.state().app, &made).options.repeat_header, !repeat);
        steps(&mut h, 3);
        assert_eq!(calls(&h, journal, "table.options").len(), 1);
        undo_once(&mut h);
        assert_eq!(table(&h.state().app, &made).options.repeat_header, repeat);
    }

    #[test]
    fn installed_cell_graphic_request_is_nonediting_and_text_conversion_is_undoable() {
        let (mut app, made) = table_app();
        let png = designcraft_render::Rendered { width: 2, height: 2, pixels: [255, 0, 0, 255].repeat(4) }.to_png();
        app.run("table.placeGraphic", json!({"base64": designcraft_engine::cmd::base64_encode(&png), "name": "cell.png"})).unwrap();
        let mut h = harness(app);
        let before = table(&h.state().app, &made);
        assert!(before.cell(0, 0).unwrap().graphic.is_some());
        let undo = undo_len(&h);
        let journal = h.state().app.session.journal.len();
        tab_to(&mut h, "Button", "Text");
        key(&mut h, Key::Space);
        assert!(table(&h.state().app, &made).cell(0, 0).unwrap().graphic.is_none());
        assert_eq!(table(&h.state().app, &made).cell(0, 0).unwrap().text, before.cell(0, 0).unwrap().text);
        assert_eq!(calls(&h, journal, "table.textCell"), [json!({})]);
        assert_eq!(undo_len(&h), undo + 1);
        undo_once(&mut h);
        assert_eq!(table(&h.state().app, &made), before);
        click(&mut h, "Button", "Graphic…");
        assert_eq!(h.state().app.asked.len(), 1, "production request is queued, never shown by this headless fixture");
        assert_eq!(table(&h.state().app, &made), before);
        assert_eq!(undo_len(&h), undo);
        steps(&mut h, 3);
        assert_eq!(h.state().app.asked.len(), 1, "idle does not queue another dialog");
    }

    #[test]
    fn installed_cell_alignment_preserves_repeated_selection_command_policy_and_localized_names() {
        let (mut app, made) = table_app();
        app.ui.language = "de".into();
        select(&mut app, &made, [0, 1], [0, 1]);
        let mut h = harness(app);
        let before = table(&h.state().app, &made);
        let journal = h.state().app.session.journal.len();
        click(&mut h, "Button", "Bottom");
        assert_eq!(calls(&h, journal, "table.setCell"), [json!({"vj": "bottom"})]);
        let after = table(&h.state().app, &made);
        assert_ne!(after.cell(0, 0).unwrap().vj, before.cell(0, 0).unwrap().vj);
        assert_eq!(after.cell(0, 0).unwrap().vj, after.cell(1, 1).unwrap().vj);
        click(&mut h, "Button", "Bottom");
        assert_eq!(calls(&h, journal, "table.setCell").len(), 2, "unlike direction, existing cell alignment dispatches a repeated pick");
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
    fn apply_payload(name: &str, made: &Value, rows: [usize; 2], cols: [usize; 2]) -> Value {
        json!({"name": name, "story": made["story"], "table": made["table"], "rows": rows, "cols": cols})
    }
    fn undo(h: &mut Harness<'_, DesignApp>, before: &Quiet) {
        h.state_mut().run("edit.undo", json!({})).unwrap();
        idle(h, 2);
        let st = h.state().session.active().unwrap();
        assert_eq!(st.doc.as_ref(), before.document.as_ref(), "one actual Undo restores the complete document/catalog/table state");
        assert!(Arc::ptr_eq(&st.saved_doc, &before.saved));
        assert_eq!(st.history.undo.len(), before.undo.len());
    }

    #[test]
    fn ui_table_cell_style_natural_preview_escape_then_commit_exact_inclusive_range_and_undo() {
        let (app, made, other) = fixture();
        let untouched = table(&app, &other);
        let mut h = harness(app);
        sdk(&h, "Select", egui::accesskit::Role::ComboBox, "Cell Style");
        let before = quiet(h.state());
        let journal = h.state().session.journal.clone();
        tab_to(&mut h, egui::accesskit::Role::ComboBox, "Cell Style");
        key(&mut h, Key::Enter);
        key(&mut h, Key::End);
        assert_quiet(h.state(), &before);
        assert_eq!(h.state().session.journal, journal, "open keyboard proposals cannot edit or apply a style");
        key(&mut h, Key::Escape);
        assert_quiet(h.state(), &before);
        key(&mut h, Key::Enter);
        key(&mut h, Key::End);
        key(&mut h, Key::Enter);
        assert_eq!(calls(h.state(), journal.len(), "style.cell.apply"), [apply_payload(CELL_STYLE, &made, [1, 2], [1, 2])]);
        let mut expected = table_before(&before, &made);
        let resolved = designcraft_doc::resolve_cell_style(&before.document.styles.cell, CELL_STYLE);
        for row in 1..=2 {
            for col in 1..=2 {
                // A plain apply keeps the cell's own values: those that differ from a new cell's.
                let cell = expected.cell_mut(row, col).unwrap();
                let (own, blank) = (cell.clone(), designcraft_doc::Cell::default());
                resolved.apply_to(cell);
                for i in 0..4 {
                    if own.insets[i] != blank.insets[i] {
                        cell.insets[i] = own.insets[i];
                    }
                }
                if own.vj != blank.vj {
                    cell.vj = own.vj;
                }
            }
        }
        assert_eq!(table(h.state(), &made), expected);
        assert_eq!(table(h.state(), &other), untouched);
        assert_one_edit(h.state(), &before);
        let after = h.state().session.journal.clone();
        idle(&mut h, 3);
        assert_eq!(h.state().session.journal, after);
        undo(&mut h, &before);
    }
    fn table_before(before: &Quiet, made: &Value) -> Table {
        (**before.document.story(StoryId(made["story"].as_u64().unwrap())).unwrap().tables.get(&made["table"].as_u64().unwrap()).unwrap()).clone()
    }

    #[test]
    fn ui_table_table_style_pointer_uses_complete_catalog_name_and_exact_table_payload() {
        let (app, made, other) = fixture();
        let untouched = table(&app, &other);
        let mut h = harness(app);
        sdk(&h, "Select", egui::accesskit::Role::ComboBox, "Table Style");
        let before = quiet(h.state());
        let journal = h.state().session.journal.len();
        click(&mut h, egui::accesskit::Role::ComboBox, "Table Style");
        assert_quiet(h.state(), &before);
        assert_eq!(h.get_all_by_role_and_label(egui::accesskit::Role::ListBoxOption, TABLE_STYLE).count(), 1);
        click(&mut h, egui::accesskit::Role::ListBoxOption, TABLE_STYLE);
        assert_eq!(calls(h.state(), journal, "style.table.apply"), [apply_payload(TABLE_STYLE, &made, [1, 2], [1, 2])]);
        let mut expected = table_before(&before, &made);
        before.document.styles.resolve_table_style(TABLE_STYLE).apply_to(&mut expected, &before.document.styles.cell);
        assert_eq!(table(h.state(), &made), expected);
        assert_eq!(table(h.state(), &other), untouched);
        assert_one_edit(h.state(), &before);
        undo(&mut h, &before);
    }

    #[test]
    fn ui_table_new_style_plus_keeps_twenty_pixel_artwork_default_names_selection_capture_and_undo() {
        for cell in [false, true] {
            let (app, made, other) = fixture();
            let untouched = table(&app, &other);
            let mut h = harness(app);
            let (label, command, name) = if cell {
                ("New Cell Style", "style.cell.create", "Cell Style 1")
            } else {
                ("New Table Style", "style.table.create", "Table Style 1")
            };
            let actual = sdk(&h, "IconButton", egui::accesskit::Role::Button, label);
            assert_eq!(actual.rect.size(), egui::vec2(20.0, 20.0));
            let before = quiet(h.state());
            let journal = h.state().session.journal.len();
            if cell {
                tab_to(&mut h, egui::accesskit::Role::Button, label);
                key(&mut h, Key::Space);
            } else {
                click(&mut h, egui::accesskit::Role::Button, label);
            }
            let payload = if cell { json!({"name": name, "fromSelection": true}) } else { json!({"name": name}) };
            assert_eq!(calls(h.state(), journal, command), [payload]);
            let styles = &h.state().session.active().unwrap().doc.styles;
            if cell {
                assert_eq!(styles.cell.len(), before.document.styles.cell.len() + 1);
                assert_eq!(styles.table, before.document.styles.table);
                let made_style = styles.cell.iter().find(|s| s.name == name).unwrap();
                let source = table_before(&before, &made).cell(1, 1).unwrap().clone();
                assert_eq!(made_style.insets, Some(source.insets));
                assert_eq!(made_style.vj, Some(source.vj));
                assert_eq!(made_style.fill.as_ref(), Some(&source.fill));
            } else {
                assert_eq!(styles.table.len(), before.document.styles.table.len() + 1);
                assert_eq!(styles.cell, before.document.styles.cell);
                assert!(styles.table.iter().any(|s| s.name == name));
            }
            assert_eq!(table(h.state(), &made), table_before(&before, &made), "creation does not silently apply");
            assert_eq!(table(h.state(), &other), untouched);
            assert_one_edit(h.state(), &before);
            let calls_after = h.state().session.journal.clone();
            idle(&mut h, 3);
            assert_eq!(h.state().session.journal, calls_after);
            undo(&mut h, &before);
        }
    }

    #[test]
    fn ui_table_style_menu_duplicates_the_current_style_and_opens_its_options_and_delete_dialogs() {
        use egui::accesskit::Role;
        for cell in [true, false] {
            let (mut app, made, _) = fixture();
            let (kind, name, menu) = if cell { ("cell", CELL_STYLE, "Cell Style Menu") } else { ("table", TABLE_STYLE, "Table Style Menu") };
            app.run(&format!("style.{kind}.apply"), apply_payload(name, &made, [1, 2], [1, 2])).unwrap();
            let mut h = harness(app);
            let journal = h.state().session.journal.len();
            click(&mut h, Role::Button, menu);
            click(&mut h, Role::MenuItem, &format!("Duplicate \"{name}\""));
            assert_eq!(calls(h.state(), journal, &format!("style.{kind}.duplicate")), [json!({"name": name})]);

            let (edit_id, delete_id) = if cell { ("cellStyleOptions", "deleteCellStyle") } else { ("tableStyleOptions", "deleteTableStyle") };
            for (item, expected) in [(format!("Edit \"{name}\"…"), edit_id), (format!("Delete \"{name}\"…"), delete_id)] {
                click(&mut h, Role::Button, menu);
                click(&mut h, Role::MenuItem, &item);
                assert_eq!(h.state_mut().ui.dialog.take().expect("a dialog opened").id, expected);
            }
        }
    }

    #[test]
    fn ui_table_style_menu_of_a_range_inside_a_merged_cell_names_the_merged_cells_style() {
        use egui::accesskit::Role;
        let (mut app, made, _) = fixture();
        select(&mut app, &made, [0, 1], [0, 1]);
        app.run("table.merge", json!({})).unwrap();
        app.run("style.cell.apply", apply_payload(CELL_STYLE, &made, [0, 0], [0, 0])).unwrap();
        select(&mut app, &made, [0, 0], [1, 1]);
        let mut h = harness(app);
        let journal = h.state().session.journal.len();
        click(&mut h, Role::Button, "Cell Style Menu");
        click(&mut h, Role::MenuItem, &format!("Duplicate \"{CELL_STYLE}\""));
        assert_eq!(calls(h.state(), journal, "style.cell.duplicate"), [json!({"name": CELL_STYLE})]);
    }

    #[test]
    fn ui_table_new_style_original_name_is_uniqued_by_engine_and_absent_target_refuses() {
        let (mut app, _, _) = fixture();
        app.run("style.cell.create", json!({"name": "Cell Style 1", "fromSelection": true})).unwrap();
        app.run("style.table.create", json!({"name": "Table Style 1"})).unwrap();
        let mut h = harness(app);
        for (label, command) in [("New Cell Style", "style.cell.create"), ("New Table Style", "style.table.create")] {
            let before = quiet(h.state());
            let journal = h.state().session.journal.len();
            tab_to(&mut h, egui::accesskit::Role::Button, label);
            key(&mut h, Key::Enter);
            let styles = &h.state().session.active().unwrap().doc.styles;
            let new_names: Vec<_> = if command == "style.cell.create" {
                styles.cell.iter().filter(|s| !before.document.styles.cell.iter().any(|old| old.name == s.name)).map(|s| s.name.clone()).collect()
            } else {
                styles.table.iter().filter(|s| !before.document.styles.table.iter().any(|old| old.name == s.name)).map(|s| s.name.clone()).collect()
            };
            assert_eq!(new_names.len(), 1);
            assert_ne!(new_names[0], if command == "style.cell.create" { "Cell Style 1" } else { "Table Style 1" });
            assert_eq!(calls(h.state(), journal, command).len(), 1);
            assert_one_edit(h.state(), &before);
            undo(&mut h, &before);
        }
        h.state_mut().run("selection.set", json!({"ids": []})).unwrap();
        idle(&mut h, 2);
        assert!(h.query_by_role_and_label(egui::accesskit::Role::Button, "New Cell Style").is_none());
        let before = quiet(h.state());
        assert!(
            h.state_mut().session.execute("style.cell.create", &json!({"name": "Cell Style 1", "fromSelection": true})).is_err(),
            "unchanged real engine refuses capture without a cell target"
        );
        assert_quiet(h.state(), &before);
    }

    #[test]
    fn ui_table_row_mode_commits_without_height_changes_preview_edits_or_other_table_mutation() {
        for keyboard in [false, true] {
            let (app, made, other) = fixture();
            let untouched = table(&app, &other);
            let mut h = harness(app);
            sdk(&h, "Select", egui::accesskit::Role::ComboBox, "Row Height");
            let before = quiet(h.state());
            let journal = h.state().session.journal.len();
            if keyboard {
                tab_to(&mut h, egui::accesskit::Role::ComboBox, "Row Height");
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
                click(&mut h, egui::accesskit::Role::ComboBox, "Row Height");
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
            click(&mut h, egui::accesskit::Role::ComboBox, "Row Height");
            click(&mut h, egui::accesskit::Role::ListBoxOption, "At Least");
            assert_eq!(calls(h.state(), journal, "table.setRowHeight"), [json!({"mode": "exactly"}), json!({"mode": "atLeast"})]);
            assert_eq!(table(h.state(), &made), table_before(&before, &made), "returning to At Least still changes no height");
            assert_one_edit(h.state(), &exact);
            undo(&mut h, &exact);
            undo(&mut h, &before);
        }
    }

    #[test]
    fn ui_table_open_style_choice_drops_changed_range_table_catalog_or_recreated_document_and_recovers() {
        for change in ["range", "table", "reorder", "remove", "replace"] {
            let (app, made, other) = fixture();
            let mut h = harness(app);
            tab_to(&mut h, egui::accesskit::Role::ComboBox, "Cell Style");
            let retired_owner = sdk(&h, "Select", egui::accesskit::Role::ComboBox, "Cell Style").id;
            key(&mut h, Key::Enter);
            key(&mut h, Key::End);
            assert!(h.query_all_by_role(egui::accesskit::Role::ListBoxOption).count() > 0, "old real popup must be open before {change}");
            match change {
                "range" => select(h.state_mut(), &made, [0, 0], [0, 1]),
                "table" => select(h.state_mut(), &other, [0, 1], [1, 2]),
                "reorder" | "remove" => {
                    h.state_mut()
                        .session
                        .edit(|doc, _| {
                            if change == "remove" {
                                doc.styles_mut().cell.retain(|style| style.name != CELL_STYLE);
                            } else {
                                let styles = &mut doc.styles_mut().cell;
                                let last = styles.len() - 1;
                                styles.swap(last, last - 1);
                            }
                            Ok(())
                        })
                        .unwrap();
                }
                "replace" => {
                    let old = h.state().session.active().unwrap();
                    let uid = old.uid;
                    let epoch = old.identity_epoch;
                    let mut replacement = designcraft_engine::DocState::new(old.doc.as_ref().clone(), None);
                    replacement.uid = uid;
                    assert_ne!(replacement.identity_epoch, epoch);
                    *h.state_mut().session.active_mut().unwrap() = replacement;
                    select(h.state_mut(), &made, [1, 2], [1, 2]);
                }
                _ => panic!("unknown case {change:?}"),
            }
            // The external change is deliberate. From this point every render and focus gesture must be nonediting.
            let before = quiet(h.state());
            let journal = h.state().session.journal.len();
            idle(&mut h, 2);
            assert_quiet(h.state(), &before);
            assert!(h.state().session.journal[journal..].is_empty(), "retiring the old popup cannot dispatch an engine command after {change}");
            let current_owner = sdk(&h, "Select", egui::accesskit::Role::ComboBox, "Cell Style").id;
            assert_ne!(current_owner, retired_owner, "the actual owner must change after {change}");
            assert_eq!(
                h.query_all_by_role(egui::accesskit::Role::ListBoxOption).count(),
                0,
                "old popup must retire BEFORE refocusing after {change}"
            );
            // This is a NEW Enter, not the old proposal's held input. Reach its real current field with natural Tab.
            // Do not send it to an unobserved focus target (the measured old fixture dispatched Distribute Rows).
            tab_to(&mut h, egui::accesskit::Role::ComboBox, "Cell Style");
            assert_quiet(h.state(), &before);
            assert!(h.state().session.journal[journal..].is_empty(), "natural refocus must not edit after {change}");
            key(&mut h, Key::Enter);
            // TABLE_STALE_CONTEXT_BEGIN stale-enter
            {
                let now = h.state().session.active().unwrap();
                eprintln!(
                    "Table stale ownership change={change}, phase=current-owner-enter-after-retirement: document_arc={}, document_values={}, before_uid_epoch_revision={:?}, current_uid_epoch_revision={:?}, selection={:?}, commands={:?}",
                    Arc::ptr_eq(&now.doc, &before.document),
                    now.doc.as_ref() == before.document.as_ref(),
                    (before.uid, before.epoch, before.revision),
                    (now.uid, now.identity_epoch, now.revision),
                    now.selection,
                    &h.state().session.journal[journal..]
                );
                if !Arc::ptr_eq(&now.doc, &before.document) {
                    eprintln!("Table stale document before={:?}", before.document);
                    eprintln!("Table stale document current={:?}", now.doc);
                }
            }
            // TABLE_STALE_CONTEXT_END stale-enter
            assert_quiet(h.state(), &before);
            assert!(h.state().session.journal[journal..].is_empty(), "opening the current field cannot dispatch any engine command after {change}");
            assert!(h.query_all_by_role(egui::accesskit::Role::ListBoxOption).count() > 0, "new current popup must really open after {change}");
            assert!(calls(h.state(), journal, "style.cell.apply").is_empty(), "stale popup cannot commit after {change}");
            key(&mut h, Key::Escape);
            // TABLE_STALE_CONTEXT_BEGIN escape-after-stale-enter
            {
                let now = h.state().session.active().unwrap();
                eprintln!(
                    "Table stale ownership change={change}, phase=current-owner-escape-after-retirement: document_arc={}, document_values={}, before_uid_epoch_revision={:?}, current_uid_epoch_revision={:?}, selection={:?}, commands={:?}",
                    Arc::ptr_eq(&now.doc, &before.document),
                    now.doc.as_ref() == before.document.as_ref(),
                    (before.uid, before.epoch, before.revision),
                    (now.uid, now.identity_epoch, now.revision),
                    now.selection,
                    &h.state().session.journal[journal..]
                );
                if !Arc::ptr_eq(&now.doc, &before.document) {
                    eprintln!("Table stale document before={:?}", before.document);
                    eprintln!("Table stale document current={:?}", now.doc);
                }
            }
            // TABLE_STALE_CONTEXT_END escape-after-stale-enter
            assert_quiet(h.state(), &before);
            assert!(
                h.state().session.journal[journal..].is_empty(),
                "dismissing the current popup cannot dispatch any engine command after {change}"
            );
            assert_eq!(
                h.query_all_by_role(egui::accesskit::Role::ListBoxOption).count(),
                0,
                "Escape must dismiss the actual current popup after {change}"
            );
            // A fresh natural gesture uses the CURRENT real range/catalog, not the old proposal.
            tab_to(&mut h, egui::accesskit::Role::ComboBox, "Cell Style");
            key(&mut h, Key::Enter);
            key(&mut h, Key::End);
            key(&mut h, Key::Enter);
            let info = h.state_mut().session.execute("table.get", &json!({})).unwrap();
            let expected_name = before.document.styles.cell.last().unwrap().name.clone();
            assert_eq!(
                calls(h.state(), journal, "style.cell.apply"),
                [
                    json!({"name": expected_name, "story": info["story"], "table": info["table"], "rows": [info["range"]["r0"], info["range"]["r1"]], "cols": [info["range"]["c0"], info["range"]["c1"]]})
                ]
            );
            assert_one_edit(h.state(), &before);
        }
    }

    #[test]
    fn ui_table_held_plus_does_not_follow_range_document_or_absence_and_fresh_click_recovers() {
        for change in ["range", "switch", "close", "delete"] {
            let (app, made, _) = fixture();
            let mut h = harness(app);
            let pos = h.get_by_role_and_label(egui::accesskit::Role::Button, "New Cell Style").rect().center();
            frame(&mut h, Some(Event::PointerMoved(pos)));
            pointer(&mut h, pos, true);
            if change == "range" {
                select(h.state_mut(), &made, [0, 0], [0, 0]);
            } else if change == "switch" {
                let doc = h.state().session.active().unwrap().doc.as_ref().clone();
                h.state_mut().run("file.new", json!({})).unwrap();
                let st = h.state_mut().session.active_mut().unwrap();
                st.doc = Arc::new(doc);
                st.bump_revision();
                select(h.state_mut(), &made, [1, 2], [1, 2]);
            } else if change == "close" {
                h.state_mut().session.execute("file.close", &json!({"force": true})).unwrap();
            } else {
                h.state_mut().run("table.delete", json!({})).unwrap();
            }
            idle(&mut h, 2);
            let journal = h.state().session.journal.len();
            if change == "close" {
                assert!(h.state().session.active().is_none());
                pointer(&mut h, pos, false);
                idle(&mut h, 2);
                assert!(h.state().session.active().is_none());
                assert!(calls(h.state(), journal, "style.cell.create").is_empty());
                continue;
            }
            let before = quiet(h.state());
            pointer(&mut h, pos, false);
            idle(&mut h, 2);
            assert_quiet(h.state(), &before);
            assert!(calls(h.state(), journal, "style.cell.create").is_empty(), "held plus cannot follow {change}");
            if change == "delete" {
                assert!(h.query_by_role_and_label(egui::accesskit::Role::Button, "New Cell Style").is_none());
                continue;
            }
            click(&mut h, egui::accesskit::Role::Button, "New Cell Style");
            assert_eq!(calls(h.state(), journal, "style.cell.create"), [json!({"name": "Cell Style 1", "fromSelection": true})]);
            assert_one_edit(h.state(), &before);
            if change == "switch" {
                let docs = h.state().session.documents();
                assert_eq!(docs.len(), 2);
                assert!(!docs[0].doc.styles.cell.iter().any(|style| style.name == "Cell Style 1"), "the old document's catalog is untouched");
            }
        }
    }

    #[test]
    fn ui_table_removed_applied_style_is_not_an_enabled_orphan() {
        let (mut app, made, _) = fixture();
        app.run("style.cell.apply", apply_payload(CELL_STYLE, &made, [1, 2], [1, 2])).unwrap();
        app.session
            .edit(|doc, _| {
                doc.styles_mut().cell.retain(|style| style.name != CELL_STYLE);
                Ok(())
            })
            .unwrap();
        let mut h = harness(app);
        let before = quiet(h.state());
        let journal = h.state().session.journal.len();
        click(&mut h, egui::accesskit::Role::ComboBox, "Cell Style");
        assert!(h.query_by_role_and_label(egui::accesskit::Role::ListBoxOption, CELL_STYLE).is_none());
        let names: Vec<_> = h.query_all_by_role(egui::accesskit::Role::ListBoxOption).map(|node| node.accesskit_node().label().unwrap()).collect();
        assert_eq!(names, before.document.styles.cell.iter().map(|style| style.name.clone()).collect::<Vec<_>>());
        key(&mut h, Key::Escape);
        assert_quiet(h.state(), &before);
        assert!(calls(h.state(), journal, "style.cell.apply").is_empty());
    }

    #[test]
    fn ui_table_whole_app_parent_uses_real_style_select_and_exact_engine_target() {
        let (app, made, other) = fixture();
        let untouched = table(&app, &other);
        let mut h = crate::test_window::open(app, egui::vec2(1400.0, 1000.0));
        let ctx = h.ctx.clone();
        h.state_mut().app.install_framework(&ctx);
        h.state_mut().app.run("window.panel", json!({"panel": "table"})).unwrap();
        fn step(h: &mut Harness<'_, crate::test_window::Window>, event: Option<Event>) {
            let mut raw = std::mem::take(h.input_mut());
            if let Some(event) = event {
                raw.events.push(event);
            }
            let ctx = h.ctx.clone();
            h.state_mut().app.raw_input_hook(&ctx, &mut raw);
            *h.input_mut() = raw;
            h.step();
        }
        fn at(h: &mut Harness<'_, crate::test_window::Window>, role: egui::accesskit::Role, label: &str) {
            let pos = h.get_by_role_and_label(role, label).rect().center();
            step(h, Some(Event::PointerMoved(pos)));
            for pressed in [true, false] {
                step(h, Some(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }));
            }
            for _ in 0..2 {
                step(h, None);
            }
        }
        for _ in 0..3 {
            step(&mut h, None);
        }
        assert_eq!(h.get_all_by_role_and_label(egui::accesskit::Role::ComboBox, "Table Style").count(), 1);
        assert_eq!(h.get_all_by_role_and_label(egui::accesskit::Role::Button, "New Table Style").count(), 1);
        let before = quiet(&h.state().app);
        let journal = h.state().app.session.journal.len();
        at(&mut h, egui::accesskit::Role::ComboBox, "Table Style");
        assert_quiet(&h.state().app, &before);
        at(&mut h, egui::accesskit::Role::ListBoxOption, TABLE_STYLE);
        assert_eq!(calls(&h.state().app, journal, "style.table.apply"), [apply_payload(TABLE_STYLE, &made, [1, 2], [1, 2])]);
        assert_eq!(table(&h.state().app, &made).style, TABLE_STYLE);
        assert_eq!(table(&h.state().app, &other), untouched);
        assert_one_edit(&h.state().app, &before);
    }

    // TABLE_RESELECT_TESTS_BEGIN
    #[test]
    fn ui_table_displayed_cell_style_reselection_unifies_mixed_range_and_keeps_overrides_once_with_real_undo() {
        const DISPLAYED: &str = "Editorial cell";
        for keyboard in [false, true] {
            let (mut app, made, other) = fixture();
            app.run("style.cell.apply", apply_payload(DISPLAYED, &made, [1, 1], [1, 1])).unwrap();
            app.run("style.cell.apply", apply_payload(CELL_STYLE, &made, [1, 2], [2, 2])).unwrap();
            app.run("table.setCell", json!({"row": 1, "col": 1, "insets": [42, 43, 44, 45]})).unwrap();
            select(&mut app, &made, [1, 2], [1, 2]);
            let mixed = table(&app, &made);
            assert_eq!(mixed.cell(1, 1).unwrap().style, DISPLAYED, "the actual first selected cell supplies the displayed name");
            assert_eq!(mixed.cell(1, 2).unwrap().style, CELL_STYLE, "another selected cell really has a different style");
            assert_eq!(mixed.cell(1, 1).unwrap().insets, [42.0, 43.0, 44.0, 45.0]);
            let untouched = table(&app, &other);
            let mut h = harness(app);
            sdk(&h, "Select", egui::accesskit::Role::ComboBox, "Cell Style");
            let before = quiet(h.state());
            let journal = h.state().session.journal.len();
            let at = before.document.styles.cell.iter().position(|style| style.name == DISPLAYED).unwrap();
            if keyboard {
                tab_to(&mut h, egui::accesskit::Role::ComboBox, "Cell Style");
                key(&mut h, Key::Enter);
                key(&mut h, Key::Home);
                for _ in 0..at {
                    key(&mut h, Key::ArrowDown);
                }
                assert_quiet(h.state(), &before);
                assert!(calls(h.state(), journal, "style.cell.apply").is_empty(), "previewing the displayed name cannot reapply it");
                key(&mut h, Key::Escape);
                assert_quiet(h.state(), &before);
                key(&mut h, Key::Enter);
                key(&mut h, Key::Home);
                for _ in 0..at {
                    key(&mut h, Key::ArrowDown);
                }
                assert_quiet(h.state(), &before);
                key(&mut h, Key::Enter);
            } else {
                click(&mut h, egui::accesskit::Role::ComboBox, "Cell Style");
                assert_quiet(h.state(), &before);
                assert_eq!(h.get_all_by_role_and_label(egui::accesskit::Role::ListBoxOption, DISPLAYED).count(), 1);
                click(&mut h, egui::accesskit::Role::ListBoxOption, DISPLAYED);
            }
            assert_eq!(
                calls(h.state(), journal, "style.cell.apply"),
                [apply_payload(DISPLAYED, &made, [1, 2], [1, 2])],
                "one explicit equal-name activation still sends the original complete inclusive payload"
            );
            let actual = table(h.state(), &made);
            for row in 1..=2 {
                for col in 1..=2 {
                    assert_eq!(actual.cell(row, col).unwrap().style, DISPLAYED, "reselection gives ALL selected owners the named style");
                }
            }
            assert_ne!(actual, mixed, "this is a genuine unification, not a no-op fixture");
            assert_eq!(actual.cell(1, 1).unwrap().insets, [42.0, 43.0, 44.0, 45.0], "a plain apply keeps the cell's own insets");
            assert_eq!(table(h.state(), &other), untouched);
            assert_eq!(h.state().session.active().unwrap().doc.styles, before.document.styles);
            assert_one_edit(h.state(), &before);
            let after = h.state().session.journal.clone();
            idle(&mut h, 3);
            assert_eq!(h.state().session.journal, after, "idle cannot replay reapplication");
            undo(&mut h, &before);
        }
    }

    #[test]
    fn ui_table_displayed_table_style_reselection_keeps_the_tables_own_formatting_for_pointer_and_keyboard() {
        for keyboard in [false, true] {
            let (mut app, made, other) = fixture();
            app.run("style.table.apply", apply_payload(TABLE_STYLE, &made, [1, 2], [1, 2])).unwrap();
            app.run("table.options", json!({"spaceBefore": 41})).unwrap();
            let overridden = table(&app, &made);
            assert_eq!(overridden.style, TABLE_STYLE, "the actual table still displays its named style");
            assert_eq!(overridden.options.space_before, 41.0);
            let untouched = table(&app, &other);
            let mut h = harness(app);
            sdk(&h, "Select", egui::accesskit::Role::ComboBox, "Table Style");
            let before = quiet(h.state());
            let journal = h.state().session.journal.len();
            if keyboard {
                tab_to(&mut h, egui::accesskit::Role::ComboBox, "Table Style");
                key(&mut h, Key::Enter);
                key(&mut h, Key::End);
                assert_quiet(h.state(), &before);
                assert!(calls(h.state(), journal, "style.table.apply").is_empty(), "same-name proposals are not app edits");
                key(&mut h, Key::Escape);
                assert_quiet(h.state(), &before);
                key(&mut h, Key::Enter);
                key(&mut h, Key::End);
                assert_quiet(h.state(), &before);
                key(&mut h, Key::Enter);
            } else {
                click(&mut h, egui::accesskit::Role::ComboBox, "Table Style");
                assert_quiet(h.state(), &before);
                assert_eq!(h.get_all_by_role_and_label(egui::accesskit::Role::ListBoxOption, TABLE_STYLE).count(), 1);
                click(&mut h, egui::accesskit::Role::ListBoxOption, TABLE_STYLE);
            }
            assert_eq!(calls(h.state(), journal, "style.table.apply"), [apply_payload(TABLE_STYLE, &made, [1, 2], [1, 2])]);
            let actual = table(h.state(), &made);
            assert_eq!(actual.style, TABLE_STYLE);
            assert_eq!(actual.options.space_before, 41.0, "a plain apply of the displayed name keeps the table's own spacing");
            assert_eq!(table(h.state(), &other), untouched);
            assert_eq!(h.state().session.active().unwrap().doc.styles, before.document.styles);
            assert_one_edit(h.state(), &before);
            let after = h.state().session.journal.clone();
            idle(&mut h, 3);
            assert_eq!(h.state().session.journal, after);
            undo(&mut h, &before);
        }
    }
    // TABLE_RESELECT_TESTS_END
}
// TABLE_STYLE_TESTS_END
