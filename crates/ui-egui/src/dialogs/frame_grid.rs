//! Object › Frame Grid Options: the grid of the selected frame grids' story (Text Frame Options
//! on a frame grid opens it too, as in InDesign).

use craft_ui_panels::sections::GroupBox;
use craft_ui_widgets::contract::{Props as _, ShowContainer as _};
use craft_ui_widgets::form::FieldGroup;
use craft_ui_widgets::layout_components::Stack;
use egui::Ui;
use serde_json::{Map, Value, json};

use super::Dialog;
use super::frame_forms::{captioned, field, select, text_chars};
use super::framework::Form;
use crate::DesignApp;
use crate::i18n::tr;

/// Object › Frame Grid Options.
pub(crate) const FORM: Form = Form::new(form).width(420.0);

/// The line alignments of a grid (`FrameGrid::line_alignment`), in InDesign's order.
const LINE_ALIGNMENTS: &[(&str, &str)] = &[
    ("leftOrTopAlign", "Align Left"),
    ("centerAlign", "Align Center"),
    ("rightOrBottomAlign", "Align Right"),
    ("leftOrTopJustify", "Justify with Last Line Aligned Left"),
    ("centerJustify", "Justify with Last Line Aligned Center"),
    ("rightOrBottomJustify", "Justify with Last Line Aligned Right"),
    ("fullJustify", "Justify All Lines"),
];

/// Where a line sits in its row (`none`: the lines aren't aligned to the grid).
const GRID_ALIGNMENTS: &[(&str, &str)] = &[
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

/// Opens the dialog on the first selected frame grid; says so when none is selected.
pub fn open_frame_grid_options(app: &mut DesignApp) {
    let info = app.session.execute("object.frameGridInfo", &json!({})).ok();
    let Some(grid) = info.as_ref().and_then(|v| v["grids"].get(0)).map(|g| g["grid"].clone()) else {
        app.status(tr(&app.ui.language, "Select a frame grid").to_owned());
        return;
    };
    app.ui.dialog = Some(Dialog::new("frameGridOptions", fields(&grid)));
}

/// The dialog's fields from a grid as `object.frameGridInfo` gives it.
fn fields(grid: &Value) -> Value {
    let pt = |k: &str| grid[k].as_f64().map_or(String::new(), |x| format!("{} pt", (x * 1000.0).round() / 1000.0));
    let pct = |k: &str| grid[k].as_f64().map_or_else(|| "100".to_owned(), |x| format!("{}", (x * 1000.0).round() / 10.0));
    let s = |k: &str| grid[k].as_str().unwrap_or_default().to_owned();
    json!({
        "font": s("font"), "fontStyle": s("fontStyle"), "size": pt("size"), "vScale": pct("vScale"), "hScale": pct("hScale"),
        "charAki": pt("charAki"), "lineAki": pt("lineAki"), "lineAlignment": s("lineAlignment"),
        "gridAlignment": grid["gridAlignment"].as_str().unwrap_or("none"), "characterAlignment": s("characterAlignment"),
    })
}

/// Grid Attributes (the font and its style, the size, the two scales and the aki between characters and between
/// lines) and Alignment Options (the lines, the grid and the characters), each a column of fields in InDesign's order.
fn form(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &'static str| tr(&lang, s).to_owned();
    Stack::new().id_salt("frame_grid_form").fill_width().show(ui, |ui, _| {
        let title = tr("Grid Attributes");
        GroupBox::new(title.clone(), None).id_salt("frame_grid_attributes").show(ui, |ui, _| {
            FieldGroup::new(title.clone()).id_salt("frame_grid_attribute_fields").show(ui, |ui, _| {
                for (key, label, chars) in [
                    ("font", "Font:", 24),
                    ("fontStyle", "Font Style:", 16),
                    ("size", "Size:", NUMBER_CHARS),
                    ("vScale", "Vertical:", NUMBER_CHARS),
                    ("hScale", "Horizontal:", NUMBER_CHARS),
                    ("charAki", "Character Aki:", NUMBER_CHARS),
                    ("lineAki", "Line Aki:", NUMBER_CHARS),
                ] {
                    let label = tr(label);
                    field(ui, &label, key, |ui| {
                        text_chars(ui, d, key, &label, true, chars);
                    });
                }
            });
        });
        let title = tr("Alignment Options");
        GroupBox::new(title.clone(), None).id_salt("frame_grid_alignment").show(ui, |ui, _| {
            FieldGroup::new(title.clone()).id_salt("frame_grid_alignment_fields").show(ui, |ui, _| {
                // A character is always somewhere in its cell: no None.
                let in_cell = GRID_ALIGNMENTS.get(1..).unwrap_or_default();
                for (key, label, options) in [
                    ("lineAlignment", "Line Alignment:", LINE_ALIGNMENTS),
                    ("gridAlignment", "Grid Alignment:", GRID_ALIGNMENTS),
                    ("characterAlignment", "Character Alignment:", in_cell),
                ] {
                    let label = tr(label);
                    field(ui, &label, key, |ui| select(ui, d, key, &label, &captioned(&lang, options), true));
                }
            });
        });
    });
    None
}

/// The parameters of `object.frameGridOptions` from the dialog: fields that don't read as a
/// number are left out (the grid keeps its value), and the engine brings the rest into range.
pub(super) fn params(d: &Dialog) -> Value {
    let mut p = Map::new();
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
    for k in ["size", "charAki", "lineAki"] {
        if let Some(v) = d.pt(k).filter(|v| v.is_finite()) {
            p.insert(k.into(), json!(v));
        }
    }
    for k in ["vScale", "hScale"] {
        if let Some(v) = d.n(k).filter(|v| v.is_finite()) {
            p.insert(k.into(), json!(v / 100.0));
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
        assert_eq!(kit::undo_steps(&h), undo, "editing the draft changes no document");
        let before = kit::journal(&h, "object.frameGridOptions").len();
        kit::click(&mut h, &[Role::Button], "OK", 0);
        kit::steps(&mut h, 3);
        assert!(h.state().ui.dialog.is_none(), "OK closes the dialog");
        assert_eq!(kit::journal(&h, "object.frameGridOptions").len(), before + 1, "one command");
        assert_eq!(kit::undo_steps(&h), undo + 1, "one undo step");
        let g = h.state().session.active().unwrap().doc.story(story).unwrap().frame_grid.clone().unwrap();
        assert_eq!((g.size, g.v_scale), (12.0, 1.125));
        assert_eq!(g.grid_alignment.map(|a| format!("{a:?}")).as_deref(), Some("IcfBottom"));
    }

    #[test]
    fn the_fields_go_back_as_the_grid_they_came_from() {
        let grid = json!({"size": 9.213, "hScale": 0.9, "vScale": 1.0, "charAki": 0.0, "lineAki": 6.9, "font": "Source Serif 4", "fontStyle": null,
            "lineAlignment": "centerJustify", "gridAlignment": null, "characterAlignment": "icfBottom"});
        let d = Dialog::new("frameGridOptions", fields(&grid));
        assert_eq!(d.s("gridAlignment"), "none", "a grid without grid alignment shows None");
        let p = params(&d);
        assert_eq!(p["size"], json!(9.213));
        assert!((p["hScale"].as_f64().unwrap() - 0.9).abs() < 1e-9);
        assert_eq!((p["font"].clone(), p["fontStyle"].clone()), (json!("Source Serif 4"), Value::Null));
        assert_eq!((p["lineAlignment"].clone(), p["gridAlignment"].clone()), (json!("centerJustify"), json!("none")));
        // A field that isn't a number is left out.
        let mut d = d;
        d.fields.insert("size".into(), json!("large"));
        assert!(params(&d).get("size").is_none());
    }
}
