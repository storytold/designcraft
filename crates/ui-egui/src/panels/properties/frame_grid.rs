//! Properties › Frame Grid: the grid of the selected frame grid (or of the one that shows the caret), as InDesign's
//! Properties panel has it. Grid Format Attributes (font, style, size), Alignment Options (line, grid and character
//! alignment) and Lines and Columns (characters per line, lines, columns, gutter). Every control runs
//! `object.frameGridOptions`; text in the grid's format follows the grid.

use egui::Ui;
use serde_json::{Map, Value, json};

use super::{DesignApp, FIELD_H, block, divider, full_width, section, sub, text_frame_target, units};
use crate::dialogs::{GRID_ALIGNMENTS, line_alignments};
use crate::framework_transform::{Number, Quantity, caption, choice, font_style_select, icon_number, number_field};

/// The width of the captions before the alignment selects and the count fields.
const CAPTION_W: f32 = 84.0;

/// The frame grid the panel is about, as `object.frameGridInfo` gives it: the selected text frame's, or the one that
/// shows the caret. `None` when that frame is not a frame grid.
pub(super) fn target(app: &mut DesignApp) -> Option<Value> {
    let (frame, _, _) = text_frame_target(app)?;
    app.session.execute("object.frameGridInfo", &json!({"ids": [frame.0]})).ok()?.get("grids")?.get(0).cloned()
}

fn cid(ui: &Ui, key: &str) -> egui::Id {
    ui.scope_id().with(("properties-frame-grid", key))
}

/// Sets `key` of the grid of frame `frame`.
fn set(app: &mut DesignApp, frame: u64, key: &str, value: Value) {
    let mut p = Map::new();
    p.insert("ids".into(), json!([frame]));
    p.insert(key.into(), value);
    if let Err(e) = app.run("object.frameGridOptions", Value::Object(p)) {
        app.status(e);
    }
}

/// The three sections, each under its title, with the divider after them.
pub(super) fn sections(app: &mut DesignApp, ui: &mut Ui, info: &Value) {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    let frame = info["id"].as_u64().unwrap_or_default();
    let grid = &info["grid"];
    let vertical = info["vertical"].as_bool().unwrap_or(false);

    section(ui, &tr("Grid Attributes"), true);
    let full = full_width(ui);
    let b = block(ui, FIELD_H);
    let english = app.session.prefs.show_font_names_in_english;
    // A grid that names no font leaves the text's font as it is: [None], as in Frame Grid Options.
    let mut families = vec![(String::new(), tr("[None]"))];
    families.extend(crate::panels::font_menu(app).iter().map(|f| (f.family.clone(), f.label(english).to_string())));
    let family = grid["font"].as_str().map(str::to_owned);
    // A font that is not installed shows by its name.
    let held = family.clone().filter(|f| families.iter().any(|(name, _)| name == f)).or_else(|| family.is_none().then(String::new));
    if let Some(picked) = choice(ui, Some(sub(b, 0.0, 0.0, full, FIELD_H)), cid(ui, "font"), &tr("Font"), held, &families, family.as_deref()) {
        set(app, frame, "font", if picked.is_empty() { Value::Null } else { json!(picked) });
    }
    ui.add_space(4.0);
    let b = block(ui, FIELD_H);
    let style = grid["fontStyle"].as_str().unwrap_or_default();
    if let Some(family) = &family
        && let Some(picked) = font_style_select(app, ui, Some(sub(b, 0.0, 0.0, 104.0, FIELD_H)), cid(ui, "style"), family, style)
    {
        set(app, frame, "fontStyle", json!(picked));
    }
    let label = tr("Font Size");
    let n = Number::new(&label, grid["size"].as_f64(), Quantity::Points).range(0.1, 1296.0);
    if let Some(Some(v)) = icon_number(ui, sub(b, 114.0, 1.0, 19.0, 19.0), sub(b, 138.0, 0.0, 78.0, FIELD_H), cid(ui, "size"), "font-size", n) {
        set(app, frame, "size", json!(v));
    }
    divider(ui);

    section(ui, &tr("Alignment Options"), true);
    let lines = line_alignments(vertical);
    // A character is always somewhere in its cell: no None.
    let in_cell = GRID_ALIGNMENTS.get(1..).unwrap_or_default();
    let rows: [(&str, &str, &[(&str, &str)]); 3] = [
        ("lineAlignment", "Line Alignment", &lines),
        ("gridAlignment", "Grid Alignment", GRID_ALIGNMENTS),
        ("characterAlignment", "Character Alignment", in_cell),
    ];
    for (k, (key, name, options)) in rows.into_iter().enumerate() {
        if k > 0 {
            ui.add_space(4.0);
        }
        let b = block(ui, FIELD_H);
        let label = tr(name);
        caption(ui, Some(sub(b, 0.0, 0.0, CAPTION_W, FIELD_H)), &label);
        let choices: Vec<(String, String)> = options.iter().map(|(value, shown)| ((*value).to_owned(), tr(shown))).collect();
        // A grid without grid alignment shows None.
        let current = grid[key].as_str().unwrap_or("none").to_owned();
        let at = sub(b, CAPTION_W + 4.0, 0.0, (full - CAPTION_W - 4.0).max(60.0), FIELD_H);
        if let Some(picked) = choice(ui, Some(at), cid(ui, key), &label, Some(current), &choices, None) {
            set(app, frame, key, json!(picked));
        }
    }
    divider(ui);

    section(ui, &tr("Lines and Columns"), true);
    // A frame that is not a rectangle has no whole cells to count.
    for (k, (key, name)) in [("chars", "Characters per Line"), ("lines", "Number of Lines")].into_iter().enumerate() {
        let Some(count) = info[key].as_f64() else { continue };
        if k > 0 {
            ui.add_space(4.0);
        }
        let b = block(ui, FIELD_H);
        let label = tr(name);
        caption(ui, Some(sub(b, 0.0, 0.0, CAPTION_W, FIELD_H)), &label);
        let n = Number::new(&label, Some(count), Quantity::Plain { decimals: 0 }).range(1.0, 10_000.0);
        if let Some(Some(v)) = number_field(ui, Some(sub(b, CAPTION_W + 4.0, 0.0, 64.0, FIELD_H)), cid(ui, key), n) {
            set(app, frame, key, json!(v.round().max(1.0) as u64));
        }
    }
    ui.add_space(4.0);
    let b = block(ui, FIELD_H);
    let label = tr("Number of Columns");
    let n = Number::new(&label, info["columns"].as_f64().or(Some(1.0)), Quantity::Plain { decimals: 0 }).range(1.0, 40.0);
    if let Some(Some(v)) = icon_number(ui, sub(b, 0.0, 1.0, 19.0, 19.0), sub(b, 22.0, 0.0, 54.0, FIELD_H), cid(ui, "columns"), "text-columns", n) {
        set(app, frame, "columns", json!(v.round().max(1.0) as u64));
    }
    let label = tr("Gutter");
    let n = Number::new(&label, info["gutter"].as_f64().or(Some(0.0)), Quantity::Length(units(app))).range(0.0, 1440.0);
    if let Some(Some(v)) = icon_number(ui, sub(b, 83.0, 1.0, 19.0, 19.0), sub(b, 105.0, 0.0, 76.0, FIELD_H), cid(ui, "gutter"), "text-gutter", n) {
        set(app, frame, "gutter", json!(v));
    }
    divider(ui);
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod tests {
    use super::super::framework_test_kit as kit;
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;
    use serde_json::json;

    /// A selected frame grid with `vertical` text; its id.
    fn frame_grid(app: &mut crate::DesignApp, vertical: bool) -> u64 {
        let p = json!({"rect": [72, 72, 300, 300], "content": "text", "caret": false, "vertical": vertical, "grid": {"size": 10, "lineAki": 6}});
        app.run("frame.create", p).expect("a frame grid")["id"].as_u64().expect("an id")
    }

    fn info(h: &mut kit::Window) -> serde_json::Value {
        h.state_mut().session.execute("object.frameGridInfo", &json!({})).expect("the info")["grids"][0].clone()
    }

    /// A selected frame grid is named Frame Grid and shows its grid where a text frame shows its columns and insets:
    /// a picked alignment and a typed count each set the grid in one command.
    #[test]
    fn a_frame_grid_shows_its_grid_and_sets_it() {
        let mut app = kit::document();
        frame_grid(&mut app, false);
        let mut h = kit::open(app, crate::panels::properties::show);
        // The grid's fields stand where a text frame's insets do.
        assert!(kit::has(&h, Role::ComboBox, "Line Alignment") && !kit::has(&h, Role::SpinButton, "Top"));
        // A grid that names no font says so.
        assert!(h.query_all_by(|n| n.role() == Role::ComboBox && n.value().as_deref() == Some("[None]")).next().is_some());
        // Lines of horizontal text go left and right.
        kit::pick(&mut h, "Line Alignment", "Right Justify");
        assert_eq!(info(&mut h)["grid"]["lineAlignment"], "rightOrBottomJustify");
        kit::pick(&mut h, "Grid Alignment", "ICF Bottom");
        assert_eq!(info(&mut h)["grid"]["gridAlignment"], "icfBottom");
        kit::type_into(&mut h, "Characters per Line", "12");
        kit::type_into(&mut h, "Number of Lines", "4");
        let i = info(&mut h);
        assert_eq!((i["chars"].as_u64(), i["lines"].as_u64()), (Some(12), Some(4)));
        assert_eq!(i["size"], json!([120.0, 58.0]), "12 cells of 10 pt, 4 rows of 10 pt with 6 pt between them");
        assert_eq!(kit::journal(&h, "object.frameGridOptions").len(), 4, "one command for each");
    }

    /// Lines of vertical text go to the top and bottom.
    #[test]
    fn a_vertical_frame_grid_aligns_its_lines_to_the_top_and_bottom() {
        let mut app = kit::document();
        frame_grid(&mut app, true);
        let mut h = kit::open(app, crate::panels::properties::show);
        assert!(h.query_all_by(|n| n.role() == Role::ComboBox && n.value().as_deref() == Some("Top Justify")).next().is_some(), "the default");
        kit::pick(&mut h, "Line Alignment", "Bottom Align");
        assert_eq!(info(&mut h)["grid"]["lineAlignment"], "rightOrBottomAlign");
    }
}
