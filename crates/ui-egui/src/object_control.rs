//! The object Control panel: fixed, compact two-row groups, independent of widget layout growth.

use egui::{Rect, Sense, Ui, vec2};

use crate::DesignApp;
use crate::widgets::FIELD_H;

const ROW_PITCH: f32 = FIELD_H + 4.0;
pub(crate) const HEIGHT: f32 = ROW_PITCH + FIELD_H;

fn group(ui: &mut Ui, id: &str, width: f32, draw: impl FnOnce(&mut Ui, Rect)) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::hover());
    ui.interact(rect, egui::Id::unique(("object_control", id)), Sense::hover());
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    draw(&mut child, rect);
}

/// Auto-Fit is an ordinary bool proposal; the engine owns fitting and Undo.
fn auto_fit_checkbox(app: &DesignApp, ui: &mut Ui, value: &mut bool, label: &str) -> bool {
    use craft_theme::ControlSize;
    use craft_ui_widgets::choice::Checkbox;
    use craft_ui_widgets::contract::{Bind, Props as _, Show as _};

    // A held activation belongs to this exact document incarnation and ordered selection.
    // Do not let its release apply to a replacement document or a different set of frames.
    let target =
        app.session.active().map(|st| format!("{:?}", (st.uid, st.identity_epoch, &st.selection.items, &st.selection.text, &st.selection.cells)));
    let id = ui.scope_id().with(("object-control-auto-fit", target));

    let output = Checkbox::new(Bind::given(*value)).id(id).label(label.to_owned()).size(ControlSize::Sm).show(ui);
    if let Some(next) = output.events.committed().copied().filter(|next| *next != *value) {
        *value = next;
        return true;
    }
    false
}

/// Lay out the fixed two-row control groups for reference, geometry, transform, rotate/flip, appearance, wrap, corners, fitting, alignment and conditional text frame columns and gutter, vertical justification, inset and auto-size.
pub(crate) fn show(app: &mut DesignApp, ui: &mut Ui) {
    framework::show(app, ui);
}

pub(crate) mod framework {
    use super::{FIELD_H, ROW_PITCH, group};
    use crate::DesignApp;
    use crate::framework_transform::{self as kit, Length, Number, Quantity};
    use crate::panels::{self, properties};
    use craft_theme::ControlSize;
    use craft_ui_widgets::buttons::IconButton;
    use craft_ui_widgets::contract::{Bind, Props as _, Show as _};
    use craft_ui_widgets::display::Divider;
    use craft_ui_widgets::primitives::IconSpec;
    use craft_ui_widgets::runtime::env::with_env;
    use designcraft_geom::{Unit, corners::CornerShape};
    use egui::{Rect, Sense, Ui, vec2};
    use serde_json::{Value, json};

    /// A cell of a group, at `x` in row `row`: its framework controls take the compact control size and follow
    /// `enabled`.
    pub(crate) fn cell<R>(ui: &mut Ui, group: Rect, x: f32, row: usize, width: f32, enabled: bool, draw: impl FnOnce(&mut Ui, Rect) -> R) -> R {
        let rect = Rect::from_min_size(group.min + vec2(x, row as f32 * ROW_PITCH), vec2(width, FIELD_H));
        properties::place(ui, rect, |ui| {
            with_env(
                ui,
                |env| {
                    env.size = Some(ControlSize::Sm);
                    if !enabled {
                        env.enabled = Some(false);
                    }
                },
                |ui| draw(ui, rect),
            )
        })
    }

    /// The id of the control `key` of the panel.
    fn id(key: impl std::hash::Hash + std::fmt::Debug) -> egui::Id {
        egui::Id::unique(("object-control", key))
    }

    /// The rule between two groups.
    pub(crate) fn separator(ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(vec2(4.0, super::HEIGHT), Sense::hover());
        Divider::vertical().show_at(ui, rect);
    }

    /// The link toggle of a group, kept in the panel's memory under `key`: whether it is on after this pass.
    fn link(ui: &mut Ui, group: Rect, x: f32, key: &str, tip: &str) -> bool {
        let memory = egui::Id::unique(key);
        let on = ui.data(|d| d.get_temp::<bool>(memory)).unwrap_or(false);
        let rect = Rect::from_min_size(group.min + vec2(x, 12.5), vec2(20.0, FIELD_H));
        let clicked = properties::place(ui, rect, |ui| {
            with_env(
                ui,
                |env| env.size = Some(ControlSize::Sm),
                |ui| kit::icon_button(ui, rect, id(key), if on { "link" } else { "link-broken" }, tip, on),
            )
        });
        if clicked {
            ui.data_mut(|d| d.insert_temp(memory, !on));
        }
        on != clicked
    }

    /// A number field committed this pass, in a cell.
    fn number(ui: &mut Ui, rect: Rect, key: &str, n: Number<'_>) -> Option<f64> {
        kit::number_field(ui, Some(rect), id(key), n).flatten()
    }

    /// The swatch chip of the fill or the stroke at `rect`, with the id `control`: a select of the document's swatches
    /// whose face is the chip alone, the stroke's drawn as a ring as the native chip is. The swatch picked this pass.
    pub(crate) fn chip(
        app: &DesignApp,
        ui: &mut Ui,
        rect: Rect,
        control: egui::Id,
        stroke: bool,
        current: Option<&str>,
        label: &str,
    ) -> Option<String> {
        use craft_ui_widgets::contract::Entry;
        use craft_ui_widgets::pickers::Select;
        use craft_ui_widgets::primitives::ContentPainterCx;
        let doc = app.session.active().map(|st| st.doc.clone())?;
        let entries: Vec<Entry<String>> = doc.swatches.iter().map(|sw| Entry::new(sw.name.clone(), sw.name.clone())).collect();
        let held = current.filter(|c| doc.swatches.iter().any(|sw| sw.name == *c)).map(str::to_owned);
        let shown = held.clone().map_or(craft_behavior::Mixed::Mixed, craft_behavior::Mixed::Same);
        let inner = crate::theme::Tokens::get(ui.ctx()).panel;
        let picked = Select::new(label.to_owned(), Bind::given(shown), &entries)
            .id(control)
            .tooltip(label.to_owned())
            .picture(|name: &String, cx: &ContentPainterCx<'_>, at: Rect| {
                let chip = Rect::from_center_size(at.center(), vec2(18.0, 18.0));
                let (color, gradient) = crate::widgets::swatch_colors(&doc, name, 1.0);
                if !stroke {
                    crate::widgets::paint_chip(&cx.painter, chip, color, gradient);
                } else if gradient.is_some() {
                    crate::widgets::paint_chip(&cx.painter, chip, color, gradient);
                    cx.painter.rect_filled(chip.shrink(5.4), 0.0, inner);
                } else {
                    crate::widgets::paint_stroke_chip(&cx.painter, chip, color, inner);
                }
            })
            .picture_only()
            .show_at(ui, rect)
            .events
            .committed()
            .cloned();
        picked.filter(|picked| Some(picked) != held.as_ref())
    }

    /// The four text-frame vertical justification buttons of the object Control panel: Top and
    /// Center on the first row, Bottom and Justify on the second.
    const VERTICAL_JUSTIFICATIONS: [(designcraft_doc::VerticalJustification, &str, &str); 4] = [
        (designcraft_doc::VerticalJustification::Top, "vjust-top", "Align Top"),
        (designcraft_doc::VerticalJustification::Center, "vjust-center", "Align Center"),
        (designcraft_doc::VerticalJustification::Bottom, "vjust-bottom", "Align Bottom"),
        (designcraft_doc::VerticalJustification::Justify, "vjust-justify", "Justify Vertically"),
    ];

    /// The Auto-Size choices of the object Control panel, by their `object.textFrameOptions` names.
    const AUTO_SIZES: [(designcraft_doc::AutoSize, &str, &str); 5] = [
        (designcraft_doc::AutoSize::Off, "off", "Off"),
        (designcraft_doc::AutoSize::HeightOnly, "heightOnly", "Height Only"),
        (designcraft_doc::AutoSize::WidthOnly, "widthOnly", "Width Only"),
        (designcraft_doc::AutoSize::HeightAndWidth, "heightAndWidth", "Height and Width"),
        (designcraft_doc::AutoSize::HeightAndWidthProportionally, "heightAndWidthProportionally", "Height and Width (Keep Proportions)"),
    ];

    /// One option of the selected non-path text frames: `None` when the selection is empty or
    /// includes any non-text item or type on a path, `Some(Some(v))` when every selected frame
    /// shares `v`, and `Some(None)` when selected text frames differ (mixed).
    fn selected_frame_option<T: PartialEq>(app: &DesignApp, of: impl Fn(&designcraft_doc::TextFrameOptions) -> T) -> Option<Option<T>> {
        let st = app.session.active()?;
        let (&first_id, rest) = st.selection.items.split_first()?;
        let value = |id: designcraft_doc::ItemId| st.doc.item(id)?.text_frame().filter(|tf| tf.options.path.is_none()).map(|tf| of(&tf.options));
        let first = value(first_id)?;
        let mut same = true;
        for &id in rest {
            if value(id)? != first {
                same = false;
            }
        }
        Some(same.then_some(first))
    }

    /// The object Control panel: reference point, X/Y/W/H, scale, rotation and shear, rotate and flip, fill, stroke
    /// and opacity, text wrap, corners, fitting, alignment, and a text frame's columns and gutter, vertical justification, inset and auto-size.
    pub(super) fn show(app: &mut DesignApp, ui: &mut Ui) {
        let language = app.ui.language.clone();
        let tr = |text: &str| crate::i18n::tr(&language, text).to_owned();
        let units = app.session.active().map_or(Unit::Picas, |d| d.doc.settings.horizontal_units);
        let info = panels::sel_info(app);
        let selected = info.is_some();
        let reference = app.ui.ref_point.min(8);
        let geometry = info.as_ref().map(|i| i.page_rect);
        let object_size = info.as_ref().map(|i| i.object_size);
        let anchors = panels::selected_anchor_points(app);
        let single_anchor = anchors.len() == 1;
        // One ruler guide selected: X (vertical guide) or Y (horizontal guide) is where it is.
        let guide = panels::guide_field(app);
        let object_target = kit::object_edit_target(app);
        let geometry_target = guide.map_or(object_target, |guide| kit::guide_edit_target(app, guide));
        group(ui, "reference", 26.0, |ui, rect| {
            let proxy = Rect::from_center_size(rect.center(), vec2(26.0, 26.0));
            if let Some(point) = properties::reference_point(ui, proxy, id("reference"), &language, reference) {
                app.ui.ref_point = point;
            }
        });
        group(ui, "dimensions", 236.0, |ui, rect| {
            let constrain = link(ui, rect, 216.0, "constrain_wh", &tr("Constrain proportions"));
            let (fx, fy) = ((reference % 3) as f64 / 2.0, (reference / 3) as f64 / 2.0);
            let values = geometry.map(|r| {
                let (w, h) = if single_anchor { object_size.unwrap_or((r.width(), r.height())) } else { (r.width(), r.height()) };
                [r.x0 + r.width() * fx, r.y0 + r.height() * fy, w, h]
            });
            let mut set = serde_json::Map::new();
            for (row, fields) in [[("X:", "x", 0), ("W:", "width", 2)], [("Y:", "y", 1), ("H:", "height", 3)]].into_iter().enumerate() {
                for (column, (label, key, index)) in fields.into_iter().enumerate() {
                    let x = column as f32 * 108.0;
                    cell(ui, rect, x, row, 14.0, true, |ui, at| kit::caption(ui, Some(at), label));
                    let on_guide = guide.filter(|g| g.row() == index);
                    let value = if guide.is_some() { on_guide.map(|g| g.value) } else { values.map(|v| v[index]) };
                    let enabled = (selected || on_guide.is_some()) && !(single_anchor && index >= 2);
                    let unit = on_guide.map_or(units, |g| g.unit);
                    let name = tr(label.trim_end_matches(':'));
                    let committed = cell(ui, rect, x + 15.0, row, 86.0, enabled, |ui, at| {
                        kit::length_field_for_target(ui, at, id(key), &name, Length { value, unit, range: None }, enabled, geometry_target).0
                    });
                    let Some(v) = committed else { continue };
                    if let Some(g) = on_guide {
                        let _ = app.run("guide.move", g.move_to(v));
                        continue;
                    }
                    set.insert(key.into(), json!(v));
                    if constrain
                        && column == 1
                        && let Some(old) = value.filter(|old| *old > 0.0)
                    {
                        let other = if key == "width" { ("height", 3) } else { ("width", 2) };
                        if let Some(values) = values {
                            set.insert(other.0.into(), json!(values[other.1] * v / old));
                        }
                    }
                }
            }
            if !set.is_empty() {
                set.insert("ref".into(), json!(reference));
                if anchors.is_empty() {
                    let _ = app.run("transform.set", Value::Object(set));
                } else {
                    let _ = properties::transform_anchors(app, &Value::Object(set));
                }
            }
        });
        separator(ui);
        let transform = if selected { app.session.execute("transform.info", &json!({})).ok() } else { None };
        let placement = app.session.active().is_some_and(|d| d.selection.content) && transform.as_ref().is_some_and(|v| v.get("content").is_some());
        let scale_quantity = if placement { Quantity::PlacementScale } else { Quantity::Percent };
        let get = |key: &str| transform.as_ref().and_then(|v| v.get(key)).and_then(Value::as_f64);
        group(ui, "transform", 214.0, |ui, rect| {
            let constrain = link(ui, rect, 102.0, "ctl_constrain_scale", &tr("Constrain proportions"));
            for (row, scale, angle, angle_icon) in [(0, "scaleX", "rotation", "tool-rotate"), (1, "scaleY", "shear", "tool-shear")] {
                let scale_label = tr(if row == 0 { "Scale X Percentage" } else { "Scale Y Percentage" });
                cell(ui, rect, 0.0, row, 16.0, selected, |ui, at| kit::icon(ui, at, "tool-scale", Some(scale_label.as_str()), selected));
                if let Some(v) = cell(ui, rect, 20.0, row, 78.0, selected, |ui, at| {
                    number(ui, at, scale, Number::new(&scale_label, get(scale), scale_quantity).enabled(selected).edit_target(object_target))
                }) {
                    let mut set = json!({scale: v, "ref": reference});
                    if constrain && let Some(old) = get(scale).filter(|v| v.abs() > 0.01) {
                        let other = if row == 0 { "scaleY" } else { "scaleX" };
                        if let Some(value) = get(other) {
                            set[other] = json!(value * v / old);
                        }
                    }
                    let _ = app.run("transform.set", set);
                }
                let angle_label = tr(if row == 0 { "Rotation Angle" } else { "Shear X Angle" });
                cell(ui, rect, 126.0, row, 16.0, selected, |ui, at| kit::icon(ui, at, angle_icon, Some(angle_label.as_str()), selected));
                if let Some(v) = cell(ui, rect, 146.0, row, 68.0, selected, |ui, at| {
                    number(ui, at, angle, Number::new(&angle_label, get(angle), Quantity::Degrees).enabled(selected).edit_target(object_target))
                }) {
                    let _ = app.run("transform.set", json!({angle: v, "ref": reference}));
                }
            }
        });
        separator(ui);
        group(ui, "rotate_flip", 44.0, |ui, rect| {
            for (row, angle, rotate, axis, flip) in
                [(0, 90, "tool-rotate", "horizontal", "flip-horizontal"), (1, -90, "rotate-clockwise", "vertical", "flip-vertical")]
            {
                let tip = tr(if row == 0 { "Rotate 90° Counterclockwise" } else { "Rotate 90° Clockwise" });
                if cell(ui, rect, 0.0, row, 20.0, selected, |ui, at| kit::icon_button(ui, at, id(rotate), rotate, &tip, false)) {
                    let _ = app.run("transform.rotate", json!({"angle": angle, "ref": reference}));
                }
                let tip = tr(if row == 0 { "Flip Horizontal" } else { "Flip Vertical" });
                if cell(ui, rect, 24.0, row, 20.0, selected, |ui, at| kit::icon_button(ui, at, id(flip), flip, &tip, false)) {
                    let _ = app.run("transform.flip", json!({"axis": axis, "ref": reference}));
                }
            }
        });
        separator(ui);
        group(ui, "appearance", 224.0, |ui, rect| {
            for (row, stroke) in [(0, false), (1, true)] {
                // The chips open with nothing selected too, as they always have.
                let current = info.as_ref().map(|i| if stroke { i.stroke.clone() } else { i.fill.clone() });
                let label = tr(if stroke { "Stroke" } else { "Fill" });
                let picked = cell(ui, rect, 0.0, row, 30.0, true, |ui, at| {
                    chip(app, ui, at, id(if stroke { "stroke" } else { "fill" }), stroke, current.as_deref(), &label)
                });
                if let Some(name) = picked {
                    let _ = app.run(if stroke { "object.stroke" } else { "object.fill" }, json!({"swatch": name}));
                }
            }
            let weight_label = tr("Stroke Weight");
            cell(ui, rect, 36.0, 0, 16.0, selected, |ui, at| kit::icon(ui, at, "panel-stroke", Some(weight_label.as_str()), selected));
            if let Some(v) = cell(ui, rect, 56.0, 0, 74.0, selected, |ui, at| {
                number(
                    ui,
                    at,
                    "stroke_weight",
                    Number::new(&weight_label, info.as_ref().map(|i| i.stroke_weight), Quantity::Points).range(0.0, 1000.0).enabled(selected),
                )
            }) {
                let _ = app.run("object.stroke", json!({"weight": v}));
            }
            let kind = info.as_ref().map_or("solid", |i| i.stroke_kind.as_str()).to_owned();
            cell(ui, rect, 36.0, 1, 94.0, selected, |ui, at| properties::stroke_type_select(app, ui, at, id("stroke_type"), &kind));
            let opacity_label = tr("Opacity");
            cell(ui, rect, 138.0, 0, 16.0, selected, |ui, at| kit::icon(ui, at, "opacity", Some(opacity_label.as_str()), selected));
            if let Some(v) = cell(ui, rect, 158.0, 0, 66.0, selected, |ui, at| {
                number(
                    ui,
                    at,
                    "opacity",
                    Number::new(&opacity_label, info.as_ref().map(|i| i.opacity * 100.0), Quantity::Percent).range(0.0, 100.0).enabled(selected),
                )
            }) {
                let _ = app.run("object.opacity", json!({"opacity": v / 100.0}));
            }
            let shadow = info.as_ref().is_some_and(|i| i.shadow);
            let effects = tr("Effects");
            let ran = cell(ui, rect, 138.0, 1, 20.0, selected, |ui, at| {
                let opener = IconButton::new(IconSpec::svg(crate::icons::id("fx")))
                    .id(id("effects"))
                    .label(effects.clone())
                    .tooltip(effects.clone())
                    .selected(shadow)
                    .glyphs(craft_ui_widgets::style::GlyphRole::Tool)
                    .show_at(ui, crate::icons::small_button_at(ui, at));
                let drop_shadow = tr("Drop Shadow");
                let rows = [vec![kit::MenuRow { key: (), label: &drop_shadow, checked: Some(shadow), enabled: true, shortcut: None }]];
                kit::menu(ui, id("effects_menu"), &effects, &opener, &rows)
            });
            if ran.is_some() {
                let _ = app.run("object.dropShadow", json!({}));
            }
        });
        separator(ui);
        group(ui, "wrap", 68.0, |ui, rect| {
            for (index, (icon, mode, tip)) in [
                ("wrap-none", "none", "No Text Wrap"),
                ("wrap-bbox", "boundingBox", "Wrap Around Bounding Box"),
                ("wrap-contour", "contour", "Wrap Around Object Shape"),
                ("wrap-jump", "jumpObject", "Jump Object"),
                ("wrap-next", "jumpToNextColumn", "Jump to Next Column"),
            ]
            .into_iter()
            .enumerate()
            {
                let on = info.as_ref().is_some_and(|i| i.wrap == mode);
                if cell(ui, rect, (index % 3) as f32 * 24.0, index / 3, 20.0, selected, |ui, at| {
                    kit::icon_button(ui, at, id(icon), icon, &tr(tip), on)
                }) {
                    let _ = app.run("object.textWrap", json!({"mode": mode}));
                }
            }
        });
        separator(ui);
        group(ui, "corners", 102.0, |ui, rect| {
            let (shape, size) = info.as_ref().map_or((CornerShape::None, 0.0), |i| i.corner);
            let corner_label = tr("Corner Size");
            cell(ui, rect, 0.0, 0, 16.0, selected, |ui, at| kit::icon(ui, at, "corner", Some(corner_label.as_str()), selected));
            let value = info.as_ref().map(|i| i.corner.1);
            if let Some(v) = cell(ui, rect, 22.0, 0, 80.0, selected, |ui, at| {
                kit::length_field_for_target(
                    ui,
                    at,
                    id("corner"),
                    &corner_label,
                    Length { value, unit: units, range: Some(0.0..=1000.0) },
                    selected,
                    object_target,
                )
                .0
            }) {
                let shape = if shape == CornerShape::None { CornerShape::Rounded } else { shape };
                let _ = app.run("object.cornerOptions", json!({"shape": shape, "size": v}));
            }
            cell(ui, rect, 0.0, 1, 102.0, selected, |ui, at| properties::corner_shape_select(app, ui, at, id("corner_shape"), shape, size));
        });
        separator(ui);
        group(ui, "fitting", 116.0, |ui, rect| {
            let graphic = info.as_ref().is_some_and(|i| i.is_graphic);
            for (index, (icon, mode, tip)) in [
                ("fit-fill", "fillProportionally", "Fill Frame Proportionally"),
                ("fit-prop", "fitProportionally", "Fit Content Proportionally"),
                ("fit-content", "fitContentToFrame", "Fit Content to Frame"),
                ("fit-frame", "fitFrameToContent", "Fit Frame to Content"),
                ("fit-center", "centerContent", "Center Content"),
            ]
            .into_iter()
            .enumerate()
            {
                if cell(ui, rect, index as f32 * 24.0, 0, 20.0, graphic, |ui, at| kit::icon_button(ui, at, id(icon), icon, &tr(tip), false)) {
                    let _ = app.run("object.fit", json!({"mode": mode}));
                }
            }
            // The displayed state intentionally follows the first selected graphic, not a new mixed-state policy.
            let mut auto = app
                .session
                .active()
                .and_then(|st| st.selection.items.first().and_then(|id| st.doc.item(*id)))
                .and_then(|it| it.graphic())
                .is_some_and(|g| g.auto_fit != designcraft_doc::Fitting::None);
            if cell(ui, rect, 0.0, 1, 116.0, graphic, |ui, _| super::auto_fit_checkbox(app, ui, &mut auto, &tr("Auto-Fit"))) {
                let _ = app.run("object.fittingOptions", json!({"autoFit": auto}));
            }
        });
        separator(ui);
        group(ui, "align", 68.0, |ui, rect| {
            for (index, (edge, icon, tip)) in [
                ("left", "objalign-left", "Align left edges"),
                ("hcenter", "objalign-hcenter", "Align horizontal centers"),
                ("right", "objalign-right", "Align right edges"),
                ("top", "objalign-top", "Align top edges"),
                ("vcenter", "objalign-vcenter", "Align vertical centers"),
                ("bottom", "objalign-bottom", "Align bottom edges"),
            ]
            .into_iter()
            .enumerate()
            {
                if cell(ui, rect, (index % 3) as f32 * 24.0, index / 3, 20.0, selected, |ui, at| {
                    kit::icon_button(ui, at, id(icon), icon, &tr(tip), false)
                }) {
                    let _ = app.run("object.align", json!({"edge": edge}));
                }
            }
        });
        if let Some(columns) = info.as_ref().and_then(|i| i.columns) {
            separator(ui);
            let columns_label = tr("Number of Columns");
            let gutter_label = tr("Gutter");
            // The gutter of the first selected text frame, as Columns shows its column count.
            let gutter = app
                .session
                .active()
                .and_then(|st| st.selection.items.iter().find_map(|id| st.doc.item(*id)?.text_frame().map(|tf| tf.options.gutter)));
            group(ui, "columns", 80.0, |ui, rect| {
                cell(ui, rect, 0.0, 0, 16.0, true, |ui, at| kit::icon_tip(ui, at, "text-columns", &columns_label, true));
                if let Some(v) = cell(ui, rect, 20.0, 0, 60.0, true, |ui, at| {
                    number(
                        ui,
                        at,
                        "columns",
                        Number::new(&columns_label, Some(columns as f64), Quantity::Plain { decimals: 0 })
                            .range(1.0, 40.0)
                            .step(1.0)
                            .edit_target(object_target),
                    )
                }) {
                    let _ = app.run("object.textFrameOptions", json!({"columns": v.max(1.0) as u64}));
                }
                cell(ui, rect, 0.0, 1, 16.0, true, |ui, at| kit::icon_tip(ui, at, "text-gutter", &gutter_label, true));
                if let Some(v) = cell(ui, rect, 20.0, 1, 60.0, true, |ui, at| {
                    number(
                        ui,
                        at,
                        "gutter",
                        Number::new(&gutter_label, gutter, Quantity::Length(units)).range(0.0, 1440.0).edit_target(object_target),
                    )
                }) {
                    let _ = app.run("object.textFrameOptions", json!({"gutter": v}));
                }
            });
        }
        if let Some(cur) = selected_frame_option(app, |o| o.vertical_justification) {
            separator(ui);
            let mut chosen = None;
            group(ui, "vertical_justification", 50.0, |ui, rect| {
                for (index, (vj, icon, tip)) in VERTICAL_JUSTIFICATIONS.into_iter().enumerate() {
                    if cell(ui, rect, (index % 2) as f32 * 26.0, index / 2, 24.0, true, |ui, at| {
                        kit::icon_toggle(ui, at, id(icon), icon, &tr(tip), cur == Some(vj))
                    }) {
                        chosen = Some(vj);
                    }
                }
            });
            if let Some(vj) = chosen
                && cur != Some(vj)
            {
                let _ = app.run("object.textFrameOptions", json!({"verticalJustification": vj}));
            }
        }
        // Inset Spacing and Auto-Size do not apply to type on a path.
        if let Some(inset) = selected_frame_option(app, |o| o.inset) {
            separator(ui);
            // One field for all four sides: it shows a value only when every side of every selected frame has it.
            let even = inset.filter(|i| i.iter().all(|v| (v - i[0]).abs() < 1e-9)).map(|i| i[0]);
            let auto_size = selected_frame_option(app, |o| o.auto_size).flatten();
            let inset_label = tr("Inset Spacing");
            let auto_size_label = tr("Auto-Sizing");
            let choices: Vec<(&'static str, String)> = AUTO_SIZES.iter().map(|&(_, name, label)| (name, tr(label))).collect();
            let held = AUTO_SIZES.iter().find(|(mode, ..)| Some(*mode) == auto_size).map(|&(_, name, _)| name);
            group(ui, "frame_inset", 146.0, |ui, rect| {
                cell(ui, rect, 0.0, 0, 16.0, true, |ui, at| kit::icon_tip(ui, at, "text-inset", &inset_label, true));
                if let Some(v) = cell(ui, rect, 20.0, 0, 76.0, true, |ui, at| {
                    number(ui, at, "inset", Number::new(&inset_label, even, Quantity::Length(units)).range(0.0, 15552.0).edit_target(object_target))
                }) {
                    let _ = app.run("object.textFrameOptions", json!({"inset": v}));
                }
                cell(ui, rect, 0.0, 1, 16.0, true, |ui, at| kit::icon_tip(ui, at, "text-autosize", &auto_size_label, true));
                let picked =
                    cell(ui, rect, 20.0, 1, 126.0, true, |ui, at| kit::choice(ui, Some(at), id("auto_size"), &auto_size_label, held, &choices, None));
                if let Some(name) = picked.filter(|name| Some(*name) != held) {
                    let _ = app.run("object.textFrameOptions", json!({"autoSize": name}));
                }
            });
        }
    }
}

#[cfg(test)]
mod auto_fit_workflow_tests {
    use super::{FIELD_H, HEIGHT, ROW_PITCH};
    use crate::DesignApp;
    use crate::panels;
    use crate::theme::Tokens;
    use craft_ui_widgets::runtime::inspect::{Element, Recorded, record};
    use designcraft_doc::{Document, Fitting, Item, ItemId};
    use egui::{Event, Key, Modifiers, PointerButton, Rect, UiBuilder, vec2};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use serde_json::json;
    use std::{collections::HashSet, sync::Arc};

    struct Rig {
        app: DesignApp,
        controls: Option<Arc<Recorded>>,
        enabled: bool,
        sizing: bool,
        canvas: bool,
        toolbar: Option<Rect>,
    }
    type Mark = (Arc<Document>, String, (usize, usize));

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
    fn key(h: &mut Harness<'_, Rig>, key: Key) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        }
    }
    fn pointer(h: &mut Harness<'_, Rig>, pos: egui::Pos2, pressed: bool) {
        event(h, Event::PointerMoved(pos));
        event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    fn click_at(h: &mut Harness<'_, Rig>, pos: egui::Pos2) {
        pointer(h, pos, true);
        pointer(h, pos, false);
        idle(h, 2);
    }
    fn harness(mut app: DesignApp) -> Harness<'static, Rig> {
        app.run("window.workspace", json!({"name":"Advanced"})).unwrap();
        assert!(app.ui.control_bar);
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(1800.0, 900.0)).build_ui_state(
            move |ui, state: &mut Rig| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &state.app.ui.language);
                    crate::theme::apply(ui.ctx(), &Tokens::for_brightness(state.app.ui.brightness));
                    ready = true;
                    return;
                }
                crate::canvas::begin_frame(ui.ctx());
                let builder = if state.sizing { UiBuilder::new().sizing_pass() } else { UiBuilder::new() };
                ui.scope_builder(builder, |ui| {
                    ui.add_enabled_ui(state.enabled, |ui| {
                        // The shipping parent, its top Panel, horizontal scroller and fixed cells all run.
                        let parent_id = ui.scope_id().with("control_bar");
                        state.controls =
                            record(ui, egui::Id::unique("object-auto-fit-workflow"), |ui| crate::chrome::control_bar(&mut state.app, ui)).1;
                        state.toolbar = egui::containers::panel::PanelState::load(ui.ctx(), parent_id).map(|panel| panel.outer_rect);
                        if state.canvas {
                            egui::CentralPanel::default().show(ui, |ui| crate::canvas::show(&mut state.app, ui));
                        }
                    });
                });
            },
            Rig { app, controls: None, enabled: true, sizing: false, canvas: false, toolbar: None },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 4);
        h
    }
    fn fixture() -> (DesignApp, [u64; 3]) {
        let mut session = designcraft_engine::Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
        let mut ids = Vec::new();
        for x in [100, 400, 700] {
            let id = session.execute("frame.create", &json!({"rect":[x,100,x+200,300]})).unwrap()["id"].as_u64().unwrap();
            session
                .execute("file.place", &json!({"base64":designcraft_engine::cmd::base64_encode(&png), "name":"auto-fit.png", "frame":id}))
                .unwrap();
            ids.push(id);
        }
        // Keep both real history stacks populated, so an idle draw cannot hide a stray edit.
        session.execute("frame.create", &json!({"rect":[20,400,40,420]})).unwrap();
        session.execute("edit.undo", &json!({})).unwrap();
        session.execute("selection.set", &json!({"ids":[ids[0]]})).unwrap();
        assert!(!session.active().unwrap().history.undo.is_empty());
        assert_eq!(session.active().unwrap().history.redo.len(), 1);
        (DesignApp::new_for_panel_tests(session, crate::Services::default()), ids.try_into().unwrap())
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
        assert_eq!(mark(h), *before, "document, identity, selection and both real history stacks remain unchanged");
    }
    fn item(h: &Harness<'_, Rig>, id: u64) -> Item {
        h.state().app.session.active().unwrap().doc.item(ItemId(id)).unwrap().clone()
    }
    fn checkbox(h: &Harness<'_, Rig>) -> Element {
        let controls = h.state().controls.as_ref().unwrap();
        let found: Vec<_> = controls
            .elements
            .iter()
            .filter(|e| e.component == "Checkbox" && e.part.is_none() && e.facts.as_ref().is_some_and(|f| f.name.as_deref() == Some("Auto-Fit")))
            .cloned()
            .collect();
        assert_eq!(found.len(), 1, "one actual installed SDK Auto-Fit Checkbox in the complete toolbar");
        let field = found.into_iter().next().unwrap();
        assert_eq!(field.facts.as_ref().unwrap().role, format!("{:?}", egui::accesskit::Role::CheckBox));
        field
    }
    fn checked(h: &Harness<'_, Rig>, expected: bool) {
        let node = h.get_by(|n| n.role() == egui::accesskit::Role::CheckBox && n.label().as_deref() == Some("Auto-Fit"));
        assert_eq!(node.accesskit_node().toggled(), Some(if expected { egui::accesskit::Toggled::True } else { egui::accesskit::Toggled::False }));
    }
    fn fitting_cell(h: &Harness<'_, Rig>) -> Rect {
        let group = h.ctx.read_response(egui::Id::unique(("object_control", "fitting"))).unwrap().rect;
        assert_eq!(group.size(), vec2(116.0, HEIGHT));
        let cell = Rect::from_min_size(group.min + vec2(0.0, ROW_PITCH), vec2(116.0, FIELD_H));
        assert_eq!(cell.height(), 21.0);
        let parent = h.state().toolbar.expect("the shipping top Panel persisted its actual outer rectangle");
        assert!((parent.height() - 59.0).abs() < 1e-6, "measure the shipping parent, not a test-owned substitute: {parent:?}");
        assert!(
            group.contains_rect(cell) && parent.contains_rect(group) && parent.contains_rect(cell),
            "actual second-row cell stays inside the unchanged parent toolbar: {cell:?}, {parent:?}"
        );
        cell
    }
    fn painted_label(h: &Harness<'_, Rig>) -> Rect {
        fn collect(shape: &egui::Shape, clip: Rect, labels: &mut Vec<(Rect, Rect)>) {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text == "Auto-Fit" => labels.push((t.visual_bounding_rect(), clip)),
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect(shape, clip, labels);
                    }
                }
                _ => {}
            }
        }
        let mut labels = Vec::new();
        for shape in &h.output().shapes {
            collect(&shape.shape, shape.clip_rect, &mut labels);
        }
        assert_eq!(labels.len(), 1, "measure the real full painted caption, not an assumed checkbox width");
        let (label, clip) = labels[0];
        assert!(label.is_finite() && label.width() > 0.0 && label.height() > 0.0);
        assert!(
            fitting_cell(h).expand(0.5).contains_rect(label) && clip.expand(0.5).contains_rect(label),
            "the complete caption is inside its real cell and paint clip, not merely a clipped taller row: {label:?}, {clip:?}"
        );
        label
    }
    fn native_geometry(h: &Harness<'_, Rig>) -> (Element, Rect) {
        let field = checkbox(h);
        let cell = fitting_cell(h);
        assert!(cell.expand(0.5).contains_rect(field.rect), "the real SDK control fits the original 21-point cell: {:?}", field.rect);
        let label = painted_label(h);
        let controls = h.state().controls.as_ref().unwrap();
        let hits: Vec<_> = controls.hits.iter().filter(|hit| hit.owner == field.id && hit.part.is_none()).collect();
        assert!(!hits.is_empty(), "the SDK registered its real pointer hit target");
        assert!(
            hits.iter().all(|hit| cell.expand(0.5).contains_rect(hit.rect)),
            "hit targets do not intrude into the fitting actions above or outside the cell"
        );
        assert!(hits.iter().any(|hit| hit.rect.contains(label.center())), "the visible caption is genuinely clickable");
        let node = h.get_by(|n| n.role() == egui::accesskit::Role::CheckBox && n.label().as_deref() == Some("Auto-Fit"));
        assert!(
            cell.expand(0.5).contains_rect(node.rect()) && field.rect.contains(node.rect().center()),
            "the SDK's named indicator AX node stays inside its real cell; the separate label claim is checked above"
        );
        (field, label)
    }
    fn tab_to_checkbox(h: &mut Harness<'_, Rig>) {
        let mut visited = HashSet::new();
        loop {
            if h.get_by(|n| n.role() == egui::accesskit::Role::CheckBox && n.label().as_deref() == Some("Auto-Fit")).is_focused() {
                assert_eq!(h.ctx.memory(|m| m.focused()), Some(checkbox(h).id));
                return;
            }
            assert!(visited.insert(h.ctx.memory(|m| m.focused())), "natural Tab traversal of the real toolbar reaches Auto-Fit");
            key(h, Key::Tab);
        }
    }
    fn journal_one(h: &Harness<'_, Rig>, start: usize, value: bool) {
        assert_eq!(&h.state().app.session.journal[start..], &[("object.fittingOptions".to_owned(), json!({"autoFit":value}))]);
    }
    fn click_auto_fit(h: &mut Harness<'_, Rig>) {
        let label = painted_label(h);
        click_at(h, label.center());
    }

    #[test]
    fn installed_auto_fit_enable_resize_move_disable_and_each_real_undo_redo() {
        let (app, ids) = fixture();
        let mut h = harness(app);
        let before = mark(&h);
        let untouched = [item(&h, ids[1]), item(&h, ids[2])];
        native_geometry(&h);
        checked(&h, false);
        let mut documents = vec![before.0.clone()];
        let start = h.state().app.session.journal.len();
        click_auto_fit(&mut h);
        journal_one(&h, start, true);
        checked(&h, true);
        assert_eq!(item(&h, ids[0]).graphic().unwrap().auto_fit, Fitting::FillProportionally);
        documents.push(mark(&h).0);

        // The real Selection-tool handle reaches transform.resize, which owns downstream refitting.
        // The unchanged W/H numeric path is transform.set and is deliberately not substituted for it.
        let (resized, graphic_xf) = resize_by_handle(&mut h, ids[0]);
        documents.push(resized);

        // A real content-move command establishes the moved picture that turning Auto-Fit off must preserve.
        h.state_mut().app.run("transform.move", json!({"dx":7.0,"dy":9.0,"content":true})).unwrap();
        idle(&mut h, 2);
        let moved = item(&h, ids[0]).graphic().unwrap().xf;
        assert_ne!(moved, graphic_xf);
        documents.push(mark(&h).0);
        // The resize focused the real Canvas, whose native Tab lock intentionally keeps Tab.
        // Re-enter a different real toolbar editor by pointer before testing toolbar traversal.
        assert_eq!(h.state().app.session.tool_id(), "selection");
        let canvas_owner = h.ctx.memory(|m| m.focused()).expect("the completed Canvas gesture owns focus");
        let canvas_response = h.ctx.read_response(canvas_owner).expect("the focused Canvas response remains live");
        assert!(
            canvas_response.rect.contains_rect(h.state().app.canvas_rect.unwrap()),
            "Canvas focus covers the real view, including its ruler margin"
        );
        let traversal_before = mark(&h);
        let traversal_start = h.state().app.session.journal.len();
        // The X field is named by its caption, as the framework names a field.
        let entry = h.get_by_role_and_label(egui::accesskit::Role::TextInput, "X").rect();
        assert!(h.state().toolbar.unwrap().contains_rect(entry), "the unique X editor is in the actual toolbar");
        click_at(&mut h, entry.center());
        assert!(h.get_by_role_and_label(egui::accesskit::Role::TextInput, "X").is_focused());
        assert!(h.ctx.text_edit_focused(), "ordinary pointer input entered the real numeric TextEdit");
        let entry_owner = h.ctx.memory(|m| m.focused()).expect("the toolbar editor owns actual focus");
        assert_ne!(entry_owner, canvas_owner);
        let entry_response = h.ctx.read_response(entry_owner).expect("the focused toolbar editor response is live");
        // One field, its two nodes nested: the AX text input and the focused editor's response lie one inside the other,
        // whichever the framework names (the field's box or its text part).
        assert!(
            entry_response.rect.expand(0.5).contains_rect(entry) || entry.expand(0.5).contains_rect(entry_response.rect),
            "AX focus and egui focus identify the same X field: {entry:?} and {:?}",
            entry_response.rect
        );
        unchanged(&h, &traversal_before);
        assert_eq!(h.state().app.session.journal.len(), traversal_start, "toolbar entry alone submits no command");
        tab_to_checkbox(&mut h);
        unchanged(&h, &traversal_before);
        assert_eq!(h.state().app.session.journal.len(), traversal_start, "natural toolbar traversal submits no command");
        let start = h.state().app.session.journal.len();
        key(&mut h, Key::Space);
        idle(&mut h, 2);
        journal_one(&h, start, false);
        checked(&h, false);
        assert_eq!(item(&h, ids[0]).graphic().unwrap().xf, moved, "disable alone must not recenter or refit moved content");
        assert_eq!(item(&h, ids[0]).graphic().unwrap().auto_fit, Fitting::None);
        documents.push(mark(&h).0);
        assert_eq!(mark(&h).2, (before.2.0 + 4, 0), "enable, resize, move and disable are four independent real edits");
        assert_eq!([item(&h, ids[1]), item(&h, ids[2])], untouched);
        for i in (0..4).rev() {
            h.state_mut().app.run("edit.undo", json!({})).unwrap();
            idle(&mut h, 2);
            assert_eq!(mark(&h).0, documents[i], "one real Undo restores precisely operation {i}'s preimage");
            assert_eq!(mark(&h).2, (before.2.0 + i, 4 - i));
        }
        for (i, document) in documents.iter().enumerate().skip(1).take(4) {
            h.state_mut().app.run("edit.redo", json!({})).unwrap();
            idle(&mut h, 2);
            assert_eq!(mark(&h).0, *document);
            assert_eq!(mark(&h).2, (before.2.0 + i, 4 - i));
        }
        assert_eq!([item(&h, ids[1]), item(&h, ids[2])], untouched);
    }

    /// The real Selection-tool handle resizes the frame at `id` by 80 points: one committed `transform.resize`,
    /// which refits the graphic downstream. The document mark after it, and the graphic's transform.
    fn resize_by_handle(h: &mut Harness<'_, Rig>, id: u64) -> (std::sync::Arc<designcraft_doc::Document>, designcraft_geom::Affine) {
        h.state_mut().canvas = true;
        idle(h, 3);
        let frame_before = item(h, id).bounds();
        let content_before_resize = item(h, id).graphic().unwrap().xf;
        let st = h.state().app.session.active().unwrap();
        let layout = h.state().app.session.layout();
        let (spread_to_canvas, _) = crate::canvas::item_canvas_xf(&st.doc, &layout, ItemId(id)).unwrap();
        let xf = crate::canvas::Xf::new(h.state().app.canvas_rect.unwrap(), h.state().app.view().unwrap());
        let from = xf.to_screen(spread_to_canvas * designcraft_geom::Point::new(frame_before.x1, frame_before.center().y));
        let to = from + vec2(80.0 * xf.zoom as f32, 0.0);
        assert!(h.state().app.canvas_rect.unwrap().contains(from) && h.state().app.canvas_rect.unwrap().contains(to));
        let start = h.state().app.session.journal.len();
        pointer(h, from, true);
        for fraction in [0.25, 0.5, 0.75, 1.0] {
            event(h, Event::PointerMoved(from + (to - from) * fraction));
        }
        pointer(h, to, false);
        idle(h, 3);
        let frame_after = item(h, id).bounds();
        assert!(
            (frame_after.width() - frame_before.width() - 80.0).abs() < 1e-3,
            "the actual frame handle resizes, rather than moving or scaling its content: {frame_before:?} -> {frame_after:?}"
        );
        assert!((frame_after.height() - frame_before.height()).abs() < 1e-6);
        let commands = &h.state().app.session.journal[start..];
        assert_eq!(commands.len(), 1, "one committed command from the genuine multi-pass handle gesture");
        assert_eq!(
            commands[0],
            (
                "transform.resize".to_owned(),
                json!({
                    "from":[frame_before.x0,frame_before.y0,frame_before.x1,frame_before.y1],
                    "to":[frame_after.x0,frame_after.y0,frame_after.x1,frame_after.y1], "content":false,"distribute":false
                })
            )
        );
        let resized = item(h, id);
        let graphic = resized.graphic().unwrap();
        assert_eq!(
            graphic.xf,
            graphic.fitted(resized.inner_bounds(), graphic.auto_fit).unwrap(),
            "the real frame resize refits the graphic downstream"
        );
        assert_ne!(graphic.xf, content_before_resize, "proves a changed graphic transform, not just the Auto-Fit flag");
        (mark(h).0, graphic.xf)
    }

    #[test]
    fn installed_auto_fit_real_parent_geometry_idle_label_and_hit_bounds() {
        let (app, _) = fixture();
        let mut h = harness(app);
        let before = mark(&h);
        let status = h.state().app.ui.status.clone();
        let start = h.state().app.session.journal.len();
        let old = native_geometry(&h).0.id;
        idle(&mut h, 8);
        assert_eq!(native_geometry(&h).0.id, old);
        unchanged(&h, &before);
        assert_eq!(h.state().app.ui.status, status);
        assert_eq!(h.state().app.session.journal.len(), start);
    }

    #[test]
    fn installed_auto_fit_keeps_first_selected_display_and_exact_selected_graphic_targets() {
        let (mut app, ids) = fixture();
        app.run("object.fittingOptions", json!({"ids":[ids[1]],"autoFit":true,"fitting":"fitProportionally"})).unwrap();
        app.run("selection.set", json!({"ids":[ids[0],ids[1]]})).unwrap();
        let mut h = harness(app);
        checked(&h, false); // Not mixed: the original first-selected-graphic policy.
        let untouched = item(&h, ids[2]);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        click_auto_fit(&mut h);
        journal_one(&h, start, true);
        assert_eq!(item(&h, ids[0]).graphic().unwrap().auto_fit, Fitting::FillProportionally);
        assert_eq!(item(&h, ids[1]).graphic().unwrap().auto_fit, Fitting::FitProportionally, "keep an existing fitting mode");
        assert_eq!(item(&h, ids[2]), untouched);
        assert_eq!(mark(&h).2, (before.2.0 + 1, 0));
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 2);
        assert_eq!(mark(&h).0, before.0);
        h.state_mut().app.run("selection.set", json!({"ids":[ids[1],ids[0]]})).unwrap();
        idle(&mut h, 2);
        checked(&h, true);
    }

    #[test]
    fn installed_auto_fit_natural_space_submits_once_and_enter_never() {
        let (app, ids) = fixture();
        let mut h = harness(app);
        for value in [true, false] {
            tab_to_checkbox(&mut h);
            let before = mark(&h);
            let start = h.state().app.session.journal.len();
            key(&mut h, Key::Enter);
            idle(&mut h, 4);
            unchanged(&h, &before);
            assert_eq!(h.state().app.session.journal.len(), start);
            key(&mut h, Key::Space);
            idle(&mut h, 4);
            journal_one(&h, start, value);
            checked(&h, value);
            assert_eq!(mark(&h).2, (before.2.0 + 1, 0));
            assert_eq!(item(&h, ids[0]).graphic().unwrap().auto_fit != Fitting::None, value);
        }
    }

    #[test]
    fn installed_auto_fit_held_pointer_retires_on_selection_expansion_reorder_and_replacement() {
        let (app, ids) = fixture();
        let mut h = harness(app);
        for selected in [vec![ids[0], ids[1]], vec![ids[1], ids[0]], vec![ids[2]]] {
            let (old, label) = native_geometry(&h);
            let start = h.state().app.session.journal.len();
            pointer(&mut h, label.center(), true);
            assert_eq!(h.state().app.session.journal.len(), start, "activation waits for the release");
            h.state_mut().app.run("selection.set", json!({"ids":selected})).unwrap();
            idle(&mut h, 2);
            let before = mark(&h);
            let start = h.state().app.session.journal.len();
            assert_ne!(checkbox(&h).id, old.id);
            pointer(&mut h, label.center(), false);
            idle(&mut h, 2);
            unchanged(&h, &before);
            assert_eq!(h.state().app.session.journal.len(), start);
        }
        let start = h.state().app.session.journal.len();
        click_auto_fit(&mut h);
        journal_one(&h, start, true);
        assert_eq!(item(&h, ids[2]).graphic().unwrap().auto_fit, Fitting::FillProportionally);
        assert_eq!(item(&h, ids[0]).graphic().unwrap().auto_fit, Fitting::None);
    }

    #[test]
    fn installed_auto_fit_held_pointer_cannot_cross_documents_reusing_item_ids() {
        let (app, ids) = fixture();
        let mut h = harness(app);
        let original = mark(&h);
        let (old, label) = native_geometry(&h);
        pointer(&mut h, label.center(), true);
        h.state_mut().app.run("file.new", json!({})).unwrap();
        let other = h.state_mut().app.run("frame.create", json!({"rect":[100,100,300,300]})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(other, ids[0], "real new documents reuse document-local IDs");
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
        h.state_mut().app.run("file.place", json!({"base64":designcraft_engine::cmd::base64_encode(&png),"name":"other.png","frame":other})).unwrap();
        idle(&mut h, 2);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        assert_ne!(checkbox(&h).id, old.id);
        pointer(&mut h, label.center(), false);
        idle(&mut h, 2);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        h.state_mut().app.session.execute("file.close", &json!({})).unwrap();
        idle(&mut h, 2);
        unchanged(&h, &original);
        let start = h.state().app.session.journal.len();
        click_auto_fit(&mut h);
        journal_one(&h, start, true);
    }

    #[test]
    fn installed_auto_fit_held_pointer_cannot_cross_revert_with_same_uid_and_item_ids() {
        let (mut app, ids) = fixture();
        let dir = tempfile::tempdir().unwrap();
        app.run("file.saveAs", json!({"path":dir.path().join("AutoFit.designcraft")})).unwrap();
        app.run("transform.move", json!({"dx":7.0,"dy":9.0,"content":true})).unwrap();
        let mut h = harness(app);
        let uid = h.state().app.session.active().unwrap().uid;
        let epoch = h.state().app.session.active().unwrap().identity_epoch;
        let (old, label) = native_geometry(&h);
        pointer(&mut h, label.center(), true);
        h.state_mut().app.session.execute("file.revert", &json!({})).unwrap();
        h.state_mut().app.run("selection.set", json!({"ids":[ids[0]]})).unwrap();
        idle(&mut h, 2);
        assert_eq!(h.state().app.session.active().unwrap().uid, uid);
        assert_ne!(h.state().app.session.active().unwrap().identity_epoch, epoch);
        assert_ne!(checkbox(&h).id, old.id, "the new incarnation must not inherit a held activation merely because uid/items match");
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        pointer(&mut h, label.center(), false);
        idle(&mut h, 2);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        click_auto_fit(&mut h);
        journal_one(&h, start, true);
    }

    #[test]
    fn installed_auto_fit_disabled_empty_non_graphic_and_no_document_never_submit() {
        let (mut app, _) = fixture();
        let text = app.run("frame.create", json!({"rect":[100,400,200,500],"content":"text","text":"Body"})).unwrap()["id"].as_u64().unwrap();
        let mut h = harness(app);
        for selected in [vec![], vec![text]] {
            h.state_mut().app.run("selection.set", json!({"ids":selected})).unwrap();
            idle(&mut h, 2);
            assert!(!panels::sel_info(&h.state().app).is_some_and(|info| info.is_graphic));
            assert!(checkbox(&h).facts.unwrap().disabled);
            let label = painted_label(&h);
            let before = mark(&h);
            let start = h.state().app.session.journal.len();
            click_at(&mut h, label.center());
            idle(&mut h, 4);
            unchanged(&h, &before);
            assert_eq!(h.state().app.session.journal.len(), start);
        }
        let app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        let mut empty = harness(app);
        assert!(checkbox(&empty).facts.unwrap().disabled);
        let label = painted_label(&empty);
        let start = empty.state().app.session.journal.len();
        click_at(&mut empty, label.center());
        key(&mut empty, Key::Tab);
        key(&mut empty, Key::Space);
        key(&mut empty, Key::Enter);
        assert!(empty.state().app.session.active().is_none());
        assert_eq!(empty.state().app.session.journal.len(), start);
    }

    #[test]
    fn installed_auto_fit_disabled_or_sizing_parent_cannot_commit_then_recovers() {
        let (app, _) = fixture();
        let mut h = harness(app);
        for sizing in [false, true] {
            let label = painted_label(&h);
            pointer(&mut h, label.center(), true);
            h.state_mut().enabled = sizing;
            h.state_mut().sizing = sizing;
            idle(&mut h, 2);
            let before = mark(&h);
            let start = h.state().app.session.journal.len();
            pointer(&mut h, label.center(), false);
            idle(&mut h, 2);
            unchanged(&h, &before);
            assert_eq!(h.state().app.session.journal.len(), start);
            h.state_mut().enabled = true;
            h.state_mut().sizing = false;
            idle(&mut h, 3);
        }
        let start = h.state().app.session.journal.len();
        click_auto_fit(&mut h);
        journal_one(&h, start, true);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod successor_tests;
