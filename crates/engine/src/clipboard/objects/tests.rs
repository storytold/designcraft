use std::sync::Arc;

use craft_objects::model::{self as co, Feature};
use craft_objects::{Limits, bundle, fixtures};
use designcraft_color::swatch::{Swatch, SwatchValue};
use designcraft_color::{Color, ColorType, Gradient, GradientKind, GradientStop};
use designcraft_doc::build::NewDocument;
use designcraft_doc::{Arrowhead, Asset, AssetData, AssetId, Content, Document, Fill, Item, ItemId, Shape, SpreadRef, Stroke, StrokeType};
use designcraft_geom::{Affine, PathData, Point, Rect, shapes};
use serde_json::json;

use super::{from_objects, to_objects};
use crate::clipboard::ClipSnapshot;

fn swatch(name: &str, value: SwatchValue) -> Swatch {
    Swatch { name: name.into(), value, locked: false, named: true, hidden: false }
}

fn item(d: &mut Document, shape: Shape, path: PathData, xf: Affine) -> Item {
    let mut it = Item::new(ItemId(d.alloc()), d.default_layer(), shape, path);
    it.xf = xf;
    it
}

/// Encode and decode as another process would, then read back.
fn round_trip(payload: &co::Payload) -> (Arc<Document>, craft_objects::Report) {
    let bytes = bundle::encode(payload, &Limits::DEFAULT).expect("encodes");
    let decoded = bundle::decode(&bytes, &Limits::DEFAULT).expect("decodes");
    let (snap, report) = from_objects(decoded).expect("converts");
    assert_eq!(snap.origin, 0.0);
    (snap.doc, report)
}

fn items(d: &Document) -> Vec<Arc<Item>> {
    d.spreads[0].items.iter().cloned().collect()
}

/// The item's path in its parent's space, anchor by anchor.
fn assert_same_geometry(a: &Item, b: &Item) {
    let (pa, pb) = (a.path.transformed(a.xf), b.path.transformed(b.xf));
    assert_eq!(pa.subpaths.len(), pb.subpaths.len());
    for (sa, sb) in pa.subpaths.iter().zip(&pb.subpaths) {
        assert_eq!(sa.closed, sb.closed);
        assert_eq!(sa.anchors.len(), sb.anchors.len());
        for (x, y) in sa.anchors.iter().zip(&sb.anchors) {
            for (p, q) in [(x.p, y.p), (x.h_in, y.h_in), (x.h_out, y.h_out)] {
                assert!((p - q).hypot() < 1e-6, "{p:?} != {q:?}");
            }
        }
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn objects_survive_a_round_trip_through_the_payload() {
    let mut d = Document::new(&NewDocument::default());
    d.swatches.push(swatch("Brand CMYK", SwatchValue::Color { color: Color::cmyk(0.25, 0.5, 0.75, 0.125), color_type: ColorType::Process }));
    let glow = Gradient {
        kind: GradientKind::Radial,
        stops: vec![
            GradientStop { midpoint: 0.25, ..GradientStop::new(0.0, Color::rgb(1.0, 0.5, 0.0)) },
            GradientStop { opacity: 0.5, ..GradientStop::new(1.0, Color::rgb(0.0, 0.0, 0.5)) },
        ],
    };
    d.swatches.push(swatch("Glow", SwatchValue::Gradient { gradient: glow.clone() }));
    d.swatches.push(Swatch {
        hidden: true,
        named: false,
        ..swatch("R=0 G=128 B=0", SwatchValue::Color { color: Color::rgb(0.0, 0.5, 0.0), color_type: ColorType::Process })
    });

    let mut rect = item(&mut d, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 100.0, 50.0)), Affine::translate((36.0, 72.0)));
    rect.fill = Fill::swatch("Brand CMYK");
    rect.stroke = Stroke {
        weight: 2.0,
        kind: StrokeType::Dashed { pattern: vec![6.0, 3.0] },
        start: Arrowhead::Triangle,
        end: Arrowhead::CircleSolid,
        ..Stroke::default()
    };
    rect.opacity = 0.5;
    rect.name = "Box".into();

    let mut oval = item(&mut d, Shape::Oval, shapes::ellipse(Rect::new(0.0, 0.0, 80.0, 40.0)), Affine::translate((10.0, 10.0)));
    oval.fill = Fill::swatch("Glow");
    let mut group = item(&mut d, Shape::Group, PathData::default(), Affine::translate((200.0, 100.0)));
    group.content = Content::Group { items: vec![Arc::new(oval)] };

    let mut inner = item(&mut d, Shape::Rectangle, shapes::rectangle(Rect::new(-20.0, -20.0, 100.0, 100.0)), Affine::IDENTITY);
    inner.fill = Fill::swatch("R=0 G=128 B=0");
    let mut frame = item(&mut d, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 60.0, 60.0)), Affine::translate((300.0, 50.0)));
    frame.content = Content::Group { items: vec![Arc::new(inner)] };

    let asset = AssetId(d.alloc());
    let asset = d.add_asset(Asset {
        id: asset,
        name: "grid.png".into(),
        mime: "image/png".into(),
        data: AssetData::embedded(fixtures::PNG_2X2.to_vec()),
        pixels: Some((2, 2)),
        ..Default::default()
    });
    let mut picture = item(&mut d, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 40.0, 40.0)), Affine::translate((400.0, 300.0)));
    picture.content = Content::Graphic(designcraft_doc::Graphic {
        transparency: Default::default(),
        source_asset: None,
        layer_options: None,
        asset,
        size: (48.0, 48.0),
        xf: Affine::translate((-4.0, -4.0)),
        clip: None,
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Fill::none(),
        color: None,
    });

    for it in [rect, group, frame, picture] {
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    }
    let source = Arc::new(d);
    let payload = to_objects(&ClipSnapshot { doc: source.clone(), origin: 0.0, source: None, copy: None }, &designcraft_compose::Cache::new());
    assert_eq!(payload.swatches.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Brand CMYK", "[Black]", "Glow"]);
    let (pasted, report) = round_trip(&payload);
    assert!(report.is_empty(), "{:?}", report.dropped());
    let (src, out) = (items(&source), items(&pasted));
    assert_eq!(out.len(), 4);

    // The rectangle: geometry, CMYK fill by its swatch, dashed stroke with arrowheads.
    assert_same_geometry(&src[0], &out[0]);
    let r = &out[0];
    assert_eq!((r.name.as_str(), r.opacity), ("Box", 0.5));
    assert_eq!(r.fill.swatch, "Brand CMYK");
    assert_eq!(pasted.resolve_color(&r.fill.swatch, r.fill.tint), Some(Color::cmyk(0.25, 0.5, 0.75, 0.125)));
    assert_eq!(r.stroke.swatch, "[Black]");
    assert_eq!((r.stroke.weight, &r.stroke.kind), (2.0, &StrokeType::Dashed { pattern: vec![6.0, 3.0] }));
    assert_eq!((r.stroke.start, r.stroke.end), (Arrowhead::Triangle, Arrowhead::CircleSolid));

    // The group and its radial gradient, placed as before.
    assert!(out[1].is_group());
    assert!(close(out[1].xf.translation().x, 200.0));
    let (a, b) = (&src[1].children()[0], &out[1].children()[0]);
    assert_same_geometry(a, b);
    assert_eq!(b.fill.swatch, "Glow");
    assert_eq!(designcraft_color::swatch::resolve_gradient(&pasted.swatches, "Glow"), Some(&glow));
    let bounds = b.path.bounds().unwrap();
    let ((c1, rx1, ry1), (c2, rx2, ry2)) = (a.fill.radial_ellipse(bounds), b.fill.radial_ellipse(bounds));
    assert!((c1 - c2).hypot() < 1e-6 && close(rx1, rx2) && close(ry1, ry2), "{c1:?} {rx1} {ry1} / {c2:?} {rx2} {ry2}");

    // Paste Into: the frame holds its object, clipped.
    assert_same_geometry(&src[2], &out[2]);
    let Content::Group { items: held } = &out[2].content else { panic!("not a frame with content: {:?}", out[2].content) };
    assert!(!out[2].is_group() && held.len() == 1);
    assert_same_geometry(&src[2].children()[0], &held[0]);
    assert_eq!(pasted.resolve_color(&held[0].fill.swatch, 1.0), Some(Color::rgb(0.0, 0.5, 0.0)));
    assert!(pasted.swatch(&held[0].fill.swatch).unwrap().hidden);

    // The image: its bytes, its frame and where its pixels land.
    assert_same_geometry(&src[3], &out[3]);
    let (Content::Graphic(g0), Content::Graphic(g1)) = (&src[3].content, &out[3].content) else { panic!("not a graphic") };
    assert_eq!(pasted.assets[&g1.asset].data.embedded_bytes().unwrap().as_slice(), fixtures::PNG_2X2);
    let pixels = |it: &Item, g: &designcraft_doc::Graphic| it.xf * g.xf * Affine::scale_non_uniform(g.size.0 / 2.0, g.size.1 / 2.0);
    for (x, y) in pixels(&src[3], g0).as_coeffs().iter().zip(pixels(&out[3], g1).as_coeffs()) {
        assert!(close(*x, y), "{:?} / {:?}", pixels(&src[3], g0), pixels(&out[3], g1));
    }
}

#[test]
fn the_sample_payload_pastes_with_its_fallbacks_and_reports_its_losses() {
    let decoded = bundle::decode(fixtures::VECTOR_V1_0, &Limits::DEFAULT).unwrap();
    let (snap, report) = from_objects(decoded).unwrap();
    let out = items(&snap.doc);
    let kinds: Vec<(String, &'static str)> = out
        .iter()
        .map(|it| {
            let kind = match &it.content {
                Content::Group { .. } if it.is_group() => "group",
                Content::Group { .. } => "frame",
                Content::Graphic(_) => "graphic",
                Content::Text(_) => "text",
                Content::Unassigned => "path",
            };
            (it.name.clone(), kind)
        })
        .collect();
    let names: Vec<String> = kinds.iter().map(|(n, k)| format!("{n}: {k}")).collect();
    assert_eq!(
        names,
        [
            "Artwork: group",
            "Effect with vector fallback: group",
            "Effect with rendered fallback: path",
            "Point text with outlines: text",
            ": text",
            ": text",
            ": text",
            "Price table: text",
            ": text"
        ]
    );
    let art = out[0].children();
    let parts: Vec<&str> = art
        .iter()
        .map(|c| match &c.content {
            Content::Group { .. } if c.is_group() => "group",
            Content::Group { .. } => "frame",
            Content::Graphic(_) => "graphic",
            _ => "path",
        })
        .collect();
    assert_eq!(parts, ["path", "frame", "path", "graphic", "group"]);
    assert!(out[0].isolate && art[3].locked && art[4].hidden && art[4].knockout);
    assert_eq!(art[1].children().len(), 1, "the Paste Into frame holds the clipped rectangle");
    assert_eq!(art[2].shape, Shape::GraphicLine);
    // The even-odd compound path keeps its hole.
    {
        use designcraft_geom::Shape as _;
        let compound = art[0].path.to_bezpath();
        assert_eq!(compound.winding(Point::new(60.0, 40.0)), 0);
        assert_ne!(compound.winding(Point::new(10.0, 10.0)), 0);
    }
    for f in [
        Feature::VariationAxes,
        Feature::MultipleFills,
        Feature::RadialGradient,
        Feature::Profile,
        Feature::Dash,
        Feature::Arrowheads,
        Feature::ImageLink,
    ] {
        assert!(report.dropped().contains(&f), "{f:?} not in {:?}", report.dropped());
    }
    for f in [Feature::FillRule, Feature::Text, Feature::Table] {
        assert!(!report.dropped().contains(&f), "{f:?} in {:?}", report.dropped());
    }
}

/// A path filled even-odd with a hole: the pasted path fills non-zero, with its hole.
#[test]
fn an_even_odd_donut_keeps_its_hole() {
    use designcraft_geom::Shape as _;
    let circle = |r: f64| super::write::subpaths(&shapes::ellipse(Rect::new(100.0 - r, 100.0 - r, 100.0 + r, 100.0 + r)));
    let mut subpaths = circle(40.0);
    subpaths.extend(circle(20.0));
    let red = co::Paint::Solid(co::Solid { colour: super::write::colour(Color::rgb(1.0, 0.0, 0.0)), ..Default::default() });
    let mut payload = co::Payload::new(co::Generator::default());
    payload.nodes = vec![co::Node::new(
        co::NodeId(0),
        co::NodeKind::Path(co::Path { subpaths, fill_rule: co::FillRule::EvenOdd, fills: vec![red], strokes: vec![] }),
    )];
    let (pasted, report) = round_trip(&payload);
    assert!(report.is_empty(), "{:?}", report.dropped());
    let donut = items(&pasted)[0].path.to_bezpath();
    assert_eq!(donut.winding(Point::new(100.0, 100.0)), 0, "the hole is filled");
    assert_ne!(donut.winding(Point::new(130.0, 100.0)), 0, "the ring is empty");
}

#[test]
fn an_even_odd_path_of_many_rings_converts_quickly_and_keeps_its_holes() {
    use designcraft_geom::Shape as _;
    let circle = |cx: f64, cy: f64, r: f64| super::write::subpaths(&shapes::ellipse(Rect::new(cx - r, cy - r, cx + r, cy + r)));
    let centre = |i: usize| (f64::from((i % 25) as u32) * 30.0, f64::from((i / 25) as u32) * 30.0);
    let mut subpaths = Vec::new();
    for i in 0..500 {
        let (x, y) = centre(i);
        subpaths.extend(circle(x, y, 12.0));
        subpaths.extend(circle(x, y, 6.0));
    }
    let mut payload = co::Payload::new(co::Generator::default());
    payload.nodes = vec![co::Node::new(
        co::NodeId(0),
        co::NodeKind::Path(co::Path {
            subpaths,
            fill_rule: co::FillRule::EvenOdd,
            fills: vec![co::Paint::Solid(co::Solid::default())],
            strokes: vec![],
        }),
    )];
    let started = std::time::Instant::now();
    let (pasted, report) = round_trip(&payload);
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
    assert!(report.is_empty(), "{:?}", report.dropped());
    let rings = items(&pasted)[0].path.to_bezpath();
    for i in [0, 137, 499] {
        let (x, y) = centre(i);
        assert_eq!(rings.winding(Point::new(x, y)), 0, "ring {i}'s hole is empty");
        assert_ne!(rings.winding(Point::new(x + 9.0, y)), 0, "ring {i} is filled");
    }
}

/// A filled even-odd path of closed polygons through `polygons`' points, in a payload of its own.
fn even_odd_polygons(polygons: impl IntoIterator<Item = Vec<Point>>) -> co::Payload {
    use designcraft_geom::{Anchor, SubPath};
    let path = PathData::new(polygons.into_iter().map(|points| SubPath::new(points.into_iter().map(Anchor::corner).collect(), true)).collect());
    let mut payload = co::Payload::new(co::Generator::default());
    payload.nodes = vec![co::Node::new(
        co::NodeId(0),
        co::NodeKind::Path(co::Path {
            subpaths: super::write::subpaths(&path),
            fill_rule: co::FillRule::EvenOdd,
            fills: vec![co::Paint::Solid(co::Solid::default())],
            strokes: vec![],
        }),
    )];
    payload
}

/// Every `step`th of `n` points around a circle of radius 50 at (`cx`, 100), starting at the top:
/// with `step` 1 a polygon, otherwise a star whose one outline crosses itself.
fn star(n: usize, step: usize, cx: f64) -> Vec<Point> {
    (0..n)
        .map(|k| {
            let a = std::f64::consts::TAU * ((k * step) % n) as f64 / n as f64;
            Point::new(cx + 50.0 * a.sin(), 100.0 - 50.0 * a.cos())
        })
        .collect()
}

#[test]
fn an_even_odd_pentagram_pastes_with_its_centre_open() {
    use designcraft_geom::Shape as _;
    let (pasted, report) = round_trip(&even_odd_polygons([star(5, 2, 100.0)]));
    assert!(report.is_empty(), "{:?}", report.dropped());
    let star = items(&pasted)[0].path.to_bezpath();
    assert_eq!(star.winding(Point::new(100.0, 100.0)), 0, "the centre is filled");
    assert_ne!(star.winding(Point::new(100.0, 70.0)), 0, "the top point is empty");
}

/// Paste doesn't resolve an even-odd path whose subpaths cross too often, or that cross with too
/// many segments: it keeps the outline as copied and reports the fill rule.
#[test]
fn an_even_odd_path_past_the_resolving_limits_keeps_its_outline_and_reports_the_fill_rule() {
    use designcraft_geom::pathfinder::{EVEN_ODD_MAX_CROSSINGS, EVEN_ODD_MAX_SEGMENTS};
    // A star of n points, each edge crossing most of the others: about n² / 4 crossings.
    let n = 4 * (EVEN_ODD_MAX_CROSSINGS as f64).sqrt() as usize + 1;
    // Two polygons that cross twice, with more segments between them than the limit.
    let m = EVEN_ODD_MAX_SEGMENTS / 2 + 1;
    for polygons in [vec![star(n, n / 2, 100.0)], vec![star(m, 1, 100.0), star(m, 1, 130.0)]] {
        let anchors: usize = polygons.iter().map(Vec::len).sum();
        let (pasted, report) = round_trip(&even_odd_polygons(polygons));
        assert!(report.dropped().contains(&Feature::FillRule), "{:?}", report.dropped());
        let path = &items(&pasted)[0].path;
        assert_eq!(path.anchor_count(), anchors, "the outline as copied");
    }
}

/// A path whose fill and stroke paint opacities differ pastes with them as its fill and stroke
/// levels, reports nothing lost, and copies back out with the same paint opacities.
#[test]
fn fill_and_stroke_paint_opacities_round_trip_as_their_levels() {
    let solid = |opacity: f64| co::Paint::Solid(co::Solid { colour: super::write::colour(Color::rgb(1.0, 0.0, 0.0)), opacity, ..Default::default() });
    let square = super::write::subpaths(&shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)));
    let mut payload = co::Payload::new(co::Generator::default());
    let path = co::Path { subpaths: square, fills: vec![solid(0.4)], strokes: vec![co::Stroke::new(solid(1.0), 1.0)], ..Default::default() };
    payload.nodes = vec![co::Node::new(co::NodeId(0), co::NodeKind::Path(path))];

    let (pasted, report) = round_trip(&payload);
    assert!(!report.dropped().contains(&Feature::Opacity), "{:?}", report.dropped());
    let it = &items(&pasted)[0];
    let (fill, stroke) = (f64::from(it.levels.fill.opacity), f64::from(it.levels.stroke.opacity));
    assert!(close(fill, 0.4) && close(stroke, 1.0), "fill {fill}, stroke {stroke}");
    assert!(it.opacity >= 1.0, "the object level stays opaque: {}", it.opacity);

    let out = to_objects(&ClipSnapshot { doc: pasted.clone(), origin: 0.0, source: None, copy: None }, &designcraft_compose::Cache::new());
    let co::NodeKind::Path(p) = &out.nodes[0].kind else { panic!("not a path: {:?}", out.nodes[0].kind) };
    let opacity = |paint: &co::Paint| match paint {
        co::Paint::Solid(s) => s.opacity,
        other => panic!("not solid: {other:?}"),
    };
    assert!(close(opacity(&p.fills[0]), 0.4) && close(opacity(&p.strokes[0].paint), 1.0), "{p:?}");
}

/// A swatch name the destination has keeps the destination's definition.
#[test]
fn a_clashing_swatch_name_keeps_the_destinations_colour() {
    let mut payload = co::Payload::new(co::Generator::default());
    let red = super::write::colour(Color::rgb(1.0, 0.0, 0.0));
    payload.swatches = vec![co::Swatch {
        name: "Brand".into(),
        paint: co::Paint::Solid(co::Solid { colour: red.clone(), ..Default::default() }),
        global: true,
        spot: false,
    }];
    let fill = co::Paint::Solid(co::Solid { colour: red, swatch: Some(co::SwatchId(0)), ..Default::default() });
    let square = super::write::subpaths(&shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)));
    payload.nodes = vec![co::Node::new(co::NodeId(0), co::NodeKind::Path(co::Path { subpaths: square, fills: vec![fill], ..Default::default() }))];
    let (clip, _) = round_trip(&payload);

    let mut s = crate::Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.edit(|d, _| {
        d.swatches.push(swatch("Brand", SwatchValue::Color { color: Color::rgb(0.0, 0.0, 1.0), color_type: ColorType::Process }));
        Ok(())
    })
    .unwrap();
    s.clipboard = Some(ClipSnapshot { doc: clip, origin: 0.0, source: None, copy: None });
    let ids = s.execute("edit.paste", &json!({})).unwrap()["ids"].clone();
    let d = &s.doc().unwrap().doc;
    let it = d.item(ItemId(ids[0].as_u64().unwrap())).unwrap();
    assert_eq!(it.fill.swatch, "Brand");
    assert_eq!(d.resolve_color("Brand", 1.0), Some(Color::rgb(0.0, 0.0, 1.0)));
    assert_eq!(d.swatches.iter().filter(|w| w.name == "Brand").count(), 1);
}

#[test]
fn page_and_bounds_are_in_the_points_of_the_page_the_objects_are_on() {
    let mut s = crate::Session::new();
    s.execute("file.new", &json!({"pages": 4, "facingPages": true})).unwrap();
    let cache = designcraft_compose::Cache::new();
    // Spread 1 is pages 2 and 3 (the copy is on the left one), spread 2 page 4 alone on the left.
    for spread in [1, 2] {
        let left = s.doc().unwrap().doc.spreads[spread].pages[0].x;
        let sr = serde_json::to_value(designcraft_doc::SpreadRef::Doc(spread)).unwrap();
        let id = s.execute("frame.create", &json!({"spread": sr, "rect": [left + 20.0, 30.0, left + 120.0, 90.0]})).unwrap()["id"].clone();
        s.execute("selection.set", &json!({"ids": [id]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let payload = to_objects(s.clipboard.as_ref().unwrap(), &cache);
        let (page, b) = (payload.page.unwrap(), payload.bounds.unwrap());
        assert!(b.x0 >= 0.0 && b.y0 >= 0.0 && b.x1 <= page.width && b.y1 <= page.height, "spread {spread}: {b:?} in {page:?}");
        assert!(close(b.x0, 20.0) && close(b.y0, 30.0), "spread {spread}: {b:?}");
    }
}

/// The format's grey is light (0 black, 1 white) and DesignCraft's is ink (0 white). The payload is
/// built by hand, so a conversion left out of both the writer and the reader can't pass.
#[test]
fn grey_is_light_in_the_payload_and_ink_in_the_document() {
    let grey = co::Colour { space: co::ColourSpace::Gray, components: vec![0.25], profile: None, spot: None };
    let square = super::write::subpaths(&shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)));
    let fill = co::Paint::Solid(co::Solid { colour: grey, ..Default::default() });
    let mut payload = co::Payload::new(co::Generator::default());
    payload.nodes = vec![co::Node::new(co::NodeId(0), co::NodeKind::Path(co::Path { subpaths: square, fills: vec![fill], ..Default::default() }))];
    let (pasted, _) = round_trip(&payload);
    let it = &items(&pasted)[0];
    assert_eq!(pasted.resolve_color(&it.fill.swatch, it.fill.tint), Some(Color::gray(0.75)), "a dark grey is three quarters ink");

    let mut d = Document::new(&NewDocument::default());
    d.swatches.push(swatch("Ink", SwatchValue::Color { color: Color::gray(1.0), color_type: ColorType::Process }));
    let mut black = item(&mut d, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)), Affine::IDENTITY);
    black.fill = Fill::swatch("Ink");
    d.insert_item(SpreadRef::Doc(0), black, None).unwrap();
    let payload = to_objects(&ClipSnapshot { doc: Arc::new(d), origin: 0.0, source: None, copy: None }, &designcraft_compose::Cache::new());
    let co::NodeKind::Path(p) = &payload.nodes[0].kind else { panic!("a path: {:?}", payload.nodes[0].kind) };
    let co::Paint::Solid(s) = &p.fills[0] else { panic!("a solid fill: {:?}", p.fills) };
    assert_eq!((s.colour.space, s.colour.components.as_slice()), (co::ColourSpace::Gray, [0.0].as_slice()), "full ink is black");
}
