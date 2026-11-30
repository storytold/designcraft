//! Object › Frame Grid Options: the grid of the selected frame grid's story and the frame's cells (Text Frame Options
//! on a frame grid opens it too, as in InDesign). Grid Attributes (font and style, size, the two scales, the aki between
//! characters and between lines with the pitch each gives), Alignment Options (the lines, the grid and the characters)
//! and Lines and Columns (characters per line, lines, columns and gutter, with the frame size they make).

use craft_ui_panels::sections::GroupBox;
use craft_ui_widgets::contract::{Props as _, Show as _, ShowContainer as _};
use craft_ui_widgets::display::{Shade, Text};
use craft_ui_widgets::form::FieldGroup;
use craft_ui_widgets::layout_components::Stack;
use designcraft_doc::FrameGrid;
use egui::Ui;
use serde_json::{Map, Value, json};

use super::Dialog;
use super::frame_forms::{captioned, field, select, text_chars};
use super::framework::Form;
use crate::DesignApp;
use crate::i18n::tr;

/// Object › Frame Grid Options.
pub(crate) const FORM: Form = Form::new(form).width(440.0);

/// The line alignments of a grid (`FrameGrid::line_alignment`) in InDesign's order, named by the direction of the text:
/// lines of horizontal text go to the left and right, lines of vertical text to the top and bottom.
pub(crate) fn line_alignments(vertical: bool) -> [(&'static str, &'static str); 7] {
    let (start, end, start_justify, end_justify) = if vertical {
        ("Top Align", "Bottom Align", "Top Justify", "Bottom Justify")
    } else {
        ("Left Align", "Right Align", "Left Justify", "Right Justify")
    };
    [
        ("leftOrTopAlign", start),
        ("centerAlign", "Center Align"),
        ("rightOrBottomAlign", end),
        ("leftOrTopJustify", start_justify),
        ("centerJustify", "Center Justify"),
        ("rightOrBottomJustify", end_justify),
        ("fullJustify", "Full Justify"),
    ]
}

/// Where a line sits in its row (`none`: the lines aren't aligned to the grid).
pub(crate) const GRID_ALIGNMENTS: &[(&str, &str)] = &[
    ("none", "None"),
    ("baseline", "Roman Baseline"),
    ("emTop", "Em Box Top"),
    ("emCenter", "Em Box Center"),
    ("emBottom", "Em Box Bottom"),
    ("icfTop", "ICF Top"),
    ("icfBottom", "ICF Bottom"),
];

/// The characters a number field asks room for: a size with its unit (`9.213 pt`).
const NUMBER_CHARS: u16 = 10;

/// Opens the dialog on the selected frame grid, or the one that shows the caret; says so when there is none.
pub fn open_frame_grid_options(app: &mut DesignApp) {
    let frame = designcraft_engine::cmd::text_frame_options_frames(&app.session).first().copied();
    let info = frame.and_then(|id| app.session.execute("object.frameGridInfo", &json!({"ids": [id.0]})).ok());
    let Some(info) = info.as_ref().and_then(|v| v["grids"].get(0)) else {
        app.status(tr(&app.ui.language, "Select a frame grid").to_owned());
        return;
    };
    app.ui.dialog = Some(Dialog::new("frameGridOptions", fields(info)));
}

/// A length in points as the fields show it.
fn points(x: f64) -> String {
    format!("{} pt", (x * 1000.0).round() / 1000.0)
}

/// The dialog's fields from a frame grid as `object.frameGridInfo` gives it.
fn fields(info: &Value) -> Value {
    let grid = &info["grid"];
    let pt = |k: &str| grid[k].as_f64().map_or(String::new(), points);
    let pct = |k: &str| grid[k].as_f64().map_or_else(|| "100".to_owned(), |x| format!("{}", (x * 1000.0).round() / 10.0));
    let s = |k: &str| grid[k].as_str().unwrap_or_default().to_owned();
    let count = |k: &str| info[k].as_u64().map_or(String::new(), |n| n.to_string());
    json!({
        "frame": info["id"], "vertical": info["vertical"].as_bool().unwrap_or(false),
        "font": s("font"), "fontStyle": s("fontStyle"), "size": pt("size"), "vScale": pct("vScale"), "hScale": pct("hScale"),
        "charAki": pt("charAki"), "lineAki": pt("lineAki"), "lineAlignment": s("lineAlignment"),
        "gridAlignment": grid["gridAlignment"].as_str().unwrap_or("none"), "characterAlignment": s("characterAlignment"),
        "chars": count("chars"), "lines": count("lines"), "columns": count("columns"),
        "gutter": info["gutter"].as_f64().map_or(String::new(), points),
    })
}

/// The grid the draft's numbers make, for the pitches and the frame size the dialog shows: a field that is no number
/// keeps the default's value.
fn drafted(d: &Dialog) -> FrameGrid {
    let base = FrameGrid::default();
    let scale = |k: &str, or: f64| d.n(k).filter(|v| v.is_finite()).map_or(or, |v| v / 100.0);
    let pt = |k: &str, or: f64| d.pt(k).filter(|v| v.is_finite()).unwrap_or(or);
    FrameGrid {
        size: pt("size", base.size),
        h_scale: scale("hScale", base.h_scale),
        v_scale: scale("vScale", base.v_scale),
        char_aki: pt("charAki", base.char_aki),
        line_aki: pt("lineAki", base.line_aki),
        ..base
    }
    .sanitized()
}

/// A whole number of the draft from 1 up, or `None`.
fn count(d: &Dialog, key: &str) -> Option<u32> {
    d.n(key)
        .filter(|v| v.is_finite() && v.fract() == 0.0 && *v >= 1.0 && *v <= f64::from(designcraft_doc::framegrid::MAX_GRID_COUNT))
        .map(|v| v as u32)
}

/// The frame the draft's cells make, width then height, when its counts read.
fn frame_size(d: &Dialog) -> Option<(f64, f64)> {
    let (g, vertical) = (drafted(d), d.b("vertical"));
    let (chars, lines, columns) = (count(d, "chars")?, count(d, "lines")?, count(d, "columns")?);
    let gutter = d.pt("gutter").filter(|v| v.is_finite() && *v >= 0.0)?;
    let (cells, rows) = g.extent(chars, lines, vertical);
    let along = f64::from(columns) * cells + f64::from(columns - 1) * gutter;
    Some(if vertical { (rows, along) } else { (along, rows) })
}

fn form(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| tr(&lang, s).to_owned();
    let vertical = d.b("vertical");
    let english = app.session.prefs.show_font_names_in_english;
    // A grid that names no font leaves the text's font as it is.
    let mut families = vec![(String::new(), tr("[None]"))];
    families.extend(crate::panels::font_menu(app).iter().map(|f| (f.family.clone(), f.label(english).to_string())));
    let family = d.s("font");
    let mut styles = vec![(String::new(), tr("[None]"))];
    if !family.is_empty() {
        styles.extend(crate::panels::fonts(app).styles(&family).into_iter().map(|s| (s.clone(), s)));
    }
    Stack::new().id_salt("frame_grid_form").fill_width().show(ui, |ui, _| {
        let title = tr("Grid Attributes");
        GroupBox::new(title.clone(), None).id_salt("frame_grid_attributes").show(ui, |ui, _| {
            FieldGroup::new(title.clone()).id_salt("frame_grid_attribute_fields").show(ui, |ui, _| {
                let label = tr("Font:");
                field(ui, &label, "font", |ui| select(ui, d, "font", &label, &families, true));
                let label = tr("Font Style:");
                field(ui, &label, "fontStyle", |ui| select(ui, d, "fontStyle", &label, &styles, !family.is_empty()));
                for (key, label) in
                    [("size", "Size:"), ("vScale", "Vertical:"), ("hScale", "Horizontal:"), ("charAki", "Character Aki:"), ("lineAki", "Line Aki:")]
                {
                    let label = tr(label);
                    field(ui, &label, key, |ui| {
                        text_chars(ui, d, key, &label, true, NUMBER_CHARS);
                    });
                }
            });
            // What the aki make with the cell: the advance of a character and of a line.
            let g = drafted(d);
            let pitches = format!(
                "{} {}   {} {}",
                tr("Character Pitch:"),
                points(g.cell(vertical).0 + g.char_aki),
                tr("Line Pitch:"),
                points(g.row_pitch(vertical))
            );
            Text::new(pitches).shade(Shade::Muted).show(ui);
        });
        let title = tr("Alignment Options");
        GroupBox::new(title.clone(), None).id_salt("frame_grid_alignment").show(ui, |ui, _| {
            FieldGroup::new(title.clone()).id_salt("frame_grid_alignment_fields").show(ui, |ui, _| {
                let lines = line_alignments(vertical);
                // A character is always somewhere in its cell: no None.
                let in_cell = GRID_ALIGNMENTS.get(1..).unwrap_or_default();
                let rows: [(&str, &str, &[(&str, &str)]); 3] = [
                    ("lineAlignment", "Line Alignment:", &lines),
                    ("gridAlignment", "Grid Alignment:", GRID_ALIGNMENTS),
                    ("characterAlignment", "Character Alignment:", in_cell),
                ];
                for (key, label, options) in rows {
                    let label = tr(label);
                    field(ui, &label, key, |ui| select(ui, d, key, &label, &captioned(&lang, options), true));
                }
            });
        });
        // A frame that is not a rectangle has no whole cells to count.
        if !d.s("chars").is_empty() {
            let title = tr("Lines and Columns");
            GroupBox::new(title.clone(), None).id_salt("frame_grid_cells").show(ui, |ui, _| {
                FieldGroup::new(title.clone()).id_salt("frame_grid_cell_fields").show(ui, |ui, _| {
                    for (key, label) in
                        [("chars", "Characters per Line:"), ("lines", "Number of Lines:"), ("columns", "Number of Columns:"), ("gutter", "Gutter:")]
                    {
                        let label = tr(label);
                        field(ui, &label, key, |ui| {
                            text_chars(ui, d, key, &label, true, NUMBER_CHARS);
                        });
                    }
                });
                if let Some((width, height)) = frame_size(d) {
                    let size = format!("{} {} {} × {} {}", tr("Size:"), tr("Height"), points(height), tr("Width"), points(width));
                    Text::new(size).shade(Shade::Muted).show(ui);
                }
            });
        }
    });
    None
}

/// The parameters of `object.frameGridOptions` from the dialog: fields that don't read as a
/// number are left out (the grid keeps its value), and the engine brings the rest into range.
pub(super) fn params(d: &Dialog) -> Value {
    let mut p = Map::new();
    if let Some(frame) = d.fields.get("frame").and_then(Value::as_u64) {
        p.insert("ids".into(), json!([frame]));
    }
    for k in ["font", "fontStyle"] {
        let v = d.s(k);
        p.insert(k.into(), if v.trim().is_empty() { Value::Null } else { json!(v.trim()) });
    }
    for k in ["lineAlignment", "gridAlignment", "characterAlignment"] {
        let v = d.s(k);
        if !v.is_empty() {
            p.insert(k.into(), json!(v));
        }
    }
    for k in ["size", "charAki", "lineAki", "gutter"] {
        if let Some(v) = d.pt(k).filter(|v| v.is_finite()) {
            p.insert(k.into(), json!(v));
        }
    }
    for k in ["vScale", "hScale"] {
        if let Some(v) = d.n(k).filter(|v| v.is_finite()) {
            p.insert(k.into(), json!(v / 100.0));
        }
    }
    for k in ["chars", "lines", "columns"] {
        if let Some(v) = count(d, k) {
            p.insert(k.into(), json!(v));
        }
    }
    Value::Object(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dialog on a frame grid shows the grid's values whole, takes a typed size and a picked alignment into its
    /// draft without changing the document, and OK sets the grid in one command and one undo step.
    #[test]
    fn the_form_shows_the_grid_and_ok_sets_it_in_one_command() {
        use super::super::table_layout_kit as kit;
        use egui::accesskit::Role;
        use egui_kittest::kittest::Queryable;
        let mut app = kit::app(1, false);
        let r = app.run("frame.create", json!({"rect": [36, 36, 300, 300], "content": "text", "caret": false})).unwrap();
        let story = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        app.run("object.frameType", json!({"type": "grid"})).unwrap();
        app.run("object.frameGridOptions", json!({"size": 9.213, "vScale": 1.125, "lineAki": 6.75})).unwrap();
        kit::open(&mut app, "object.frameGridOptions");
        let mut h = kit::harness(app);
        let _ = h.get_by_role_and_label(Role::Dialog, "Frame Grid Options");
        // Each number shows whole, where a field two characters wide read `100` as `10`.
        for (key, value) in [("size", "9.213 pt"), ("vScale", "112.5"), ("hScale", "100"), ("lineAki", "6.75 pt")] {
            assert_eq!(kit::draft(&h).s(key), value);
            let widest = h.query_all_by_value(value).map(|n| n.rect().width()).fold(0.0, f32::max);
            assert!(widest >= 60.0, "{key} shows {value} in {widest} pt");
        }
        let undo = kit::undo_steps(&h);
        kit::type_and_commit(&mut h, "Size:", 0, "12 pt");
        kit::pick(&mut h, "Grid Alignment:", "ICF Bottom");
        assert_eq!((kit::draft(&h).s("size"), kit::draft(&h).s("gridAlignment")), ("12 pt".to_owned(), "icfBottom".to_owned()));
        // Horizontal text: the lines go left and right. The cells the frame has show, and the pitch the size gives.
        kit::pick(&mut h, "Line Alignment:", "Right Justify");
        assert_eq!(kit::draft(&h).s("lineAlignment"), "rightOrBottomJustify");
        kit::type_and_commit(&mut h, "Characters per Line:", 0, "15");
        assert!(kit::shows(&h, "Character Pitch: 12 pt   Line Pitch: 20.25 pt"));
        assert_eq!(kit::undo_steps(&h), undo, "editing the draft changes no document");
        let before = kit::journal(&h, "object.frameGridOptions").len();
        kit::click(&mut h, &[Role::Button], "OK", 0);
        kit::steps(&mut h, 3);
        assert!(h.state().ui.dialog.is_none(), "OK closes the dialog");
        assert_eq!(kit::journal(&h, "object.frameGridOptions").len(), before + 1, "one command");
        assert_eq!(kit::undo_steps(&h), undo + 1, "one undo step");
        let g = h.state().session.active().unwrap().doc.story(story).unwrap().frame_grid.clone().unwrap();
        assert_eq!((g.size, g.v_scale), (12.0, 1.125));
        assert_eq!(format!("{:?}", g.line_alignment), "RightOrBottomJustify");
        let info = h.state_mut().session.execute("object.frameGridInfo", &json!({})).unwrap()["grids"][0].clone();
        assert_eq!(info["chars"].as_u64(), Some(15), "the frame takes the characters per line typed");
        assert_eq!(g.grid_alignment.map(|a| format!("{a:?}")).as_deref(), Some("IcfBottom"));
    }

    /// Lines of vertical text go to the top and bottom, and the frame the cells make is as wide as its rows.
    #[test]
    fn a_vertical_grid_names_its_alignments_top_and_bottom() {
        let names = |vertical: bool| line_alignments(vertical).map(|(_, name)| name);
        assert_eq!(names(false), ["Left Align", "Center Align", "Right Align", "Left Justify", "Center Justify", "Right Justify", "Full Justify"]);
        assert_eq!(names(true), ["Top Align", "Center Align", "Bottom Align", "Top Justify", "Center Justify", "Bottom Justify", "Full Justify"]);
        assert_eq!(line_alignments(true).map(|(value, _)| value), line_alignments(false).map(|(value, _)| value), "the values are the same");
        let info = |vertical: bool| {
            json!({"id": 1, "vertical": vertical, "chars": 20, "lines": 5, "columns": 2, "gutter": 10.0,
                "grid": {"size": 10.0, "hScale": 1.0, "vScale": 1.0, "charAki": 2.0, "lineAki": 6.0}})
        };
        // Two columns of 20 cells (238) with a 10 pt gutter, 5 rows (74).
        assert_eq!(frame_size(&Dialog::new("frameGridOptions", fields(&info(false)))), Some((486.0, 74.0)));
        assert_eq!(frame_size(&Dialog::new("frameGridOptions", fields(&info(true)))), Some((74.0, 486.0)));
    }

    #[test]
    fn the_fields_go_back_as_the_grid_they_came_from() {
        let grid = json!({"id": 7, "vertical": false, "chars": 22, "lines": 6, "columns": 1, "gutter": 12.0, "grid": {"size": 9.213, "hScale": 0.9,
            "vScale": 1.0, "charAki": 0.0, "lineAki": 6.9, "font": "Source Serif 4", "fontStyle": null, "lineAlignment": "centerJustify",
            "gridAlignment": null, "characterAlignment": "icfBottom"}});
        let d = Dialog::new("frameGridOptions", fields(&grid));
        assert_eq!(d.s("gridAlignment"), "none", "a grid without grid alignment shows None");
        let p = params(&d);
        assert_eq!(p["size"], json!(9.213));
        assert!((p["hScale"].as_f64().unwrap() - 0.9).abs() < 1e-9);
        assert_eq!((p["font"].clone(), p["fontStyle"].clone()), (json!("Source Serif 4"), Value::Null));
        assert_eq!((p["lineAlignment"].clone(), p["gridAlignment"].clone()), (json!("centerJustify"), json!("none")));
        assert_eq!(
            (p["ids"].clone(), p["chars"].clone(), p["lines"].clone(), p["columns"].clone(), p["gutter"].clone()),
            (json!([7]), json!(22), json!(6), json!(1), json!(12.0))
        );
        // A field that isn't a number is left out.
        let mut d = d;
        d.fields.insert("size".into(), json!("large"));
        assert!(params(&d).get("size").is_none());
    }
}
