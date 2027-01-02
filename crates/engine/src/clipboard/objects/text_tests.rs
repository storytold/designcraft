//! Text through craft-objects: stories, styles, threads, on-path text, fallbacks and caret paste.

use std::num::NonZeroU32;
use std::sync::Arc;

use craft_objects::model::{self as co, Feature};
use craft_objects::{Limits, bundle, fixtures};
use designcraft_color::swatch::{Swatch, SwatchValue};
use designcraft_color::{Color, ColorType, Gradient, GradientKind, GradientStop};
use designcraft_doc::build::NewDocument;
use designcraft_doc::{Align, CharProps, Content, Document, Item, ItemId, ParaAttrs, ParaFormat, ParagraphStyle, PathType, SpreadRef, StoryId};
use designcraft_geom::{Affine, Point, Rect, shapes};
use serde_json::json;

use super::{from_objects, text_from_objects, to_objects};
use crate::clipboard::ClipSnapshot;

fn round_trip(payload: &co::Payload) -> (Arc<Document>, co::Report) {
    let bytes = bundle::encode(payload, &Limits::DEFAULT).expect("encodes");
    let decoded = bundle::decode(&bytes, &Limits::DEFAULT).expect("decodes");
    let (snap, report) = from_objects(decoded).expect("converts");
    (snap.doc, report)
}

fn payload_of(d: Document) -> co::Payload {
    to_objects(&ClipSnapshot { doc: Arc::new(d), origin: 0.0, source: None, copy: None }, &designcraft_compose::Cache::new())
}

fn body_style(space_after: f64, align: Align) -> ParagraphStyle {
    ParagraphStyle {
        name: "Body".into(),
        based_on: None,
        next_style: None,
        para: ParaAttrs { space_after: Some(space_after), align: Some(align), ..Default::default() },
        chars: Default::default(),
        shortcut: String::new(),
    }
}

/// A frame of two paragraphs in style Body (the second centred locally) whose second word is bold
/// Brand Red, and a story threaded through two frames.
fn text_document() -> (Document, StoryId, StoryId, [ItemId; 3]) {
    let mut d = Document::new(&NewDocument::default());
    d.swatches.push(Swatch {
        name: "Brand Red".into(),
        value: SwatchValue::Color { color: Color::rgb(0.875, 0.125, 0.25), color_type: ColorType::Process },
        locked: false,
        named: true,
        hidden: false,
    });
    d.styles_mut().paragraph.push(body_style(6.0, Align::Left));
    let layer = d.default_layer();
    let body = ParaFormat { style: "Body".into(), ..Default::default() };
    let (a, s1) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 236.0, 136.0), layer, "Plain bold\nSecond line", body).unwrap();
    let st = d.story_mut(s1).unwrap();
    st.format_chars(6..10, |f| {
        f.over.font_style = Some("Bold".into());
        f.over.fill = Some("Brand Red".into());
    });
    st.format_paras(11..12, |p| p.para.align = Some(Align::Center));
    let (b, s2) = d
        .add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 200.0, 136.0, 260.0), layer, "Threaded text that flows on", ParaFormat::default())
        .unwrap();
    let mut second = d.item(b).unwrap().clone();
    second.id = ItemId(d.alloc());
    second.xf = Affine::translate((200.0, 0.0)) * second.xf;
    let c = second.id;
    d.insert_item(SpreadRef::Doc(0), second, None).unwrap();
    d.story_mut(s2).unwrap().frames.push(c);
    (d, s1, s2, [a, b, c])
}

/// Each run's text, character style and the resolved attributes a test looks at.
fn runs(d: &Document, sid: StoryId) -> Vec<(String, String, String, String, f64)> {
    let st = d.story(sid).unwrap();
    let mut out = Vec::new();
    for (pi, range) in st.para_ranges().into_iter().enumerate() {
        let (_, pc) = d.styles.resolve_para(&st.paras[pi]);
        for (r, f) in st.runs() {
            let (s, e) = (r.start.max(range.start), r.end.min(range.end));
            if s < e {
                let cp: CharProps = d.styles.resolve_char(&pc, f);
                out.push((st.text[s..e].to_string(), f.style.clone(), cp.font_style, cp.fill, cp.size));
            }
        }
    }
    out
}

fn text_items(d: &Document) -> Vec<Arc<Item>> {
    d.spreads[0].items.iter().filter(|it| matches!(it.content, Content::Text(_))).cloned().collect()
}

fn story_of(it: &Item) -> StoryId {
    it.text_frame().unwrap().story
}

#[test]
fn text_frames_survive_a_round_trip_with_styles_runs_and_threads() {
    let (d, s1, s2, [a, b, c]) = text_document();
    let src_runs = (runs(&d, s1), runs(&d, s2));
    let src_xf = [a, b, c].map(|id| d.item(id).unwrap().xf);
    let payload = payload_of(d);
    assert_eq!(payload.stories.len(), 2);
    assert_eq!(payload.stories[0].text, "Plain bold\nSecond line");
    assert!(payload.para_styles.iter().any(|s| s.name == "Body"));
    assert!(payload.fonts.iter().any(|f| f.style == "Bold"));

    let (pasted, report) = round_trip(&payload);
    assert!(!report.dropped().contains(&Feature::Text), "{:?}", report.dropped());
    let frames = text_items(&pasted);
    assert_eq!(frames.len(), 3);
    let (p1, p2) = (story_of(&frames[0]), story_of(&frames[1]));
    assert_eq!(story_of(&frames[2]), p2, "both frames show the threaded story");
    assert_eq!(runs(&pasted, p1), src_runs.0);
    assert_eq!(runs(&pasted, p2), src_runs.1);
    let st = pasted.story(p1).unwrap();
    assert_eq!(st.paras.iter().map(|p| p.style.as_str()).collect::<Vec<_>>(), ["Body", "Body"]);
    let resolved: Vec<_> = st.paras.iter().map(|p| pasted.styles.resolve_para(p).0).collect();
    assert_eq!((resolved[0].align, resolved[1].align), (Align::Left, Align::Center));
    assert_eq!((resolved[0].space_after, resolved[1].space_after), (6.0, 6.0));
    assert_eq!(pasted.styles.para("Body").and_then(|s| s.para.space_after), Some(6.0));
    let thread: Vec<Affine> = pasted.story(p2).unwrap().frames.iter().map(|id| pasted.item(*id).unwrap().xf).collect();
    for (got, want) in thread.iter().zip(&src_xf[1..]) {
        assert!(got.as_coeffs().iter().zip(want.as_coeffs()).all(|(x, y)| (x - y).abs() < 1e-6), "{got:?} != {want:?}");
    }
    assert_eq!(thread.len(), 2);
    assert_eq!(pasted.resolve_color("Brand Red", 1.0), Some(Color::rgb(0.875, 0.125, 0.25)));
}

#[test]
fn text_on_a_path_keeps_its_start_and_end() {
    let mut d = Document::new(&NewDocument::default());
    let layer = d.default_layer();
    let (id, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 100.0, 20.0), layer, "Along", ParaFormat::default()).unwrap();
    let it = d.item_mut(id).unwrap();
    it.path = shapes::line(Point::new(0.0, 0.0), Point::new(100.0, 0.0));
    it.xf = Affine::translate((50.0, 300.0));
    it.text_frame_mut().unwrap().options.path = Some(PathType { start: 10.0, end: Some(80.0), ..Default::default() });
    let payload = payload_of(d);
    let co::NodeKind::Text(t) = &payload.nodes[0].kind else { panic!("{:?}", payload.nodes[0].kind) };
    let co::Frame::OnPath { start, end, .. } = &t.frame else { panic!("{:?}", t.frame) };
    assert!((start - 0.1).abs() < 1e-9 && (end - 0.8).abs() < 1e-9, "{start} {end}");

    let (pasted, _) = round_trip(&payload);
    let frame = &text_items(&pasted)[0];
    let pt = frame.text_frame().unwrap().options.path.clone().unwrap();
    assert!((pt.start - 10.0).abs() < 1e-6 && pt.end.is_some_and(|e| (e - 80.0).abs() < 1e-6), "{pt:?}");
    assert_eq!(pasted.story(story_of(frame)).unwrap().text, "Along");
}

#[test]
fn closed_path_wrapped_start_survives_clipboard_round_trip() {
    let rect = designcraft_geom::PathData::single(designcraft_geom::SubPath::polyline(
        &[Point::new(120.0, 30.0), Point::new(0.0, 30.0), Point::new(0.0, 0.0), Point::new(120.0, 0.0)],
        true,
    ));
    for (start_in, expected_start) in [(5000.0, 200.0), (300.0, 300.0)] {
        let mut d = Document::new(&NewDocument::default());
        let layer = d.default_layer();
        let (id, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 120.0, 30.0), layer, "Along", ParaFormat::default()).unwrap();
        let it = d.item_mut(id).unwrap();
        it.shape = designcraft_doc::Shape::Polygon;
        it.path = rect.clone();
        it.text_frame_mut().unwrap().options.path = Some(PathType { start: start_in, end: None, ..Default::default() });
        let payload = payload_of(d);
        let (pasted, _) = round_trip(&payload);
        let pt = text_items(&pasted)[0].text_frame().unwrap().options.path.clone().unwrap();
        assert!((pt.start - expected_start).abs() < 1e-6 && pt.end.is_none(), "start={start_in}: got {pt:?}");
    }
}

#[test]
fn text_on_a_compound_path_is_measured_and_outlined_along_the_subpath_written() {
    let mut d = Document::new(&NewDocument::default());
    let layer = d.default_layer();
    let (id, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 100.0, 20.0), layer, "Along", ParaFormat::default()).unwrap();
    let it = d.item_mut(id).unwrap();
    // The text fits on the first subpath; the second, three times as long, lies far below it.
    let mut path = shapes::line(Point::new(0.0, 0.0), Point::new(100.0, 0.0));
    path.subpaths.extend(shapes::line(Point::new(0.0, 200.0), Point::new(300.0, 200.0)).subpaths);
    it.path = path;
    it.text_frame_mut().unwrap().options.path = Some(PathType { start: 10.0, end: Some(80.0), ..Default::default() });
    let payload = payload_of(d);
    let node = &payload.nodes[0];
    let co::NodeKind::Text(t) = &node.kind else { panic!("{:?}", node.kind) };
    let co::Frame::OnPath { start, end, .. } = &t.frame else { panic!("{:?}", t.frame) };
    assert!((start - 0.1).abs() < 1e-9 && (end - 0.8).abs() < 1e-9, "fractions of the first subpath: {start} {end}");
    let Some(co::Fallback::Nodes(outlines)) = &node.fallback else { panic!("outlines: {:?}", node.fallback) };
    let glyphs: Vec<Point> = outlines
        .iter()
        .flat_map(|n| match &n.kind {
            co::NodeKind::Path(p) => p.subpaths.iter().flat_map(|sp| sp.anchors.iter().map(|a| a.p)).collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect();
    assert!(!glyphs.is_empty() && glyphs.iter().all(|p| p.y < 100.0), "along the first subpath: {glyphs:?}");

    let (pasted, _) = round_trip(&payload);
    let pt = text_items(&pasted)[0].text_frame().unwrap().options.path.clone().unwrap();
    assert!((pt.start - 10.0).abs() < 1e-6 && pt.end.is_some_and(|e| (e - 80.0).abs() < 1e-6), "{pt:?}");
}

/// The destination's Body wins; the copied paragraph's own alignment and the copied run's look stay.
#[test]
fn pasted_text_takes_the_destinations_style_and_keeps_its_local_look() {
    let (d, ..) = text_document();
    let (clip, _) = {
        let bytes = bundle::encode(&payload_of(d), &Limits::DEFAULT).unwrap();
        from_objects(bundle::decode(&bytes, &Limits::DEFAULT).unwrap()).unwrap()
    };
    let mut s = crate::Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.edit(|d, _| {
        d.styles_mut().paragraph.push(body_style(20.0, Align::Right));
        Ok(())
    })
    .unwrap();
    s.clipboard = Some(clip);
    let ids = s.execute("edit.paste", &json!({})).unwrap()["ids"].clone();
    let d = &s.doc().unwrap().doc;
    let first = d.item(ItemId(ids[0].as_u64().unwrap())).unwrap();
    let sid = story_of(first);
    let st = d.story(sid).unwrap();
    assert_eq!(d.styles.paragraph.iter().filter(|p| p.name == "Body").count(), 1);
    assert_eq!(d.styles.para("Body").and_then(|p| p.para.space_after), Some(20.0));
    let resolved: Vec<_> = st.paras.iter().map(|p| d.styles.resolve_para(p).0).collect();
    assert_eq!(st.paras[0].style, "Body");
    assert_eq!((resolved[0].space_after, resolved[0].align), (20.0, Align::Right), "the destination's Body");
    assert_eq!(resolved[1].align, Align::Center, "the copied local alignment");
    let looks = runs(d, sid);
    assert_eq!(looks[1], ("bold".into(), "[None]".into(), "Bold".into(), "Brand Red".into(), 12.0));
    assert_eq!(d.resolve_color("Brand Red", 1.0), Some(Color::rgb(0.875, 0.125, 0.25)));
}

/// A story with a value this version doesn't know pastes as its frames' outlines.
#[test]
fn a_story_dropped_by_decode_pastes_as_its_outlines() {
    let mut d = Document::new(&NewDocument::default());
    let layer = d.default_layer();
    d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 236.0, 136.0), layer, "Outlined", ParaFormat::default()).unwrap();
    let mut payload = payload_of(d);
    assert!(matches!(payload.nodes[0].fallback, Some(co::Fallback::Nodes(ref n)) if !n.is_empty()), "the frame carries its outlines");
    payload.stories[0].runs[0].attrs.leading = co::Leading::Unknown;
    let (pasted, report) = round_trip(&payload);
    assert!(report.dropped().contains(&Feature::Leading), "{:?}", report.dropped());
    let out = &pasted.spreads[0].items;
    assert_eq!(out.len(), 1);
    assert!(out[0].is_group() && !out[0].children().is_empty(), "{:?}", out[0].content);
    assert!(text_items(&pasted).is_empty() && pasted.stories.is_empty());
}

#[test]
fn text_from_objects_gives_the_plain_text_and_its_formatting() {
    let payload = fixtures::vector_decoded();
    let (slice, plain, source) = text_from_objects(&payload).expect("the payload has text");
    let a = designcraft_doc::TABLE_ANCHOR;
    // The inline table stays in its story; the placed table follows the stories, in a paragraph of
    // its own. Cells' stories are no paragraphs of the slice.
    let text = format!(
        "Point text\nRich text: bold, light, shifted.\nPrice\t12.50\nשלום עולם\nAlong a curve\nBefore the table.\n{a}\nAfter the table.\n{a}"
    );
    assert_eq!(slice.text, text);
    assert_eq!(plain, text.replace(a, ""), "the plain text leaves the table anchors out");
    assert_eq!(slice.paras.len(), 9);
    assert!(slice.frames.is_empty());
    slice.check().unwrap();
    let tables: Vec<_> = slice.paras.iter().filter_map(|p| p.table).map(|id| &slice.tables[&id]).collect();
    assert_eq!(tables.iter().map(|t| (t.nrows(), t.ncols())).collect::<Vec<_>>(), [(1, 2), (3, 3)]);
    let mut at = 0;
    let mut pieces = Vec::new();
    for r in &slice.chars {
        pieces.push((&slice.text[at..at + r.len], r.format.style.as_str()));
        at += r.len;
    }
    assert!(pieces.contains(&("bold, ", "Emphasis")), "{pieces:?}");
    let light = slice.chars[pieces.iter().position(|p| p.0 == "light, ").unwrap()].format.over.clone();
    assert_eq!((light.size, light.underline), (Some(10.0), Some(true)));
    let fill = light.fill.unwrap();
    assert_eq!(source.resolve_color(&fill, 1.0), Some(Color::cmyk(0.0, 0.25, 0.5, 0.125)));
    assert_eq!(slice.paras[1].style, "Body");
    assert!(source.styles.char_style("Emphasis").is_some() && source.styles.para("Body").is_some());
}

/// A pasted gradient keeps its stops where the destination has another hidden "Gradient".
#[test]
fn a_pasted_gradient_keeps_its_stops_beside_a_hidden_gradient_of_the_same_name() {
    let stops = |a: Color, b: Color| Gradient { kind: GradientKind::Linear, stops: vec![GradientStop::new(0.0, a), GradientStop::new(1.0, b)] };
    let ours = stops(Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.0, 0.0, 1.0));
    let mut payload = co::Payload::new(co::Generator::default());
    let paint = co::Paint::Gradient(co::Gradient {
        stops: ours
            .stops
            .iter()
            .map(|s| co::Stop { offset: f64::from(s.offset), colour: super::write::colour(s.color), opacity: 1.0, midpoint: 0.5 })
            .collect(),
        end: Point::new(10.0, 0.0),
        ..Default::default()
    });
    let square = super::write::subpaths(&shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)));
    payload.nodes = vec![co::Node::new(co::NodeId(0), co::NodeKind::Path(co::Path { subpaths: square, fills: vec![paint], ..Default::default() }))];
    let (clip, _) = round_trip(&payload);

    let mut s = crate::Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.edit(|d, _| {
        let theirs = stops(Color::rgb(0.0, 1.0, 0.0), Color::rgb(1.0, 1.0, 0.0));
        d.swatches.push(Swatch {
            name: "Gradient".into(),
            value: SwatchValue::Gradient { gradient: theirs },
            locked: false,
            named: false,
            hidden: true,
        });
        Ok(())
    })
    .unwrap();
    s.clipboard = Some(ClipSnapshot { doc: clip, origin: 0.0, source: None, copy: None });
    let ids = s.execute("edit.paste", &json!({})).unwrap()["ids"].clone();
    let d = &s.doc().unwrap().doc;
    let it = d.item(ItemId(ids[0].as_u64().unwrap())).unwrap();
    assert_ne!(it.fill.swatch, "Gradient");
    let Some(SwatchValue::Gradient { gradient }) = d.swatch(&it.fill.swatch).map(|w| &w.value) else { panic!("{:?}", it.fill) };
    assert_eq!(gradient.stops.iter().map(|s| s.color).collect::<Vec<_>>(), [Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.0, 0.0, 1.0)]);
    assert!(
        matches!(d.swatch("Gradient").map(|w| &w.value), Some(SwatchValue::Gradient { gradient }) if gradient.stops[0].color == Color::rgb(0.0, 1.0, 0.0))
    );
}

#[test]
fn values_outside_designcraft_s_ranges_paste_clamped() {
    let mut d = Document::new(&NewDocument::default());
    let layer = d.default_layer();
    d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 100.0, 20.0), layer, "Huge", ParaFormat::default()).unwrap();
    let mut payload = payload_of(d);
    let co::NodeKind::Text(t) = &mut payload.nodes[0].kind else { panic!() };
    (t.columns, t.gutter) = (NonZeroU32::new(1000).unwrap(), 1e9);
    t.insets = co::Insets { top: 1e9, right: -5.0, bottom: 0.0, left: 0.0 };
    let a = &mut payload.stories[0].runs[0].attrs;
    (a.size, a.leading, a.tracking, a.baseline_shift) = (1e6, co::Leading::Points(1e7), -1e6, 1e9);
    (a.horizontal_scale, a.vertical_scale, a.stroke_width) = (0.0, 1e3, 1e5);
    let p = &mut payload.stories[0].paragraphs[0].attrs;
    (p.first_indent, p.start_indent, p.space_before) = (-1e9, -50.0, 1e9);
    let square = super::write::subpaths(&shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)));
    let mut stroke = co::Stroke::new(co::Paint::Solid(co::Solid::default()), 1e9);
    stroke.miter = 0.0;
    payload.nodes.push(co::Node::new(co::NodeId(99), co::NodeKind::Path(co::Path { subpaths: square, strokes: vec![stroke], ..Default::default() })));

    let (pasted, _) = round_trip(&payload);
    let frame = &text_items(&pasted)[0];
    let opts = &frame.text_frame().unwrap().options;
    assert_eq!((opts.columns, opts.gutter, opts.inset), (40, 1440.0, [15552.0, 0.0, 0.0, 0.0]));
    let story = pasted.story(story_of(frame)).unwrap();
    let c = &story.chars[0].format.over;
    assert_eq!(
        (c.size, c.leading, c.tracking, c.baseline_shift),
        (Some(1296.0), Some(designcraft_doc::Leading::Points(5000.0)), Some(-1000.0), Some(5000.0))
    );
    assert_eq!((c.h_scale, c.v_scale, c.stroke_weight), (Some(0.01), Some(10.0), Some(800.0)));
    let para = &story.paras[0].para;
    // 0 is the default, so the paragraph leaves the clamped left indent out.
    assert_eq!((para.first_line_indent, para.left_indent.unwrap_or(0.0), para.space_before), (Some(-15552.0), 0.0, Some(15552.0)));
    let path = pasted.spreads[0].items.iter().find(|it| !matches!(it.content, Content::Text(_))).expect("the path");
    assert_eq!((path.stroke.weight, path.stroke.miter_limit), (1000.0, 1.0));
}

/// A paragraph style's character settings travel with it, and a run keeps as local overrides only
/// what differs from them.
#[test]
fn a_paragraph_styles_character_settings_round_trip_and_leave_only_true_overrides_local() {
    let mut d = Document::new(&NewDocument::default());
    d.swatches.push(Swatch {
        name: "Brand Red".into(),
        value: SwatchValue::Color { color: Color::rgb(0.875, 0.125, 0.25), color_type: ColorType::Process },
        locked: false,
        named: true,
        hidden: false,
    });
    let mut heading = body_style(0.0, Align::Left);
    heading.name = "Heading".into();
    heading.chars.font_family = Some("Helvetica".into());
    heading.chars.size = Some(24.0);
    heading.chars.fill = Some("Brand Red".into());
    d.styles_mut().paragraph.push(heading);
    let layer = d.default_layer();
    let style = ParaFormat { style: "Heading".into(), ..Default::default() };
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 200.0, 100.0), layer, "Plain big", style).unwrap();
    d.story_mut(sid).unwrap().format_chars(6..9, |f| f.over.size = Some(40.0));

    let (pasted, _) = round_trip(&payload_of(d));
    let own = pasted.styles.para("Heading").expect("the style comes along");
    assert_eq!((own.chars.font_family.as_deref(), own.chars.size, own.chars.fill.as_deref()), (Some("Helvetica"), Some(24.0), Some("Brand Red")));
    let st = pasted.story(story_of(&text_items(&pasted)[0])).unwrap();
    assert_eq!(st.paras[0].style, "Heading");
    let overs: Vec<_> = st.chars.iter().map(|c| (c.len, c.format.over.size, c.format.over.font_family.clone(), c.format.over.fill.clone())).collect();
    assert_eq!(overs, [(6, None, None, None), (3, Some(40.0), None, None)]);
}
