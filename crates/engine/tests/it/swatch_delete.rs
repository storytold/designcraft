//! Delete Swatch on a swatch in use: what used it takes another swatch, or keeps the colour as an
//! unnamed colour.

use designcraft_engine::Session;
use serde_json::{Value, json};

/// A frame filled with "Brand", a story whose text is set in it, and a gradient with a stop on it.
fn brand_in_use() -> (Session, u64) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("swatch.create", &json!({"name": "Brand", "color": "#c03060"})).unwrap();
    s.execute("swatch.create", &json!({"name": "Sea", "color": "#108080"})).unwrap();
    let shape = s.execute("frame.create", &json!({"rect": [36, 36, 200, 200], "content": "unassigned"})).unwrap();
    let id = shape["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"swatch": "Brand", "ids": [id]})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [36, 220, 300, 320], "content": "text", "text": "Hello"})).unwrap();
    s.execute("text.select", &json!({"story": frame["story"], "anchor": 0, "focus": 5})).unwrap();
    s.execute("type.char", &json!({"fill": "Brand"})).unwrap();
    s.execute(
        "swatch.create",
        &json!({"name": "Fade", "gradient": {"stops": [{"location": 0, "swatch": "Brand"}, {"location": 100, "color": "#ffffff"}]}}),
    )
    .unwrap();
    s.execute("text.select", &json!({"story": frame["story"], "anchor": 0, "focus": 5})).unwrap();
    (s, id)
}

fn fill_of(s: &Session, id: u64) -> String {
    s.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().fill.swatch.clone()
}

fn text_fill(s: &mut Session) -> Value {
    s.execute("type.selectionAttrs", &json!({})).unwrap()["chars"]["fill"].clone()
}

fn first_stop(s: &Session) -> (Option<String>, designcraft_color::Color) {
    let doc = &s.doc().unwrap().doc;
    let designcraft_color::SwatchValue::Gradient { gradient } = &doc.swatch("Fade").unwrap().value else { panic!("Fade is a gradient") };
    (gradient.stops[0].swatch.clone(), gradient.stops[0].color)
}

#[test]
fn replacing_moves_every_use_to_the_other_swatch_and_undo_brings_it_back() {
    let (mut s, id) = brand_in_use();
    let before = s.doc().unwrap().doc.clone();
    let r = s.execute("swatch.delete", &json!({"name": "Brand", "replaceWith": "Sea"})).unwrap();
    assert_eq!(r["inUse"], true);
    let doc = &s.doc().unwrap().doc;
    assert!(doc.swatch("Brand").is_none());
    assert!(!doc.swatch_in_use("Brand"), "nothing names the deleted swatch any more");
    assert_eq!(fill_of(&s, id), "Sea");
    assert_eq!(text_fill(&mut s), "Sea");
    let sea = s.doc().unwrap().doc.resolve_color("Sea", 1.0).unwrap();
    assert_eq!(first_stop(&s), (Some("Sea".into()), sea), "the gradient stop takes the new swatch and its colour");

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(*s.doc().unwrap().doc, *before);
}

#[test]
fn keeping_the_colour_leaves_what_used_it_unchanged_and_hides_the_swatch() {
    let (mut s, id) = brand_in_use();
    let colour = s.doc().unwrap().doc.resolve_color("Brand", 1.0);
    s.execute("swatch.delete", &json!({"name": "Brand", "keepColor": true})).unwrap();
    let w = s.doc().unwrap().doc.swatch("Brand").unwrap();
    assert!(w.hidden, "an unnamed colour, out of the Swatches panel");
    assert_eq!(fill_of(&s, id), "Brand");
    assert_eq!(s.doc().unwrap().doc.resolve_color("Brand", 1.0), colour);
    assert_eq!(text_fill(&mut s), "Brand");
    // Add Unnamed Colors lists it again.
    s.execute("swatch.addUnnamed", &json!({})).unwrap();
    assert!(!s.doc().unwrap().doc.swatch("Brand").unwrap().hidden);
}

#[test]
fn an_unused_swatch_reports_so_and_a_plain_delete_still_works() {
    let (mut s, _) = brand_in_use();
    let r = s.execute("swatch.delete", &json!({"name": "Sea"})).unwrap();
    assert_eq!(r["inUse"], false);
    assert!(s.doc().unwrap().doc.swatch("Sea").is_none());
}

#[test]
fn replacements_that_cannot_take_the_place_are_refused_and_change_nothing() {
    let (mut s, _) = brand_in_use();
    let before = s.doc().unwrap().doc.clone();
    for params in [
        json!({"name": "Brand", "replaceWith": "Brand"}),
        json!({"name": "Brand", "replaceWith": "Missing"}),
        // Fade is made from Brand.
        json!({"name": "Brand", "replaceWith": "Fade"}),
        // A gradient stop is on Brand, so only a colour swatch can take its place.
        json!({"name": "Brand", "replaceWith": "[None]"}),
        json!({"name": "Brand", "replaceWith": "Sea", "keepColor": true}),
        json!({"name": "[Black]", "replaceWith": "Sea"}),
    ] {
        assert!(s.execute("swatch.delete", &params).is_err(), "{params}");
        assert_eq!(*s.doc().unwrap().doc, *before, "{params}");
    }
}
