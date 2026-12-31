//! `printBlankPages: false` against the PDF File › Print writes: objects with soft effects go into it
//! as images larger than the objects, and a page called blank has no part of one on it.

use std::sync::Arc;

use designcraft_compose::Cache;
use designcraft_doc::{Content, Document, Item, Shape, SpreadRef, Stroke, StrokeAlign};
use designcraft_geom::{Affine, Rect};
use designcraft_pdf::{BlankCheck, PdfOptions};

use support::{BLEED, HEIGHT, INK, PLACES, WIDTH, document, filled, outlines, pages, painted, shape, shows_in};

#[path = "../../../../pdf/tests/support/blank_pages.rs"]
mod support;

/// `outlines(rect)[outline]` with a heavy stroke outside it.
fn stroked(doc: &mut Document, rect: Rect, outline: usize) -> Item {
    let (_, path) = outlines(rect)[outline].clone();
    let mut item = shape(doc, path);
    item.stroke = Stroke { swatch: INK.into(), weight: 6.0, miter_limit: 9.0, align: StrokeAlign::Outside, ..Stroke::default() };
    item
}

type Make = fn(&mut Document, Rect) -> Item;

const EFFECTS: [(&str, Make); 6] = [
    ("shadow", |doc, rect| {
        let mut item = filled(doc, rect);
        (item.effects.drop_shadow.on, item.effects.drop_shadow.distance, item.effects.drop_shadow.size) = (true, 6.0, 8.0);
        item
    }),
    ("group with a glow around a stroked object", |doc, rect| {
        let child = stroked(doc, rect, 2);
        let mut group = shape(doc, outlines(rect)[0].1.clone());
        group.shape = Shape::Group;
        group.content = Content::Group { items: vec![Arc::new(child)] };
        (group.effects.outer_glow.on, group.effects.outer_glow.size) = (true, 15.0);
        group
    }),
    ("feathered stroked object", |doc, rect| {
        let mut item = stroked(doc, rect, 0);
        item.effects.feather = 3.0;
        item
    }),
    ("bevel on a needle", |doc, rect| {
        let mut item = stroked(doc, rect, 2);
        item.effects.bevel.on = true;
        item
    }),
    ("glow on the stroke of a scaled object", |doc, rect| {
        let centre = rect.center().to_vec2();
        let about = |scale: f64| Affine::translate(centre) * Affine::scale(scale) * Affine::translate(-centre);
        let mut item = stroked(doc, about(0.5).transform_rect_bbox(rect), 1);
        item.xf = about(2.0);
        let glow = &mut item.levels.stroke.effects.outer_glow;
        (glow.on, glow.size, glow.spread) = (true, 4.0, 50.0);
        item
    }),
    ("inner shadow on a line", |doc, rect| {
        let mut item = stroked(doc, rect, 3);
        item.effects.inner_shadow.on = true;
        item
    }),
];

/// So far from the page that the glow reaches it only from the edge of the stroke inside the group.
const FAR: (&str, Rect) = ("far beyond the bleed", Rect::new(433.0, 40.0, 533.0, 98.0));

#[test]
fn a_blank_page_has_no_part_of_an_effects_image_on_it() {
    // Every image is rendered at 300 ppi, so only the places at an edge, and one on the page.
    let near = ["on the page", "up to the spine", "just before the spine", "in the bleed", "beyond the bleed, on the right"];
    let places: Vec<(&str, Rect)> = PLACES.into_iter().filter(|(place, _)| near.contains(place)).chain([FAR]).collect();
    assert_eq!(places.len(), near.len() + 1);
    let mut doc = document(EFFECTS.len() * places.len());
    let mut names = Vec::new();
    for (at, (place, rect)) in places.iter().enumerate() {
        for (kind, make) in EFFECTS {
            let item = make(&mut doc, *rect);
            doc.insert_item(SpreadRef::Doc(names.len() + 1), item, None).unwrap();
            names.push((format!("{kind} {place}"), at));
        }
    }
    let cache = Cache::new();
    let mut check = BlankCheck::new(&doc, &cache);
    let pdf = super::pdf::print_pdf(&doc, &cache, &PdfOptions { bleed: true, ..Default::default() }, None).unwrap().bytes;
    let marks = painted(&pdf, HEIGHT + 2.0 * BLEED);
    let on_sheet = Rect::new(BLEED, BLEED, BLEED + WIDTH, BLEED + HEIGHT);
    let mut blank = 0;
    for (abs, si, pi, (name, place)) in pages(&names) {
        let trim = doc.spreads[si].pages[pi].bounds();
        let painted = shows_in(&marks[abs], on_sheet);
        let is_blank = check.is_blank(si, trim.inflate(BLEED, BLEED), &[trim]);
        assert!(!(painted && is_blank), "page {pi} of the spread: {name}");
        let expected = places[*place].0 == "on the page" || name == "group with a glow around a stroked object far beyond the bleed";
        assert!(!expected || pi == 0 || painted, "{name} doesn't reach the page");
        blank += usize::from(is_blank);
    }
    assert!(blank > names.len() / 4, "{blank} blank pages of {}", 2 * names.len());
}
