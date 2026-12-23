//! Load Styles for object styles, per-style conflict choices and the comparison of definitions; Save Styles' file
//! loading back.

use designcraft_color::{Color, Swatch, SwatchValue};
use designcraft_doc::{CellStroke, CellStrokeAttrs, ItemId, ParaFormat, Rule, SpreadRef, Stroke, StrokeType, StyleKind, Styles};
use designcraft_engine::Session;
use designcraft_engine::cmd::{base64_decode, base64_encode, to_bytes};
use designcraft_geom::Rect;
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

fn fill_of(st: &Styles, name: &str) -> Option<String> {
    st.object_style(name).unwrap_or_else(|| panic!("object style {name}")).fill.as_ref().map(|f| f.swatch.clone())
}

#[test]
fn loading_object_styles_brings_their_dependencies_and_honours_per_style_conflicts() {
    // The file: Card fills with Brand and sets Caption on its text; Panel fills with Brand too.
    let mut src = new_doc();
    src.edit(|d, _| {
        d.swatches.push(Swatch::color("Brand", Color::cmyk(0.9, 0.0, 0.4, 0.2)));
        Ok(())
    })
    .unwrap();
    src.execute("style.paragraph.create", &json!({"name": "Caption", "chars": {"size": 8}})).unwrap();
    src.execute("style.object.create", &json!({"name": "Card", "fill": "Brand", "paragraphStyle": "Caption"})).unwrap();
    src.execute("style.object.create", &json!({"name": "Panel", "fill": "Brand"})).unwrap();
    let file = file_of(&src);

    // This document defines both names differently, and a frame uses its Card.
    let mut s = new_doc();
    s.execute("style.object.create", &json!({"name": "Card", "fill": "[Black]"})).unwrap();
    s.execute("style.object.create", &json!({"name": "Panel", "fill": "[Black]"})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    s.execute("style.object.apply", &json!({"name": "Card", "ids": [frame]})).unwrap();

    // The comparison names an attribute the two Cards set differently.
    let listed = s.execute("style.load.list", &json!({"base64": file, "describe": true})).unwrap();
    let card = listed["object"].as_array().unwrap().iter().find(|r| r["name"] == "Card").expect("Card is listed");
    assert_eq!(card["conflict"], json!(true));
    let value_in = |side: &Value, key: &Value| side.as_array().unwrap().iter().find(|e| e["key"] == *key).map(|e| e["value"].clone());
    let incoming = card["incoming"].as_array().expect("a conflicting row describes the incoming style");
    assert!(incoming.iter().any(|e| value_in(&card["existing"], &e["key"]) != Some(e["value"].clone())), "some key differs between {card}");

    let before = styles(&s);
    let r = s
        .execute(
            "style.load",
            &json!({"base64": file, "paragraph": [], "character": [], "object": ["Card", "Panel"], "conflicts": "redefine",
                "conflictsFor": {"object": {"Panel": "autoRename"}}}),
        )
        .unwrap();
    let st = styles(&s);

    // Card is replaced, and what it names came along.
    assert_eq!(r["object"]["replaced"], json!(["Card"]));
    assert_eq!(fill_of(&st, "Card"), Some("Brand".into()));
    assert!(st.para("Caption").is_some(), "Card's paragraph style came with it");
    assert!(s.doc().unwrap().doc.swatch("Brand").is_some(), "Card's fill swatch came with it");
    // The frame using Card follows the new definition, as it follows an edit of the style.
    assert_eq!(s.doc().unwrap().doc.item(ItemId(frame)).unwrap().fill.swatch, "Brand");

    // Panel's own choice wins over `conflicts`: the document's Panel stays and the file's comes in beside it.
    let renamed = r["object"]["renamed"]["Panel"].as_str().expect("Panel came in under a new name");
    assert_ne!(renamed, "Panel");
    assert_eq!(fill_of(&st, "Panel"), fill_of(&before, "Panel"));
    assert_eq!(fill_of(&st, renamed), Some("Brand".into()));
}

#[test]
fn saved_styles_load_back() {
    let mut src = new_doc();
    src.execute("style.paragraph.create", &json!({"name": "Body", "chars": {"size": 11}})).unwrap();
    src.execute("style.paragraph.create", &json!({"name": "Heads/Head", "basedOn": "Body", "chars": {"size": 18}})).unwrap();
    src.execute("style.paragraph.create", &json!({"name": "Unsaved"})).unwrap();
    let saved = src.execute("style.save", &json!({"kinds": ["paragraph"], "names": {"paragraph": ["Heads/Head"]}})).unwrap();
    let file = saved["base64"].as_str().expect("without a path the file comes back");

    let mut s = new_doc();
    s.execute("style.load", &json!({"base64": file})).unwrap();
    let st = styles(&s);
    let head = st.para("Heads/Head").expect("the saved style loads");
    assert_eq!(head.based_on.as_deref(), Some("Body"), "it keeps its base");
    assert!(st.para("Body").is_some(), "the style it is based on was saved with it");
    assert!(st.para("Unsaved").is_none(), "a style not chosen stays out of the file");
    assert!(st.groups_of(StyleKind::Paragraph).iter().any(|g| g == "Heads"), "the group came with it");
}

/// A saved style drawn with a stroke style of the document brings that stroke style, so it draws the same where it is
/// loaded; a stroke style the loading document already has keeps its own definition.
#[test]
fn saved_styles_bring_the_stroke_styles_they_draw_with() {
    let mut src = new_doc();
    for name in ["Rails", "Wire", "Rule", "Below", "Box", "Edge", "Cell", "Frame", "Border", "Band", "Column", "Mine"] {
        src.execute("strokeStyle.new", &json!({"name": name, "type": "stripes", "bands": [[0, 0.3], [0.7, 0.3]]})).unwrap();
    }
    for (kind, name) in [("object", "Card"), ("object", "Tag"), ("paragraph", "Ruled"), ("cell", "Boxed"), ("table", "Framed")] {
        src.execute(&format!("style.{kind}.create"), &json!({"name": name})).unwrap();
    }
    let named = |n: &str| StrokeType::Style { name: n.into() };
    src.edit(|d, _| {
        for name in ["Gap", "RuleGap", "Ruby"] {
            d.swatches.push(Swatch::color(name, Color::cmyk(0.0, 0.5, 0.0, 0.0)));
        }
        let st = d.styles_mut();
        let card = st.object.iter_mut().find(|o| o.name == "Card").unwrap();
        card.stroke = Some(Stroke { swatch: "[Black]".into(), weight: 2.0, kind: named("Rails"), ..Stroke::default() });
        let tag = st.object.iter_mut().find(|o| o.name == "Tag").unwrap();
        tag.stroke = Some(Stroke { swatch: "[Black]".into(), weight: 1.0, kind: named("Wire"), ..Stroke::default() });
        let ruled = st.paragraph.iter_mut().find(|p| p.name == "Ruled").unwrap();
        ruled.para.rule_above = Some(Rule { on: true, kind: named("Rule"), ..Rule::default() });
        ruled.para.border_type = Some(named("Box"));
        ruled.para.border_gap_color = Some("Gap".into());
        ruled.para.rule_below = Some(Rule { on: true, kind: named("Below"), gap_color: "RuleGap".into(), ..Rule::default() });
        ruled.chars.ruby_fill = Some("Ruby".into());
        let boxed = st.cell.iter_mut().find(|c| c.name == "Boxed").unwrap();
        boxed.strokes[0] = CellStrokeAttrs { weight: Some(1.0), kind: Some(named("Edge")), ..CellStrokeAttrs::default() };
        let framed = st.table.iter_mut().find(|t| t.name == "Framed").unwrap();
        boxed.stroke = Some(CellStroke { kind: named("Cell"), ..CellStroke::default() });
        framed.border = Some(CellStroke { kind: named("Border"), ..CellStroke::default() });
        framed.row_strokes.first_stroke.kind = Some(named("Band"));
        framed.column_strokes.next_stroke.kind = Some(named("Column"));
        framed.borders[0] = CellStrokeAttrs { weight: Some(1.0), kind: Some(named("Frame")), ..CellStrokeAttrs::default() };
        Ok(())
    })
    .unwrap();
    let saved = src.execute("style.save", &json!({})).unwrap();
    let file = saved["base64"].as_str().unwrap();

    let mut s = new_doc();
    s.execute("strokeStyle.new", &json!({"name": "Rails", "type": "stripes", "bands": [[0, 0.5]]})).unwrap();
    let mine = s.doc().unwrap().doc.stroke_styles.clone();
    let r = s.execute("style.load", &json!({"base64": file, "object": ["Card", "Tag"], "cell": ["Boxed"], "table": ["Framed"]})).unwrap();
    let d = &s.doc().unwrap().doc;
    let has = |n: &str| d.stroke_styles.iter().any(|x| x.name == n);
    for n in ["Wire", "Rule", "Below", "Box", "Edge", "Cell", "Frame", "Border", "Band", "Column"] {
        assert!(has(n), "the stroke style {n} came with the style drawn with it: {r}");
    }
    for n in ["Gap", "RuleGap", "Ruby"] {
        assert!(d.swatch(n).is_some(), "the swatch {n} came with the paragraph style using it: {r}");
    }
    assert!(!has("Mine"), "a stroke style no loaded style uses stays out");
    assert_eq!(d.stroke_styles.iter().find(|x| x.name == "Rails"), mine.first(), "the document's own Rails is kept");
}

/// The file Save Styles writes defines every swatch its styles name, gradient stops, tint bases and [Paper] included,
/// as the document does, default swatches it edited too. Loading keeps the swatches a document has.
#[test]
fn saved_styles_keep_the_documents_own_colours() {
    const EDITED: &str = "C=0 M=100 Y=0 K=0";
    const STOP: &str = "C=100 M=0 Y=0 K=0";
    const BASE: &str = "C=0 M=0 Y=100 K=0";
    const DELETED: &str = "C=15 M=100 Y=100 K=0";
    let mut src = new_doc();
    for (name, color) in [
        (EDITED, json!({"c": 100, "m": 0, "y": 100, "k": 0})),
        (STOP, json!({"c": 10, "m": 20, "y": 30, "k": 0})),
        (BASE, json!({"c": 5, "m": 60, "y": 0, "k": 20})),
        ("[Paper]", json!("#fff8e0")),
    ] {
        let own_name = name != "[Paper]";
        let mut p = json!({"name": name, "color": color});
        if own_name {
            p["nameWithValue"] = json!(false);
        }
        src.execute("swatch.options", &p).unwrap();
        assert!(src.doc().unwrap().doc.swatch(name).is_some(), "{name} keeps its name");
    }
    src.execute("swatch.options", &json!({"name": "C=75 M=5 Y=100 K=0", "spot": true, "nameWithValue": false})).unwrap();
    src.execute(
        "swatch.create",
        &json!({"name": "Fade", "gradient": {"stops": [{"location": 0, "swatch": STOP}, {"location": 100, "swatch": "[Paper]"}]}}),
    )
    .unwrap();
    src.execute("swatch.delete", &json!({"name": DELETED})).unwrap();
    src.execute("style.object.create", &json!({"name": "Card", "fill": "Fade"})).unwrap();
    for (kind, name) in [("paragraph", "Body"), ("character", "Mark"), ("cell", "Boxed"), ("table", "Framed")] {
        src.execute(&format!("style.{kind}.create"), &json!({"name": name})).unwrap();
    }
    src.edit(|d, _| {
        d.swatches
            .push(Swatch { value: SwatchValue::Tint { base: BASE.into(), tint: 0.3 }, ..Swatch::color("Pale", Color::cmyk(0.0, 0.0, 0.0, 0.0)) });
        let st = d.styles_mut();
        st.paragraph.iter_mut().find(|p| p.name == "Body").unwrap().chars.fill = Some(EDITED.into());
        st.character.iter_mut().find(|c| c.name == "Mark").unwrap().chars.fill = Some("Pale".into());
        let boxed = st.cell.iter_mut().find(|c| c.name == "Boxed").unwrap();
        boxed.stroke = Some(CellStroke { color: "C=75 M=5 Y=100 K=0".into(), ..CellStroke::default() });
        let framed = st.table.iter_mut().find(|t| t.name == "Framed").unwrap();
        framed.border = Some(CellStroke { color: "[Paper]".into(), ..CellStroke::default() });
        Ok(())
    })
    .unwrap();
    let saved = src.execute("style.save", &json!({})).unwrap();
    let file = saved["base64"].as_str().unwrap();
    let written = designcraft_format::load(&base64_decode(file)).unwrap();
    let own = &src.doc().unwrap().doc;
    for name in [EDITED, STOP, BASE, "C=75 M=5 Y=100 K=0", "Fade", "Pale", "[Paper]", "[Black]"] {
        assert_eq!(written.swatch(name), own.swatch(name), "{name} in the file");
        assert!(written.swatch(name).is_some(), "{name} is in the file");
    }
    assert!(written.swatch(DELETED).is_none(), "a swatch the document deleted stays out");
    written.check().unwrap();

    let mut s = new_doc();
    let before = s.doc().unwrap().doc.clone();
    s.execute("swatch.delete", &json!({"name": BASE})).unwrap();
    s.execute("style.load", &json!({"base64": file})).unwrap();
    let d = &s.doc().unwrap().doc;
    for name in [EDITED, STOP, "[Paper]"] {
        assert_eq!(d.swatch(name), before.swatch(name), "{name} of the loading document is kept");
    }
    assert_eq!(d.swatch(BASE), own.swatch(BASE), "a swatch it lacks comes as the file defines it");
}

/// Load Styles cuts groups nested deeper than 32 levels, but pages moved to another document bring the styles their
/// text uses under the names that text has.
#[test]
fn moved_pages_bring_deeply_grouped_styles_under_their_own_names() {
    let deep = format!("{}/Deep", (0..40).map(|i| format!("g{i}")).collect::<Vec<_>>().join("/"));
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    s.edit(|d, _| {
        // No command makes so deep a name; a file can bring one.
        let chars = designcraft_doc::CharAttrs { size: Some(20.0), ..Default::default() };
        let style = designcraft_doc::ParagraphStyle {
            name: deep.clone(),
            based_on: None,
            next_style: None,
            para: Default::default(),
            chars,
            shortcut: String::new(),
        };
        d.styles_mut().paragraph.push(style);
        let para = ParaFormat { style: deep.clone(), ..Default::default() };
        d.add_text_frame(SpreadRef::Doc(1), Rect::new(72.0, 72.0, 300.0, 200.0), d.default_layer(), "Deep text", para)?;
        Ok(())
    })
    .unwrap();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
    s.set_active(0);

    s.execute("layout.pages.moveToDocument", &json!({"pages": "2", "document": 1})).unwrap();
    let there = &s.documents()[1].doc;
    assert!(there.styles.para(&deep).is_some(), "the style the moved text names came along under that name");
}

/// Where the styles come from and go is never guessed: a `path` that isn't text, `path` with `base64`, and a
/// `conflictsFor` choice for a style the file lacks are refused.
#[test]
fn style_files_refuse_ambiguous_sources() {
    let mut src = new_doc();
    src.execute("style.paragraph.create", &json!({"name": "Body"})).unwrap();
    assert!(src.execute("style.save", &json!({"path": 5})).is_err(), "a path that isn't text");
    let file = file_of(&src);

    let mut s = new_doc();
    for id in ["style.load", "style.load.list"] {
        assert!(s.execute(id, &json!({"base64": file, "path": "elsewhere.designcraft"})).is_err(), "{id}: both sources");
        assert!(s.execute(id, &json!({"path": 5})).is_err(), "{id}: a path that isn't text");
    }
    let unknown = json!({"base64": file, "conflictsFor": {"paragraph": {"Nope": "autoRename"}}});
    assert!(s.execute("style.load", &unknown).is_err(), "a choice for a style the file lacks");
    s.execute("style.load", &json!({"base64": file, "conflictsFor": {"paragraph": {"Body": "autoRename"}}})).unwrap();
}
