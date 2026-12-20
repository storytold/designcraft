//! Load Styles for table and cell styles: what a loaded style brings with it, how conflicts end, and junk params.

use designcraft_color::{Color, Swatch};
use designcraft_doc::{Cell, CellStyle, StoryId, Styles, TableStyle};
use designcraft_engine::Session;
use designcraft_engine::cmd::{base64_encode, to_bytes};
use serde_json::{Value, json};

fn new_doc() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s
}

fn file_of(s: &Session) -> String {
    base64_encode(&to_bytes(&s.doc().unwrap().doc).unwrap())
}

fn styles(s: &Session) -> Styles {
    (*s.doc().unwrap().doc.styles).clone()
}

/// A document whose table style Grid puts header rows in Head (filled with the Brand swatch) and body rows in Body.
fn source() -> Session {
    let mut s = new_doc();
    s.edit(|d, _| {
        d.swatches.push(Swatch::color("Brand", Color::cmyk(0.9, 0.0, 0.4, 0.2)));
        Ok(())
    })
    .unwrap();
    s.execute("style.cell.create", &json!({"name": "Head", "fill": "Brand", "insets": 6})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Body", "insets": 3})).unwrap();
    s.execute("style.table.create", &json!({"name": "Grid", "header": "Head", "body": "Body"})).unwrap();
    s
}

/// `style.load` params for `file` that load no paragraph or character style, with `extra` added.
fn load(file: &str, extra: Value) -> Value {
    let mut p = json!({"base64": file, "paragraph": [], "character": []});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    p
}

/// A 2×2 table at the start of a new text frame: (story, table).
fn with_table(s: &mut Session) -> (u64, u64) {
    let made = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = made["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    (sid, table)
}

fn cell_at(s: &Session, sid: u64, table: u64, r: usize, c: usize) -> Cell {
    s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(r, c).unwrap().clone()
}

fn cell_style<'a>(st: &'a Styles, name: &str) -> &'a CellStyle {
    st.cell.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("cell style {name}"))
}

#[test]
fn loading_a_table_style_brings_what_it_depends_on() {
    let file = file_of(&source());

    // Into a document without them: the cell styles Grid's regions name and the swatch Head fills with come along.
    let mut s = new_doc();
    let r = s.execute("style.load", &load(&file, json!({"table": ["Grid"]}))).unwrap();
    assert_eq!(r["table"]["added"], json!(["Grid"]));
    for name in ["Head", "Body"] {
        assert!(r["cell"]["added"].as_array().unwrap().contains(&json!(name)), "{name} came with Grid: {r}");
    }
    assert!(s.doc().unwrap().doc.swatch("Brand").is_some(), "Head's fill came with it");

    // autoRename: the document keeps its own Head, and the loaded Grid names the loaded Head under its new name.
    let mut s = new_doc();
    s.execute("style.cell.create", &json!({"name": "Head", "fill": "[Black]"})).unwrap();
    let r = s.execute("style.load", &load(&file, json!({"table": ["Grid"], "cell": ["Head"], "conflicts": "autoRename"}))).unwrap();
    let renamed = r["cell"]["renamed"]["Head"].as_str().expect("Head came in under a new name").to_string();
    let st = styles(&s);
    assert_eq!(cell_style(&st, "Head").fill.as_deref(), Some("[Black]"), "the document's Head stays");
    assert_eq!(cell_style(&st, &renamed).fill.as_deref(), Some("Brand"));
    let grid: &TableStyle = st.table.iter().find(|t| t.name == "Grid").unwrap();
    assert_eq!(grid.header.as_deref(), Some(renamed.as_str()), "Grid's header rows use the loaded Head");

    // redefine: the cells using Head take the loaded definition, and a cell's own fill stays.
    let mut s = new_doc();
    let (sid, table) = with_table(&mut s);
    s.execute("style.cell.create", &json!({"name": "Head", "fill": "[Black]", "insets": 1})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Head", "table": table})).unwrap();
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "fill": "[Paper]"})).unwrap();
    let before = cell_at(&s, sid, table, 0, 0);
    s.execute("style.load", &load(&file, json!({"cell": ["Head"]}))).unwrap();
    let (own, plain) = (cell_at(&s, sid, table, 0, 0), cell_at(&s, sid, table, 1, 1));
    assert_eq!(plain.fill, "Brand", "a cell using Head takes the loaded fill");
    assert_eq!(own.fill, before.fill, "a cell's own fill stays");
    assert_ne!(own.insets, before.insets, "the cell takes the loaded insets");
    assert_eq!(own.insets, plain.insets);
}

#[test]
fn load_and_apply_refuse_junk_and_stop_style_loops() {
    let mut s = new_doc();
    let (_, table) = with_table(&mut s);
    let before = styles(&s);
    let file = file_of(&source());
    assert!(s.execute("style.load", &json!({"base64": file, "cell": "Head"})).is_err(), "a name where a list belongs");

    // A table style the file bases on itself is refused, not followed round the loop.
    let mut looped = new_doc();
    looped
        .edit(|d, _| {
            d.styles_mut().table.push(TableStyle { name: "Loop".into(), based_on: Some("Loop".into()), ..Default::default() });
            Ok(())
        })
        .unwrap();
    let err = s.execute("style.load", &load(&file_of(&looped), json!({"table": ["Loop"]}))).unwrap_err().to_string();
    assert!(err.contains("Loop"), "{err}");
    assert!(styles(&s) == before, "a refused load changes no style");

    assert!(s.execute("style.table.apply", &json!({"name": "[Basic Table]", "table": table, "clearCellStyles": "yes"})).is_err());
    s.execute("style.table.apply", &json!({"name": "[Basic Table]", "table": table, "clearCellStyles": true})).unwrap();
}
