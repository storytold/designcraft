use designcraft_doc::build::NewDocument;
use designcraft_doc::{Align, Composer, Document, ParaAttrs, ParaFormat, SpreadRef};
use designcraft_geom::Rect;

use super::*;

mod framegrid;
mod hyphen_ranks;

#[test]
fn long_wrapped_paragraph_rechecks_width_after_estimated_slots_end() {
    let text="Distinctive shapes and warm colours set the rhythm of the page. The story flows around the illustration while the frame keeps its original dimensions. ".repeat(14);
    let (mut d, sid, _) = doc_with(&text, Rect::new(36.0, 36.0, 576.0, 756.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
        f.over.font_family = Some("Source Serif 4".into());
        f.over.size = Some(13.0);
        f.over.leading = Some(designcraft_doc::Leading::Points(17.0));
    });
    add_wrap_objects(&mut d, &[(Rect::new(180.0, 135.0, 440.0, 568.3333333333334), [13.5; 4], WrapMode::Contour)]);
    let composed = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &composed.frames[0].lines;
    assert!(lines.iter().any(|l| l.baseline > 450.0 && l.baseline < 560.0));
    for line in lines {
        for glyph in line.glyphs.iter().filter(|g| g.visible && text.as_bytes().get(g.byte).is_some_and(|b| !b.is_ascii_whitespace())) {
            assert!(
                glyph.x + glyph.adv <= line.x1 + 0.5,
                "glyph {} ends at {} outside the segment {}..{} on baseline {}",
                glyph.byte,
                glyph.x + glyph.adv,
                line.x0,
                line.x1,
                line.baseline
            );
        }
    }
}

const LOREM: &str = "Typography is the art and technique of arranging type to make written language legible, readable and appealing when displayed. \
The arrangement of type involves selecting typefaces, point sizes, line lengths, line spacing, and letter spacing, and adjusting the space between pairs of letters.";

fn doc_with(text: &str, rect: Rect, para: ParaAttrs) -> (Document, StoryId, ItemId) {
    // Cache identity assertions below assume stable font inputs. The isolated integration
    // regression covers initial catalog publication while a composition is cached.
    let _ = FontDb::global().families();
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (fid, sid) = d.add_text_frame(SpreadRef::Doc(0), rect, lid, text, ParaFormat { para, ..Default::default() }).unwrap();
    (d, sid, fid)
}

fn all_lines(cs: &ComposedStory) -> Vec<&Line> {
    cs.frames.iter().flat_map(|f| f.lines.iter()).collect()
}

/// A long run of soft hyphens composes: each one's hyphen width comes from the last other glyph,
/// kept as the breaker goes (it searched back over the whole run for every one).
#[test]
fn a_run_of_soft_hyphens_composes() {
    let text = format!("Word{}end", "\u{AD}".repeat(3_900));
    let (d, sid, _) = doc_with(&text, Rect::new(36.0, 36.0, 300.0, 700.0), ParaAttrs::default());
    let t = std::time::Instant::now();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(t.elapsed() < std::time::Duration::from_secs(20), "{:?}", t.elapsed());
    assert!(!all_lines(&cs).is_empty());
}

#[test]
fn composes_simple_paragraph() {
    let (d, sid, _) = doc_with(LOREM, Rect::new(36.0, 36.0, 300.0, 700.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let lines = all_lines(&cs);
    assert!(lines.len() >= 5, "{}", lines.len());
    // Baselines increase by the auto leading (12 × 120% = 14.4).
    for w in lines.windows(2) {
        assert!((w[1].baseline - w[0].baseline - 14.4).abs() < 1e-6);
    }
    // Lines fit their measure.
    for l in &lines {
        assert!(l.end_x <= l.x1 + 0.5, "line overflows: {} > {}", l.end_x, l.x1);
    }
}

#[test]
fn line_ranges_partition_the_story() {
    let text = format!("{LOREM}\n\nSecond paragraph here.\n{LOREM}");
    let (d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 200.0, 2000.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let mut pos = 0;
    for l in &lines {
        // Each line starts where the previous ended (or after a paragraph separator).
        assert!(l.range.start == pos || l.range.start == pos + 1, "gap at {pos}: {:?}", l.range);
        pos = l.range.end;
    }
    assert_eq!(pos, text.len());
    assert_eq!(lines.iter().filter(|l| l.first_in_para).count(), 4);
}

#[test]
fn justified_lines_fill_the_measure() {
    let (d, sid, _) = doc_with(LOREM, Rect::new(0.0, 0.0, 220.0, 2000.0), ParaAttrs { align: Some(Align::LeftJustified), ..Default::default() });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    for l in &lines[..lines.len() - 1] {
        assert!((l.end_x - l.x1).abs() < 0.6, "justified line ends at {} not {}", l.end_x, l.x1);
    }
    let last = lines.last().unwrap();
    assert!(last.end_x < last.x1 - 1.0, "last line is ragged");
}

#[test]
fn small_frame_oversets() {
    let (d, sid, _) = doc_with(LOREM, Rect::new(0.0, 0.0, 200.0, 40.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(cs.is_overset());
    let shown = cs.frames[0].range.clone();
    assert_eq!(cs.overset_at.unwrap(), shown.end.max(cs.overset_at.unwrap()).min(cs.overset_at.unwrap()));
    assert!(cs.frames[0].lines.len() <= 3);
}

#[test]
fn text_flows_through_threaded_frames() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let long = [LOREM; 4].join("\n");
    let (a, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 200.0, 120.0), lid, &long, ParaFormat::default()).unwrap();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(250.0, 0.0, 450.0, 2000.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(a, b).unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    assert!(!cs.frames[0].lines.is_empty() && !cs.frames[1].lines.is_empty());
    assert_eq!(cs.frames[0].range.end, cs.frames[1].range.start.min(cs.frames[0].range.end).max(cs.frames[0].range.end));
    // The second frame's lines start at its top.
    assert!(cs.frames[1].lines[0].baseline < 20.0);
}

#[test]
fn columns_fill_left_to_right() {
    let (mut d, sid, fid) = doc_with(&[LOREM; 3].join(" "), Rect::new(0.0, 0.0, 400.0, 150.0), ParaAttrs::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!(lines.iter().any(|l| l.column == 1));
    let c1 = lines.iter().find(|l| l.column == 1).unwrap();
    assert!(c1.x0 > 200.0);
}

#[test]
fn centered_text_is_centered() {
    let (d, sid, _) = doc_with("Hello", Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs { align: Some(Align::Center), ..Default::default() });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let left = l.glyphs[0].x - l.x0;
    let right = l.x1 - l.end_x;
    assert!((left - right).abs() < 0.5, "{left} vs {right}");
}

#[test]
fn caret_and_hit_roundtrip() {
    let (d, sid, _) = doc_with(LOREM, Rect::new(0.0, 0.0, 200.0, 1000.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    for pos in [0, 5, 40, 100, LOREM.len()] {
        let (fi, x, b, _, _) = caret(&cs, pos).unwrap();
        let back = hit(&cs, fi, Point::new(x + 0.1, b - 2.0)).unwrap();
        assert!((back as i64 - pos as i64).abs() <= 1, "{pos} -> {back}");
    }
}

#[test]
fn empty_story_has_one_line() {
    let (d, sid, _) = doc_with("", Rect::new(0.0, 0.0, 200.0, 100.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(cs.line_count(), 1);
    assert!(caret(&cs, 0).is_some());
}

#[test]
fn wrap_pushes_text_aside() {
    let (mut d, sid, _) = doc_with(&[LOREM; 2].join(" "), Rect::new(0.0, 0.0, 300.0, 800.0), ParaAttrs::default());
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let mut it =
        designcraft_doc::Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 120.0, 60.0)));
    it.wrap.mode = WrapMode::BoundingBox;
    it.wrap.offsets = [0.0, 0.0, 6.0, 6.0];
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let first = &cs.frames[0].lines[0];
    assert!(first.x0 >= 126.0 - 1e-6, "{}", first.x0);
    let below = cs.frames[0].lines.iter().find(|l| l.baseline - l.ascent > 66.0).unwrap();
    assert!(below.x0 < 1.0);
}

/// The x where the first line starts beside a 120 × 60 bounding box wrap object (offsets 6 on the
/// right) whose stroke is `weight` wide, aligned `align`; None: no stroke.
fn first_line_x_beside_stroked_wrap(stroke: Option<(f64, designcraft_doc::StrokeAlign)>) -> f64 {
    let (mut d, sid, _) = doc_with(&[LOREM; 2].join(" "), Rect::new(0.0, 0.0, 300.0, 800.0), ParaAttrs::default());
    let lid = d.default_layer();
    let mut it = designcraft_doc::Item::new(
        ItemId(d.alloc()),
        lid,
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 120.0, 60.0)),
    );
    it.wrap.mode = WrapMode::BoundingBox;
    it.wrap.offsets = [0.0, 0.0, 6.0, 6.0];
    it.stroke = match stroke {
        Some((weight, align)) => designcraft_doc::Stroke { swatch: "Black".into(), weight, align, ..Default::default() },
        None => designcraft_doc::Stroke { swatch: designcraft_color::swatch::NONE.into(), ..Default::default() },
    };
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].x0
}

#[test]
fn wrap_offsets_are_measured_from_the_outer_edge_of_the_stroke() {
    use designcraft_doc::StrokeAlign::{Center, Inside, Outside};
    // As measured in InDesign 2026: a centred stroke adds half its weight to the offset, an outside
    // stroke all of it, an inside stroke or none nothing.
    assert!(near(first_line_x_beside_stroked_wrap(None), 126.0));
    assert!(near(first_line_x_beside_stroked_wrap(Some((4.0, Center))), 128.0));
    assert!(near(first_line_x_beside_stroked_wrap(Some((10.0, Center))), 131.0));
    assert!(near(first_line_x_beside_stroked_wrap(Some((6.0, Outside))), 132.0));
    assert!(near(first_line_x_beside_stroked_wrap(Some((6.0, Inside))), 126.0));
}

/// Where the first line starts beside the object `path` (a `shape`, drawn through `xf`, no
/// offsets) with `stroke`.
fn first_line_x_beside_stroked(
    path: designcraft_geom::PathData,
    shape: designcraft_doc::Shape,
    stroke: designcraft_doc::Stroke,
    xf: designcraft_geom::Affine,
    mode: WrapMode,
) -> f64 {
    let (mut d, sid, _) = doc_with(&[LOREM; 2].join(" "), Rect::new(0.0, 0.0, 300.0, 800.0), ParaAttrs::default());
    let lid = d.default_layer();
    let mut it = designcraft_doc::Item::new(ItemId(d.alloc()), lid, shape, path);
    it.xf = xf;
    it.wrap.mode = mode;
    it.wrap.side = WrapSide::RightSide;
    it.wrap.offsets = [0.0; 4];
    it.stroke = stroke;
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].x0
}

#[test]
fn an_arrowhead_does_not_push_wrapped_text_beyond_the_stroke() {
    use designcraft_doc::{Arrowhead, Stroke};
    let stroke = |end| Stroke { swatch: "Black".into(), weight: 2.0, end, ..Default::default() };
    // A vertical line at x = 120, 60 pt long, as the text's right-hand neighbour is the line's one side.
    let line = || designcraft_geom::shapes::line(designcraft_geom::Point::new(120.0, 0.0), designcraft_geom::Point::new(120.0, 60.0));
    for mode in [WrapMode::BoundingBox, WrapMode::Contour] {
        let beside =
            |end| first_line_x_beside_stroked(line(), designcraft_doc::Shape::GraphicLine, stroke(end), designcraft_geom::Affine::IDENTITY, mode);
        let (plain, arrowed) = (beside(Arrowhead::None), beside(Arrowhead::Triangle));
        assert!(near(plain, arrowed), "{mode:?}: {plain} without an arrowhead, {arrowed} with one");
    }
}

#[test]
fn an_absurd_stroke_weight_does_not_drop_a_bounding_box_wrap() {
    use designcraft_doc::{Stroke, StrokeAlign};
    // An outside stroke of the largest weight drawn twice as large: its reach on the spread is
    // beyond a number, and the wrap goes on without it, as a contour wrap does.
    let stroke = Stroke { swatch: "Black".into(), weight: f64::MAX, align: StrokeAlign::Outside, ..Default::default() };
    let xf = designcraft_geom::Affine::scale(2.0);
    let rect = || designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 60.0, 30.0));
    let bbox = first_line_x_beside_stroked(rect(), designcraft_doc::Shape::Rectangle, stroke.clone(), xf, WrapMode::BoundingBox);
    let contour = first_line_x_beside_stroked(rect(), designcraft_doc::Shape::Rectangle, stroke, xf, WrapMode::Contour);
    assert!(near(bbox, 120.0), "bounding box: {bbox}");
    assert!(near(contour, bbox), "contour {contour} against bounding box {bbox}");
}

/// Where the first line starts beside a wrap object (rectangle `path`, drawn through `xf`, with a
/// 4 pt centred stroke and no offsets) in a text frame drawn through `frame_xf`, in the frame's own
/// units.
fn first_line_x_beside_transformed_wrap(path: Rect, xf: designcraft_geom::Affine, frame_xf: designcraft_geom::Affine, mode: WrapMode) -> f64 {
    let (mut d, sid, fid) = doc_with(&[LOREM; 2].join(" "), Rect::new(0.0, 0.0, 300.0, 800.0), ParaAttrs::default());
    d.item_mut(fid).unwrap().xf = frame_xf;
    let lid = d.default_layer();
    let mut it = designcraft_doc::Item::new(ItemId(d.alloc()), lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(path));
    it.xf = xf;
    it.wrap.mode = mode;
    it.wrap.offsets = [0.0; 4];
    it.stroke = designcraft_doc::Stroke { swatch: "Black".into(), weight: 4.0, align: designcraft_doc::StrokeAlign::Center, ..Default::default() };
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].x0
}

#[test]
fn a_stroke_drawn_through_a_scaled_transform_reaches_as_far_as_it_is_drawn() {
    use designcraft_geom::Affine;
    let at = |path, xf| first_line_x_beside_transformed_wrap(path, xf, Affine::IDENTITY, WrapMode::BoundingBox);
    // As in InDesign 2026: a rectangle whose own transform scales it by 2 strokes a 4 pt weight
    // 8 pt wide (the PDF says `8 w`) and the text starts at the edge of that stroke.
    assert!(near(at(Rect::new(0.0, 0.0, 120.0, 60.0), Affine::IDENTITY), 122.0));
    assert!(near(at(Rect::new(0.0, 0.0, 60.0, 30.0), Affine::scale(2.0)), 124.0));
    assert!(near(at(Rect::new(0.0, 0.0, 40.0, 20.0), Affine::scale(3.0)), 126.0));
    // Scaled along x only: the stroke is as wide again on the sides that face x.
    assert!(near(at(Rect::new(0.0, 0.0, 60.0, 60.0), Affine::scale_non_uniform(2.0, 1.0)), 124.0));
    // Turned a quarter turn about the spread's origin and scaled by 2: the rectangle's right edge is
    // then at 0 and the stroke reaches 4 beyond it, along x as along y.
    assert!(near(at(Rect::new(0.0, 0.0, 60.0, 30.0), Affine::scale(2.0) * Affine::rotate(std::f64::consts::FRAC_PI_2)), 4.0));
}

#[test]
fn contour_and_bounding_box_wraps_clear_a_stroke_the_same_in_a_scaled_frame() {
    use designcraft_geom::Affine;
    // The text frame is drawn at twice its size, so its own units are half the spread's: a 4 pt
    // centred stroke reaches 2 pt on the spread and 1 in the frame, and both wraps must agree.
    let rect = Rect::new(0.0, 0.0, 120.0, 60.0);
    let bbox = first_line_x_beside_transformed_wrap(rect, Affine::IDENTITY, Affine::scale(2.0), WrapMode::BoundingBox);
    let contour = first_line_x_beside_transformed_wrap(rect, Affine::IDENTITY, Affine::scale(2.0), WrapMode::Contour);
    assert!(near(bbox, 61.0), "bounding box: {bbox}");
    assert!(near(contour, bbox), "contour {contour} against bounding box {bbox}");
}

#[test]
fn contour_and_bounding_box_wraps_clear_a_stroke_the_same_under_a_scale_of_one_axis() {
    use designcraft_geom::Affine;
    let wide = Affine::scale_non_uniform(2.0, 1.0);
    // (object rectangle, its transform, the frame's transform, where the first line starts in the
    // frame's units): a 4 pt centred stroke reaches 2 in the object's own units.
    let cases = [
        // Scaled along x: the transformed path ends at 120 and the stroke reaches 4 beyond it.
        (Rect::new(0.0, 0.0, 60.0, 60.0), wide, Affine::IDENTITY, 124.0),
        // A frame drawn twice as wide: the object's edge and the 2 pt of stroke are halved.
        (Rect::new(0.0, 0.0, 120.0, 60.0), Affine::IDENTITY, wide, 61.0),
        // Both: the object's own x scale is cancelled by the frame's, the stroke keeps its 2.
        (Rect::new(0.0, 0.0, 60.0, 60.0), wide, wide, 62.0),
    ];
    for (i, (rect, xf, frame_xf, expected)) in cases.into_iter().enumerate() {
        let bbox = first_line_x_beside_transformed_wrap(rect, xf, frame_xf, WrapMode::BoundingBox);
        let contour = first_line_x_beside_transformed_wrap(rect, xf, frame_xf, WrapMode::Contour);
        assert!(near(bbox, expected), "case {i} bounding box: {bbox}, expected {expected}");
        assert!(near(contour, expected), "case {i} contour: {contour}, expected {expected}");
    }
}

#[test]
fn scaled_text_frame_keeps_a_contour_wrap_offset_in_page_units() {
    let first_line = |mode, wrap_width| {
        let (mut d, sid, frame) = doc_with(LOREM, Rect::new(0.0, 0.0, 300.0, 800.0), ParaAttrs::default());
        let xf = Affine::scale_non_uniform(2.0, 3.0);
        d.item_mut(frame).unwrap().xf = xf;
        add_wrap_objects(&mut d, &[(Rect::new(0.0, 0.0, wrap_width, 60.0), [6.0; 4], mode)]);
        let story = compose_story(&d, sid, &ComposeOptions::default());
        let line = &story.frames[0].lines[0];
        xf * Point::new(line.x0, line.baseline - line.ascent)
    };
    let contour = first_line(WrapMode::Contour, 120.0).x;
    let bounds = first_line(WrapMode::BoundingBox, 120.0).x;
    assert!((contour - bounds).abs() < 1e-6, "contour starts at {contour}, bounding box at {bounds}");

    // A wrap object across the entire frame leaves no side gap, so the first line goes below it.
    let contour = first_line(WrapMode::Contour, 600.0).y;
    let bounds = first_line(WrapMode::BoundingBox, 600.0).y;
    assert!(contour >= 66.0 - 1e-6, "first line top {contour} is above the wrap offset");
    assert!((contour - bounds).abs() < 1e-6, "contour clears at {contour}, bounding box at {bounds}");
}

/// A small frame holding one character (a tombstone at the end of an article: a 7.6 pt symbol in
/// a 10.5 pt box), in a paragraph whose style is 14 pt, with a text-wrap object on the spread at
/// `wrap`.
fn tombstone(frame: Rect, wrap: Rect) -> (Document, StoryId) {
    let (mut d, sid, _) = doc_with("X", frame, ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    st.paras[0].chars = designcraft_doc::CharAttrs { size: Some(14.0), ..Default::default() };
    st.format_chars(0..1, |f| f.over.size = Some(7.6));
    let lid = d.default_layer();
    let mut it = designcraft_doc::Item::new(ItemId(d.alloc()), lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(wrap));
    it.wrap.mode = WrapMode::BoundingBox;
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    (d, sid)
}

/// A text-wrap object elsewhere on the spread doesn't affect a frame it doesn't overlap: the small
/// frame's one character is set (it was overset: every frame took every wrap object on the
/// spread, and then no gap narrower than 1.5 em of the paragraph's size was used).
#[test]
fn small_single_character_frame_sets_beside_unrelated_text_wrap() {
    let (d, sid) = tombstone(Rect::new(300.0, 300.0, 310.5, 310.5), Rect::new(0.0, 0.0, 120.0, 60.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset(), "the tombstone is set");
    assert_eq!(cs.line_count(), 1);
}

/// A narrow frame that a text-wrap object overlaps further down sets the lines the object doesn't
/// reach: the minimum gap width only applies to gaps a wrap object cuts.
#[test]
fn narrow_frame_sets_lines_no_wrap_object_reaches() {
    let (d, sid) = tombstone(Rect::new(300.0, 300.0, 310.5, 340.0), Rect::new(290.0, 330.0, 330.0, 360.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset(), "the first line is above the wrap object");
    assert_eq!(cs.line_count(), 1);
    let (top, baseline) = (cs.frames[0].columns[0].y0, cs.frames[0].lines[0].baseline);
    assert!(baseline - top < 20.0, "on the first line: {baseline} (text area from {top})");
}

/// A wrap object that cuts a narrow frame leaves the sliver beside it (under 1.5 em) empty: no
/// line is set beside the object, and the text continues below it.
#[test]
fn a_wrap_object_cutting_a_narrow_frame_leaves_its_sliver_empty() {
    let text = ["of"; 400].join(" ");
    let (mut d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 60.0, 400.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.size = Some(6.0));
    // An 8 pt sliver at 6 pt: narrower than 1.5 em (9 pt), wide enough for a word.
    add_wrap_objects(&mut d, &[(Rect::new(0.0, 50.0, 52.0, 120.0), [0.0; 4], WrapMode::BoundingBox)]);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &cs.frames[0].lines;
    assert!(lines.iter().all(|l| l.baseline <= 50.0 + 1e-6 || l.baseline - l.ascent >= 120.0 - 1e-6), "a line beside the object");
    assert!(lines.iter().any(|l| l.baseline - l.ascent >= 120.0 - 1e-6), "no text below the object");
}

/// A wrap object beside the second column of a two-column frame leaves the first column, narrower
/// than 1.5 em, set in full.
#[test]
fn a_wrap_object_beside_column_two_leaves_a_narrow_column_one_set() {
    let (mut d, sid, fid) = doc_with(&["X"; 12].join(" "), Rect::new(0.0, 0.0, 46.0, 100.0), ParaAttrs::default());
    let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
    o.columns = 2;
    o.gutter = 12.0;
    // 17 pt columns at 14 pt: narrower than 1.5 em (21 pt).
    d.story_mut(sid).unwrap().format_chars(0..23, |f| f.over.size = Some(14.0));
    add_wrap_objects(&mut d, &[(Rect::new(35.0, 0.0, 60.0, 100.0), [0.0; 4], WrapMode::BoundingBox)]);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let first = all_lines(&cs).iter().filter(|l| l.column == 0).count();
    assert!(first >= 4, "{first} lines in column 1");
}

/// In a frame of narrow columns, a wrap object beside column 2 leaves column 1 alone: only a gap
/// the object cuts in its own column is held to the minimum width (it was dropped, as the object
/// overlapped the line's band, and the text went past column 1).
#[test]
fn wrap_object_beside_one_narrow_column_leaves_the_other_alone() {
    // Two 18 pt columns (12 pt gutter): narrower than 1.5 em of the 14 pt paragraph.
    let (mut d, sid) = tombstone(Rect::new(300.0, 300.0, 348.0, 340.0), Rect::new(336.0, 300.0, 380.0, 340.0));
    let fid = d.spreads[0].items.iter().find(|i| i.text_frame().is_some_and(|t| t.story == sid)).unwrap().id;
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let f = &cs.frames[0];
    assert_eq!(f.columns.len(), 2);
    assert!(f.columns[0].width() < 21.0, "column 1 is narrower than 1.5 em: {}", f.columns[0].width());
    assert!(!cs.is_overset());
    let l = &f.lines[0];
    assert_eq!(l.column, 0, "set in column 1");
    assert!(l.baseline - f.columns[0].y0 < 20.0, "on its first line: {}", l.baseline);
}

/// Insert rectangles with wrap, given as (bounds, [top, left, bottom, right] offsets, mode).
fn add_wrap_objects(d: &mut Document, objects: &[(Rect, [f64; 4], WrapMode)]) {
    let lid = d.default_layer();
    for &(r, offsets, mode) in objects {
        let id = ItemId(d.alloc());
        let mut it = designcraft_doc::Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(r));
        it.wrap.mode = mode;
        it.wrap.offsets = offsets;
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    }
}

/// 10 pt on 12 pt text in a 288 × 528 frame at (36, 36), with wrap objects.
fn wrap_doc(para: ParaAttrs, objects: &[(Rect, [f64; 4], WrapMode)]) -> (Document, StoryId) {
    let text = [LOREM; 6].join(" ");
    let (mut d, sid, _) = doc_with(&text, Rect::new(36.0, 36.0, 324.0, 564.0), para);
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
        f.over.size = Some(10.0);
        f.over.leading = Some(designcraft_doc::Leading::Points(12.0));
    });
    add_wrap_objects(&mut d, objects);
    (d, sid)
}

/// A wrap object inside a group wraps text on its own, as in InDesign.
#[test]
fn wrap_inside_a_group_pushes_text() {
    use designcraft_doc::{Content, Item, Shape};
    let (mut d, sid) = wrap_doc(ParaAttrs::default(), &[]);
    let lid = d.default_layer();
    let mut wrap = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(200.0, 100.0, 330.0, 200.0)));
    wrap.wrap.mode = WrapMode::BoundingBox;
    let other = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(400.0, 400.0, 420.0, 420.0)));
    let mut g = Item::new(ItemId(d.alloc()), lid, Shape::Group, designcraft_geom::PathData::default());
    g.content = Content::Group { items: vec![std::sync::Arc::new(wrap), std::sync::Arc::new(other)] };
    d.insert_item(SpreadRef::Doc(0), g, None).unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let beside = cs.frames[0].lines.iter().find(|l| l.baseline > 120.0 && l.baseline < 190.0).unwrap();
    assert!(beside.x1 <= 200.5, "the line stops at the grouped wrap: {}", beside.x1);
}

/// An object on a hidden layer keeps wrapping text unless the layer suppresses its wrap (Layer
/// Options › Suppress Text Wrap When Layer Is Hidden), as in InDesign; it used to stop wrapping
/// whenever the layer was hidden.
#[test]
fn hidden_layer_wraps_unless_it_suppresses_wrap() {
    let beside = |suppress: bool| {
        let (mut d, sid) = wrap_doc(ParaAttrs::default(), &[(Rect::new(200.0, 100.0, 330.0, 200.0), [0.0; 4], WrapMode::BoundingBox)]);
        for l in &mut d.layers {
            l.visible = false;
            l.suppress_wrap_when_hidden = suppress;
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        cs.frames[0].lines.iter().find(|l| l.baseline > 120.0 && l.baseline < 190.0).map_or(0.0, |l| l.x1)
    };
    assert!(beside(false) <= 200.5, "{}", beside(false));
    assert!(beside(true) > 300.0, "{}", beside(true));
}

/// The first line whose baseline is below the top of `ex`.
fn first_line_below<'a>(cs: &'a ComposedStory, ex: &Exclusion) -> &'a Line {
    cs.frames[0].lines.iter().find(|l| l.baseline > ex.rect.y0).unwrap()
}

/// 14 pt on 18 pt `text` in a frame from y 62.36 to 532.91 with first baseline offset Leading, so lines
/// sit at 80.36 + n × 18 (the setup measured in InDesign), with Jump Object wraps given as
/// (bounds, [top, left, bottom, right] offsets).
fn jump_doc(text: &str, objects: &[(Rect, [f64; 4])]) -> (Document, StoryId, ItemId) {
    let (mut d, sid, fid) = doc_with(text, Rect::new(36.0, 62.36, 324.0, 532.91), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
        f.over.size = Some(14.0);
        f.over.leading = Some(designcraft_doc::Leading::Points(18.0));
    });
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.first_baseline = FirstBaseline::Leading;
    let objects: Vec<_> = objects.iter().map(|&(r, o)| (r, o, WrapMode::JumpObject)).collect();
    add_wrap_objects(&mut d, &objects);
    (d, sid, fid)
}

/// Baselines of the last line above the top of the first wrap and of the first line below it.
fn around_wrap(d: &Document, sid: StoryId) -> (Option<f64>, f64) {
    let specs = frame_specs(d, sid);
    let ex = &specs[0].exclusions[0];
    let cs = compose_story(d, sid, &ComposeOptions::default());
    let lines = &cs.frames[0].lines;
    let above = lines.iter().rev().find(|l| l.baseline <= ex.rect.y0 + 1e-6).map(|l| l.baseline);
    (above, first_line_below(&cs, ex).baseline)
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn jump_object_moves_the_next_line_down_by_whole_leadings() {
    // As measured: last baseline above 386.41, wrap bottom 472.77 → 494.40 (6 leadings). Here the last
    // line above is at 386.36 and the wrap ends 86.36 below it.
    let text = [LOREM; 8].join(" ");
    let (d, sid, _) = jump_doc(&text, &[(Rect::new(36.0, 395.0, 200.0, 472.72), [0.0; 4])]);
    let (above, below) = around_wrap(&d, sid);
    assert!(near(above.unwrap(), 386.36), "{above:?}");
    assert!(near(below, 386.36 + 6.0 * 18.0), "{below}");
    // The lines after it keep the leading.
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let next = cs.frames[0].lines.iter().find(|l| l.baseline > below + 1.0).unwrap();
    assert!(near(next.baseline, below + 18.0));
}

#[test]
fn jump_object_clears_the_wrap_with_the_leading_not_the_ascent() {
    // As measured: last 152.38, wrap bottom 246.90 → 278.38. Clearing the wrap with the line's ascent
    // instead of its leading would put the line one leading higher (here the wrap ends a little higher,
    // as the test font's ascent is larger).
    let text = [LOREM; 8].join(" ");
    let (d, sid, _) = jump_doc(&text, &[(Rect::new(36.0, 160.0, 324.0, 244.0), [0.0; 4])]);
    let (above, below) = around_wrap(&d, sid);
    assert!(near(above.unwrap(), 152.36), "{above:?}");
    assert!(near(below, 152.36 + 7.0 * 18.0), "{below}");
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let asc = cs.frames[0].lines[0].ascent;
    let by_ascent = (1..).map(|k| 152.36 + k as f64 * 18.0).find(|b| b - asc >= 244.0).unwrap();
    assert!(!near(by_ascent, below), "the case must tell the two rules apart ({asc})");
}

#[test]
fn jump_object_adds_space_before_once() {
    // As measured: a heading at 78.36, then a paragraph with 60 pt space before, wrap bottom 439.71 →
    // 462.36 = 78.36 + 60 + 18 × 18.
    let text = format!("Heading\n{}", [LOREM; 6].join(" "));
    let (mut d, sid, _) = jump_doc(&text, &[(Rect::new(36.0, 90.0, 324.0, 439.71), [0.0; 4])]);
    d.story_mut(sid).unwrap().format_paras(10..10, |p| p.para.space_before = Some(60.0));
    let (above, below) = around_wrap(&d, sid);
    assert!(near(above.unwrap(), 80.36), "{above:?}");
    assert!(near(below, 80.36 + 60.0 + 18.0 * 18.0), "{below}");
}

#[test]
fn jump_object_at_the_frame_top_starts_text_like_a_frame_top() {
    // As measured: wrap bottom 266.83 → first baseline 284.835 (Leading offset: one leading below).
    let text = [LOREM; 8].join(" ");
    let (mut d, sid, fid) = jump_doc(&text, &[(Rect::new(36.0, 50.0, 324.0, 266.83), [0.0; 4])]);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &cs.frames[0].lines;
    assert!(near(lines[0].baseline, 266.83 + 18.0), "{}", lines[0].baseline);
    assert!(near(lines[1].baseline, 266.83 + 36.0), "{}", lines[1].baseline);
    // Ascent offset: the line's ascent below the wrap.
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.first_baseline = FirstBaseline::Ascent;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    assert!(near(l.baseline, 266.83 + l.ascent), "{} vs {}", l.baseline, l.ascent);
}

#[test]
fn line_above_jump_object_stays_while_its_baseline_is_above_the_wrap() {
    let text = [LOREM; 8].join(" ");
    // The line at 386.36 hangs its descenders into the object and stays.
    let (d, sid, _) = jump_doc(&text, &[(Rect::new(36.0, 386.36, 324.0, 420.0), [0.0; 4])]);
    let (above, below) = around_wrap(&d, sid);
    assert!(near(above.unwrap(), 386.36), "{above:?}");
    assert!(near(below, 440.36), "{below}");
    // A wrap starting just above its baseline makes it jump.
    let (d, sid, _) = jump_doc(&text, &[(Rect::new(36.0, 386.3, 324.0, 420.0), [0.0; 4])]);
    let (above, below) = around_wrap(&d, sid);
    assert!(near(above.unwrap(), 368.36), "{above:?}");
    assert!(near(below, 440.36), "{below}");
}

#[test]
fn negative_jump_offsets_shrink_the_wrap() {
    let text = [LOREM; 8].join(" ");
    let (d, sid, _) = jump_doc(&text, &[(Rect::new(36.0, 300.0, 324.0, 500.0), [-20.0, 0.0, -30.0, 0.0])]);
    let specs = frame_specs(&d, sid);
    let r = specs[0].exclusions[0].rect;
    assert!(near(r.y0, 320.0) && near(r.y1, 470.0), "{r:?}");
    let (above, below) = around_wrap(&d, sid);
    assert!(near(above.unwrap(), 314.36), "{above:?}");
    assert!(near(below, 494.36), "{below}");
}

#[test]
fn jump_object_down_to_the_frame_bottom_sends_text_to_the_next_frame() {
    let text = [LOREM; 8].join(" ");
    let (mut d, sid, a) = jump_doc(&text, &[(Rect::new(36.0, 300.0, 324.0, 540.0), [0.0; 4])]);
    let lid = d.default_layer();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(350.0, 62.36, 550.0, 532.91), lid, "", ParaFormat::default()).unwrap();
    d.item_mut(b).unwrap().text_frame_mut().unwrap().options.first_baseline = FirstBaseline::Leading;
    d.thread(a, b).unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let last = cs.frames[0].lines.last().unwrap();
    assert!(near(last.baseline, 296.36), "{}", last.baseline);
    assert!(near(cs.frames[1].lines[0].baseline, 62.36 + 18.0), "{}", cs.frames[1].lines[0].baseline);
    assert_eq!(cs.frames[0].range.end, cs.frames[1].range.start);
}

#[test]
fn full_width_bounding_box_wrap_resumes_exactly_below() {
    // A bounding-box wrap across the whole column leaves no slot: the line jumps it like Jump Object.
    let (d, sid) = wrap_doc(ParaAttrs::default(), &[(Rect::new(20.0, 100.0, 340.0, 150.25), [0.0; 4], WrapMode::BoundingBox)]);
    let specs = frame_specs(&d, sid);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let ex = &specs[0].exclusions[0];
    let l = first_line_below(&cs, ex);
    assert!((l.baseline - l.ascent - ex.rect.y1).abs() < 0.01, "{} vs {}", l.baseline - l.ascent, ex.rect.y1);
    // A slot narrower than 1.5 × the size is no slot either.
    let (d, sid) = wrap_doc(ParaAttrs::default(), &[(Rect::new(50.0, 100.0, 340.0, 150.25), [0.0; 4], WrapMode::BoundingBox)]);
    let specs = frame_specs(&d, sid);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let ex = &specs[0].exclusions[0];
    let l = first_line_below(&cs, ex);
    assert!((l.baseline - l.ascent - ex.rect.y1).abs() < 0.01, "{} vs {}", l.baseline - l.ascent, ex.rect.y1);
}

#[test]
fn jump_object_keeps_grid_aligned_lines_on_the_grid() {
    // The wrap ends at 166.5, off the 12 pt grid; a second object blocks the grid line the line jumps
    // to, so the line moves on to the grid line after that object.
    let objects = [
        (Rect::new(36.0, 100.0, 200.0, 160.5), [0.0, 0.0, 6.0, 0.0], WrapMode::JumpObject),
        (Rect::new(250.0, 178.0, 324.0, 190.0), [0.0; 4], WrapMode::JumpObject),
    ];
    let (d, sid) = wrap_doc(ParaAttrs { grid_align: Some(GridAlign::AllLines), ..Default::default() }, &objects);
    let specs = frame_specs(&d, sid);
    let (g0, inc) = specs[0].grid.unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let on_grid = |b: f64| (((b - g0) / inc).round() * inc + g0 - b).abs() < 1e-6;
    let lines = &cs.frames[0].lines;
    assert!(lines.iter().all(|l| on_grid(l.baseline)), "{:?}", lines.iter().map(|l| l.baseline).collect::<Vec<_>>());
    let exs = &specs[0].exclusions;
    let l = first_line_below(&cs, &exs[0]);
    // Naive oracle: the first grid line whose leading band clears the objects.
    let clear = |b: f64, exs: &[Exclusion]| exs.iter().all(|e| b <= e.rect.y0 || b - l.leading >= e.rect.y1);
    let want = |exs: &[Exclusion]| (0..).map(|n| g0 + n as f64 * inc).find(|&b| b > exs[0].rect.y0 && clear(b, exs)).unwrap();
    assert!((l.baseline - want(exs)).abs() < 1e-6, "baseline {} should be on grid line {}", l.baseline, want(exs));
    assert!(want(&exs[..1]) < want(exs), "the second object pushed the line again");

    // First line only: a later line of the paragraph jumps by whole leadings from the line above.
    let (d, sid) = wrap_doc(ParaAttrs { grid_align: Some(GridAlign::FirstLineOnly), ..Default::default() }, &objects[..1]);
    let specs = frame_specs(&d, sid);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let ex = &specs[0].exclusions[0];
    let l = first_line_below(&cs, ex);
    assert!(!l.first_in_para);
    let above = cs.frames[0].lines.iter().rev().find(|a| a.baseline <= ex.rect.y0).unwrap().baseline;
    let want = (1..).map(|k| above + k as f64 * 12.0).find(|b| b - 12.0 >= ex.rect.y1).unwrap();
    assert!((l.baseline - want).abs() < 1e-6, "{} vs {want}", l.baseline);
}

/// An automatic page number wider than its frame stays on one line and hangs out, as in InDesign
/// ("136" in a frame made for two digits); breaking it put "13" over "4".
#[test]
fn page_number_wider_than_its_frame_stays_whole() {
    let text = designcraft_doc::story::PAGE_NUMBER.to_string();
    let (d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 10.0, 40.0), ParaAttrs::default());
    let mut specs = frame_specs(&d, sid);
    specs[0].page_name = Some("136".into());
    let cs = compose(&d, d.story(sid).unwrap(), &specs, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(!cs.is_overset());
    // A word of ordinary letters that doesn't fit still breaks where it must.
    let (d, sid, _) = doc_with("Wordwiderthanframe", Rect::new(0.0, 0.0, 30.0, 200.0), ParaAttrs::default());
    assert!(all_lines(&compose_story(&d, sid, &ComposeOptions::default())).len() > 1);
}

#[test]
fn hostile_wrap_geometry_terminates() {
    let (d, sid) = wrap_doc(ParaAttrs { grid_align: Some(GridAlign::AllLines), ..Default::default() }, &[]);
    let mut specs = frame_specs(&d, sid);
    let ex = |x0: f64, y0: f64, x1: f64, y1: f64, mode| Exclusion {
        rect: Rect::new(x0, y0, x1, y1),
        mode,
        side: WrapSide::BothSides,
        contour: None,
        after: None,
        anchor_baseline: None,
    };
    let f = &mut specs[0];
    f.exclusions.push(ex(f64::NAN, f64::NAN, f64::NAN, f64::NAN, WrapMode::JumpObject));
    f.exclusions.push(ex(-1e308, 300.0, 1e308, f64::INFINITY, WrapMode::JumpObject));
    f.exclusions.push(ex(0.0, f64::NEG_INFINITY, 400.0, 40.0, WrapMode::BoundingBox));
    // A wall of overlapping strips, each ending 0.25 pt below the previous.
    for i in 0..3000 {
        let y = 60.0 + i as f64 * 0.25;
        f.exclusions.push(ex(0.0, y, 400.0, y + 1.0, if i % 2 == 0 { WrapMode::JumpObject } else { WrapMode::BoundingBox }));
    }
    f.grid = Some((0.0, 1e-300));
    let story = d.story(sid).unwrap();
    let cs = compose(&d, story, &specs, &ComposeOptions::default());
    assert!(cs.is_overset());
    for l in &cs.frames[0].lines {
        assert!(l.baseline.is_finite() && l.baseline - l.ascent >= 40.0 && l.baseline + l.descent <= 300.0, "{}", l.baseline);
    }
}

/// A text frame (0,0)-(300,800) with an ellipse (110,100)-(190,200) wrapped as `mode`/`side`.
fn doc_with_ellipse(mode: WrapMode, side: WrapSide) -> (Document, StoryId) {
    let (mut d, sid, _) = doc_with(&[LOREM; 4].join(" "), Rect::new(0.0, 0.0, 300.0, 800.0), ParaAttrs::default());
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let mut it =
        designcraft_doc::Item::new(id, lid, designcraft_doc::Shape::Oval, designcraft_geom::shapes::ellipse(Rect::new(110.0, 100.0, 190.0, 200.0)));
    it.wrap.mode = mode;
    it.wrap.side = side;
    it.wrap.offsets = [4.0; 4];
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    (d, sid)
}

#[test]
fn wrap_on_both_sides_sets_text_left_then_right_of_the_object() {
    let (d, sid) = doc_with_ellipse(WrapMode::Contour, WrapSide::BothSides);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &cs.frames[0].lines;
    let pairs: Vec<(&Line, &Line)> = lines.windows(2).filter(|w| w[0].baseline == w[1].baseline).map(|w| (&w[0], &w[1])).collect();
    assert!(pairs.len() >= 4, "{} lines share a baseline", pairs.len());
    let ex = &frame_specs(&d, sid)[0].exclusions[0];
    for (l, r) in &pairs {
        // Left segment, then the right one; the text runs on from one to the other.
        assert!(l.x1 < 150.0 && r.x0 > 150.0, "{} {}", l.x1, r.x0);
        assert_eq!(l.range.end, r.range.start);
        // No glyph inside the wrapped outline at its line.
        let (a, b) = ex.contour.as_ref().unwrap().band_extent(l.baseline - l.ascent, l.baseline).unwrap();
        let n = l.glyphs.len().saturating_sub(1);
        // The left segment's last glyph may be the space the line breaks at.
        for g in l.glyphs.iter().take(n).chain(&r.glyphs).filter(|g| g.visible) {
            assert!(g.x + g.adv <= a + 0.5 || g.x >= b - 0.5, "glyph at {}..{} in {a}..{b}", g.x, g.x + g.adv);
        }
    }
    // Lines beside the narrow top of the ellipse reach closer to its centre than those at its middle.
    let mid = pairs.iter().map(|(l, _)| l.x1).fold(f64::INFINITY, f64::min);
    let top = pairs.first().unwrap().0.x1;
    assert!(top > mid + 5.0, "top {top}, middle {mid}");
    assert!(!cs.is_overset());
}

/// A 60 × 200 pt frame at the origin holding `text` with vertical justification `vj`, and a bar
/// at `bar` whose text wrap `wrap` keeps 1 mm above it: (baseline, descent) of each line, the
/// text area and the wrap's top (None when the bar doesn't wrap the frame).
fn bar_chart_lines(
    text: &str,
    vj: designcraft_doc::VerticalJustification,
    wrap: WrapMode,
    side: WrapSide,
    bar: Rect,
) -> (Vec<(f64, f64)>, Rect, Option<f64>) {
    let (mut d, sid, fid) = doc_with(text, Rect::new(0.0, 0.0, 60.0, 200.0), ParaAttrs::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = vj;
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let mut it = designcraft_doc::Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(bar));
    it.wrap.mode = wrap;
    it.wrap.side = side;
    it.wrap.offsets = [72.0 / 25.4, 0.0, 0.0, 0.0];
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let spec = frame_specs(&d, sid).remove(0);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let lines = all_lines(&cs).iter().map(|l| (l.baseline, l.descent)).collect();
    (lines, spec.area, spec.exclusions.first().map(|e| e.rect.y0))
}

/// Bottom, Center and Justify keep the lines out of a text wrap under them: a number aligned to
/// the bottom of its frame sits on the wrap's top offset over a bar instead of on the bar (#1831),
/// with every wrap mode that stops text there.
#[test]
fn vertical_justification_stops_at_a_wrap_under_the_text() {
    use designcraft_doc::VerticalJustification::{Bottom, Center, Justify, Top};
    let bar = Rect::new(0.0, 150.0, 60.0, 300.0);
    for wrap in [WrapMode::BoundingBox, WrapMode::Contour, WrapMode::JumpObject, WrapMode::JumpToNextColumn] {
        let run = |vj, text| bar_chart_lines(text, vj, wrap, WrapSide::BothSides, bar);
        let (top, _, wrap_top) = run(Top, "42");
        let wrap_top = wrap_top.unwrap();
        assert!((wrap_top - (150.0 - 72.0 / 25.4)).abs() < 1e-6, "{wrap:?}: the wrap's top is 1 mm above the bar: {wrap_top}");

        let (bottom, _, _) = run(Bottom, "42");
        let b = bottom[0].0;
        assert!((b - wrap_top).abs() < 1e-6, "{wrap:?}: Bottom put the baseline at {b}, not on the wrap's top at {wrap_top}");
        assert!(b > top[0].0 + 50.0, "{wrap:?}: Bottom moved the line down: {b}, {}", top[0].0);

        // Center takes half the room Bottom takes.
        let (center, _, _) = run(Center, "42");
        assert!((center[0].0 - top[0].0 - (b - top[0].0) / 2.0).abs() < 1e-6, "{wrap:?}: Center at {}, Bottom at {b}", center[0].0);

        // Justify keeps the first baseline and puts the last where Bottom puts it.
        let (top2, _, _) = run(Top, "12\n34");
        let (bottom2, _, _) = run(Bottom, "12\n34");
        let (justify, _, _) = run(Justify, "12\n34");
        assert_eq!(justify.len(), 2);
        assert!((justify[0].0 - top2[0].0).abs() < 1e-6, "{wrap:?}: Justify moved the first line: {justify:?}");
        assert!((justify[1].0 - bottom2[1].0).abs() < 1e-6, "{wrap:?}: Justify {justify:?}, Bottom {bottom2:?}");
        assert!(justify[1].0 <= wrap_top + 1e-6);
    }
}

/// Without a wrap, or beside one, Bottom still moves the text down to the frame's bottom (no
/// inset here, so the descenders end on the text area's bottom).
#[test]
fn vertical_justification_passes_wraps_that_do_not_stop_the_text() {
    use designcraft_doc::VerticalJustification::Bottom;
    // Wrap off: the number goes down over the bar.
    let (lines, area, wrap_top) = bar_chart_lines("42", Bottom, WrapMode::None, WrapSide::BothSides, Rect::new(0.0, 150.0, 60.0, 300.0));
    assert!(wrap_top.is_none());
    assert!((lines[0].0 + lines[0].1 - area.y1).abs() < 1e-6, "{lines:?}, bottom {}", area.y1);
    // A bar on the right half from the frame's top: the number is set beside it and goes down
    // beside it.
    let (lines, area, wrap_top) = bar_chart_lines("42", Bottom, WrapMode::BoundingBox, WrapSide::BothSides, Rect::new(30.0, 0.0, 60.0, 300.0));
    assert!(wrap_top.is_some());
    assert!((lines[0].0 + lines[0].1 - area.y1).abs() < 1e-6, "{lines:?}, bottom {}", area.y1);
}

/// A one-sided wrap in the second column leaves the first column's lines free to go down, as it
/// leaves them when they are set.
#[test]
fn vertical_justification_passes_a_one_sided_wrap_in_another_column() {
    let (mut d, sid, fid) = doc_with("One", Rect::new(0.0, 0.0, 400.0, 200.0), ParaAttrs::default());
    let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
    o.columns = 2;
    o.vertical_justification = designcraft_doc::VerticalJustification::Bottom;
    let lid = d.default_layer();
    let mut it = designcraft_doc::Item::new(
        ItemId(d.alloc()),
        lid,
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(250.0, 100.0, 350.0, 300.0)),
    );
    it.wrap.mode = WrapMode::BoundingBox;
    it.wrap.side = WrapSide::RightSide;
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = all_lines(&cs)[0];
    assert_eq!(l.column, 0);
    assert!((l.baseline + l.descent - 200.0).abs() < 1e-6, "baseline {}, descent {}", l.baseline, l.descent);
}

/// Beside a contour that widens further down, Bottom moves a line only as far as its band stays
/// clear of the contour.
#[test]
fn vertical_justification_stops_where_a_contour_beside_the_text_widens() {
    use designcraft_doc::VerticalJustification::{Bottom, Top};
    // Right edge fixed at 60, left edge x = 55 − 50y/190 from y = 0 down to y = 190.
    let edge = |y: f64| 55.0 - 50.0 * y / 190.0;
    let pts = [Point::new(55.0, 0.0), Point::new(60.0, 0.0), Point::new(60.0, 190.0), Point::new(5.0, 190.0)];
    let run = |vj| {
        let (mut d, sid, fid) = doc_with("42", Rect::new(0.0, 0.0, 60.0, 200.0), ParaAttrs::default());
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = vj;
        let lid = d.default_layer();
        let path = designcraft_geom::path::PathData::single(designcraft_geom::path::SubPath::polyline(&pts, true));
        let mut it = designcraft_doc::Item::new(ItemId(d.alloc()), lid, designcraft_doc::Shape::Polygon, path);
        it.wrap.mode = WrapMode::Contour;
        it.wrap.side = WrapSide::BothSides;
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(!cs.is_overset());
        let l = all_lines(&cs)[0];
        (l.baseline, l.x1)
    };
    let (top, x1) = run(Top);
    assert!(x1 <= edge(top) + 1e-6, "Top sets the line clear of the contour: x1 {x1}, edge {}", edge(top));
    let (bottom, x1) = run(Bottom);
    assert!(bottom >= top - 1e-6 && bottom < 190.0, "Bottom at {bottom}, Top at {top}");
    assert!(x1 <= edge(bottom) + 1e-6, "Bottom moved the line into the contour: baseline {bottom}, x1 {x1}, edge {}", edge(bottom));
}

/// Under a contour whose box starts beside the column and which widens into it further down,
/// Bottom moves a line down to where the contour meets its slot, not to the top of the box.
#[test]
fn vertical_justification_stops_where_a_contour_under_the_text_meets_it() {
    // Left edge x = 70 − 40(y − 100)/90 from y = 100 down to y = 190: it crosses the column's
    // right edge (60) at y = 122.5.
    let pts = [Point::new(70.0, 100.0), Point::new(80.0, 100.0), Point::new(80.0, 190.0), Point::new(30.0, 190.0)];
    let (mut d, sid, fid) = doc_with("42", Rect::new(0.0, 0.0, 60.0, 200.0), ParaAttrs::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = designcraft_doc::VerticalJustification::Bottom;
    let lid = d.default_layer();
    let path = designcraft_geom::path::PathData::single(designcraft_geom::path::SubPath::polyline(&pts, true));
    let mut it = designcraft_doc::Item::new(ItemId(d.alloc()), lid, designcraft_doc::Shape::Polygon, path);
    it.wrap.mode = WrapMode::Contour;
    it.wrap.side = WrapSide::BothSides;
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let b = all_lines(&cs)[0].baseline;
    assert!(b <= 122.5 + 1e-6, "Bottom moved the baseline to {b}, past where the contour meets the column at 122.5");
    assert!(b > 122.0, "Bottom stopped the line at {b}, short of where the contour meets the column at 122.5");
}

/// A line set in the open middle of a U-shaped contour goes down between its arms: Bottom stops
/// it on the contour's base, not where the line starts because the arms span its slot.
#[test]
fn vertical_justification_moves_a_line_down_between_the_arms_of_a_contour() {
    use designcraft_doc::VerticalJustification::{Bottom, Top};
    // Arms 0..15 and 45..60 from y = 0, joined by a base from y = 170 down to y = 190.
    let pts = [
        Point::new(0.0, 0.0),
        Point::new(15.0, 0.0),
        Point::new(15.0, 170.0),
        Point::new(45.0, 170.0),
        Point::new(45.0, 0.0),
        Point::new(60.0, 0.0),
        Point::new(60.0, 190.0),
        Point::new(0.0, 190.0),
    ];
    let run = |vj| {
        let (mut d, sid, fid) = doc_with("42", Rect::new(0.0, 0.0, 60.0, 200.0), ParaAttrs::default());
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = vj;
        let lid = d.default_layer();
        let path = designcraft_geom::path::PathData::single(designcraft_geom::path::SubPath::polyline(&pts, true));
        let mut it = designcraft_doc::Item::new(ItemId(d.alloc()), lid, designcraft_doc::Shape::Polygon, path);
        it.wrap.mode = WrapMode::Contour;
        it.wrap.side = WrapSide::BothSides;
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(!cs.is_overset());
        let l = all_lines(&cs)[0];
        (l.baseline, l.x0, l.x1)
    };
    let (top, x0, x1) = run(Top);
    assert!(x0 >= 15.0 - 1e-6 && x1 <= 45.0 + 1e-6, "Top sets the line between the arms: {x0}..{x1}");
    let (b, x0, x1) = run(Bottom);
    assert!(x0 >= 15.0 - 1e-6 && x1 <= 45.0 + 1e-6, "Bottom keeps the line between the arms: {x0}..{x1}");
    assert!(b <= 170.0 + 1e-6, "Bottom moved the baseline to {b}, into the contour's base at 170");
    assert!(b > 169.9, "Bottom stopped the line at {b} (Top at {top}), short of the contour's base at 170");
}

/// An object anchored in the text and positioned from its anchor moves down with the lines, so
/// Center places lines above it as it places them without its wrap.
#[test]
fn vertical_justification_passes_an_anchored_object_that_moves_with_the_text() {
    let baselines = |wrap| {
        let (mut d, sid, fid) = doc_with("One\nTwo", Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = designcraft_doc::VerticalJustification::Center;
        // Hung 40 pt under the first line's baseline, under the second line.
        anchor_box(&mut d, sid, 1, 0.0, 40.0, true, wrap);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().map(|l| l.baseline).collect::<Vec<_>>()
    };
    let plain = baselines(WrapMode::None);
    let wrapped = baselines(WrapMode::BoundingBox);
    assert_eq!(plain.len(), 2);
    assert!(plain[0] > 150.0, "Center moved the lines down: {plain:?}");
    assert_eq!(plain.len(), wrapped.len());
    assert!(plain.iter().zip(&wrapped).all(|(a, b)| (a - b).abs() < 1e-6), "without the wrap {plain:?}, with it {wrapped:?}");
}

/// Justify keeps the first line in place, so a wrap between it and the next line does not stop
/// the later lines from spreading down to the frame's bottom.
#[test]
fn vertical_justify_passes_a_wrap_under_the_first_line() {
    let (mut d, sid, fid) = doc_with("One\nTwo\nSix", Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = designcraft_doc::VerticalJustification::Justify;
    let lid = d.default_layer();
    let mut it = designcraft_doc::Item::new(
        ItemId(d.alloc()),
        lid,
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(0.0, 20.0, 300.0, 40.0)),
    );
    it.wrap.mode = WrapMode::JumpObject;
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert_eq!(lines.len(), 3);
    assert!(
        lines[0].baseline < 20.0 && lines[1].baseline - lines[1].ascent >= 40.0 - 1e-6,
        "{:?}",
        lines.iter().map(|l| l.baseline).collect::<Vec<_>>()
    );
    let last = lines[2];
    assert!((last.baseline + last.descent - 400.0).abs() < 1e-6, "{:?}", lines.iter().map(|l| l.baseline).collect::<Vec<_>>());
}

/// Justify moves each row by its own share of the space, so a wrap between the second and third
/// rows limits the second row's move, not the third's.
#[test]
fn vertical_justify_limits_each_row_by_the_wrap_under_it() {
    use designcraft_doc::VerticalJustification::{Justify, Top};
    let para = ParaAttrs { space_before: Some(40.0), ..Default::default() };
    let run = |vj, bar: Option<Rect>| {
        let (mut d, sid, fid) = doc_with("One\nTwo\nSix", Rect::new(0.0, 0.0, 300.0, 400.0), para.clone());
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = vj;
        if let Some(bar) = bar {
            let lid = d.default_layer();
            let mut it =
                designcraft_doc::Item::new(ItemId(d.alloc()), lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(bar));
            it.wrap.mode = WrapMode::JumpObject;
            d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().map(|l| (l.baseline, l.ascent, l.descent)).collect::<Vec<_>>()
    };
    let top = run(Top, None);
    assert_eq!(top.len(), 3);
    let b2 = top[1].0;
    let (b3, a3, _) = top[2];
    // A bar 20 pt under the second baseline, clear of the third line.
    let bar = Rect::new(0.0, b2 + 20.0, 300.0, b2 + 30.0);
    assert!(b3 - a3 > bar.y1, "the third line starts under the bar: {top:?}");
    let set = run(Top, Some(bar));
    assert!(set.iter().zip(&top).all(|(a, b)| (a.0 - b.0).abs() < 1e-6), "the bar moves no line: {set:?}");
    let justify = run(Justify, Some(bar));
    assert!((justify[0].0 - top[0].0).abs() < 1e-6, "{justify:?}");
    // The second row's baseline comes down to the bar; the third row moves twice as far.
    let moved = justify[1].0 - b2;
    assert!((moved - 20.0).abs() < 1e-6, "the second row moved {moved}: {justify:?}");
    assert!((justify[2].0 - b3 - 2.0 * moved).abs() < 1e-6, "{justify:?}");
}

/// Each anchored object's own position decides whether its wrap moves with the text: a fixed
/// object without a wrap on the same line leaves the moving one skipped.
#[test]
fn vertical_justification_matches_each_wrap_to_its_anchored_object() {
    let baselines = |wrap| {
        let (mut d, sid, fid) = doc_with("One\nTwo", Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = designcraft_doc::VerticalJustification::Center;
        // A fixed object from the frame's top, then one hung 40 pt under the first line.
        anchor_box(&mut d, sid, 1, 150.0, 0.0, false, WrapMode::None);
        anchor_box(&mut d, sid, 1 + OBJECT_LEN, 0.0, 40.0, true, wrap);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert_eq!(cs.frames[0].objects.len(), 2);
        all_lines(&cs).iter().map(|l| l.baseline).collect::<Vec<_>>()
    };
    let plain = baselines(WrapMode::None);
    let wrapped = baselines(WrapMode::BoundingBox);
    assert!(plain[0] > 150.0, "Center moved the lines down: {plain:?}");
    assert_eq!(plain.len(), wrapped.len());
    assert!(plain.iter().zip(&wrapped).all(|(a, b)| (a - b).abs() < 1e-6), "without the wrap {plain:?}, with it {wrapped:?}");
}

/// An object positioned from its anchor but kept within its column can stop at the column's
/// bottom, so Bottom does not move the lines after its anchor into it.
#[test]
fn vertical_justification_stops_at_an_anchored_object_kept_within_its_column() {
    let (mut d, sid, fid) = doc_with("One\nTwo", Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = designcraft_doc::VerticalJustification::Bottom;
    anchor_box(&mut d, sid, 1, 0.0, 40.0, true, WrapMode::BoundingBox);
    if let designcraft_doc::AnchorPosition::Custom { keep_within_column, .. } =
        &mut std::sync::Arc::make_mut(&mut d.story_mut(sid).unwrap().objects[0]).position
    {
        *keep_within_column = true;
    }
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let o = &cs.frames[0].objects[0];
    let (top, bottom) = (o.origin.y, o.origin.y + 60.0);
    assert!(bottom <= 400.0 + 1e-6, "the object stays in the column: {top}..{bottom}");
    let l = lines[1];
    assert!(
        l.baseline <= top + 1e-6 || l.baseline - l.ascent >= bottom - 1e-6,
        "the second line at {} meets the object at {top}..{bottom}",
        l.baseline
    );
}

/// An object positioned from its anchor and kept within its column moves with its anchor's line
/// until it reaches the column's bottom, so Bottom moves the lines above it down that far, not
/// only as far as where the object starts.
#[test]
fn vertical_justification_moves_an_object_kept_within_its_column_until_it_stops() {
    use designcraft_doc::VerticalJustification::{Bottom, Center, Justify};
    for vj in [Bottom, Center, Justify] {
        let (mut d, sid, fid) = doc_with("One\nTwo", Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = vj;
        // Hung 40 pt under the first baseline, under the second line, and far above the column's
        // bottom.
        anchor_box(&mut d, sid, 1, 0.0, 40.0, true, WrapMode::BoundingBox);
        if let designcraft_doc::AnchorPosition::Custom { keep_within_column, .. } =
            &mut std::sync::Arc::make_mut(&mut d.story_mut(sid).unwrap().objects[0]).position
        {
            *keep_within_column = true;
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        let o = &cs.frames[0].objects[0];
        let (top, bottom) = (o.origin.y, o.origin.y + 60.0);
        let l = lines[1];
        assert!(l.baseline <= top + 1e-6, "{vj:?}: the second line at {} meets the object at {top}..{bottom}", l.baseline);
        match vj {
            // The object stops at the column's bottom and the second line comes down onto it.
            Bottom => {
                assert!((bottom - 400.0).abs() < 1e-6, "{vj:?}: the object stopped at {top}..{bottom}, above the column's bottom");
                assert!(l.baseline > top - 0.01, "{vj:?}: the second line stopped at {}, above the object at {top}", l.baseline);
            }
            // Justify keeps the first line, and the object anchored in it, in place; the second
            // line comes down onto the object.
            Justify => {
                assert!((top - lines[0].baseline - 40.0).abs() < 1e-6, "{vj:?}: the object moved to {top}..{bottom}");
                assert!(l.baseline > top - 0.01, "{vj:?}: the second line stopped at {}, above the object at {top}", l.baseline);
            }
            // Center moves the lines half of the room under them: the object moves with them.
            _ => assert!(bottom < 400.0 - 1e-6 && l.baseline > 150.0, "{vj:?}: second line at {}, object at {top}..{bottom}", l.baseline),
        }
    }
}

/// An object anchored in the first line, positioned from its anchor and kept within its column,
/// is held at the column's top. Justify keeps the first line in place, so the object stays there,
/// and the second line comes down onto the wider lower part of its contour.
#[test]
fn vertical_justify_keeps_the_room_under_an_object_held_at_the_columns_top() {
    use designcraft_doc::anchored::AnchorRelative as R;
    let (mut d, sid, fid) = doc_with("One\nTwo", Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = designcraft_doc::VerticalJustification::Justify;
    // Beside the lines at x 250..300 down to y 100, then x 100..300 down to y 160.
    let pts = [
        Point::new(150.0, 0.0),
        Point::new(200.0, 0.0),
        Point::new(200.0, 160.0),
        Point::new(0.0, 160.0),
        Point::new(0.0, 100.0),
        Point::new(150.0, 100.0),
    ];
    let lid = d.default_layer();
    let path = designcraft_geom::path::PathData::single(designcraft_geom::path::SubPath::polyline(&pts, true));
    let mut it = designcraft_doc::Item::new(ItemId(d.alloc()), lid, designcraft_doc::Shape::Polygon, path);
    it.wrap.mode = WrapMode::Contour;
    it.wrap.side = WrapSide::BothSides;
    // 50 pt above the first baseline, so the column's top holds it.
    let position = designcraft_doc::AnchorPosition::Custom {
        x_relative: R::TextFrame,
        y_relative: R::Anchor,
        x_offset: 100.0,
        y_offset: -50.0,
        object_point: 0,
        ref_point: 0,
        keep_within_column: true,
        spine_relative: false,
    };
    d.story_mut(sid).unwrap().insert_object(1, designcraft_doc::AnchoredObject::new(it, position));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert_eq!(lines.len(), 2);
    let top = cs.frames[0].objects[0].origin.y;
    assert!(lines[0].baseline < 50.0 && top.abs() < 1e-6, "the object is held at the column's top: {top}, {}", lines[0].baseline);
    let wide = top + 100.0;
    let b = lines[1].baseline;
    assert!(b <= wide + 1e-6, "Justify moved the second line to {b}, into the contour's wider part at {wide}");
    assert!(b > wide - 0.01, "Justify stopped the second line at {b}, short of the contour's wider part at {wide}");
}

/// Justify keeps the first line in place and moves later lines further, so an object anchored in
/// the first line and hung under the last one still stops the lines after its anchor.
#[test]
fn vertical_justify_stops_at_an_object_anchored_above_the_lines_it_wraps() {
    let (mut d, sid, fid) = doc_with("One\nTwo\nSix", Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = designcraft_doc::VerticalJustification::Justify;
    anchor_box(&mut d, sid, 1, 0.0, 50.0, true, WrapMode::BoundingBox);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert_eq!(lines.len(), 3);
    let top = cs.frames[0].objects[0].origin.y;
    assert!((top - lines[0].baseline - 50.0).abs() < 1e-6, "the object hangs 50 pt under the first line: {top}, {}", lines[0].baseline);
    let last = lines[2].baseline;
    assert!(last <= top + 1e-6, "Justify moved the last line to {last}, into the object at {top}");
    assert!(last > lines[0].baseline + 40.0, "Justify spread the lines: {:?}", lines.iter().map(|l| l.baseline).collect::<Vec<_>>());
}

/// Justify moves an object anchored in the second line with that line, so the third line spreads
/// down until it meets the object where it ends up, not where it started.
#[test]
fn vertical_justify_follows_an_object_anchored_in_a_later_line() {
    let (mut d, sid, fid) = doc_with("One\nTwo\nSix", Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = designcraft_doc::VerticalJustification::Justify;
    anchor_box(&mut d, sid, 5, 0.0, 40.0, true, WrapMode::BoundingBox);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert_eq!(lines.len(), 3);
    let baselines = lines.iter().map(|l| l.baseline).collect::<Vec<_>>();
    let top = cs.frames[0].objects[0].origin.y;
    assert!((top - lines[1].baseline - 40.0).abs() < 1e-6, "the object hangs 40 pt under the second line: {top}, {baselines:?}");
    let last = lines[2].baseline;
    assert!((top - last).abs() < 1e-6, "Justify moved the last line to {last}, not down to the object at {top}: {baselines:?}");
}

/// An Alpha Channel contour counts only where the graphic's clipping path shows the image: here
/// the visible pixels are in the right half and the clipping path shows the left half, so the
/// image wraps nothing; inverted, the clipping path shows the right half and the image wraps.
#[test]
fn an_alpha_channel_contour_stops_at_the_clipping_path() {
    use designcraft_geom::{PathData, Point, SubPath};
    let rect = |x0: f64, x1: f64| {
        PathData::single(SubPath::polyline(&[Point::new(x0, 0.0), Point::new(x1, 0.0), Point::new(x1, 200.0), Point::new(x0, 200.0)], true))
    };
    let lines_beside = |invert: bool| {
        let (mut d, sid, _) = doc_with(&[LOREM; 4].join(" "), Rect::new(0.0, 0.0, 300.0, 800.0), ParaAttrs::default());
        let lid = d.default_layer();
        let asset = designcraft_doc::AssetId(d.alloc());
        let mut it = designcraft_doc::Item::new(
            ItemId(d.alloc()),
            lid,
            designcraft_doc::Shape::Rectangle,
            designcraft_geom::shapes::rectangle(Rect::new(150.0, 100.0, 300.0, 300.0)),
        );
        let mut clip = designcraft_doc::ClippingPath::new(designcraft_doc::ClippingKind::DetectEdges, rect(0.0, 75.0));
        clip.invert = invert;
        it.content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset,
            size: (150.0, 200.0),
            xf: designcraft_geom::Affine::translate((150.0, 100.0)),
            clip: Some(std::sync::Arc::new(clip)),
            auto_fit: Default::default(),
            fit_align: 0,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        });
        it.wrap.mode = WrapMode::Contour;
        it.wrap.side = WrapSide::LeftSide;
        it.wrap.contour = designcraft_doc::ContourType::AlphaChannel;
        d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
        d.alpha_outlines.push(std::sync::Arc::new(designcraft_doc::AlphaOutline {
            asset,
            kind: designcraft_doc::OutlineKind::Alpha,
            colour: 0,
            paths: Vec::new(),
            clipping: None,
            fallback: None,
            threshold: designcraft_doc::DEFAULT_ALPHA_THRESHOLD,
            width: 150,
            height: 200,
            outer: rect(75.0, 150.0),
            holes: PathData::default(),
            source: designcraft_doc::SourceKey(0),
            serial: designcraft_doc::AlphaOutline::next_serial(),
        }));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        cs.frames[0].lines.iter().filter(|l| l.baseline - l.ascent > 100.0 && l.baseline + l.descent < 300.0).map(|l| l.x1).collect::<Vec<_>>()
    };
    let shown_left = lines_beside(false);
    assert!(!shown_left.is_empty() && shown_left.iter().all(|x| *x > 260.0), "nothing visible wraps nothing: {shown_left:?}");
    let shown_right = lines_beside(true);
    assert!(!shown_right.is_empty() && shown_right.iter().all(|x| *x <= 225.0 + 1e-6), "the right half wraps: {shown_right:?}");
}

#[test]
fn below_ruby_on_one_segment_keeps_the_rows_room() {
    // Text on both sides of a rectangular object shares a baseline. Ruby below the line on the
    // first segment still pushes the next row down, though the segment after it has none.
    let (mut d, sid, _) = doc_with(&[LOREM; 4].join(" "), Rect::new(0.0, 0.0, 300.0, 800.0), ParaAttrs::default());
    let lid = d.default_layer();
    let mut it = designcraft_doc::Item::new(
        ItemId(d.alloc()),
        lid,
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(120.0, 100.0, 180.0, 600.0)),
    );
    it.wrap.mode = WrapMode::BoundingBox;
    it.wrap.side = WrapSide::BothSides;
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let base = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &base.frames[0].lines;
    let (baseline, range) = lines
        .windows(2)
        .find(|w| w[0].baseline == w[1].baseline)
        .map(|w| (w[0].baseline, w[0].range.clone()))
        .expect("text on both sides of the object");
    let next_gap = |lines: &[Line]| lines.iter().find(|l| l.baseline > baseline + 1e-9).map(|l| l.baseline - baseline).unwrap();
    let base_gap = next_gap(lines);
    d.story_mut(sid).unwrap().format_chars(range, |f| {
        f.over.ruby = Some("かんじ".into());
        f.over.ruby_adjust_leading = Some(true);
        f.over.ruby_position = Some(designcraft_doc::ruby::RubyPosition::BelowLeft);
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &cs.frames[0].lines;
    let shared = lines.iter().filter(|l| (l.baseline - baseline).abs() < 1e-9).count();
    assert!(shared >= 2, "the row keeps both segments: {shared}");
    let gap = next_gap(lines);
    assert!(gap > base_gap + 5.0, "row gap {gap} did not grow from {base_gap}");
}

/// Same As Clipping follows a placed graphic's clipping path: beside a triangle that widens
/// downwards, text reaches further in at the narrow top than at the wide bottom.
#[test]
fn same_as_clipping_wrap_follows_the_clipping_path() {
    use designcraft_geom::{PathData, Point, SubPath};
    let (mut d, sid, _) = doc_with(&[LOREM; 4].join(" "), Rect::new(0.0, 0.0, 300.0, 800.0), ParaAttrs::default());
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let mut it = designcraft_doc::Item::new(
        id,
        lid,
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(150.0, 100.0, 300.0, 300.0)),
    );
    let triangle = PathData::single(SubPath::polyline(&[Point::new(75.0, 0.0), Point::new(150.0, 200.0), Point::new(0.0, 200.0)], true));
    it.content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset: designcraft_doc::AssetId(1),
        size: (150.0, 200.0),
        xf: designcraft_geom::Affine::translate((150.0, 100.0)),
        clip: Some(std::sync::Arc::new(designcraft_doc::ClippingPath::new(designcraft_doc::ClippingKind::DetectEdges, triangle))),
        auto_fit: Default::default(),
        fit_align: 0,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        color: None,
    });
    it.wrap.mode = WrapMode::Contour;
    it.wrap.side = WrapSide::LeftSide;
    it.wrap.contour = designcraft_doc::ContourType::SameAsClipping;
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let beside: Vec<&Line> = cs.frames[0].lines.iter().filter(|l| l.baseline - l.ascent > 100.0 && l.baseline + l.descent < 300.0).collect();
    let (top, bottom) = (beside.first().unwrap().x1, beside.last().unwrap().x1);
    assert!(top > bottom + 40.0, "top {top}, bottom {bottom}");
    assert!(bottom < 160.0, "the bottom lines stop near the triangle's base: {bottom}");
}

/// LOREM beside an ellipse wrapped on both sides along its contour that leaves a sliver (about
/// 20 pt at its middle) between it and the frame's right edge.
fn sliver_wrap(para: ParaAttrs) -> (Document, StoryId, String) {
    let text = [LOREM; 4].join(" ");
    let (mut d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, 800.0), para);
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let mut it =
        designcraft_doc::Item::new(id, lid, designcraft_doc::Shape::Oval, designcraft_geom::shapes::ellipse(Rect::new(150.0, 100.0, 276.0, 220.0)));
    it.wrap.mode = WrapMode::Contour;
    it.wrap.side = WrapSide::BothSides;
    it.wrap.offsets = [4.0; 4];
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    (d, sid, text)
}

#[test]
fn words_stay_whole_beside_a_wrap_sliver() {
    for align in [Align::Left, Align::LeftJustified] {
        for hyphenate in [true, false] {
            let (d, sid, text) = sliver_wrap(ParaAttrs { align: Some(align), hyphenate: Some(hyphenate), ..Default::default() });
            let ex = &frame_specs(&d, sid)[0].exclusions[0];
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            let lines = all_lines(&cs);
            let word = |i: usize| text.as_bytes().get(i).is_some_and(u8::is_ascii_alphanumeric);
            let mut empty_slivers = 0;
            for (i, l) in lines.iter().enumerate() {
                let line = &text[l.range.clone()];
                // A line ends inside a word only at a hyphenation point.
                assert!(l.hyphenated || !(word(l.range.end - 1) && word(l.range.end)), "{align:?} {hyphenate}: split word in {line:?}");
                // Every word fits its segment whole.
                for g in l.glyphs.iter().filter(|g| g.visible) {
                    assert!(g.x + g.adv <= l.x1 + 0.5, "{align:?} {hyphenate}: {line:?} overflows its {}..{} segment", l.x0, l.x1);
                }
                // A left segment beside the object whose sliver stays empty: the next word doesn't fit it.
                let Some((_, b)) = ex.contour.as_ref().unwrap().band_extent(l.baseline - l.ascent, l.baseline) else { continue };
                let next = lines.get(i + 1);
                if l.x1 > b || 300.0 - b < 18.0 || next.is_some_and(|n| n.baseline == l.baseline) {
                    continue;
                }
                let Some(next) = next else { continue };
                let first = text[next.range.clone()].split(' ').next().unwrap_or_default();
                let w: f64 = next.glyphs.iter().filter(|g| g.byte < next.range.start + first.len()).map(|g| g.adv).sum();
                assert!(w > 300.0 - b, "{align:?} {hyphenate}: {first:?} ({w}) fits the {} pt sliver beside {line:?}", 300.0 - b);
                empty_slivers += 1;
            }
            if !hyphenate {
                assert!(empty_slivers > 0, "{align:?}: no sliver stays empty");
            }
            assert!(!cs.is_overset());
        }
    }
}

#[test]
fn one_sided_wrap_leaves_the_other_side_empty() {
    for (side, right) in [(WrapSide::RightSide, true), (WrapSide::LeftSide, false), (WrapSide::LargestArea, false)] {
        let (d, sid) = doc_with_ellipse(WrapMode::BoundingBox, side);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let beside: Vec<&Line> = cs.frames[0].lines.iter().filter(|l| l.baseline - l.ascent < 200.0 && l.baseline + l.descent > 100.0).collect();
        assert!(!beside.is_empty());
        let mut rows: Vec<f64> = beside.iter().map(|l| l.baseline).collect();
        rows.dedup();
        assert_eq!(rows.len(), beside.len(), "{side:?}: one segment per line");
        for l in beside {
            assert!(if right { l.x0 >= 194.0 - 1e-6 } else { l.x1 <= 106.0 + 1e-6 }, "{side:?}: {}..{}", l.x0, l.x1);
        }
    }
}

#[test]
fn contour_wrap_follows_the_outline_band_by_band() {
    let (d, sid) = doc_with_ellipse(WrapMode::Contour, WrapSide::BothSides);
    let ex = &frame_specs(&d, sid)[0].exclusions[0];
    let c = ex.contour.as_ref().unwrap();
    let width = |y0: f64, y1: f64| c.band_extent(y0, y1).map_or(0.0, |(a, b)| b - a);
    let (top, mid, bottom) = (width(100.0, 104.0), width(146.0, 154.0), width(196.0, 200.0));
    // 80 wide plus the 4 pt offset each side at the middle; much narrower at the ends.
    assert!((mid - 88.0).abs() < 0.5, "{mid}");
    assert!(top < mid - 20.0 && bottom < mid - 20.0, "{top} {mid} {bottom}");
    // The band is the line's height, not its baseline: a band reaching the middle is full width.
    assert!((width(120.0, 150.0) - 88.0).abs() < 0.5);
    // Outside the outline and its offset: no block.
    assert!(c.band_extent(205.0, 210.0).is_none());
    // A bounding-box wrap blocks the rectangle at every band.
    let (d, sid) = doc_with_ellipse(WrapMode::BoundingBox, WrapSide::BothSides);
    let ex = &frame_specs(&d, sid)[0].exclusions[0];
    assert!(ex.contour.is_none());
    assert_eq!(ex.rect, Rect::new(106.0, 96.0, 194.0, 204.0));
}

/// A curve with enormous (finite) coordinates is flattened with a tolerance relative to its size,
/// not cut into billions of 0.25 pt pieces; an outline with more elements than the contour limit
/// is given up before flattening.
#[test]
fn huge_contour_curves_flatten_in_bounded_work() {
    use designcraft_geom::{Affine, BezPath, Point};
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    p.curve_to((1.0e15, 0.0), (1.0e15, 1.0e15), (0.0, 1.0e15));
    p.close_path();
    let t = std::time::Instant::now();
    let rings = flatten_rings(&p, Affine::IDENTITY).expect("flattened");
    assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
    assert!(rings.iter().map(Vec::len).sum::<usize>() <= MAX_CONTOUR_POINTS);
    // A page-sized curve keeps the fixed tolerance.
    let mut small = BezPath::new();
    small.move_to((0.0, 0.0));
    small.curve_to((100.0, 0.0), (100.0, 100.0), (0.0, 100.0));
    assert!(control_extent(&small) * CONTOUR_RELATIVE_TOLERANCE < CONTOUR_TOLERANCE);
    // Past the extent kurbo can subdivide without overflowing: given up at once.
    let mut vast = BezPath::new();
    vast.move_to((0.0, 0.0));
    vast.curve_to((1.0e155, 0.0), (1.0e155, 1.0e155), (0.0, 1.0e155));
    vast.close_path();
    assert!(flatten_rings(&vast, Affine::IDENTITY).is_none());
    // A non-finite point is unbounded, even beside finite ones.
    let mut nan = BezPath::new();
    nan.move_to((0.0, 0.0));
    nan.line_to((f64::NAN, 1.0));
    assert!(control_extent(&nan).is_infinite());
    assert!(flatten_rings(&nan, Affine::IDENTITY).is_none());
    // Too many elements: given up at once.
    let mut many = BezPath::new();
    many.move_to(Point::ZERO);
    for i in 0..MAX_CONTOUR_POINTS {
        many.line_to((i as f64, (i % 2) as f64));
    }
    assert!(flatten_rings(&many, Affine::IDENTITY).is_none());
}

/// A contour wrap with a slanted right edge, x = 100 + 2(y − 50) for y in 50..100, text to its right.
fn doc_with_slant(contour: designcraft_geom::path::PathData) -> (Document, StoryId) {
    let (mut d, sid, _) = doc_with(&[LOREM; 2].join(" "), Rect::new(0.0, 0.0, 300.0, 800.0), ParaAttrs::default());
    let lid = d.default_layer();
    let mut it = designcraft_doc::Item::new(ItemId(d.alloc()), lid, designcraft_doc::Shape::Polygon, contour);
    it.wrap.mode = WrapMode::Contour;
    it.wrap.side = WrapSide::RightSide;
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    (d, sid)
}

#[test]
fn a_line_meets_the_wrap_from_its_top_to_its_baseline() {
    let pts = [Point::new(0.0, 50.0), Point::new(100.0, 50.0), Point::new(200.0, 100.0), Point::new(0.0, 100.0)];
    let path = designcraft_geom::path::PathData::single(designcraft_geom::path::SubPath::polyline(&pts, true));
    let (d, sid) = doc_with_slant(path);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let beside: Vec<&Line> = cs.frames[0].lines.iter().filter(|l| l.baseline - l.ascent > 50.0 && l.baseline < 100.0).collect();
    assert!(beside.len() >= 2, "{} lines beside the slant", beside.len());
    for l in beside {
        // The edge at the baseline, not at the bottom of the descenders (about 6 pt further out).
        let edge = 100.0 + 2.0 * (l.baseline - 50.0);
        assert!((l.x0 - edge).abs() < 0.5, "line at {} starts at {}, edge {edge}", l.baseline, l.x0);
    }
}

#[test]
fn an_image_contour_stops_at_its_frame() {
    let (mut d, sid, _) = doc_with(&[LOREM; 2].join(" "), Rect::new(0.0, 0.0, 300.0, 800.0), ParaAttrs::default());
    let lid = d.default_layer();
    // An L-shaped frame: its right edge is at x = 150 down to y = 150, then at 250 below.
    let pts = [(0.0, 50.0), (150.0, 50.0), (150.0, 150.0), (250.0, 150.0), (250.0, 200.0), (0.0, 200.0)].map(|(x, y)| Point::new(x, y));
    let frame = designcraft_geom::path::PathData::single(designcraft_geom::path::SubPath::polyline(&pts, true));
    let mut it = designcraft_doc::Item::new(ItemId(d.alloc()), lid, designcraft_doc::Shape::Polygon, frame);
    // The image overhangs the frame on every side.
    it.content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset: designcraft_doc::AssetId(d.alloc()),
        size: (300.0, 250.0),
        xf: designcraft_geom::Affine::IDENTITY,
        clip: None,
        auto_fit: designcraft_doc::Fitting::None,
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        color: None,
    });
    it.wrap.mode = WrapMode::Contour;
    it.wrap.side = WrapSide::RightSide;
    it.wrap.contour = designcraft_doc::ContourType::BoundingBox;
    it.wrap.offsets = [4.0; 4];
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let beside: Vec<&Line> = cs.frames[0].lines.iter().filter(|l| l.baseline - l.ascent > 54.0 && l.baseline < 146.0).collect();
    assert!(beside.len() >= 3, "{} lines beside the frame", beside.len());
    for l in beside {
        assert!((l.x0 - 154.0).abs() < 0.5, "line at {} starts at {}", l.baseline, l.x0);
    }
    // Below the step the frame is wider.
    let low = cs.frames[0].lines.iter().find(|l| l.baseline - l.ascent > 154.0 && l.baseline < 196.0).unwrap();
    assert!((low.x0 - 254.0).abs() < 0.5, "{}", low.x0);
}

/// An outline taken from the placed graphic is not along the frame's stroke: its wrap keeps the
/// offset alone, however thick the frame's stroke is.
#[test]
fn a_graphic_contour_keeps_the_offset_alone_inside_a_thickly_stroked_frame() {
    let (mut d, sid, _) = doc_with(&[LOREM; 2].join(" "), Rect::new(0.0, 0.0, 300.0, 800.0), ParaAttrs::default());
    let lid = d.default_layer();
    let mut it = designcraft_doc::Item::new(
        ItemId(d.alloc()),
        lid,
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(0.0, 50.0, 150.0, 150.0)),
    );
    it.content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset: designcraft_doc::AssetId(d.alloc()),
        size: (200.0, 200.0),
        xf: designcraft_geom::Affine::IDENTITY,
        clip: None,
        auto_fit: designcraft_doc::Fitting::None,
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        color: None,
    });
    it.stroke = designcraft_doc::Stroke { swatch: "Black".into(), weight: 10.0, align: designcraft_doc::StrokeAlign::Center, ..Default::default() };
    it.wrap.mode = WrapMode::Contour;
    it.wrap.side = WrapSide::RightSide;
    it.wrap.contour = designcraft_doc::ContourType::BoundingBox;
    it.wrap.offsets = [4.0; 4];
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let beside: Vec<&Line> = cs.frames[0].lines.iter().filter(|l| l.baseline - l.ascent > 54.0 && l.baseline < 146.0).collect();
    assert!(beside.len() >= 3, "{} lines beside the frame", beside.len());
    for l in beside {
        assert!((l.x0 - 154.0).abs() < 0.5, "line at {} starts at {}", l.baseline, l.x0);
    }
}

/// A clipping path (Detect Edges with a large inset) that overhangs its frame: a Same As
/// Clipping wrap follows it only within the frame.
#[test]
fn a_clipping_path_contour_stops_at_its_frame() {
    let (mut d, sid, _) = doc_with(&[LOREM; 4].join(" "), Rect::new(0.0, 0.0, 300.0, 800.0), ParaAttrs::default());
    let lid = d.default_layer();
    let mut it = designcraft_doc::Item::new(
        ItemId(d.alloc()),
        lid,
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(150.0, 100.0, 300.0, 300.0)),
    );
    // The clip path reaches 100 pt left of the frame.
    let wide = designcraft_geom::path::PathData::single(designcraft_geom::path::SubPath::polyline(
        &[Point::new(-100.0, 0.0), Point::new(150.0, 0.0), Point::new(150.0, 200.0), Point::new(-100.0, 200.0)],
        true,
    ));
    it.content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset: designcraft_doc::AssetId(1),
        size: (150.0, 200.0),
        xf: designcraft_geom::Affine::translate((150.0, 100.0)),
        clip: Some(std::sync::Arc::new(designcraft_doc::ClippingPath::new(designcraft_doc::ClippingKind::DetectEdges, wide))),
        auto_fit: Default::default(),
        fit_align: 0,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        color: None,
    });
    it.wrap.mode = WrapMode::Contour;
    it.wrap.side = WrapSide::LeftSide;
    it.wrap.contour = designcraft_doc::ContourType::SameAsClipping;
    it.wrap.offsets = [4.0; 4];
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let beside: Vec<&Line> = cs.frames[0].lines.iter().filter(|l| l.baseline - l.ascent > 104.0 && l.baseline < 296.0).collect();
    assert!(beside.len() >= 5, "{} lines beside the frame", beside.len());
    for l in beside {
        assert!(l.x1 > 140.0 && l.x1 <= 146.0 + 1e-6, "line at {} ends at {}", l.baseline, l.x1);
    }
}

#[test]
fn paragraph_composer_is_no_worse_than_greedy() {
    // Sum of squared slack over lines (excluding last) should not exceed the greedy result.
    let measure = 180.0;
    let mk = |c: designcraft_doc::Composer| {
        let (d, sid, _) = doc_with(
            &[LOREM; 2].join(" "),
            Rect::new(0.0, 0.0, measure, 4000.0),
            ParaAttrs { composer: Some(c), hyphenate: Some(false), ..Default::default() },
        );
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        let n = lines.len();
        lines[..n - 1].iter().map(|l| (l.x1 - l.end_x).powi(2)).sum::<f64>()
    };
    let kp = mk(designcraft_doc::Composer::Paragraph);
    let gr = mk(designcraft_doc::Composer::SingleLine);
    assert!(kp <= gr * 1.05 + 1.0, "kp {kp} greedy {gr}");
}

#[test]
fn tabs_align_to_stops() {
    let pa = ParaAttrs {
        tabs: Some(vec![designcraft_doc::TabStop { position: 100.0, align: TabAlign::Right, leader: String::new(), align_on: String::new() }]),
        ..Default::default()
    };
    let (d, sid, _) = doc_with("Name\t42", Rect::new(0.0, 0.0, 300.0, 100.0), pa);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    assert!((l.end_x - 100.0).abs() < 0.5, "{}", l.end_x);
}

/// A number in a table cell whose paragraph has a decimal tab stop and no tab character lines up
/// its decimal point on the stop, as if a tab came first (in a cell the Tab key moves to the next
/// cell). It was set flush left (#3733). The same paragraph outside a table needs its tab.
#[test]
fn a_decimal_tab_stop_aligns_a_number_in_a_table_cell_without_a_tab() {
    let number = "\u{2013}773.975";
    let stop = designcraft_doc::TabStop { position: 34.0, align: TabAlign::Char, leader: String::new(), align_on: ".".into() };
    let para = ParaFormat { para: ParaAttrs { tabs: Some(vec![stop]), ..Default::default() }, ..Default::default() };
    let dot_x = |cs: &ComposedStory| {
        let dot = number.find('.').unwrap();
        cs.frames.iter().flat_map(|f| &f.lines).flat_map(|l| &l.glyphs).find(|g| g.len > 0 && g.byte == dot).map(|g| g.x)
    };
    let (mut d, sid, _) = doc_with("", Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
    let mut table = designcraft_doc::Table::new(1, 1, 1, 0, 0, 100.0);
    table.cells[0] = designcraft_doc::Cell::with_text(number, para.clone());
    d.story_mut(sid).unwrap().insert_table(0, table);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let cell = cs.frames[0].tables.first().and_then(|t| t.cells.first()).expect("the table is placed");
    let in_cell = dot_x(&cell.text).expect("the decimal point is set");
    assert!((in_cell - 34.0).abs() < 0.01, "the decimal point sits on the stop: {in_cell}");
    // Outside a table, a paragraph without a tab doesn't move to its stop.
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 100.0), lid, number, para).unwrap();
    let in_frame = dot_x(&compose_story(&d, sid, &ComposeOptions::default())).unwrap();
    assert!(in_frame < in_cell - 1.0, "{in_frame} vs {in_cell}");
}

/// The text of a one-cell table `width` wide, with no insets, holding `text` (at `size`): its
/// paragraph has a stop at 30 pt aligned as `align` (on "."), and a first line in a character
/// style of another colour ("Lead").
fn cell_with_a_stop(text: &str, align: TabAlign, width: f64, size: Option<f64>) -> std::sync::Arc<ComposedStory> {
    let stop = designcraft_doc::TabStop { position: 30.0, align, leader: String::new(), align_on: ".".into() };
    let nested = vec![designcraft_doc::NestedLineStyle { style: "Lead".into(), lines: 1 }];
    let para =
        ParaFormat { para: ParaAttrs { tabs: Some(vec![stop]), nested_line_styles: Some(nested), ..Default::default() }, ..Default::default() };
    let (mut d, sid, _) = doc_with("", Rect::new(0.0, 0.0, 300.0, 200.0), ParaAttrs::default());
    let chars = designcraft_doc::CharAttrs { fill: Some("[Registration]".into()), ..Default::default() };
    std::sync::Arc::make_mut(&mut d.styles).character.push(designcraft_doc::CharacterStyle {
        name: "Lead".into(),
        based_on: None,
        chars,
        shortcut: String::new(),
    });
    let mut table = designcraft_doc::Table::new(1, 1, 1, 0, 0, width);
    table.cells[0] = designcraft_doc::Cell::with_text(text, para);
    table.cells[0].insets = [0.0; 4];
    if let Some(size) = size {
        table.cells[0].text.format_chars(0..text.len(), |f| f.over.size = Some(size));
    }
    d.story_mut(sid).unwrap().insert_table(0, table);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    cs.frames[0].tables.first().and_then(|t| t.cells.first()).expect("the table is placed").text.clone()
}

/// The tab a table cell's paragraph lines up with (#3733) only moves its text along the line: a
/// number set at 6 pt in a 12 pt paragraph keeps the first baseline of its own text.
#[test]
fn the_tab_a_table_cell_lines_up_with_keeps_the_line_height() {
    let baseline = |align| all_lines(&cell_with_a_stop("773.975", align, 100.0, Some(6.0)))[0].baseline;
    let (on_stop, flush) = (baseline(TabAlign::Char), baseline(TabAlign::Left));
    assert!((on_stop - flush).abs() < 1e-6, "{on_stop} vs {flush}");
}

/// A nested line style ends where the line does once the tab a table cell lines up with (#3733)
/// has moved the text along: the first line of "12.34 56.78" holds only "12.34".
#[test]
fn the_tab_a_table_cell_lines_up_with_counts_for_nested_line_styles() {
    let cs = cell_with_a_stop("12.34 56.78", TabAlign::Char, 70.0, None);
    let lines = all_lines(&cs);
    assert_eq!(lines.len(), 2, "the tab moves the second number to the next line");
    let lead = |l: &Line| {
        l.glyphs.iter().filter(|g| g.len > 0 && g.visible).map(|g| cs.styles[g.style as usize].fill == "[Registration]").collect::<Vec<_>>()
    };
    assert!(lead(lines[0]).iter().all(|&r| r), "first line: {:?}", lead(lines[0]));
    assert!(lead(lines[1]).iter().all(|&r| !r), "second line: {:?}", lead(lines[1]));
}

/// A drop cap of no characters is no drop cap: the cell's number still lines up on its stop.
#[test]
fn a_drop_cap_of_no_characters_leaves_a_cell_number_on_its_stop() {
    let number = "773.975";
    let stop = designcraft_doc::TabStop { position: 34.0, align: TabAlign::Char, leader: String::new(), align_on: ".".into() };
    let para = ParaFormat {
        para: ParaAttrs { tabs: Some(vec![stop]), drop_cap_lines: Some(2), drop_cap_chars: Some(0), ..Default::default() },
        ..Default::default()
    };
    let (mut d, sid, _) = doc_with("", Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
    let mut table = designcraft_doc::Table::new(1, 1, 1, 0, 0, 100.0);
    table.cells[0] = designcraft_doc::Cell::with_text(number, para);
    d.story_mut(sid).unwrap().insert_table(0, table);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let cell = cs.frames[0].tables.first().and_then(|t| t.cells.first()).expect("the table is placed");
    let dot = number.find('.').unwrap();
    let x = all_lines(&cell.text).iter().flat_map(|l| &l.glyphs).find(|g| g.len > 0 && g.byte == dot).map(|g| g.x);
    assert!(x.is_some_and(|x| (x - 34.0).abs() < 0.01), "the decimal point sits on the stop: {x:?}");
}

/// A cell paragraph with a right indent tab of its own isn't lined up on its first stop (#3733):
/// its number stays at the left of the cell, and the right indent tab sets what follows it.
#[test]
fn a_right_indent_tab_in_a_cell_leaves_its_number_at_the_left() {
    let text = format!("12.34{}X", story::RIGHT_INDENT_TAB);
    let cs = cell_with_a_stop(&text, TabAlign::Char, 100.0, None);
    let first = all_lines(&cs).iter().flat_map(|l| &l.glyphs).find(|g| g.len > 0 && g.visible).map(|g| g.x);
    assert!(first.is_some_and(|x| x.abs() < 0.01), "the number starts at the cell's edge: {first:?}");
}

/// The text of a one-cell table 100 pt wide, with no insets, holding `text` in a paragraph with
/// attributes `para`.
fn cell_text(text: &str, para: ParaAttrs) -> std::sync::Arc<ComposedStory> {
    let (mut d, sid, _) = doc_with("", Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
    let mut table = designcraft_doc::Table::new(1, 1, 1, 0, 0, 100.0);
    table.cells[0] = designcraft_doc::Cell::with_text(text, ParaFormat { para, ..Default::default() });
    table.cells[0].insets = [0.0; 4];
    d.story_mut(sid).unwrap().insert_table(0, table);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    cs.frames[0].tables.first().and_then(|t| t.cells.first()).expect("the table is placed").text.clone()
}

/// A table cell's paragraph lines up only on a character-aligned stop its first line reaches
/// (#3733): indented past its decimal stop, a tab would go on to the next stop, a left one, so the
/// number stays at the indent.
#[test]
fn a_cell_number_indented_past_its_decimal_stop_stays_at_the_indent() {
    let stop = |position, align| designcraft_doc::TabStop { position, align, leader: String::new(), align_on: ".".into() };
    let tabs = vec![stop(20.0, TabAlign::Char), stop(60.0, TabAlign::Left)];
    let cs = cell_text("12.34", ParaAttrs { tabs: Some(tabs), first_line_indent: Some(40.0), ..Default::default() });
    let first = all_lines(&cs).iter().flat_map(|l| &l.glyphs).find(|g| g.len > 0 && g.visible).map(|g| g.x);
    assert!(first.is_some_and(|x| (x - 40.0).abs() < 0.01), "the number starts at the first-line indent: {first:?}");
}

/// A table cell's number lines up on a decimal stop only when it fits on the first line there
/// (#3733): past a 100 pt cell's edge, the tab would take the first line on its own and push the
/// number onto the next, so it stays flush left on the first line. A stop inside the cell still
/// lines it up.
#[test]
fn a_cell_number_that_would_not_fit_on_its_stop_stays_on_the_first_line() {
    let at = |position| {
        let stop = designcraft_doc::TabStop { position, align: TabAlign::Char, leader: String::new(), align_on: ".".into() };
        let cs = cell_text("12.34", ParaAttrs { tabs: Some(vec![stop]), ..Default::default() });
        let lines = all_lines(&cs);
        let dot = lines.first().and_then(|l| l.glyphs.iter().find(|g| g.len > 0 && g.byte == 2)).map(|g| g.x);
        (lines.len(), dot)
    };
    let (lines, dot) = at(120.0);
    assert!(lines == 1 && dot.is_some_and(|x| x < 100.0), "the number is set on the first line, inside the cell: {lines} lines, {dot:?}");
    let (lines, dot) = at(34.0);
    assert!(lines == 1 && dot.is_some_and(|x| (x - 34.0).abs() < 0.01), "a stop inside the cell lines it up: {lines} lines, {dot:?}");
}

/// A cell paragraph whose first line is set flush left on its page lines its number up on a
/// decimal stop (#3733): left justified (a line with a character tab isn't justified), and towards
/// the spine on a right-hand page.
#[test]
fn a_cell_number_set_flush_left_on_its_page_lines_up_on_its_stop() {
    let stop = designcraft_doc::TabStop { position: 34.0, align: TabAlign::Char, leader: String::new(), align_on: ".".into() };
    for align in [Align::LeftJustified, Align::TowardsSpine] {
        let cs = cell_text("773.975", ParaAttrs { tabs: Some(vec![stop.clone()]), align: Some(align), ..Default::default() });
        let dot = all_lines(&cs).iter().flat_map(|l| &l.glyphs).find(|g| g.len > 0 && g.byte == 3).map(|g| g.x);
        assert!(dot.is_some_and(|x| (x - 34.0).abs() < 0.01), "{align:?}: the decimal point sits on the stop: {dot:?}");
    }
}

/// A one-cell table holding `number`, with `local` applied to the cell's story. Its paragraph is
/// in style "Cell", whose character attributes are `chars` and whose one stop, at 30 pt, aligns
/// with `align` on ".". The cell's first baseline is `first`. Condition "Hidden" is hidden.
fn cell_in_a_style(
    number: &str,
    chars: designcraft_doc::CharAttrs,
    local: impl FnOnce(&mut designcraft_doc::Story),
    first: designcraft_doc::FirstBaseline,
    align: TabAlign,
) -> std::sync::Arc<ComposedStory> {
    let stop = designcraft_doc::TabStop { position: 30.0, align, leader: String::new(), align_on: ".".into() };
    let (mut d, sid, _) = doc_with("", Rect::new(0.0, 0.0, 300.0, 200.0), ParaAttrs::default());
    d.conditions.push(designcraft_doc::Condition { name: "Hidden".into(), color: [255, 0, 0], visible: false });
    std::sync::Arc::make_mut(&mut d.styles).paragraph.push(designcraft_doc::ParagraphStyle {
        name: "Cell".into(),
        based_on: None,
        next_style: None,
        para: ParaAttrs { tabs: Some(vec![stop]), ..Default::default() },
        chars,
        shortcut: String::new(),
    });
    let mut table = designcraft_doc::Table::new(1, 1, 1, 0, 0, 100.0);
    table.cells[0] = designcraft_doc::Cell::with_text(number, ParaFormat { style: "Cell".into(), ..Default::default() });
    table.cells[0].insets = [0.0; 4];
    table.cells[0].first_baseline = first;
    local(&mut table.cells[0].text);
    d.story_mut(sid).unwrap().insert_table(0, table);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    cs.frames[0].tables.first().and_then(|t| t.cells.first()).expect("the table is placed").text.clone()
}

/// The tab a table cell lines up with (#3733) is set in the formatting of the number after it.
/// A paragraph style's underline that the number turns off doesn't rule the gap before it, and an
/// underline on the number alone does.
#[test]
fn the_tab_a_table_cell_lines_up_with_is_ruled_only_where_its_text_is() {
    use designcraft_doc::{CharAttrs, FirstBaseline};
    let ruled = |chars: CharAttrs, underline: bool| {
        let number = |st: &mut designcraft_doc::Story| st.format_chars(0..5, |f| f.over.underline = Some(underline));
        let cs = cell_in_a_style("12.34", chars, number, FirstBaseline::Ascent, TabAlign::Char);
        let lines = all_lines(&cs);
        let glyphs: Vec<_> = lines.iter().flat_map(|l| &l.glyphs).collect();
        let tab = glyphs.iter().find(|g| g.rendered_char == '\t').expect("the cell lines up on a tab");
        let digit = glyphs.iter().find(|g| g.len > 0).expect("the number is set");
        (cs.styles[tab.style as usize].underline, cs.styles[digit.style as usize].underline)
    };
    assert_eq!(ruled(CharAttrs { underline: Some(true), ..Default::default() }, false), (false, false));
    assert_eq!(ruled(CharAttrs::default(), true), (true, true));
}

/// The tab a table cell lines up with (#3733) takes the formatting of the first character shown
/// after it: hidden conditional text before the number, underlined, doesn't underline the gap. A
/// cell whose text is all hidden gets no tab.
#[test]
fn the_tab_a_table_cell_lines_up_with_passes_over_hidden_text() {
    use designcraft_doc::{CharAttrs, FirstBaseline};
    let hide = |range: std::ops::Range<usize>| {
        move |st: &mut designcraft_doc::Story| {
            st.format_chars(range, |f| {
                f.over.conditions = Some(vec!["Hidden".into()]);
                f.over.underline = Some(true);
            })
        }
    };
    let tabs = |text: &str, hidden: std::ops::Range<usize>| {
        let cs = cell_in_a_style(text, CharAttrs::default(), hide(hidden), FirstBaseline::Ascent, TabAlign::Char);
        all_lines(&cs)
            .iter()
            .flat_map(|l| &l.glyphs)
            .filter(|g| g.rendered_char == '\t')
            .map(|g| cs.styles[g.style as usize].underline)
            .collect::<Vec<_>>()
    };
    assert_eq!(tabs("x12.34", 0..1), [false], "one tab, not underlined");
    assert_eq!(tabs("12.34", 0..5), Vec::<bool>::new(), "no tab");
}

/// With an Em Box Height first baseline, the tab a table cell lines up with (#3733) keeps the
/// baseline of the number's font. The paragraph's font has a taller em box.
#[test]
fn the_tab_a_table_cell_lines_up_with_keeps_the_em_box_of_its_text() {
    use designcraft_doc::{CharAttrs, FirstBaseline};
    // A CJK font (JIS code page) without its `BASE` table, whose one-em typo box tops 0.9 em above
    // the baseline. Source Sans 3, the number's font, tops 0.83 em.
    let mut b = test_font("EmBoxCell 900", Some(&[(TYPO_ASCENDER, 900), (TYPO_DESCENDER, -100), (CODE_PAGES_HIGH, 1 << 1)]));
    let tables = u16::from_be_bytes([b[4], b[5]]) as usize;
    let rec = (0..tables).map(|t| 12 + 16 * t).find(|&r| &b[r..r + 4] == b"BASE").unwrap();
    b[rec..rec + 4].copy_from_slice(b"BASX");
    designcraft_fonts::FontDb::global().add_font(b);
    let chars = CharAttrs { font_family: Some("EmBoxCell 900".into()), font_style: Some("Regular".into()), size: Some(10.0), ..Default::default() };
    let baseline = |align| {
        let number = |st: &mut designcraft_doc::Story| {
            st.format_chars(0..5, |f| {
                f.over.font_family = Some("Source Sans 3".into());
                f.over.font_style = Some("Regular".into());
            })
        };
        all_lines(&cell_in_a_style("12.34", chars.clone(), number, FirstBaseline::EmboxHeight, align))[0].baseline
    };
    let (on_stop, flush) = (baseline(TabAlign::Char), baseline(TabAlign::Left));
    assert!((on_stop - flush).abs() < 1e-6, "{on_stop} vs {flush}");
}

const SWATCH_TEXT: &str = "Color holds it all together. A restrained palette of two or three swatches, applied consistently to headlines, rules and backgrounds, gives a publication its voice. Spot inks, tints and gradients are all just named swatches, so a single change ripples through every page.";

/// Worst word-space ratio (excluding last lines) of `text` in a narrow justified column.
fn narrow_worst(para: ParaAttrs) -> f64 {
    let para = ParaAttrs { align: Some(Align::LeftJustified), first_line_indent: Some(12.0), hyph_min_word: Some(6), ..para };
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d
        .add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 170.67, 2000.0), lid, SWATCH_TEXT, ParaFormat { para, ..Default::default() })
        .unwrap();
    d.story_mut(sid).unwrap().format_chars(0..SWATCH_TEXT.len(), |f| f.over.size = Some(9.75));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let mut worst = 0.0f64;
    for l in all_lines(&cs) {
        eprintln!("{:5.2} {}", l.spacing, &SWATCH_TEXT[l.range.clone()]);
        assert!(l.end_x <= l.x1 + 0.5, "overfull line");
        if !l.last_in_para {
            assert!((l.end_x - l.x1).abs() < 0.6, "justified line ends at {} not {}", l.end_x, l.x1);
            worst = worst.max(l.spacing);
        }
    }
    worst
}

#[test]
fn justified_narrow_column_has_no_extreme_lines() {
    // Word spacing only (InDesign's defaults: letter spacing 0%, glyph scaling 100%). The first
    // line can't do better than ~2.7: "…together. A re-" is the longest first line that fits.
    let words_only = narrow_worst(ParaAttrs::default());
    assert!(words_only < 4.5, "loose line ratio {words_only}");
    // A typical magazine body setup: letter spacing −5…10% and glyph scaling 97…103% absorb the rest.
    let full = narrow_worst(ParaAttrs {
        letter_space_min: Some(-0.05),
        letter_space_max: Some(0.10),
        glyph_scale_min: Some(0.97),
        glyph_scale_max: Some(1.03),
        ..Default::default()
    });
    assert!(full < 2.0, "loose line ratio {full}");
}

#[test]
fn glyph_scaling_and_letter_spacing_are_applied() {
    let para = ParaAttrs {
        align: Some(Align::LeftJustified),
        hyphenate: Some(false),
        letter_space_min: Some(-0.05),
        letter_space_max: Some(0.2),
        glyph_scale_min: Some(0.95),
        glyph_scale_max: Some(1.05),
        ..Default::default()
    };
    let text = CORPUS.join(" ");
    let (d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 150.0, 20000.0), para.clone());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let mut scaled = false;
    let mut sum = 0.0;
    for l in &lines[..lines.len() - 1] {
        assert!((l.end_x - l.x1).abs() < 0.6, "justified line ends at {} not {}", l.end_x, l.x1);
        sum += l.spacing;
        let k = 12.0 / l.glyphs[0].face.upem;
        scaled |= l.glyphs.iter().any(|g| g.visible && (g.sx / k - 1.0).abs() > 1e-3);
    }
    assert!(scaled, "some line uses glyph scaling");
    // Word spaces stay closer to their desired width than with word spacing alone.
    let plain = ParaAttrs { align: Some(Align::LeftJustified), hyphenate: Some(false), ..Default::default() };
    let (d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 150.0, 20000.0), plain);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let pl = all_lines(&cs);
    let plain_avg = pl[..pl.len() - 1].iter().map(|l| l.spacing).sum::<f64>() / (pl.len() - 1) as f64;
    let avg = sum / (lines.len() - 1) as f64;
    assert!(avg < plain_avg - 0.1, "with tiers {avg:.3}, words only {plain_avg:.3}");
    // Desired values apply to every line, including ragged text.
    let wide = |ls: f64| {
        let (d, sid, _) =
            doc_with("Hello world", Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs { letter_space_desired: Some(ls), ..Default::default() });
        compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].end_x
    };
    assert!(wide(0.5) > wide(0.0) + 10.0 * 0.5 * 2.0);
}

/// Width of `text` set at 48 pt with `kerning`, and the advance of each visible glyph.
fn set_with_kerning(text: &str, kerning: designcraft_doc::Kerning) -> (f64, Vec<(char, f64)>) {
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 2000.0, 200.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
        f.over.size = Some(48.0);
        f.over.kerning = Some(kerning);
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let advs = l.glyphs.iter().filter(|g| g.visible).map(|g| (text[g.byte..].chars().next().unwrap_or(' '), g.adv)).collect();
    (l.end_x - l.x0, advs)
}

#[test]
fn roman_only_kerning_keeps_the_fonts_pairs_for_roman_text() {
    use designcraft_doc::Kerning;
    // With no CJK character in the run, "Metrics - Roman Only" sets exactly what "Metrics" sets.
    for text in ["AV", "To", "Wa"] {
        let (metrics, _) = set_with_kerning(text, Kerning::Metrics);
        let (roman_only, _) = set_with_kerning(text, Kerning::MetricsRomanOnly);
        assert!((metrics - roman_only).abs() < 1e-9, "{text}: {metrics} vs {roman_only}");
    }
}

#[test]
fn roman_only_kerning_splits_a_run_at_cjk_characters_only() {
    use crate::shape::{is_cjk_char, kerning_runs};
    // Ideographs, kana, Hangul, full-width and half-width forms and U+203B are CJK.
    for c in ['日', 'あ', 'カ', '한', '，', 'Ａ', 'ｱ', '\u{203B}', '\u{20000}'] {
        assert!(is_cjk_char(c), "{c:?}");
    }
    // So are the kana of the supplementary plane (hentaigana, the small kana extension).
    for c in ['\u{1AFF0}', '\u{1B000}', '\u{1B001}', '\u{1B100}', '\u{1B150}'] {
        assert!(is_cjk_char(c), "{c:?}");
    }
    // Letters of other scripts that sit inside the old U+2E80..U+D7FF range are not.
    for c in ['A', 'é', 'Ж', '\u{A640}', '\u{A500}', '\u{A840}', '\u{A4D0}', '\u{A722}', '\u{A7B0}'] {
        assert!(!is_cjk_char(c), "{c:?}");
    }
    let src = "AB日本CD";
    let runs = kerning_runs(src, 0..src.len(), true);
    assert_eq!(runs, vec![(0..2, false), (2..8, true), (8..10, false)]);
    // Off, the whole run is one non-CJK part.
    assert_eq!(kerning_runs(src, 0..src.len(), false), vec![(0..src.len(), false)]);
}

#[test]
fn roman_only_kerning_keeps_a_variation_selector_with_its_ideograph() {
    use crate::shape::kerning_runs;
    // U+845B U+E0100 is one ideographic variation sequence; U+20DD (combining enclosing circle)
    // after a Latin letter stays with it.
    let src = "A\u{845B}\u{E0100}B";
    let runs = kerning_runs(src, 0..src.len(), true);
    assert_eq!(runs.len(), 3, "{runs:?}");
    assert_eq!(&src[runs[1].0.clone()], "\u{845B}\u{E0100}");
    assert!(runs[1].1 && !runs[0].1 && !runs[2].1);
    let src = "A\u{20DD}日";
    let runs = kerning_runs(src, 0..src.len(), true);
    assert_eq!(&src[runs[0].0.clone()], "A\u{20DD}");
    // A spacing mark (U+093E, a vowel sign) too, also where vertical text splits off its upright part.
    let src = "日\u{093E}A";
    let runs = kerning_runs(src, 0..src.len(), true);
    assert_eq!(&src[runs[0].0.clone()], "日\u{093E}", "{runs:?}");
    let upright = crate::shape::upright_runs(None, src, true, false);
    assert_eq!((&src[upright[0].0.clone()], upright[0].1), ("日\u{093E}", true), "{upright:?}");
}

/// A spacing mark the text's font lacks is drawn from a fallback font, so it is shaped apart from
/// its base. In vertical text it still stands as its base does: upright after an ideograph, turned
/// after a roman letter. It was turned after both (noted in review).
#[test]
fn a_mark_from_a_fallback_font_stands_as_its_base_in_vertical_text() {
    const BASE: &str = "DC Test Base Without Mark";
    const MARK: &str = "DC Test Mark Alone";
    let db = designcraft_fonts::FontDb::global();
    db.add_font(designcraft_fonts::testing::font_mapping(BASE, &[('日', 'X'), ('A', 'A')]).unwrap());
    db.add_font(designcraft_fonts::testing::font_mapping(MARK, &[('\u{093E}', 'o')]).unwrap());
    let mark = |text: &str| {
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 200.0, 400.0), ParaAttrs::default());
        d.settings.glyph_fallback = true;
        d.story_mut(sid).unwrap().vertical = true;
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(BASE.into()));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let at = text.find('\u{093E}').unwrap();
        let g = all_lines(&cs)[0].glyphs.iter().find(|g| g.byte == at).cloned().expect("the mark is a glyph of its own");
        // Drawn by a font that has it: the one added here, or one of the system's.
        assert!(g.face.family != BASE && g.gid != 0, "{text:?}: {} {}", g.face.family, g.gid);
        g.upright
    };
    assert!(mark("日\u{093E}日"));
    assert!(!mark("A\u{093E}A"));
}

/// A mark with no base before it (at the start of the text, after a break or a tab) stands as its
/// own character does: U+302E, a Hangul tone mark, is upright. With a base it stands as that base,
/// also through a mark between them that another font draws.
#[test]
fn a_mark_with_no_base_keeps_its_own_orientation_in_vertical_text() {
    const BASE: &str = "DC Test Base Before Tone Mark";
    let db = designcraft_fonts::FontDb::global();
    db.add_font(designcraft_fonts::testing::font_mapping(BASE, &[('日', 'X'), ('A', 'A'), ('\u{302E}', 'o')]).unwrap());
    db.add_font(designcraft_fonts::testing::font_mapping("DC Test Vowel Sign Alone", &[('\u{093E}', 'o')]).unwrap());
    let marks = |text: &str, vertical: bool| {
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 200.0, 400.0), ParaAttrs::default());
        d.settings.glyph_fallback = true;
        d.story_mut(sid).unwrap().vertical = vertical;
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(BASE.into()));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let glyphs = all_lines(&cs).into_iter().flat_map(|l| l.glyphs.iter());
        glyphs.filter(|g| text.get(g.byte..).is_some_and(|t| t.starts_with(['\u{302E}', '\u{093E}']))).map(|g| g.upright).collect::<Vec<_>>()
    };
    for text in ["\u{302E}日", "A\n\u{302E}", "A\t\u{302E}", "A\u{2028}\u{302E}"] {
        assert_eq!(marks(text, true), [true], "{text:?}");
        assert_eq!(marks(text, false), [false], "{text:?}");
    }
    // How many glyphs these are depends on the font that draws the vowel sign: one, or more with a
    // dotted circle beside it. The tone mark may be a glyph of its base's cluster.
    for (text, upright) in [("日\u{302E}\u{093E}", true), ("A\u{302E}\u{093E}", false)] {
        let got = marks(text, true);
        assert!(!got.is_empty() && got.iter().all(|u| *u == upright), "{text:?}: {got:?}");
    }
}

/// A generated label (here the File Name variable) with a mark drawn from a fallback font: the mark
/// stands as its base in the label does.
#[test]
fn a_fallback_mark_in_a_generated_label_stands_as_its_base_in_vertical_text() {
    const BASE: &str = "DC Test Base Of Label Mark";
    let db = designcraft_fonts::FontDb::global();
    db.add_font(designcraft_fonts::testing::font_mapping(BASE, &[('日', 'X'), ('A', 'A')]).unwrap());
    db.add_font(designcraft_fonts::testing::font_mapping("DC Test Label Mark Alone", &[('\u{093E}', 'o')]).unwrap());
    let mark = |title: &str| {
        let mut d = Document::new(&NewDocument { title: title.into(), ..Default::default() });
        d.settings.glyph_fallback = true;
        let lid = d.default_layer();
        let var = designcraft_doc::vars::var_char(d.variable("File Name").unwrap()).unwrap().to_string();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 200.0, 400.0), lid, &var, ParaFormat::default()).unwrap();
        d.story_mut(sid).unwrap().vertical = true;
        d.story_mut(sid).unwrap().format_chars(0..var.len(), |f| f.over.font_family = Some(BASE.into()));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let g = all_lines(&cs)[0].glyphs.iter().find(|g| g.generated_text.as_deref() == Some("\u{093E}")).cloned();
        g.expect("the mark is a glyph of its own").upright
    };
    assert!(mark("日\u{093E}"));
    assert!(!mark("A\u{093E}"));
}

/// A font that kerns 日本 as Source Sans 3 kerns AV (日 is drawn as A and 本 as V): what a CJK
/// font with pairs of its own does. Added to the global database once.
fn kerned_cjk_test_font() -> &'static str {
    const FAMILY: &str = "DC Test Kerned CJK";
    static ADDED: std::sync::Once = std::sync::Once::new();
    ADDED.call_once(|| {
        let font = designcraft_fonts::testing::font_mapping(FAMILY, &[('日', 'A'), ('本', 'V'), ('A', 'A'), ('V', 'V')]).unwrap();
        designcraft_fonts::FontDb::global().add_font(font);
    });
    FAMILY
}

#[test]
fn roman_only_kerning_leaves_the_fonts_cjk_pairs_out() {
    use designcraft_doc::Kerning;
    let family = kerned_cjk_test_font();
    let width = |text: &str, kerning: Kerning| {
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 2000.0, 200.0), ParaAttrs::default());
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
            f.over.font_family = Some(family.into());
            f.over.size = Some(48.0);
            f.over.kerning = Some(kerning);
        });
        let l = &compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0];
        l.end_x - l.x0
    };
    let (metrics, none, roman_only) = (|t| width(t, Kerning::Metrics), |t| width(t, Kerning::None), |t| width(t, Kerning::MetricsRomanOnly));
    // The font kerns the CJK pair and Metrics takes it; Roman Only sets it as unkerned text.
    assert!(metrics("日本") < none("日本") - 0.5, "{} vs {}", metrics("日本"), none("日本"));
    assert!((roman_only("日本") - none("日本")).abs() < 1e-9, "{} vs {}", roman_only("日本"), none("日本"));
    // Beside it, the roman pair is kerned as Metrics kerns it, and nothing else closes up.
    let closed = none("AV日本") - roman_only("AV日本");
    assert!((closed - (none("AV") - metrics("AV"))).abs() < 1e-9, "closed up by {closed}");
}

/// Roman Only shapes a CJK bracket apart from the right-to-left text around it, so the bracket is
/// mirrored afterwards. With a combining mark on it, it was not (noted in review).
#[test]
fn roman_only_kerning_mirrors_a_bracket_under_a_mark_as_metrics_does() {
    use designcraft_doc::Kerning;
    const FAMILY: &str = "DC Test Mirrored";
    // Source Sans 3 glyphs under the characters of the test: a Hebrew letter, the full-width and
    // the half-width brackets, a combining acute and an ideograph.
    let glyphs = [('א', 'N'), ('（', '('), ('）', ')'), ('(', '('), (')', ')'), ('\u{301}', '\u{301}'), ('日', 'X')];
    designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_mapping(FAMILY, &glyphs).unwrap());
    let set = |text: &str, kerning: Kerning| {
        let para = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), ..Default::default() };
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 2000.0, 200.0), para);
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
            f.over.font_family = Some(FAMILY.into());
            f.over.kerning = Some(kerning);
        });
        let mut gids: Vec<u32> = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.iter().map(|g| g.gid).collect();
        gids.sort_unstable();
        gids
    };
    // A CJK bracket is a part of its own; a half-width one is, after a CJK character.
    for text in ["א）\u{301}", "א日)\u{301}", "א）"] {
        assert_eq!(set(text, Kerning::MetricsRomanOnly), set(text, Kerning::Metrics), "{text:?}");
    }
}

#[test]
fn optical_kerning_closes_open_pairs_and_stems_a_little() {
    use designcraft_doc::Kerning;
    // `AV` and `To` set tighter than unkerned, as in InDesign.
    for pair in ["AV", "To", "r."] {
        let (none, _) = set_with_kerning(pair, Kerning::None);
        let (optical, _) = set_with_kerning(pair, Kerning::Optical);
        assert!(optical < none - 0.5, "{pair}: optical {optical:.2} vs none {none:.2}");
    }
    // Straight stems close up a little (InDesign: about 1/100 em for `nn`), never much.
    let (none, _) = set_with_kerning("nn", Kerning::None);
    let (optical, _) = set_with_kerning("nn", Kerning::Optical);
    assert!(optical < none && none - optical < 48.0 * 0.03, "nn: optical {optical:.2} vs none {none:.2}");
    // Optical is measured, not the font's pairs: `HH` has no kern pair, so Metrics leaves it,
    // while Optical closes it up a little.
    let (metrics, _) = set_with_kerning("HH", Kerning::Metrics);
    let (optical, _) = set_with_kerning("HH", Kerning::Optical);
    assert!(optical < metrics - 0.1, "HH: optical {optical:.2} vs metrics {metrics:.2}");
}

#[test]
fn optical_kerning_is_bounded_and_skips_spaces() {
    use designcraft_doc::Kerning;
    let text = "Sphinx of black quartz, judge my vow. 1997 “Park” AWAY";
    let (_, none) = set_with_kerning(text, Kerning::None);
    let (_, optical) = set_with_kerning(text, Kerning::Optical);
    assert_eq!(none.len(), optical.len());
    for ((c, a), (_, b)) in none.iter().zip(&optical) {
        let em = (b - a) / 48.0;
        assert!((-0.145 - 1e-6..=0.024 + 1e-6).contains(&em), "{c:?}: {em:.3} em");
        if c.is_whitespace() {
            assert!((a - b).abs() < 1e-9, "space before a word keeps its width");
        }
    }
    // The glyph before a space is not kerned against it either.
    let (_, none) = set_with_kerning("r ", Kerning::None);
    let (_, optical) = set_with_kerning("r ", Kerning::Optical);
    assert!((none[0].1 - optical[0].1).abs() < 1e-9);
}

#[test]
fn optical_kerning_leaves_dash_pairs_alone() {
    use designcraft_doc::Kerning;
    // Two bars end to end have a near-zero ink gap; pulling them towards the stem gap would
    // break `--` and the double em dash `——` that Chinese sets as one continuous rule.
    for text in ["--", "\u{2014}\u{2014}", "a--b", "\u{2013}\u{2013}"] {
        let (none_w, none) = set_with_kerning(text, Kerning::None);
        let (optical_w, optical) = set_with_kerning(text, Kerning::Optical);
        assert!((none_w - optical_w).abs() < 1e-9, "{text:?}: optical {optical_w:.3} vs none {none_w:.3}");
        for ((c, a), (_, b)) in none.iter().zip(&optical) {
            assert!((a - b).abs() < 1e-9, "{text:?} {c:?}: {a:.3} vs {b:.3}");
        }
    }
}

#[test]
fn hyphen_limit_is_a_hard_constraint() {
    let text = CORPUS.join(" ");
    for limit in [1u32, 2] {
        let para = ParaAttrs { align: Some(Align::LeftJustified), hyph_limit: Some(limit), hyph_weight: Some(0.0), ..Default::default() };
        let (d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 130.0, 100_000.0), para);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let mut run = 0;
        let mut any = false;
        for l in all_lines(&cs) {
            run = if l.hyphenated { run + 1 } else { 0 };
            any |= l.hyphenated;
            assert!(run <= limit, "{run} consecutive hyphens with limit {limit}");
        }
        assert!(any);
    }
}

/// Each paragraph's own text decides, not the story's: a Korean document's English paragraphs
/// still hyphenate, and a mostly-English story's Korean paragraphs still do not (noted in review
/// of #1688).
#[test]
fn hyphenation_follows_each_paragraph_not_the_story() {
    let rect = Rect::new(0.0, 0.0, 90.0, 100_000.0);
    let para = ParaAttrs { align: Some(Align::LeftJustified), hyphenate: Some(true), ..Default::default() };
    // 이번 통지문은 아래와 같습니다 / an English paragraph that wants hyphenation
    let korean = "\u{C774}\u{BC88} \u{D1B5}\u{C9C0}\u{BB38}\u{C740} \u{C544}\u{B798}\u{C640} \u{AC19}\u{C2B5}\u{B2C8}\u{B2E4}";
    let english = "This notice about hyphenation and composition continues for a while in English";
    let hyphens = |text: &str| {
        let (d, sid, _) = doc_with(text, rect, para.clone());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        // Which paragraph each hyphenated line belongs to: the Korean one is first.
        lines.iter().filter(|l| l.hyphenated).count()
    };
    // The English paragraph in a Korean document still hyphenates: the story is mostly Hangul,
    // but that paragraph is not.
    let mixed = format!("{korean}\n{english}");
    assert!(hyphens(&mixed) > 0, "the English paragraph of a Korean document still hyphenates");
    // And the Korean paragraph alone invents none.
    assert_eq!(hyphens(korean), 0, "a Korean paragraph invents no hyphens");
}

/// The paragraph's *glyphs* decide, not its source text: hidden conditional text is not set, so
/// it does not get a vote. Reading the source let hidden Korean turn hyphenation off for the
/// visible English around it (noted in review of #1688).
#[test]
fn hidden_text_does_not_decide_whether_a_paragraph_hyphenates() {
    let rect = Rect::new(0.0, 0.0, 90.0, 100_000.0);
    let para = ParaAttrs { align: Some(Align::LeftJustified), hyphenate: Some(true), ..Default::default() };
    // 이번 통지문은 아래와 같습니다 — repeated, so the Hangul outweighs the English after it
    // (`mostly_hangul` wants at least as many Hangul characters as ASCII letters).
    let korean = "\u{C774}\u{BC88} \u{D1B5}\u{C9C0}\u{BB38}\u{C740} \u{C544}\u{B798}\u{C640} \u{AC19}\u{C2B5}\u{B2C8}\u{B2E4} ".repeat(6);
    let english = "This notice about hyphenation and composition continues for a while in English";
    let text = format!("{korean}{english}");

    let hyphens = |hide: bool| {
        let (mut d, sid, _) = doc_with(&text, rect, para.clone());
        d.conditions.push(designcraft_doc::Condition { name: "Draft".into(), color: [255, 0, 0], visible: !hide });
        let story = d.story_mut(sid).expect("the story is there");
        let chars = designcraft_doc::CharAttrs { conditions: Some(vec!["Draft".into()]), ..Default::default() };
        story.chars = vec![
            designcraft_doc::CharRun { len: korean.len(), format: designcraft_doc::CharFormat { over: chars, ..Default::default() } },
            designcraft_doc::CharRun { len: english.len(), format: designcraft_doc::CharFormat::default() },
        ];
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().filter(|l| l.hyphenated).count()
    };

    // Shown, the Hangul outweighs the English and the paragraph is not hyphenated.
    assert_eq!(hyphens(false), 0, "a visibly Korean paragraph invents no hyphens");
    // Hidden, the only text set is English, and it hyphenates like any English paragraph.
    assert!(hyphens(true) > 0, "hidden Korean does not turn hyphenation off for the visible English");
}

/// `split_drop_cap` takes the drop cap's glyphs out of the vector, so classifying the paragraph
/// after it ran lost that character's vote: with the Hangul and Latin counts level, dropping one
/// Hangul character made the paragraph read as Latin and its English words took automatic hyphens
/// (noted in review). The classification is made before the split.
#[test]
fn a_drop_cap_still_counts_when_a_paragraph_is_judged_korean() {
    let rect = Rect::new(0.0, 0.0, 90.0, 100_000.0);
    // English long enough that it really does hyphenate in a 90 pt column -- the run
    // `hidden_text_does_not_decide_whether_a_paragraph_hyphenates` uses for the same reason. A
    // short run leaves no hyphens whichever way the paragraph is classified, so the test would
    // pass without testing anything (measured: it did).
    let english = "This notice about hyphenation and composition continues for a while in English";
    let letters = english.chars().filter(char::is_ascii_alphabetic).count();
    // One Hangul syllable per Latin letter, so the counts are level -- which `hangul >= latin`
    // calls Korean, and one character either way decides it.
    let korean: String = "\u{AC00}\u{B098}\u{B2E4}\u{B77C}\u{B9C8}".chars().cycle().take(letters).collect();
    assert_eq!(korean.chars().count(), letters, "the two counts are level at {letters}");
    let text = format!("{korean} {english}");

    let hyphens = |para: ParaAttrs| {
        let (d, sid, _) = doc_with(&text, rect, para);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().filter(|l| l.hyphenated).count()
    };
    let base = ParaAttrs { align: Some(Align::LeftJustified), hyphenate: Some(true), ..Default::default() };

    // Level counts read as Korean, so nothing hyphenates.
    assert_eq!(hyphens(base.clone()), 0, "level counts read as Korean");
    // The paragraph opens on a Hangul character, so that character is the drop cap. It is still
    // set, just larger, so the answer must not change.
    let with_cap = ParaAttrs { drop_cap_lines: Some(2), drop_cap_chars: Some(1), ..base.clone() };
    assert_eq!(hyphens(with_cap), 0, "a drop cap does not turn the paragraph Latin");

    // And the fixture really is poised on the boundary: one Latin letter more and the English
    // hyphenates, so the assertions above are not passing for want of any hyphen at all.
    let tipped = format!("{korean} {english}x");
    let (d, sid, _) = doc_with(&tipped, rect, base);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(all_lines(&cs).iter().any(|l| l.hyphenated), "one more Latin letter tips it and hyphens appear");
}

/// A Korean notice leaves its paragraphs at the default English language, so English
/// hyphenation broke the Latin words Korean particles attach to and the addresses such a document
/// is full of: `New-` / `s와`, `library.exam-` / `ple.kr` (#1688). The lines may now be looser --
/// that is the cost of not hyphenating, and what #1691 is about -- but no hyphen is invented
/// inside those tokens.
#[test]
fn korean_text_and_addresses_are_not_hyphenated() {
    // Narrow enough that every line has to break somewhere.
    let rect = Rect::new(0.0, 0.0, 90.0, 100_000.0);
    let para = ParaAttrs { align: Some(Align::LeftJustified), hyphenate: Some(true), ..Default::default() };
    let hyphens_in = |text: &str| {
        let (d, sid, _) = doc_with(text, rect, para.clone());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().filter(|l| l.hyphenated).count()
    };

    // 이번 통지문은 News와 관련된 library.example.kr 주소를 포함합니다
    let korean = "\u{C774}\u{BC88} \u{D1B5}\u{C9C0}\u{BB38}\u{C740} News\u{C640} \u{AD00}\u{B828}\u{B41C} library.example.kr \u{C8FC}\u{C18C}\u{B97C} \u{D3EC}\u{D568}\u{D569}\u{B2C8}\u{B2E4}";
    assert_eq!(hyphens_in(korean), 0, "a Korean paragraph invents no hyphens");

    // An English paragraph holding the same address: the prose still hyphenates, the address does
    // not, so the protection is about the token and not about turning hyphenation off.
    let english = "This notice about hyphenation and composition mentions library.example.kr somewhere inside a long sentence";
    assert!(hyphens_in(english) > 0, "English prose is still hyphenated");
    let (d, sid, _) = doc_with(english, rect, para.clone());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    for l in all_lines(&cs).iter().filter(|l| l.hyphenated) {
        let upto = &english[..l.range.end.min(english.len())];
        let token = upto.rsplit(char::is_whitespace).next().unwrap_or("");
        assert!(!"library.example.kr".starts_with(token) || token.is_empty(), "a hyphen was invented inside the address: {token:?}");
    }
}

/// Where each glyph of `text` sits when the whole string is shaped at once with `features`, in points:
/// the pen position and the glyph's own offset.
fn whole_string_positions_with(g: &PlacedGlyph, text: &str, features: &[designcraft_fonts::Feature]) -> Vec<f64> {
    let shaped = designcraft_fonts::shape(g.face.get(), text, features, |c| c);
    let mut x = 0.0;
    shaped
        .iter()
        .map(|s| {
            let at = x + f64::from(s.x_offset) * g.sx;
            x += f64::from(s.x_advance) * g.sx;
            at
        })
        .collect()
}

fn whole_string_positions(g: &PlacedGlyph, text: &str) -> Vec<f64> {
    whole_string_positions_with(g, text, &[])
}

#[test]
fn a_word_is_kerned_against_the_space_before_it() {
    // The bundled serif kerns a space against T, V, W and Y (-20, -30, -30, -30 units): shaping
    // word by word left out the pair of the space and the letter after it.
    for text in ["ab T", "ab V", "ab W", "ab Y", "a Tab Vow Yes"] {
        let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 400.0, 100.0), ParaAttrs::default());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let line = &cs.frames[0].lines[0];
        let glyphs: Vec<&PlacedGlyph> = line.glyphs.iter().filter(|g| g.len > 0).collect();
        let expected = whole_string_positions(glyphs[0], text);
        assert_eq!(glyphs.len(), expected.len(), "{text:?}");
        for (g, e) in glyphs.iter().zip(&expected) {
            assert!((g.x - e).abs() < 1e-6, "{text:?}: glyph at byte {} is at {} where the whole string puts it at {e}", g.byte, g.x);
        }
    }
}

#[test]
fn space_kerning_does_not_count_a_features_own_advance_change_twice() {
    // Inter's `cpsp` (capital spacing) widens a capital by 32 units and moves it by 16 without
    // changing its glyph: the word shaped alone and the space and capital shaped as a pair both
    // carry that, and the pair's kerning is what the pair adds to the glyphs shaped alone.
    let text = "ab Tx Ay";
    let cpsp = designcraft_fonts::feature("cpsp").unwrap();
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 400.0, 100.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
        f.over.font_family = Some("Inter".into());
        f.over.otf_features = Some(vec!["cpsp".into()]);
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let glyphs: Vec<&PlacedGlyph> = cs.frames[0].lines[0].glyphs.iter().filter(|g| g.len > 0).collect();
    let expected = whole_string_positions_with(glyphs[0], text, &[cpsp]);
    assert_eq!(glyphs.len(), expected.len());
    for (g, e) in glyphs.iter().zip(&expected) {
        assert!((g.x - e).abs() < 1e-6, "glyph at byte {} is at {} where the whole string puts it at {e}", g.byte, g.x);
    }
}

#[test]
fn hyphenation_zone_limits_ragged_hyphens() {
    let text = CORPUS.join(" ");
    let count = |zone: f64, composer: designcraft_doc::Composer| {
        let para =
            ParaAttrs { align: Some(Align::Left), hyph_zone: Some(zone), composer: Some(composer), hyph_weight: Some(0.0), ..Default::default() };
        let (d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 110.0, 100_000.0), para);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().filter(|l| l.hyphenated).count()
    };
    // Single-line Composer: a huge zone leaves only words that start a line (no space to break
    // at) hyphenable.
    let c = designcraft_doc::Composer::SingleLine;
    let (free, zoned, huge) = (count(0.0, c), count(36.0, c), count(1000.0, c));
    assert!(free > 0 && zoned <= free && huge * 4 <= free, "{c:?}: {free} {zoned} {huge}");
    // The zone is the Single-line Composer's only (InDesign): the Paragraph Composer hyphenates
    // the same whatever it is.
    let c = designcraft_doc::Composer::Paragraph;
    let (free, zoned, huge) = (count(0.0, c), count(36.0, c), count(1000.0, c));
    assert!(free > 0 && zoned == free && huge == free, "{c:?}: {free} {zoned} {huge}");
}

#[test]
fn hyphenate_across_column_off_ends_no_column_with_a_hyphen() {
    let text = CORPUS.join(" ");
    // Column-end lines that are hyphenated, over frame heights that end the first column at each
    // line in turn.
    let ends = |across: bool, composer: designcraft_doc::Composer| {
        let mut ends = 0;
        let mut lines = 0;
        for h in (30..400).step_by(3) {
            let para = ParaAttrs {
                align: Some(Align::Left),
                hyph_weight: Some(0.0),
                hyph_across_column: Some(across),
                composer: Some(composer),
                ..Default::default()
            };
            let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 240.0, h as f64), para);
            d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            let col0: Vec<&Line> = all_lines(&cs).into_iter().filter(|l| l.column == 0).collect();
            ends += usize::from(col0.last().is_some_and(|l| l.hyphenated));
            lines += col0.len();
            // The frame's last line too, when the text goes on (overset).
            let last = all_lines(&cs).into_iter().last();
            ends += usize::from(cs.is_overset() && last.is_some_and(|l| l.hyphenated && !l.last_in_para));
        }
        (ends, lines)
    };
    for c in [designcraft_doc::Composer::Paragraph, designcraft_doc::Composer::SingleLine] {
        let (on, lines_on) = ends(true, c);
        let (off, lines_off) = ends(false, c);
        // With it on, columns do end in hyphens here; with it off, none does, and the columns
        // still fill.
        assert!(on > 3, "{c:?}: {on}");
        assert_eq!(off, 0, "{c:?}");
        assert!(lines_off * 10 >= lines_on * 9, "{c:?}: {lines_off} {lines_on}");
    }
}

#[test]
fn hyphenate_across_column_off_keeps_nested_line_styles_on_their_lines() {
    // The first line in a character style of another colour (the same widths): when its hyphen is
    // left out at a column end, the style still covers exactly the first line as set.
    let text = CORPUS.join(" ");
    let compose = |w: f64, h: f64, across: bool| {
        let para = ParaAttrs {
            align: Some(Align::Left),
            hyph_weight: Some(0.0),
            hyph_across_column: Some(across),
            nested_line_styles: Some(vec![designcraft_doc::NestedLineStyle { style: "Lead".into(), lines: 1 }]),
            ..Default::default()
        };
        let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, w, h), para);
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
        let chars = designcraft_doc::CharAttrs { fill: Some("[Registration]".into()), ..Default::default() };
        std::sync::Arc::make_mut(&mut d.styles).character.push(designcraft_doc::CharacterStyle {
            name: "Lead".into(),
            based_on: None,
            chars,
            shortcut: String::new(),
        });
        compose_story(&d, sid, &ComposeOptions::default())
    };
    let mut checked = 0;
    for w in (160..320).step_by(10) {
        for h in (12..40).step_by(2) {
            // Where, with the setting on, a hyphenated first line ends column 1.
            let on = compose(w as f64, h as f64, true);
            let lines = all_lines(&on);
            if !(lines.iter().filter(|l| l.column == 0).count() == 1 && lines[0].hyphenated) {
                continue;
            }
            let cs = compose(w as f64, h as f64, false);
            let lines = all_lines(&cs);
            assert!(!lines[0].hyphenated, "{w}×{h}");
            let lead = |l: &Line| {
                l.glyphs.iter().filter(|g| g.len > 0 && g.visible).map(|g| cs.styles[g.style as usize].fill == "[Registration]").collect::<Vec<_>>()
            };
            assert!(lead(lines[0]).iter().all(|&r| r), "{w}×{h}: first line");
            assert!(lead(lines[1]).iter().all(|&r| !r), "{w}×{h}: second line");
            checked += 1;
        }
    }
    assert!(checked > 3, "{checked}");
}

#[test]
fn discretionary_hyphen_breaks_with_both_composers_and_hyphenation_settings() {
    let text = "Wir möchten uns ganz besonders herzlich bei folgenden Personen bedanken, die auf unterschied\u{ad}lichste Weise zur Entstehung dieses Lehrbuches beigetragen haben:";
    let soft_end = text.find('\u{ad}').unwrap() + '\u{ad}'.len_utf8();
    for composer in [Composer::SingleLine, Composer::Paragraph] {
        for hyphenate in [false, true] {
            let para = ParaAttrs { composer: Some(composer), hyphenate: Some(hyphenate), ..Default::default() };
            let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 430.0, 1000.0), para);
            d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.size = Some(9.5));
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            let first = all_lines(&cs)[0];
            assert_eq!(first.range.end, soft_end, "{composer:?}, hyphenate={hyphenate}: {:?}", &text[first.range.clone()]);
            assert!(first.hyphenated);
            let hyphen = first.glyphs.last().unwrap();
            assert!(hyphen.visible && hyphen.len == 0 && hyphen.adv > 0.0);
        }
    }
}

#[test]
fn discretionary_hyphen_before_cjk_single_line() {
    discretionary_hyphen_before_cjk(Composer::SingleLine);
}

#[test]
fn discretionary_hyphen_before_cjk_paragraph() {
    discretionary_hyphen_before_cjk(Composer::Paragraph);
}

fn discretionary_hyphen_before_cjk(composer: Composer) {
    let text = "abc\u{ad}\u{65e5}\u{672c}\u{8a9e}\u{65e5}\u{672c}\u{8a9e}";
    let soft_end = text.find('\u{ad}').unwrap() + '\u{ad}'.len_utf8();
    for hyphenate in [false, true] {
        let para = ParaAttrs { composer: Some(composer), hyphenate: Some(hyphenate), ..Default::default() };
        let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 24.0, 1000.0), para);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let first = all_lines(&cs)[0];
        assert_eq!(first.range.end, soft_end, "{composer:?}, hyphenate={hyphenate}: {:?}", &text[first.range.clone()]);
        assert!(first.hyphenated, "{composer:?}, hyphenate={hyphenate}");
        let hyphen = first.glyphs.last().unwrap();
        assert!(hyphen.visible && hyphen.len == 0 && hyphen.adv > 0.0);
    }
}

#[test]
fn discretionary_hyphen_is_invisible_and_zero_width_when_unbroken() {
    for composer in [Composer::SingleLine, Composer::Paragraph] {
        let mut widths = Vec::new();
        for text in ["unterschiedlichste", "unterschied\u{ad}lichste"] {
            let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 1000.0, 100.0), ParaAttrs { composer: Some(composer), ..Default::default() });
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            let lines = all_lines(&cs);
            assert_eq!(lines.len(), 1);
            assert!(!lines[0].hyphenated);
            if let Some(soft) = text.find('\u{ad}') {
                let glyph = lines[0].glyphs.iter().find(|g| g.byte == soft).unwrap();
                assert!(!glyph.visible && glyph.adv == 0.0);
            }
            widths.push(lines[0].end_x);
        }
        assert!((widths[0] - widths[1]).abs() < 1e-6, "{composer:?}: {widths:?}");
    }
}

#[test]
fn discretionary_hyphen_replaces_automatic_points() {
    let text = "aaaa bbbb cccc extraordi\u{AD}narily dddd eeee";
    let soft = text.find('\u{AD}').unwrap();
    for composer in [Composer::SingleLine, Composer::Paragraph] {
        let mut discretionary_breaks = 0;
        let mut automatic_breaks = 0;
        for width in (90..181).step_by(10) {
            for discretionary in [false, true] {
                let source = if discretionary { text.to_string() } else { text.replace('\u{AD}', "") };
                let para = ParaAttrs { composer: Some(composer), hyphenate: Some(true), align: Some(Align::Left), ..Default::default() };
                let (d, sid, _) = doc_with(&source, Rect::new(0.0, 0.0, f64::from(width), 1000.0), para);
                let cs = compose_story(&d, sid, &ComposeOptions::default());
                for l in all_lines(&cs).into_iter().filter(|l| l.hyphenated) {
                    if discretionary {
                        assert_eq!(l.range.end, soft + '\u{AD}'.len_utf8(), "{composer:?}: {:?}", &source[l.range.clone()]);
                        discretionary_breaks += 1;
                    } else {
                        automatic_breaks += 1;
                    }
                }
            }
        }
        assert!(discretionary_breaks > 0, "{composer:?}: discretionary breaks exercised");
        assert!(automatic_breaks > 0, "{composer:?}: pattern breaks exercised without U+00AD");
    }
}

#[test]
fn hyphenation_skips_a_no_break_word_at_the_start() {
    // Used to index before the first glyph and panic.
    let text = "Extraordinarily long words wrap in a narrow column";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 60.0, 1000.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..15, |f| f.over.no_break = Some(true));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    // The no-break word stays whole on the first line.
    let first = all_lines(&cs)[0];
    assert!(!first.hyphenated && first.range.end >= 15, "{:?}", &text[first.range.clone()]);
}

/// Natural advance of each glyph of `text` by byte, and a frame width that puts the first three
/// words on a justified line with one word space of extra to share.
fn three_word_measure(text: &str) -> (std::collections::HashMap<usize, f64>, f64) {
    let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 1000.0, 100.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = all_lines(&cs)[0];
    let adv = line.glyphs.iter().map(|g| (g.byte, g.adv)).collect::<std::collections::HashMap<_, _>>();
    let third_end = text.find(" dddd").unwrap();
    let gap = line.glyphs.iter().find(|g| g.byte == third_end).unwrap();
    (adv, gap.x - line.x0 + gap.adv + 2.0 * line.x0)
}

fn justified_first_line(text: &str, width: f64, no_break: Option<std::ops::Range<usize>>) -> Line {
    let para = ParaAttrs { align: Some(Align::LeftJustified), word_space_max: Some(4.0), ..Default::default() };
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, width, 1000.0), para);
    if let Some(run) = no_break {
        d.story_mut(sid).unwrap().format_chars(run, |f| f.over.no_break = Some(true));
    }
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = all_lines(&cs)[0].clone();
    assert!((line.end_x - line.x1).abs() < 0.1, "line ends at {} not {}", line.end_x, line.x1);
    line
}

#[test]
fn no_break_spaces_stretch_on_justified_lines() {
    let text = "aaaa bbbb cccc dddd eeee ffff gggg hhhh";
    let (natural, width) = three_word_measure(text);
    // The run holds one of the line's two spaces, then both.
    for run in [0..9, 0..14] {
        let line = justified_first_line(text, width, Some(run.clone()));
        assert_eq!(text[line.range.clone()].trim_end(), "aaaa bbbb cccc");
        let words = line.glyphs.iter().filter(|g| g.byte < 14);
        let (spaces, letters): (Vec<_>, Vec<_>) = words.partition(|g| text.as_bytes()[g.byte] == b' ');
        assert_eq!(spaces.len(), 2);
        for s in &spaces {
            assert!(s.adv > natural[&s.byte] + 1.0 && (s.adv - spaces[0].adv).abs() < 1e-6, "run {run:?}: space at {} is {}", s.byte, s.adv);
        }
        for g in letters {
            assert!((g.adv - natural[&g.byte]).abs() < 1e-6, "run {run:?}: letter at {} is {}", g.byte, g.adv);
        }
    }
}

#[test]
fn nonbreaking_space_stretches_and_fixed_width_one_does_not() {
    for (nb, stretches) in [('\u{A0}', true), ('\u{202F}', false)] {
        let text = format!("aaaa{nb}bbbb cccc dddd eeee ffff gggg hhhh");
        let (natural, width) = three_word_measure(&text);
        let line = justified_first_line(&text, width, None);
        let nb_glyph = line.glyphs.iter().find(|g| g.byte == 4).unwrap();
        let space = line.glyphs.iter().find(|g| text.as_bytes()[g.byte] == b' ').unwrap();
        assert!(space.adv > natural[&space.byte] + 1.0);
        if stretches {
            assert!((nb_glyph.adv - space.adv).abs() < 1e-6, "{nb:?}: {} vs {}", nb_glyph.adv, space.adv);
        } else {
            assert!((nb_glyph.adv - natural[&4]).abs() < 1e-6, "{nb:?}: {} vs {}", nb_glyph.adv, natural[&4]);
        }
    }
}

#[test]
fn jidori_run_keeps_its_width_on_a_justified_line() {
    fn first_line(text: &str, width: f64, para: ParaAttrs, run: std::ops::Range<usize>) -> Line {
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, width, 1000.0), para);
        d.story_mut(sid).unwrap().format_chars(run, |f| f.over.jidori = Some(6));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs)[0].clone()
    }
    for sp in ['\u{A0}', ' '] {
        let text = format!("aa{sp}aa bbbb cccc dddd eeee ffff gggg hhhh");
        let run = 0..4 + sp.len_utf8();
        let run_width = |l: &Line| l.glyphs.iter().filter(|g| run.contains(&g.byte)).map(|g| g.adv).sum::<f64>();
        let ragged = first_line(&text, 1000.0, ParaAttrs::default(), run.clone());
        let gap = ragged.glyphs.iter().find(|g| g.byte == text.find(" dddd").unwrap()).unwrap();
        let width = gap.x - ragged.x0 + gap.adv + 2.0 * ragged.x0;
        let para = ParaAttrs { align: Some(Align::LeftJustified), word_space_max: Some(4.0), ..Default::default() };
        let line = first_line(&text, width, para, run.clone());
        assert_eq!(text[line.range.clone()].trim_end(), format!("aa{sp}aa bbbb cccc"));
        assert!((line.end_x - line.x1).abs() < 0.1, "{sp:?}: line ends at {} not {}", line.end_x, line.x1);
        assert!((run_width(&line) - run_width(&ragged)).abs() < 1e-6, "{sp:?}: run is {} not {}", run_width(&line), run_width(&ragged));
    }
}

#[test]
fn nonbreaking_space_alone_fills_a_justified_line() {
    let text = "10\u{A0}km 1234";
    let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 1000.0, 100.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let ragged = all_lines(&cs)[0];
    let natural = ragged.glyphs.iter().map(|g| (g.byte, g.adv)).collect::<std::collections::HashMap<_, _>>();
    let m = ragged.glyphs.iter().find(|g| g.byte == 5).unwrap();
    let width = m.x - ragged.x0 + m.adv + 15.0 + 2.0 * ragged.x0;
    let line = justified_first_line(text, width, None);
    assert_eq!(text[line.range.clone()].trim_end(), "10\u{A0}km");
    for g in line.glyphs.iter().filter(|g| g.byte < 6) {
        if g.byte == 2 {
            assert!((g.adv - natural[&2] - 15.0).abs() < 0.1, "U+00A0 is {}", g.adv);
        } else {
            assert!((g.adv - natural[&g.byte]).abs() < 1e-6, "glyph at {} is {}", g.byte, g.adv);
        }
    }
}

/// Story of `n` one-line filler paragraphs followed by `extra` paragraphs, in a 2-column frame.
fn keep_doc(fillers: usize, extra: &[&str], height: f64) -> (Document, StoryId, Vec<usize>) {
    let mut parts: Vec<String> = (0..fillers).map(|k| format!("Filler {k}")).collect();
    parts.extend(extra.iter().map(ToString::to_string));
    let text = parts.join("\n");
    let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 400.0, height), ParaAttrs::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
    (d, sid, (0..parts.len()).collect())
}

fn column_of_para(cs: &ComposedStory, pi: usize) -> Vec<u32> {
    all_lines(cs).iter().filter(|l| l.para == pi).map(|l| l.column).collect()
}

/// Lines that fit in one column of the keep test frame.
fn lines_per_column(height: f64) -> usize {
    let (d, sid, _) = keep_doc(60, &[], height);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    all_lines(&cs).iter().filter(|l| l.column == 0).count()
}

#[test]
fn keep_with_next_moves_a_heading() {
    let h = 200.0;
    let n = lines_per_column(h);
    let body = "Body text that follows the heading.";
    let (mut d, sid, _) = keep_doc(n - 1, &["Heading", body], h);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(column_of_para(&cs, n - 1), vec![0], "without keeps the heading ends column 0");
    d.story_mut(sid).unwrap().paras[n - 1].para.keep_with_next = Some(1);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(column_of_para(&cs, n - 1), vec![1]);
    assert_eq!(column_of_para(&cs, n), vec![1]);
    assert_eq!(column_of_para(&cs, n - 2), vec![0]);
}

/// A heading that would end a column moves to the next one when the body after it keeps with it.
#[test]
fn keep_with_previous_moves_the_heading_before_it() {
    let h = 200.0;
    let n = lines_per_column(h);
    let body = "Body text that follows the heading.";
    let (mut d, sid, _) = keep_doc(n - 1, &["Heading", body], h);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(column_of_para(&cs, n - 1), vec![0], "without keeps the heading ends column 0");
    d.story_mut(sid).unwrap().paras[n].para.keep_with_previous = Some(true);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(column_of_para(&cs, n - 1), vec![1], "the body pulls its heading along");
    assert_eq!(column_of_para(&cs, n), vec![1]);
    assert_eq!(column_of_para(&cs, n - 2), vec![0]);
}

/// Heading, then a description and an example that each keep with the paragraph before them:
/// when the example doesn't fit, all three go to the next column.
#[test]
fn keep_with_previous_chain_moves_together() {
    let h = 200.0;
    let n = lines_per_column(h);
    let (mut d, sid, _) = keep_doc(n - 2, &["Heading", "Description", "Example"], h);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(column_of_para(&cs, n), vec![1], "without keeps only the example moves");
    {
        let paras = &mut d.story_mut(sid).unwrap().paras;
        paras[n - 1].para.keep_with_previous = Some(true);
        paras[n].para.keep_with_previous = Some(true);
    }
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    for p in n - 2..=n {
        assert_eq!(column_of_para(&cs, p), vec![1], "paragraph {p} moves with the chain");
    }
    assert_eq!(column_of_para(&cs, n - 3), vec![0]);
}

/// Heading, a paragraph that tracked changes delete, then a body that keeps with the
/// previous paragraph: the deleted paragraph takes no room, so the body keeps with the heading.
#[test]
fn keep_with_previous_skips_a_deleted_paragraph() {
    let h = 200.0;
    let n = lines_per_column(h);
    let (mut d, sid, _) = keep_doc(n - 1, &["Heading", "Removed", "Body text that follows the heading."], h);
    {
        let st = d.story_mut(sid).unwrap();
        let removed = st.para_ranges()[n].clone();
        st.format_chars(removed.start..removed.end + 1, |f| f.over.change = Some(designcraft_doc::ChangeMark::Deleted));
        st.paras[n + 1].para.keep_with_previous = Some(true);
    }
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(column_of_para(&cs, n - 1), vec![1], "the body pulls its heading along past the deleted paragraph");
    assert_eq!(column_of_para(&cs, n + 1), vec![1]);
    assert!(all_lines(&cs).iter().all(|l| !l.keep_violation), "the keep is met");
}

/// Fillers, a one-row table, then a body that keeps with the table: find a filler count where
/// the table ends column 0 and the body starts column 1, then the keep moves the table too.
#[test]
fn keep_with_previous_moves_a_table_before_it() {
    let h = 200.0;
    let n = lines_per_column(h);
    let build = |fillers: usize, keep: bool, height: f64| {
        let (mut d, sid, _) = keep_doc(fillers, &[], h);
        let st = d.story_mut(sid).unwrap();
        let mut t = designcraft_doc::Table::new(77, 1, 1, 0, 0, 150.0);
        t.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
        t.rows[0].height = height;
        st.insert_table(st.len(), t);
        st.insert(st.len(), "Body after the table.");
        let last = st.paras.len() - 1;
        if keep {
            st.paras[last].para.keep_with_previous = Some(true);
        }
        d.check().unwrap();
        (d, sid, last)
    };
    let table_column = |cs: &ComposedStory| cs.frames.iter().flat_map(|f| &f.tables).map(|t| t.column).next().unwrap();
    let (fillers, height) = (n.saturating_sub(6)..=n + 3)
        .flat_map(|k| [4.0, 10.0, 16.0, 22.0, 28.0].map(|height| (k, height)))
        .find(|&(k, height)| {
            let (d, sid, last) = build(k, false, height);
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            table_column(&cs) == 0 && column_of_para(&cs, last) == vec![1]
        })
        .expect("a filler count leaves the table at the bottom of column 0");
    let (d, sid, last) = build(fillers, true, height);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(table_column(&cs), 1, "the body pulls the table along");
    assert_eq!(column_of_para(&cs, last), vec![1]);
    assert!(all_lines(&cs).iter().all(|l| !l.keep_violation), "the keep is met");
}

/// Keep with Previous on a story's first paragraph has nothing to keep with and changes nothing.
#[test]
fn keep_with_previous_on_the_first_paragraph_is_harmless() {
    let (mut d, sid, _) = keep_doc(3, &[], 200.0);
    d.story_mut(sid).unwrap().paras[0].para.keep_with_previous = Some(true);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(column_of_para(&cs, 0), vec![0]);
}

#[test]
fn keep_lines_together_moves_the_paragraph() {
    let h = 200.0;
    let n = lines_per_column(h);
    let long = [LOREM, LOREM].join(" ");
    let (mut d, sid, _) = keep_doc(n - 3, &[&long], h);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(column_of_para(&cs, n - 3).contains(&0));
    {
        let p = &mut d.story_mut(sid).unwrap().paras[n - 3].para;
        p.keep_lines_together = Some(true);
        p.keep_all_lines = Some(true);
    }
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(column_of_para(&cs, n - 3).iter().all(|&c| c == 1));
}

#[test]
fn keep_first_and_last_lines() {
    let h = 200.0;
    let n = lines_per_column(h);
    // Orphan: one line at the bottom of column 0 → the paragraph moves.
    let (mut d, sid, _) = keep_doc(n - 1, &[LOREM], h);
    {
        let p = &mut d.story_mut(sid).unwrap().paras[n - 1].para;
        p.keep_lines_together = Some(true);
        p.keep_all_lines = Some(false);
    }
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let cols = column_of_para(&cs, n - 1);
    assert!(cols.iter().all(|&c| c == 1), "{cols:?}");
    // Widow: a paragraph whose last line would sit alone in column 1 gives it a companion.
    let para_lines = {
        let (d, sid, _) = keep_doc(0, &[LOREM], 2000.0);
        compose_story(&d, sid, &ComposeOptions::default()).line_count()
    };
    assert!(para_lines >= 4);
    let start = n - (para_lines - 1);
    let (mut d, sid, _) = keep_doc(start, &[LOREM], h);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(column_of_para(&cs, start).iter().filter(|&&c| c == 1).count(), 1, "one widowed line without keeps");
    {
        let p = &mut d.story_mut(sid).unwrap().paras[start].para;
        p.keep_lines_together = Some(true);
        p.keep_all_lines = Some(false);
    }
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let cols = column_of_para(&cs, start);
    assert_eq!(cols.iter().filter(|&&c| c == 1).count(), 2, "{cols:?}");
    assert!(cols.iter().filter(|&&c| c == 0).count() >= 2);
}

#[test]
fn balance_ragged_lines_evens_a_headline() {
    let text = "Balanced headlines read better than a stub";
    let widths = |balance: bool| {
        let para = ParaAttrs { balance_ragged: Some(balance), hyphenate: Some(false), ..Default::default() };
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 500.0), para);
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.size = Some(18.0));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().map(|l| l.end_x - l.x0).collect::<Vec<_>>()
    };
    let plain = widths(false);
    let bal = widths(true);
    assert_eq!(plain.len(), bal.len());
    assert!(plain.len() >= 2);
    let spread = |w: &[f64]| w.iter().cloned().fold(f64::MIN, f64::max) - w.iter().cloned().fold(f64::MAX, f64::min);
    assert!(spread(&bal) < spread(&plain), "{bal:?} vs {plain:?}");
}

#[test]
fn optical_margin_hangs_punctuation() {
    let text = "Hanging punctuation, quietly. “Quotes” sit outside the measure, as do commas, periods and hyphens.";
    let run = |optical: bool| {
        let para = ParaAttrs { align: Some(Align::LeftJustified), optical_margin: Some(optical), ..Default::default() };
        let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 120.0, 1000.0), para);
        compose_story(&d, sid, &ComposeOptions::default())
    };
    let plain = run(false);
    let hung = run(true);
    for l in all_lines(&plain) {
        assert!(l.end_x <= l.x1 + 0.5);
    }
    // Some justified line ends with punctuation that now protrudes past the right edge.
    let lines = all_lines(&hung);
    assert!(lines[..lines.len() - 1].iter().any(|l| l.end_x > l.x1 + 0.5), "no line hangs");
    assert!(lines.iter().all(|l| l.end_x <= l.x1 + 12.0));
}

#[test]
fn optical_margin_hangs_the_edges_of_lines_with_tabs() {
    // Both line breakers let the edge glyphs of a line hang, tab or not, so layout hangs them
    // too: a line that fits only because its period hangs is not squeezed into the measure or
    // set past it. The left hang leaves tab stops where they are.
    let stop = designcraft_doc::TabStop { position: 40.0, align: TabAlign::Left, leader: String::new(), align_on: String::new() };
    let rest = "right here. More words follow it on the next line.";
    let cases = [
        ("tab", format!("“A”\tsits {rest}"), Align::LeftJustified),
        ("no tab", format!("“A” sits {rest}"), Align::LeftJustified),
        ("right indent tab", format!("“A” sits{}{rest}", story::RIGHT_INDENT_TAB), Align::Left),
    ];
    for (name, text, align) in &cases {
        let ch = |g: &PlacedGlyph| text.get(g.byte..).and_then(|s| s.chars().next()).unwrap_or(' ');
        let edge_glyphs = |l: &Line| -> Vec<PlacedGlyph> { l.glyphs.iter().filter(|g| g.visible && !ch(g).is_whitespace()).cloned().collect() };
        for composer in [Composer::Paragraph, Composer::SingleLine] {
            let mut ending = 0;
            for w in 100..=240 {
                let para = ParaAttrs {
                    align: Some(*align),
                    optical_margin: Some(true),
                    hyphenate: Some(false),
                    composer: Some(composer),
                    tabs: Some(vec![stop.clone()]),
                    ..Default::default()
                };
                let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, f64::from(w), 1000.0), para);
                let cs = compose_story(&d, sid, &ComposeOptions::default());
                let lines = all_lines(&cs);
                for (i, l) in lines.iter().enumerate() {
                    let Some(last) = edge_glyphs(l).last().cloned() else { continue };
                    let hang = breaker::hang(ch(&last)).1 * last.adv;
                    let end = last.x + last.adv;
                    assert!(end <= l.x1 + hang + 0.01, "{name}, {composer:?}, width {w}: line {i} ends at {end}, past {} and its hang {hang}", l.x1);
                }
                let glyphs = edge_glyphs(lines[0]);
                let (x0, x1) = (lines[0].x0, lines[0].x1);
                let first = &glyphs[0];
                assert!((first.x + first.adv - x0).abs() < 0.01, "{name}, {composer:?}, width {w}: the opening quote is at {}", first.x);
                if *name == "tab" {
                    let s = glyphs.iter().find(|g| ch(g) == 's').unwrap();
                    assert!((s.x - (x0 + 40.0)).abs() < 0.01, "{composer:?}, width {w}: the text after the tab starts at {}", s.x);
                }
                // Line 0 ends with the period of "here.": the period hangs past the measure.
                let last = glyphs.last().unwrap();
                if text.get(last.byte..).is_some_and(|s| s.starts_with(". More")) {
                    ending += 1;
                    assert!((last.x - x1).abs() < 0.01, "{name}, {composer:?}, width {w}: the period starts at {}, not at {x1}", last.x);
                }
            }
            assert!(ending > 3, "{name}, {composer:?}: line 0 ends with the period at {ending} widths");
        }
    }
}

/// How far the opening quote of a one-line paragraph at `text_size` hangs into the left margin,
/// with the story's Optical Margin Alignment `story` (on, size) and the paragraph's attributes.
fn quote_hang(text_size: f64, story: Option<f64>, para: ParaAttrs) -> f64 {
    let text = "“Quoted” words.";
    let first_x = |story: Option<f64>, para: ParaAttrs| {
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 400.0, 200.0), para);
        let st = d.story_mut(sid).unwrap();
        st.format_chars(0..text.len(), |f| f.over.size = Some(text_size));
        if let Some(size) = story {
            st.optical_margin = designcraft_doc::OpticalMargin { on: true, size };
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        assert_eq!(lines.len(), 1);
        lines[0].glyphs[0].x
    };
    first_x(None, ParaAttrs::default()) - first_x(story, para)
}

#[test]
fn story_optical_margin_hang_scales_with_its_size() {
    let at12 = quote_hang(12.0, Some(12.0), ParaAttrs::default());
    let at24 = quote_hang(12.0, Some(24.0), ParaAttrs::default());
    assert!(at12 > 1.0, "{at12}");
    assert!((at24 - 2.0 * at12).abs() < 0.01, "{at12} {at24}");
    // The size is the type size the hang is set for: 24 pt text at 24 hangs like 12 at 12, twice as far.
    let big = quote_hang(24.0, Some(24.0), ParaAttrs::default());
    assert!((big - 2.0 * at12).abs() < 0.01, "{at12} {big}");
}

#[test]
fn ignore_optical_margin_paragraph_does_not_hang() {
    let ignored = ParaAttrs { ignore_optical_margin: Some(true), optical_margin: Some(true), ..Default::default() };
    assert_eq!(quote_hang(12.0, Some(12.0), ignored.clone()), 0.0);
    assert_eq!(quote_hang(12.0, None, ignored), 0.0);
}

#[test]
fn paragraph_optical_margin_hangs_at_the_text_size() {
    // Documents saved before the story setting existed: the paragraph's switch hangs each
    // character by its own size, not the story's default 12 pt.
    let own = ParaAttrs { optical_margin: Some(true), ..Default::default() };
    let at24 = quote_hang(24.0, None, own.clone());
    assert!((at24 - quote_hang(24.0, Some(24.0), ParaAttrs::default())).abs() < 0.01);
    assert!((at24 - 2.0 * quote_hang(12.0, None, own)).abs() < 0.01);
    // The story setting, when on, sets the size.
    let story = quote_hang(24.0, Some(12.0), ParaAttrs { optical_margin: Some(true), ..Default::default() });
    assert!((story - at24 / 2.0).abs() < 0.01, "{story} {at24}");
}

// ---------- golden paragraph corpus ----------

/// Original prose (written for this corpus) with a realistic mix of short and long words.
const CORPUS: &[&str] = &[
    "Every printed page is a negotiation between the designer and the reader. The designer proposes an order: a column of type, a picture that interrupts it, a caption that explains the picture. The reader accepts that order only when nothing on the page calls attention to itself for the wrong reasons.",
    "Justified text is especially unforgiving. When the measure is narrow, the composer must choose between loose lines with rivers of white running down the column, tight lines in which words collide, and hyphenated lines that interrupt the rhythm of reading. Good composition balances all three considerations across the whole paragraph instead of one line at a time.",
    "Hyphenation dictionaries record where conventional syllable divisions fall in thousands of ordinary words: international, responsibility, characteristically, misunderstanding, photographer, extraordinarily, administration, comprehensive, establishment, unquestionably and their many relatives.",
    "Magazines often set body copy in two or three columns on a page, with generous gutters and a baseline grid that keeps neighbouring lines aligned. Headlines span the columns, pull quotes break into them, and captions sit beside photographs in a smaller, contrasting typeface.",
    "The typesetter of the nineteenth century worked with metal sorts, composing sticks and wedges of spacing material. Many of the conventions we take for granted today, such as the preference for consistent word spacing over consistent line endings, were established by those craftsmen long before computers automated their decisions.",
    "Readers rarely notice good typography, but they immediately feel the discomfort of bad typography: uneven spacing, awkward breaks, widowed lines stranded at the top of a column, and orphaned headings left at the bottom of a page without the paragraph that follows them.",
];

#[derive(Debug, Default)]
struct CorpusStats {
    lines: usize,
    overfull: usize,
    hyphens: usize,
    sum_spacing: f64,
    worst: f64,
    loose: usize,
}

fn corpus_stats(align: Align, measure: f64, size: f64) -> CorpusStats {
    let text = CORPUS.join("\n");
    let para = ParaAttrs { align: Some(align), ..Default::default() };
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, measure, 100_000.0), lid, &text, ParaFormat { para, ..Default::default() }).unwrap();
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.size = Some(size));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let mut st = CorpusStats::default();
    for l in all_lines(&cs) {
        if l.end_x > l.x1 + 0.5 {
            st.overfull += 1;
        }
        if l.hyphenated {
            st.hyphens += 1;
        }
        if !l.last_in_para {
            st.lines += 1;
            st.sum_spacing += l.spacing;
            st.worst = st.worst.max(l.spacing);
            if l.spacing > 1.33 + 1e-6 {
                st.loose += 1;
            }
        }
    }
    st
}

#[test]
fn golden_corpus_spacing() {
    let mut total = CorpusStats::default();
    for &(measure, size) in &[(120.0, 9.0), (170.67, 9.75), (240.0, 10.0), (340.0, 11.0)] {
        for align in [Align::LeftJustified, Align::Left] {
            let st = corpus_stats(align, measure, size);
            let avg = st.sum_spacing / st.lines.max(1) as f64;
            eprintln!(
                "{align:?} measure {measure:6.2} size {size:5.2}: lines {:3} hyphens {:2} avg {avg:.3} worst {:.3} loose {:2} overfull {}",
                st.lines, st.hyphens, st.worst, st.loose, st.overfull
            );
            assert_eq!(st.overfull, 0, "overfull lines at {measure}");
            if align == Align::LeftJustified && measure >= 170.0 {
                assert!(st.worst < 3.5, "worst justified line {} at {measure}", st.worst);
                assert!(avg < 1.65, "average justified word-space ratio {avg} at {measure}");
            }
            if align == Align::LeftJustified {
                total.lines += st.lines;
                total.sum_spacing += st.sum_spacing;
                total.worst = total.worst.max(st.worst);
                total.loose += st.loose;
            }
        }
    }
    let avg = total.sum_spacing / total.lines.max(1) as f64;
    eprintln!("justified total: lines {} avg {avg:.3} worst {:.3} loose {}", total.lines, total.worst, total.loose);
    assert!(avg < 1.9, "average justified word-space ratio {avg}");
}

#[test]
#[ignore = "perf: run with --release -- --ignored --nocapture"]
fn perf_compose_300k_story() {
    let mut text = String::new();
    let mut k = 0;
    while text.len() < 300_000 {
        text.push_str(CORPUS[k % CORPUS.len()]);
        text.push('\n');
        k += 1;
    }
    let para = ParaAttrs { align: Some(Align::LeftJustified), ..Default::default() };
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 240.0, 3_000_000.0), lid, &text, ParaFormat { para, ..Default::default() }).unwrap();
    // Cold run (loads hyphenation data, fills the word caches), then the best of a few warm runs.
    let t = std::time::Instant::now();
    let _ = compose_story(&d, sid, &ComposeOptions::default());
    let cold = t.elapsed().as_secs_f64() * 1000.0;
    let mut ms = f64::INFINITY;
    let mut cs = ComposedStory::default();
    for _ in 0..5 {
        let t = std::time::Instant::now();
        cs = compose_story(&d, sid, &ComposeOptions::default());
        ms = ms.min(t.elapsed().as_secs_f64() * 1000.0);
    }
    eprintln!("composed {} chars, {} lines: cold {cold:.1} ms, warm {ms:.1} ms", text.len(), cs.line_count());
    assert!(!cs.is_overset());
    if !cfg!(debug_assertions) {
        assert!(ms < 300.0, "composition took {ms:.1} ms");
    }
}

#[test]
fn column_break_moves_following_text() {
    let text = format!("First column text.{}Second column text.", designcraft_doc::story::COLUMN_BREAK);
    let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 400.0, 300.0), ParaAttrs::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert_eq!(lines.len(), 2, "{}", lines.len());
    assert_eq!(lines[0].column, 0);
    assert_eq!(lines[1].column, 1);
    assert!(lines[1].baseline < 20.0, "second column starts at the top");
}

/// InDesign: a break character ends its paragraph; the next paragraph starts on the next page (odd
/// or even for those breaks), with no empty line where the break was.
#[test]
fn break_characters_end_their_paragraph_and_keep_page_parity() {
    use designcraft_doc::story::{EVEN_PAGE_BREAK, ODD_PAGE_BREAK, PAGE_BREAK};
    let mut d = Document::new(&NewDocument { pages: 4, facing_pages: false, primary_text_frame: true, ..Default::default() });
    let sid = d.settings.primary_story.unwrap();
    let text = format!("one{ODD_PAGE_BREAK}\ntwo{EVEN_PAGE_BREAK}\nthree{PAGE_BREAK}\nfour");
    d.story_mut(sid).unwrap().insert(0, &text);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    // Frame i is on page i + 1: "one" on 1, "two" on the next odd page (3), "three" on the next
    // even page (4), and "four" has no page left.
    let lines: Vec<(usize, usize)> = cs.frames.iter().enumerate().flat_map(|(fi, f)| f.lines.iter().map(move |l| (fi, l.para))).collect();
    assert_eq!(lines, vec![(0, 0), (2, 1), (3, 2)]);
    assert_eq!(cs.overset_at, Some(text.find("four").unwrap()));
}

/// A paragraph that starts at the top of a frame isn't pushed on by Next Page, but Next Odd Page
/// (or Next Even Page) still moves it when that frame is on a page of the other parity.
#[test]
fn odd_and_even_page_starts_keep_parity_at_the_top_of_a_frame() {
    use designcraft_doc::StartParagraph;
    use designcraft_doc::story::PAGE_BREAK;
    let pages_of = |start: StartParagraph| {
        let mut d = Document::new(&NewDocument { pages: 4, facing_pages: false, primary_text_frame: true, ..Default::default() });
        let sid = d.settings.primary_story.unwrap();
        // "two" begins at the top of page 2, after the page break that ends "one".
        d.story_mut(sid).unwrap().insert(0, &format!("one{PAGE_BREAK}\ntwo\nthree"));
        d.story_mut(sid).unwrap().paras[1].para.start_paragraph = Some(start);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        // Frame i is on page i + 1.
        cs.frames.iter().enumerate().flat_map(|(fi, f)| f.lines.iter().map(move |l| (l.para, fi + 1))).collect::<Vec<_>>()
    };
    // Already at the top of an even page: Next Page and Next Even Page leave "two" where it is.
    assert_eq!(pages_of(StartParagraph::NextPage), vec![(0, 1), (1, 2), (2, 2)]);
    assert_eq!(pages_of(StartParagraph::NextEvenPage), vec![(0, 1), (1, 2), (2, 2)]);
    // Next Odd Page takes it to page 3, leaving page 2 empty.
    assert_eq!(pages_of(StartParagraph::NextOddPage), vec![(0, 1), (1, 3), (2, 3)]);
}

#[test]
fn line_before_a_break_character_is_a_last_line() {
    // As in InDesign: column, frame and page breaks end the paragraph's last line (set with the
    // last-line alignment), while a forced line break inside a justified paragraph is justified.
    use designcraft_doc::story::{COLUMN_BREAK, FORCED_LINE_BREAK, FRAME_BREAK, PAGE_BREAK};
    for (brk, align, justified) in [
        (COLUMN_BREAK, Align::LeftJustified, false),
        (FRAME_BREAK, Align::LeftJustified, false),
        (PAGE_BREAK, Align::LeftJustified, false),
        (PAGE_BREAK, Align::FullyJustified, true),
        (FORCED_LINE_BREAK, Align::LeftJustified, true),
    ] {
        // A space after the break is skipped and does not keep the break from moving the text.
        let text = format!("one two three{brk} four five six");
        let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 400.0, 300.0), ParaAttrs { align: Some(align), ..Default::default() });
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let l = &cs.frames[0].lines[0];
        let full = (l.end_x - l.x1).abs() < 0.6;
        assert_eq!(full, justified, "{brk:?} {align:?}: line ends at {} of {}", l.end_x, l.x1);
        if brk == COLUMN_BREAK {
            assert_eq!(all_lines(&cs)[1].column, 1, "the text after a column break starts the next column");
        }
    }
}

#[test]
fn tabs_without_stops_use_default_half_inch() {
    let (d, sid, _) = doc_with("A\tB", Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let b = l.glyphs.iter().find(|g| g.byte == 2).expect("B");
    assert!((b.x - 36.0).abs() < 0.5, "B at {}", b.x);
}

// ---------- tables ----------

fn table_doc(frame: Rect, t: designcraft_doc::Table) -> (Document, StoryId, ItemId) {
    let (mut d, sid, fid) = doc_with("Intro", frame, ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    let end = st.len();
    st.insert_table(end, t);
    let end = st.len();
    st.insert(end, "After");
    d.check().unwrap();
    (d, sid, fid)
}

fn filled(rows: usize, cols: usize, header: usize, width: f64) -> designcraft_doc::Table {
    let mut t = designcraft_doc::Table::new(77, rows, cols, header, 0, width);
    for r in 0..t.nrows() {
        for c in 0..t.ncols() {
            t.cell_mut(r, c).unwrap().text.insert(0, &format!("R{r}C{c}"));
        }
    }
    t
}

#[test]
fn table_rows_fit_their_content() {
    let mut t = filled(3, 3, 1, 300.0);
    t.cell_mut(2, 1).unwrap().text.insert(0, &format!("{LOREM} "));
    t.rows[3].height = 50.0;
    t.rows[3].mode = designcraft_doc::RowHeightMode::Exactly;
    let (d, sid, _) = table_doc(Rect::new(0.0, 0.0, 400.0, 1000.0), t);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let ft = &cs.frames[0];
    assert_eq!(ft.tables.len(), 1);
    let tf = &ft.tables[0];
    assert_eq!(tf.cells.len(), 12);
    let h = |r: usize| tf.cell(r, 0).unwrap().rect.height();
    // One line of 12 pt text + 4 + 4 insets.
    assert!(h(0) > 12.0 && h(0) < 25.0, "{}", h(0));
    // The long cell makes its row taller; all cells in a row share the height.
    assert!(h(2) > 5.0 * h(0), "{} vs {}", h(2), h(0));
    assert!((tf.cell(2, 2).unwrap().rect.height() - h(2)).abs() < 1e-9);
    assert!((h(3) - 50.0).abs() < 1e-9);
    // Cell text sits inside the cell insets.
    let c = tf.cell(1, 1).unwrap();
    let l = &c.text.frames[0].lines[0];
    assert!(c.origin.x + l.x0 >= c.rect.x0 + 3.99);
    assert!(c.origin.y + l.baseline < c.rect.y1);
    // Text after the table is below it.
    let len = d.story(sid).unwrap().len();
    let after = ft.lines.iter().find(|l| l.range.start == len - 5).unwrap();
    assert!(after.baseline > tf.rect.y1);
    // Strokes: outer border + inner edges.
    assert!(tf.strokes.len() >= 4 * 3 + 4);
}

/// InDesign measures a table's space before from the last baseline above it, not from the bottom
/// of that line's descent: the table starts the space before (and the paragraph's space after)
/// below the baseline whatever the size of the text above.
#[test]
fn a_table_starts_its_space_before_below_the_baseline_above_it() {
    let gap = |size: f64, space_after: f64| {
        let mut t = filled(2, 1, 0, 100.0);
        t.options.space_before = 4.0;
        // No border: a border moves a table half its weight inside the frame (see
        // `a_table_starts_half_its_outer_strokes_inside_the_frame`), which is not what this measures.
        t.options.border.weight = 0.0;
        let (mut d, sid, _) = table_doc(Rect::new(0.0, 0.0, 300.0, 1000.0), t);
        d.story_mut(sid).unwrap().format_chars(0.."Intro".len(), |f| f.over.size = Some(size));
        d.story_mut(sid).unwrap().format_paras(0.."Intro".len(), |p| p.para.space_after = Some(space_after));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let ft = &cs.frames[0];
        ft.tables[0].rect.y0 - ft.lines[0].baseline
    };
    for size in [8.0, 12.0, 24.0] {
        assert!((gap(size, 0.0) - 4.0).abs() < 1e-6, "{size}: {}", gap(size, 0.0));
    }
    assert!((gap(12.0, 6.0) - 10.0).abs() < 1e-6, "the paragraph's space after adds");
}

/// A table's space after does not carry into a table directly below it: InDesign puts the next
/// table its own space before under it (measured with space after of -4, 0 and 6 pt).
#[test]
fn a_table_directly_above_another_leaves_only_the_lower_ones_space_before() {
    let gap = |after_first: f64, before_second: f64| {
        let mut first = filled(2, 1, 0, 100.0);
        first.options.space_before = 0.0;
        first.options.space_after = after_first;
        first.options.border.weight = 0.0;
        let mut second = filled(2, 1, 0, 100.0);
        second.id = 78;
        second.options.space_before = before_second;
        second.options.space_after = 0.0;
        second.options.border.weight = 0.0;
        let (mut d, sid, _) = doc_with("", Rect::new(0.0, 0.0, 300.0, 1000.0), ParaAttrs::default());
        let st = d.story_mut(sid).unwrap();
        st.insert_table(0, first);
        let end = st.len();
        st.insert_table(end, second);
        d.check().unwrap();
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let tables = &cs.frames[0].tables;
        assert_eq!(tables.len(), 2);
        tables[1].rect.y0 - tables[0].rect.y1
    };
    for after in [-4.0, 0.0, 6.0] {
        assert!((gap(after, 4.0) - 4.0).abs() < 1e-6, "{after}: {}", gap(after, 4.0));
    }
    assert!((gap(6.0, 0.0)).abs() < 1e-6);
}

/// A table that starts a new column (here by its start option) below a paragraph spanning the
/// columns follows that paragraph's baseline, its space after and its own space before. A table
/// that ended the column before does not take the space after away.
#[test]
fn a_table_in_the_next_column_keeps_the_space_after_of_the_paragraph_above() {
    let mut first = filled(3, 1, 0, 100.0);
    first.options.space_before = 0.0;
    first.options.space_after = 0.0;
    first.options.border.weight = 0.0;
    let mut second = filled(3, 1, 0, 100.0);
    second.id = 78;
    second.options.space_before = 4.0;
    second.options.border.weight = 0.0;
    let (mut d, sid, fid) = doc_with("Heading", Rect::new(0.0, 0.0, 300.0, 1000.0), ParaAttrs::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
    d.story_mut(sid).unwrap().paras[0].para.span_columns = Some(SpanColumns::Span(0));
    d.story_mut(sid).unwrap().format_paras(0..1, |p| p.para.space_after = Some(6.0));
    let st = d.story_mut(sid).unwrap();
    let end = st.len();
    st.insert_table(end, first);
    let end = st.len();
    st.insert_table(end, second);
    // Paragraphs: the heading, the two tables, and the empty one after them.
    st.paras[2].para.start_paragraph = Some(StartParagraph::NextColumn);
    d.check().unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let ft = &cs.frames[0];
    assert_eq!(ft.tables.len(), 2, "overset at {:?}", cs.overset_at);
    let (a, b) = (&ft.tables[0], &ft.tables[1]);
    assert!(b.rect.x0 > a.rect.x1 - 1e-6, "the second table is in the next column: {:?} / {:?}", a.rect, b.rect);
    let heading = ft.lines.iter().find(|l| l.para == 0).unwrap();
    assert!((b.rect.y0 - (heading.baseline + 6.0 + 4.0)).abs() < 1e-6, "{} vs baseline {}", b.rect.y0, heading.baseline);
}

/// A table starts Space Before below the previous line's baseline, as in InDesign (not below its
/// descenders).
#[test]
fn table_starts_space_before_below_the_previous_baseline() {
    let mut t = designcraft_doc::Table::new(77, 2, 2, 0, 0, 100.0);
    t.options.space_before = 4.0;
    let (d, sid, _) = table_doc(Rect::new(0.0, 0.0, 300.0, 600.0), t);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let f = &cs.frames[0];
    let above = f.lines.iter().filter(|l| l.baseline < f.tables[0].rect.y0).map(|l| l.baseline).fold(f64::NEG_INFINITY, f64::max);
    assert!(above.is_finite(), "a line above the table");
    assert!((f.tables[0].rect.y0 - (above + 4.0)).abs() < 1e-6, "{} vs {}", f.tables[0].rect.y0, above);
}

/// As in InDesign, a table keeps its column widths: wider than the text column it runs past the
/// frame's edge (and isn't overset); a narrow one keeps its widths too (#2171).
#[test]
fn table_columns_keep_their_widths_past_the_text_column() {
    let (d, sid, _) = table_doc(Rect::new(0.0, 0.0, 200.0, 1000.0), filled(2, 4, 0, 600.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let tf = &cs.frames[0].tables[0];
    assert!((tf.rect.width() - 600.0).abs() < 1e-6, "{}", tf.rect.width());
    assert!((tf.cell(0, 3).unwrap().rect.x1 - 600.0).abs() < 1e-6);
    assert!(!cs.is_overset(), "a wide table isn't overset");
    let (d, sid, _) = table_doc(Rect::new(0.0, 0.0, 400.0, 1000.0), filled(2, 2, 0, 100.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!((cs.frames[0].tables[0].rect.width() - 100.0).abs() < 1e-6);
}

#[test]
fn table_rows_break_across_frames_with_header_repeat() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (f1, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 150.0), lid, "", ParaFormat::default()).unwrap();
    let (f2, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 200.0, 300.0, 350.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(f1, f2).unwrap();
    d.story_mut(sid).unwrap().insert_table(0, filled(9, 2, 1, 300.0));
    d.check().unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset(), "overset at {:?}", cs.overset_at);
    let (a, b) = (&cs.frames[0].tables, &cs.frames[1].tables);
    assert_eq!((a.len(), b.len()), (1, 1));
    // Every body row appears exactly once; the header is repeated in the second frame.
    let body: Vec<usize> = a[0].cells.iter().chain(b[0].cells.iter()).filter(|c| c.row > 0 && c.col == 0).map(|c| c.row).collect();
    assert_eq!(body, (1..10).collect::<Vec<_>>());
    assert!(!a[0].cell(0, 0).unwrap().repeated);
    assert!(b[0].cell(0, 0).unwrap().repeated);
    assert!((b[0].rect.y0 - 200.0).abs() < 1e-6, "{}", b[0].rect.y0);
    assert!(a[0].rect.y1 <= 150.0 + 1e-6);
    assert!(a[0].first && !a[0].last && b[0].last);
    // Without header repeat the second fragment starts with a body row.
    let st = d.story_mut(sid).unwrap();
    st.table_mut(77).unwrap().options.repeat_header = false;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(cs.frames[1].tables[0].cell(0, 0).is_none());
    // Too little room: overset.
    let st = d.story_mut(sid).unwrap();
    let t = st.table_mut(77).unwrap();
    t.insert_rows(5, 30);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(cs.is_overset());
}

/// Body rows of a two-frame table, per frame (a 9-row body under one header row; the second
/// frame holds all of them).
fn rows_per_frame(edit: impl Fn(&mut designcraft_doc::Table)) -> (Vec<usize>, Vec<usize>) {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (f1, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 150.0), lid, "", ParaFormat::default()).unwrap();
    let (f2, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 200.0, 300.0, 600.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(f1, f2).unwrap();
    let mut t = filled(9, 2, 1, 300.0);
    edit(&mut t);
    d.story_mut(sid).unwrap().insert_table(0, t);
    d.check().unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset(), "overset at {:?}", cs.overset_at);
    let body = |fi: usize| -> Vec<usize> {
        cs.frames[fi].tables.iter().flat_map(|t| t.cells.iter()).filter(|c| c.row > 0 && c.col == 0 && !c.repeated).map(|c| c.row).collect()
    };
    (body(0), body(1))
}

#[test]
fn table_rows_keep_with_next_row_and_start_in_the_next_frame() {
    let (a, b) = rows_per_frame(|_| {});
    let split = *b.first().unwrap();
    assert!(split > 3, "the first frame holds more than three body rows: {a:?} {b:?}");
    // Keep with Next Row on rows 2 up to the one before `split` (the second frame's first row
    // unkept): the run is rows 2 to `split`, and it moves on together.
    let (a2, b2) = rows_per_frame(|t| {
        for row in &mut t.rows[2..split] {
            row.keep_with_next = true;
        }
    });
    assert_eq!(a2, (1..2).collect::<Vec<_>>(), "{b2:?}");
    assert_eq!(b2.first(), Some(&2));
    // Start Row in Next Frame on row 2, though it fits.
    let (a3, b3) = rows_per_frame(|t| t.rows[2].start = designcraft_doc::StartParagraph::NextFrame);
    assert_eq!(a3, vec![1]);
    assert_eq!(b3.first(), Some(&2));
    // A kept run that doesn't fit the rest of the first frame, but fits the second, moves there whole.
    let (a6, b6) = rows_per_frame(|t| t.rows[2..].iter_mut().for_each(|r| r.keep_with_next = true));
    assert_eq!(a6, vec![1], "{b6:?}");
    assert_eq!(b6, (2..10).collect::<Vec<_>>());
    // A kept run taller than the empty frame it starts in breaks as if not kept, all of it (as
    // InDesign does): it fills that frame rather than moving its later rows on.
    let (a4, b4) = rows_per_frame(|t| t.rows.iter_mut().for_each(|r| r.keep_with_next = true));
    assert_eq!((a4, b4), (a, b));
    // A row that starts in the next frame ends the kept run before it.
    let (a5, b5) = rows_per_frame(|t| {
        (1..3).for_each(|r| t.rows[r].keep_with_next = true);
        t.rows[2].start = designcraft_doc::StartParagraph::NextFrame;
    });
    assert_eq!((a5, b5.first()), (vec![1], Some(&2)));
}

#[test]
fn a_row_starting_in_the_next_frame_leaves_a_later_column() {
    // A table at the top of the second column of a frame (after a column break): a first row
    // that asks for the next frame still moves on to the second frame (the top of a column isn't
    // the next frame), and one that asks for the next column stays.
    let compose = |start: designcraft_doc::StartParagraph| {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let text = format!("Intro{}", designcraft_doc::story::COLUMN_BREAK);
        let (f1, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 200.0), lid, &text, ParaFormat::default()).unwrap();
        let (f2, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 300.0, 300.0, 500.0), lid, "", ParaFormat::default()).unwrap();
        d.item_mut(f1).unwrap().text_frame_mut().unwrap().options.columns = 2;
        d.thread(f1, f2).unwrap();
        let mut t = filled(2, 1, 0, 100.0);
        t.rows[0].start = start;
        let st = d.story_mut(sid).unwrap();
        let end = st.len();
        st.insert(
            end, "
",
        );
        let end = st.len();
        st.insert_table(end, t);
        d.check().unwrap();
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(!cs.is_overset());
        cs.frames.iter().map(|f| f.tables.iter().map(|t| t.column).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    assert_eq!(compose(designcraft_doc::StartParagraph::Anywhere), vec![vec![1], vec![]]);
    assert_eq!(compose(designcraft_doc::StartParagraph::NextColumn), vec![vec![1], vec![]]);
    assert_eq!(compose(designcraft_doc::StartParagraph::NextFrame), vec![vec![], vec![0]]);
}

/// A row that moves to the next even page but doesn't fit there goes on to the next even page,
/// not to the odd page after it.
#[test]
fn a_row_too_tall_for_its_even_page_moves_on_to_the_next_even_page() {
    let mut d = Document::new(&NewDocument { pages: 4, facing_pages: false, ..Default::default() });
    let lid = d.default_layer();
    // Page 2 is too short for the second row; pages 3 and 4 have room.
    let frames: Vec<_> = [100.0, 40.0, 100.0, 100.0]
        .iter()
        .enumerate()
        .map(|(page, h)| d.add_text_frame(SpreadRef::Doc(page), Rect::new(36.0, 36.0, 300.0, 36.0 + h), lid, "", ParaFormat::default()).unwrap())
        .collect();
    for w in frames.windows(2) {
        d.thread(w[0].0, w[1].0).unwrap();
    }
    let mut t = filled(2, 1, 0, 100.0);
    for (r, h) in [(0, 20.0), (1, 50.0)] {
        t.rows[r].height = h;
        t.rows[r].mode = designcraft_doc::RowHeightMode::Exactly;
    }
    t.rows[1].start = designcraft_doc::StartParagraph::NextEvenPage;
    d.story_mut(frames[0].1).unwrap().insert_table(0, t);
    let cs = compose_story(&d, frames[0].1, &ComposeOptions::default());
    // Frame i is on page i + 1.
    let page_of = |row: usize| cs.frames.iter().position(|f| f.tables.iter().any(|t| t.rows.iter().any(|r| r.0 == row))).map(|fi| fi + 1);
    assert_eq!(page_of(0), Some(1));
    assert!(page_of(1).is_some_and(|p| p % 2 == 0 && p > 2), "row 1 on page {:?}", page_of(1));
}

#[test]
fn table_cells_hit_test_and_place_carets() {
    let (d, sid, _) = table_doc(Rect::new(0.0, 0.0, 300.0, 1000.0), filled(2, 3, 0, 300.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let c = cs.frames[0].tables[0].cell(1, 2).unwrap().clone();
    let p = Point::new(c.rect.x1 - 2.0, c.rect.center().y);
    let (t, r, col, b) = hit_cell(&cs, 0, p).unwrap();
    assert_eq!((t, r, col), (77, 1, 2));
    assert_eq!(b, "R1C2".len());
    let (fi, x, bl, _, _) = cell_caret(&cs, 77, 1, 2, 0).unwrap();
    assert_eq!(fi, 0);
    assert!(c.rect.contains(Point::new(x + 0.1, bl - 1.0)));
    // Outside every cell: no cell.
    assert!(hit_cell(&cs, 0, Point::new(1.0, 1.0)).is_none());
    // The anchor has a caret position (after the table).
    let a = d.story(sid).unwrap().table_anchor(77).unwrap();
    assert!(caret(&cs, a).is_some());
}

#[test]
fn table_fills_and_merged_cells() {
    let mut t = filled(4, 3, 1, 300.0);
    t.options.alt_rows = Some(designcraft_doc::AltFills { first: 1, next: 1, ..Default::default() });
    t.cell_mut(0, 0).unwrap().fill = "[Black]".into();
    t.merge(designcraft_doc::CellRange::new(1, 1, 2, 2)).unwrap();
    let (d, sid, _) = table_doc(Rect::new(0.0, 0.0, 300.0, 1000.0), t);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let tf = &cs.frames[0].tables[0];
    assert!(tf.cell(0, 0).unwrap().fill.is_some());
    assert!(tf.cell(0, 1).unwrap().fill.is_none(), "header rows don't alternate");
    assert!(tf.cell(1, 0).unwrap().fill.is_some());
    assert!(tf.cell(2, 0).unwrap().fill.is_none());
    let m = tf.cell(1, 1).unwrap();
    let both = tf.cell(1, 0).unwrap().rect.height() + tf.cell(2, 0).unwrap().rect.height();
    assert!((m.rect.height() - both).abs() < 1e-6);
    assert!(tf.cell(2, 2).is_none());
    assert_eq!(tf.cells.len(), 15 - 3);
}

#[test]
fn tab_leaders_fill_the_gap() {
    let mut doc = designcraft_doc::Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = doc.default_layer();
    let pf = designcraft_doc::ParaFormat {
        para: designcraft_doc::ParaAttrs {
            tabs: Some(vec![designcraft_doc::TabStop { position: 200.0, align: TabAlign::Right, leader: ".".into(), align_on: String::new() }]),
            ..Default::default()
        },
        ..Default::default()
    };
    let (_, sid) =
        doc.add_text_frame(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Rect::new(0.0, 0.0, 300.0, 100.0), lid, "Intro\t12", pf).unwrap();
    let cs = crate::compose_story(&doc, sid, &Default::default());
    let line = &cs.frames[0].lines[0];
    let dots: Vec<&crate::PlacedGlyph> = line.glyphs.iter().filter(|g| g.len == 0 && g.visible).collect();
    assert!(dots.len() > 20, "{} leader glyphs", dots.len());
    let last_dot = dots.iter().map(|g| g.x).fold(0.0, f64::max);
    let num_x = line.glyphs.iter().find(|g| g.byte == 6).unwrap().x;
    assert!(last_dot < num_x, "leaders stop before the page number");
}

#[test]
fn indent_to_here_starts_the_paragraphs_later_lines_at_the_character() {
    // "1.", Indent to Here, then text long enough to wrap: every line after the first starts
    // where the character sits, in this frame and the next one (#2080).
    let text = format!("1.\u{e005}{}", [LOREM; 3].join(" "));
    let para = ParaAttrs { left_indent: Some(6.0), ..Default::default() };
    let (mut d, sid, a) = doc_with(&text, Rect::new(72.0, 36.0, 272.0, 96.0), para.clone());
    let lid = d.default_layer();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, 200.0, 272.0, 800.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(a, b).unwrap();
    let cs = compose_story(&d, sid, &Default::default());
    assert!(!cs.is_overset());
    assert!(cs.frames[0].lines.len() > 1 && !cs.frames[1].lines.is_empty(), "the text wraps into the second frame");
    let lines = all_lines(&cs);
    let here = lines[0].glyphs.iter().find(|g| g.byte == 2 && g.len > 0).unwrap().x;
    assert!(here > 72.0 + 6.0 + 1.0, "the character follows the number");
    for (i, line) in lines.iter().enumerate().skip(1) {
        let start = line.glyphs.iter().find(|g| g.visible).unwrap().x;
        assert!((start - here).abs() < 0.01, "line {i} starts at {start}, not at the indent {here}");
        assert!(line.end_x <= 272.0 + 0.01, "line {i} fits the narrower measure");
    }
    // Without the character the later lines keep the paragraph's own indent.
    let (plain, psid, _) = doc_with(&text.replace('\u{e005}', " "), Rect::new(72.0, 36.0, 272.0, 400.0), para);
    let pcs = compose_story(&plain, psid, &Default::default());
    let start = pcs.frames[0].lines[1].glyphs.iter().find(|g| g.visible).unwrap().x;
    assert!((start - 78.0).abs() < 0.01, "plain second line starts at {start}");
}

/// Where each line after the first starts, and the Indent to Here character's x on the first.
fn indent_to_here_starts(text: &str, para: ParaAttrs) -> (f64, Vec<f64>) {
    let (d, sid, _) = doc_with(text, Rect::new(72.0, 36.0, 272.0, 600.0), para);
    let cs = compose_story(&d, sid, &Default::default());
    let lines = all_lines(&cs);
    assert!(lines.len() > 4, "the text wraps");
    let byte = text.find('\u{e005}').unwrap();
    let here = lines[0].glyphs.iter().find(|g| g.byte == byte && g.len > 0).unwrap().x;
    let starts = lines.iter().skip(1).map(|l| l.glyphs.iter().find(|g| g.visible).unwrap().x).collect();
    (here, starts)
}

#[test]
fn indent_to_here_after_a_tab_hangs_the_text_after_the_number() {
    // The usual hanging number: "1.", a tab to the next stop, then Indent to Here.
    let tabs = vec![designcraft_doc::TabStop { position: 24.0, align: TabAlign::Left, leader: String::new(), align_on: String::new() }];
    let (here, starts) = indent_to_here_starts(&format!("1.\t\u{e005}{LOREM}"), ParaAttrs { tabs: Some(tabs), ..Default::default() });
    assert!((here - (72.0 + 24.0)).abs() < 0.01, "the character sits at the tab stop: {here}");
    for (i, start) in starts.iter().enumerate() {
        assert!((start - here).abs() < 0.01, "line {} starts at {start}, not at {here}", i + 1);
    }
}

#[test]
fn indent_to_here_beside_a_drop_cap_is_not_indented_by_the_drop_cap_again() {
    // A three-line drop cap, then Indent to Here on the first line: the lines beside the drop
    // cap and the lines below it all start at the character, none further in.
    let (here, starts) = indent_to_here_starts(&format!("Drop \u{e005}{LOREM}"), drop_cap(3, 1));
    for (i, start) in starts.iter().enumerate() {
        assert!((start - here).abs() < 0.01, "line {} starts at {start}, not at {here}", i + 1);
    }
}

#[test]
fn indent_to_here_inside_the_drop_cap_indents_the_lines_below_it() {
    // A two-character drop cap whose second character is Indent to Here: the lines beside the
    // drop cap and the ones below it all start at the character, at the drop cap's edge.
    let (here, starts) = indent_to_here_starts(&format!("A\u{e005}{LOREM}"), drop_cap(3, 2));
    assert!(here > 72.0 + 10.0, "the character sits past the drop cap: {here}");
    assert!(starts.len() > 3, "lines below the drop cap");
    for (i, start) in starts.iter().enumerate() {
        assert!((start - here).abs() < 0.01, "line {} starts at {start}, not at {here}", i + 1);
    }
}

#[test]
fn indent_to_here_in_a_list_number_indents_to_the_generated_character() {
    // "^#.^i^t": the paragraph's later lines start where the number's Indent to Here sits,
    // right after "1.", not at the text after the tab.
    let mut para = numbered(designcraft_doc::NumberStyle::Arabic, "^#.^i^t");
    para.list_tab = Some(Some(36.0));
    let (d, sid, _) = doc_with(LOREM, Rect::new(72.0, 36.0, 272.0, 600.0), para);
    let cs = compose_story(&d, sid, &Default::default());
    let lines = all_lines(&cs);
    assert!(lines.len() > 3, "the text wraps");
    let label = |c: char| lines[0].glyphs.iter().find(|g| g.len == 0 && g.rendered_char == c).unwrap();
    let (dot, here) = (label('.'), label('\u{e005}').x);
    assert!((here - (dot.x + dot.adv)).abs() < 0.01, "the character follows the number: {here}");
    let text = lines[0].glyphs.iter().find(|g| g.len > 0).unwrap().x;
    assert!((text - (72.0 + 36.0)).abs() < 0.01 && here < text - 1.0, "the text after the tab is further in: {text}");
    for (i, line) in lines.iter().enumerate().skip(1) {
        let start = line.glyphs.iter().find(|g| g.visible).unwrap().x;
        assert!((start - here).abs() < 0.01, "line {i} starts at {start}, not at {here}");
    }
}

#[test]
fn indent_to_here_in_a_list_number_after_one_in_the_drop_cap_wins() {
    // The drop cap "A^i" sits at the indent and the number "1.^i" follows it on the first line,
    // so the number's character is the line's last one: the later lines start there, not at
    // the drop cap's.
    let mut para = ParaAttrs { drop_cap_lines: Some(3), drop_cap_chars: Some(2), ..numbered(designcraft_doc::NumberStyle::Arabic, "^#.^i^t") };
    para.list_tab = Some(Some(36.0));
    let (d, sid, _) = doc_with(&format!("A\u{e005}{LOREM}"), Rect::new(72.0, 36.0, 272.0, 600.0), para);
    let cs = compose_story(&d, sid, &Default::default());
    let lines = all_lines(&cs);
    assert!(lines.len() > 4, "the text wraps below the drop cap");
    let marker = |label: bool| lines[0].glyphs.iter().find(|g| g.rendered_char == '\u{e005}' && (g.len == 0) == label).unwrap().x;
    let (in_cap, in_label) = (marker(false), marker(true));
    assert!(in_label > in_cap + 1.0, "the number follows the drop cap: {in_cap} then {in_label}");
    for (i, line) in lines.iter().enumerate().skip(1) {
        let start = line.glyphs.iter().find(|g| g.visible).unwrap().x;
        assert!((start - in_label).abs() < 0.01, "line {i} starts at {start}, not at {in_label}");
    }
}

#[test]
fn indent_to_here_in_a_right_to_left_paragraph_indents_from_the_right() {
    // Hebrew words (the bidi classes decide the order; no Hebrew font has to be present): the
    // lines after the first end where the character sits, measured from the right edge.
    let words = "שלום עולם ".repeat(40);
    let text = format!("שלום \u{e005}{words}");
    let para = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::Right), ..Default::default() };
    let (d, sid, _) = doc_with(&text, Rect::new(72.0, 36.0, 272.0, 600.0), para);
    let cs = compose_story(&d, sid, &Default::default());
    let lines = all_lines(&cs);
    assert!(lines.len() > 3, "the text wraps");
    let byte = text.find('\u{e005}').unwrap();
    let here = lines[0].glyphs.iter().find(|g| g.byte == byte && g.len > 0).unwrap().x;
    assert!(here < 272.0 - 1.0, "the character follows the first word: {here}");
    let right_edge = |l: &Line| l.glyphs.iter().filter(|g| g.visible).map(|g| g.x + g.adv).fold(f64::MIN, f64::max);
    for (i, line) in lines.iter().enumerate().skip(1) {
        let end = right_edge(line);
        assert!((end - here).abs() < 0.01, "line {i} ends at {end}, not at {here}");
    }
}

#[test]
fn right_indent_tab_leaders_follow_stop_precedence_without_moving_text() {
    let text = "Intro\u{e006}12";
    let cases = [
        ("last interior", 0.0, vec![(200.0, "."), (80.0, "-")], Some('.')),
        ("first exterior", 0.0, vec![(380.0, "+"), (200.0, "-"), (320.0, ".")], Some('.')),
        ("at the margin", 0.0, vec![(300.0, "."), (80.0, "-")], Some('.')),
        ("no stops", 0.0, vec![], None),
        ("empty exterior", 0.0, vec![(200.0, "."), (320.0, ""), (350.0, "+")], None),
        ("empty interior", 0.0, vec![(80.0, "."), (200.0, "")], None),
        ("indented margin", 36.0, vec![(260.0, "-"), (280.0, "."), (340.0, "+")], Some('.')),
    ];
    for (name, right_indent, stops, expected) in cases {
        let tabs = stops
            .into_iter()
            .map(|(position, leader)| designcraft_doc::TabStop { position, align: TabAlign::Right, leader: leader.into(), align_on: String::new() })
            .collect();
        let para = ParaAttrs { tabs: Some(tabs), left_indent: Some(12.0), right_indent: Some(right_indent), ..Default::default() };
        // Translation and left/right indents distinguish the tab origin from line/absolute x.
        let (mut d, sid, _) = doc_with(text, Rect::new(72.0, 36.0, 372.0, 136.0), para);
        let cs = compose_story(&d, sid, &Default::default());
        assert!(!cs.is_overset(), "{name}");
        assert_eq!(cs.frames[0].lines.len(), 1, "{name}");
        let line = &cs.frames[0].lines[0];
        let tab = line.glyphs.iter().find(|g| g.byte == 5 && g.len > 0).unwrap();
        let leaders: Vec<_> = line.glyphs.iter().filter(|g| g.visible && g.len == 0).collect();
        assert_eq!(!leaders.is_empty(), expected.is_some(), "{name}");
        for g in leaders {
            assert_eq!(g.gid, g.face.get().glyph_for(expected.unwrap()), "{name}");
            let width = g.face.get().advance(g.gid) * g.sx;
            assert!(g.x >= tab.x - 0.01 && g.x + width <= tab.x + tab.adv + 0.01, "{name}: leader outside tab gap");
            assert_eq!(g.byte, tab.byte, "{name}");
        }
        assert!((line.end_x - (372.0 - right_indent)).abs() < 0.01, "{name}: number stays at the right margin");
        // Removing only the leaders must leave every source glyph and the line itself unchanged.
        for t in d.story_mut(sid).unwrap().paras[0].para.tabs.as_mut().unwrap() {
            t.leader.clear();
        }
        let plain = compose_story(&d, sid, &Default::default());
        assert_eq!(plain.frames[0].lines.len(), 1, "{name}");
        let plain_line = &plain.frames[0].lines[0];
        assert_eq!((&line.range, line.baseline, line.end_x), (&plain_line.range, plain_line.baseline, plain_line.end_x), "{name}");
        let source_positions = |l: &Line| {
            l.glyphs.iter().filter(|g| g.len > 0).map(|g| (g.byte, g.len, g.gid, g.x, g.y, g.adv, g.sx, g.sy, g.style)).collect::<Vec<_>>()
        };
        assert_eq!(source_positions(line), source_positions(plain_line), "{name}");
        assert_eq!(d.stories[&sid].text, text, "{name}: source text is not expanded");
    }
}

#[test]
fn right_indent_tab_leaders_use_the_tab_format_and_regular_tab_drawing() {
    let mut rendered = Vec::new();
    for ch in [story::RIGHT_INDENT_TAB, '\t'] {
        let text = format!("Intro{ch}12");
        let para = ParaAttrs {
            tabs: Some(vec![designcraft_doc::TabStop { position: 300.0, align: TabAlign::Right, leader: ".-".into(), align_on: String::new() }]),
            ..Default::default()
        };
        let (mut d, sid, _) = doc_with(&text, Rect::new(72.0, 36.0, 372.0, 136.0), para);
        d.story_mut(sid).unwrap().format_chars(5..5 + ch.len_utf8(), |f| {
            f.over.font_family = Some("Inter".into());
            f.over.size = Some(18.0);
            f.over.h_scale = Some(1.3);
            f.over.v_scale = Some(0.8);
            f.over.baseline_shift = Some(4.0);
            f.over.fill_tint = Some(0.4);
        });
        let cs = compose_story(&d, sid, &Default::default());
        assert!(!cs.is_overset());
        assert_eq!(cs.frames[0].lines.len(), 1);
        let line = &cs.frames[0].lines[0];
        let tab = line.glyphs.iter().find(|g| g.byte == 5 && g.len > 0).unwrap();
        let prefix = &line.glyphs[0];
        assert_ne!(tab.face.id(), prefix.face.id(), "tab uses its own font");
        assert_ne!(tab.style, prefix.style, "tab uses its own character formatting");
        assert_eq!(cs.styles[tab.style as usize].size, 18.0);
        assert_eq!(cs.styles[tab.style as usize].fill_tint, 0.4);
        let leaders: Vec<_> = line.glyphs.iter().filter(|g| g.visible && g.len == 0).collect();
        assert!(leaders.len() > 10);
        // The pattern may start or end part way (a glyph is set wherever it fits), so the first
        // glyph is either of the two.
        let dot = tab.face.get().glyph_for('.');
        let first_is_dot = leaders[0].gid == dot;
        for (i, g) in leaders.iter().enumerate() {
            assert_eq!(g.gid, tab.face.get().glyph_for(if (i % 2 == 0) == first_is_dot { '.' } else { '-' }));
            assert_eq!(g.face.id(), tab.face.id());
            assert_eq!((g.sx, g.sy, g.y, g.style, g.byte), (tab.sx, tab.sy, -4.0, tab.style, tab.byte));
            let width = g.face.get().advance(g.gid) * g.sx;
            assert!(g.x >= tab.x - 0.01 && g.x + width <= tab.x + tab.adv + 0.01);
        }
        rendered.push(leaders.iter().map(|g| (g.gid, g.x, g.y, g.sx, g.sy, g.style)).collect::<Vec<_>>());
    }
    assert_eq!(rendered[0], rendered[1], "right-indent and equivalent regular right tabs use the same leader drawing");
}

/// The leader glyphs `(index in the leader, x, advance)` of the line "A⇥12" with a right tab at
/// `position`, the advances of the leader's characters and the tab's gap (start, end).
fn leader_run(leader: &str, position: f64) -> (Vec<(usize, f64)>, Vec<f64>, f64, f64) {
    let para = ParaAttrs {
        tabs: Some(vec![designcraft_doc::TabStop { position, align: TabAlign::Right, leader: leader.into(), align_on: String::new() }]),
        ..Default::default()
    };
    let (d, sid, _) = doc_with("A\t12", Rect::new(0.0, 0.0, 300.0, 100.0), para);
    let cs = compose_story(&d, sid, &Default::default());
    let line = &cs.frames[0].lines[0];
    let tab = line.glyphs.iter().find(|g| g.byte == 1 && g.len > 0).unwrap();
    let chars: Vec<char> = leader.chars().collect();
    let face = tab.face.get();
    let advances = chars.iter().map(|&c| face.advance(face.glyph_for(c)) * tab.sx).collect();
    let set = line
        .glyphs
        .iter()
        .filter(|g| g.visible && g.len == 0)
        .map(|g| (chars.iter().position(|&c| face.glyph_for(c) == g.gid).unwrap(), g.x))
        .collect();
    (set, advances, tab.x, tab.x + tab.adv)
}

#[test]
fn a_leader_pattern_cut_by_the_gap_keeps_the_glyphs_that_fit() {
    // As measured in InDesign 2026 (Georgia 10 pt, leaders ". ", ".-", "* ", gap end moved in
    // quarter-point steps): leader glyphs sit on the grid of whole repeats and each is set when it
    // fits the gap, to within a tenth of a point, so a repeat cut by either end of the gap keeps
    // the glyphs inside it.
    for leader in [".-", ". ", "* "] {
        for step in 0..32 {
            let (set, adv, start, end) = leader_run(leader, 150.0 + f64::from(step) * 0.25);
            let n = adv.len();
            assert!(!set.is_empty(), "{leader:?} at step {step}");
            for &(k, x) in &set {
                assert!(
                    x >= start - 0.01 && x + adv[k] <= end + LEADER_FIT_TOLERANCE + 1e-6,
                    "{leader:?} step {step}: glyph {k} at {x} outside {start}..{end}"
                );
            }
            for w in set.windows(2) {
                assert_eq!(w[1].0, (w[0].0 + 1) % n, "{leader:?} step {step}: pattern order");
                assert!((w[1].1 - (w[0].1 + adv[w[0].0])).abs() < 1e-6, "{leader:?} step {step}: pattern spacing");
            }
            // Order and spacing hold when every glyph shifts by the same amount, so also pin the
            // grid itself: glyph k sits a whole number of repeats from the tab origin (the frame's
            // left edge here) plus the advances of the glyphs before it in the repeat, which is what
            // lines each leader up with the one above and below.
            let repeat: f64 = adv.iter().sum();
            for &(k, x) in &set {
                let repeats = (x - adv[..k].iter().sum::<f64>()) / repeat;
                assert!((repeats - repeats.round()).abs() * repeat < 1e-6, "{leader:?} step {step}: glyph {k} at {x} is off the grid of repeats");
            }
            // Nothing more fits at either end.
            let &(k, x) = set.last().unwrap();
            let next = (k + 1) % n;
            assert!(x + adv[k] + adv[next] > end + LEADER_FIT_TOLERANCE - 1e-6, "{leader:?} step {step}: a glyph still fits at the end");
            let &(k, x) = set.first().unwrap();
            let before = (k + n - 1) % n;
            assert!(x - adv[before] < start - 0.01 + 1e-6, "{leader:?} step {step}: a glyph still fits at the start");
        }
    }
}

#[test]
fn a_one_glyph_leader_is_set_when_it_overshoots_the_gap_end_by_up_to_the_tolerance() {
    // InDesign sets a single dot, dash or underscore that reaches 0.1 pt past the gap end as well
    // (its leader frames matched with that tolerance, not with a hundredth of a point). The glyph
    // that exactly fits stays; one a few hundredths over stays; one well over goes.
    for leader in [".", "-", "_"] {
        let (set, adv, _, end) = leader_run(leader, 200.0);
        let &(k, x) = set.last().unwrap();
        // Move the gap end to just touch the last glyph's end: the glyph that fits exactly.
        let over = x + adv[k] - end;
        let at = |overshoot: f64| leader_run(leader, 200.0 + over - overshoot).0.len();
        let exact = at(0.0);
        assert_eq!(exact, set.len(), "{leader:?}: a glyph that fits exactly is set");
        assert_eq!(at(0.05), exact, "{leader:?}: a glyph 0.05 pt past the end is set");
        assert_eq!(at(0.15), exact - 1, "{leader:?}: a glyph 0.15 pt past the end is not");
    }
}

#[test]
fn right_indent_tab_leaders_do_not_draw_when_the_gap_cannot_fit_a_pattern() {
    let text = "A\u{e006}B";
    let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &Default::default());
    let line = &cs.frames[0].lines[0];
    let natural: f64 = line.glyphs.iter().filter(|g| g.visible).map(|g| g.adv).sum();
    let first = &line.glyphs[0];
    let pattern_width = first.face.get().advance(first.face.get().glyph_for('-')) * first.sx;
    assert!(pattern_width > 0.01);
    for gap in [0.0, pattern_width / 2.0] {
        let para = ParaAttrs {
            tabs: Some(vec![designcraft_doc::TabStop { position: 1.0, align: TabAlign::Left, leader: "-".into(), align_on: String::new() }]),
            ..Default::default()
        };
        let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, natural + gap, 100.0), para);
        let cs = compose_story(&d, sid, &Default::default());
        assert!(!cs.is_overset());
        assert_eq!(cs.frames[0].lines.len(), 1);
        let line = &cs.frames[0].lines[0];
        let tab = line.glyphs.iter().find(|g| g.byte == 1 && g.len > 0).unwrap();
        assert!((tab.adv - gap).abs() < 1e-6);
        assert!(line.glyphs.iter().all(|g| g.len > 0 || !g.visible), "a partial leader pattern must not overlap adjacent text");
    }
}

#[test]
fn footnotes_sit_at_the_column_bottom_and_push_text() {
    // A short frame: without footnotes the text fills it; with two footnotes the body text
    // makes room and the footnotes stack against the bottom with a rule above.
    let text = format!("{LOREM} {LOREM} {LOREM}");
    let (mut d, sid, fid) = doc_with(&text, Rect::new(36.0, 36.0, 300.0, 236.0), ParaAttrs::default());
    let plain = compose_story(&d, sid, &ComposeOptions::default());
    let plain_lines = plain.frames[0].lines.len();
    {
        let st = d.story_mut(sid).unwrap();
        st.insert_note(10, "First note, long enough to take two lines in this narrow frame for sure.", ParaFormat::default());
        st.insert_note(40, "Second note.", ParaFormat::default());
        st.check().unwrap();
    }
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let ft = cs.frame(fid).unwrap();
    assert_eq!(ft.notes.len(), 2);
    assert!(ft.lines.len() < plain_lines, "body text makes room: {} vs {plain_lines}", ft.lines.len());
    let (a, b) = (&ft.notes[0], &ft.notes[1]);
    assert_eq!(a.label, "1");
    assert_eq!(b.label, "2");
    assert!(a.rect.y1 <= b.rect.y0 + 1e-6, "stacked in order");
    let area = ft.columns[0];
    assert!((b.rect.y1 - area.y1).abs() < 1e-6, "last footnote ends at the column bottom");
    let last = ft.lines.last().unwrap();
    assert!(last.baseline + last.descent <= a.rect.y0 - d.footnote_options.space_before + 0.01, "text clears the footnotes");
    assert!(a.text.frames[0].lines.len() >= 2);
    // The rule sits above the first footnote.
    assert!(ft.decos.iter().any(|dc| (dc.rect.width() - 72.0).abs() < 1e-6 && dc.rect.y1 <= a.rect.y0 + 1e-6));
    // The reference shows its number as superscript glyphs in the text.
    let refs: Vec<&PlacedGlyph> = ft.lines.iter().flat_map(|l| l.glyphs.iter()).filter(|g| g.byte == 10 && g.len > 0).collect();
    assert_eq!(refs.len(), 1);
    // Numbering continues from options and restarts per page when asked.
    d.footnote_options.start_at = 5;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(cs.frames[0].notes[1].label, "6");
    // Hit testing and carets reach footnote text.
    let n = &cs.frames[0].notes[1];
    let (id, _) = hit_note(&cs, 0, Point::new(n.rect.x0 + 40.0, n.rect.y0 + 5.0)).unwrap();
    assert_eq!(id, n.id);
    assert!(note_caret(&cs, n.id, 0).is_some());
}

fn justified_content_clears_footnotes(mode: designcraft_doc::VerticalJustification, table: bool) {
    for span in [false, true] {
        let (mut d, sid, fid) = doc_with("First paragraph.\nSecond paragraph.", Rect::new(0.0, 0.0, 420.0, 240.0), ParaAttrs::default());
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
        d.footnote_options.span_columns = span;
        d.footnote_options.space_before = 60.0;
        let st = d.story_mut(sid).unwrap();
        st.insert_note(5, "Synthetic footnote.", ParaFormat::default());
        if table {
            let mut t = designcraft_doc::Table::new(77, 1, 1, 0, 0, 180.0);
            t.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
            t.rows[0].height = 90.0;
            st.insert_table(st.len(), t);
        }
        let top = compose_story(&d, sid, &ComposeOptions::default());
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = mode;

        let cs = compose_story(&d, sid, &ComposeOptions::default());

        assert!(!cs.is_overset());
        let ft = cs.frame(fid).unwrap();
        let original = top.frame(fid).unwrap();
        assert_eq!(ft.notes.len(), 1);
        assert_eq!(ft.notes[0].rect, original.notes[0].rect, "footnotes must not move");
        let limit = ft.notes[0].rect.y0 - d.footnote_options.space_before;
        assert!(ft.lines.iter().all(|l| l.baseline + l.descent <= limit + 0.01), "lines overlap footnotes in {mode:?}, span {span}");
        assert!(ft.tables.iter().flat_map(|t| &t.cells).all(|c| c.rect.y1 <= limit + 0.01), "cells overlap footnotes in {mode:?}, span {span}");
        assert!(ft.lines.last().unwrap().baseline > original.lines.last().unwrap().baseline + 0.01, "content must still move down");
        if table {
            assert_eq!(ft.tables.len(), 1);
            assert!(ft.tables[0].rect.y1 > original.tables[0].rect.y1 + 0.01, "table must still move down");
        }
    }
}

#[test]
fn bottom_justified_paragraphs_clear_footnotes() {
    justified_content_clears_footnotes(designcraft_doc::VerticalJustification::Bottom, false);
}

#[test]
fn bottom_justified_tables_clear_footnotes() {
    justified_content_clears_footnotes(designcraft_doc::VerticalJustification::Bottom, true);
}

#[test]
fn center_justified_tables_clear_footnotes() {
    justified_content_clears_footnotes(designcraft_doc::VerticalJustification::Center, true);
}

#[test]
fn vertically_justified_tables_clear_footnotes() {
    justified_content_clears_footnotes(designcraft_doc::VerticalJustification::Justify, true);
}

#[test]
fn vertical_justification_counts_table_fragment_bottoms() {
    use designcraft_doc::VerticalJustification::{Bottom, Center, Justify};
    let (mut d, sid, fid) = doc_with("Reference.", Rect::new(0.0, 0.0, 200.0, 240.0), ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    st.insert_note(5, "Synthetic footnote.", ParaFormat::default());
    let mut table = designcraft_doc::Table::new(77, 1, 1, 0, 0, 180.0);
    table.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
    table.rows[0].height = 120.0;
    st.insert_table(st.len(), table);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    for mode in [Bottom, Center, Justify] {
        let mut ft = cs.frame(fid).unwrap().clone();
        let t = &ft.tables[0];
        let (anchor, bottom, baseline) = (t.line, t.rect.y1, t.rect.y0);
        // Exercise a fragment extending below its anchor, without a later text line hiding it.
        ft.lines.truncate(anchor + 1);
        ft.lines[anchor].baseline = baseline;
        let mut spec = frame_specs(&d, sid).remove(0);
        spec.opts.vertical_justification = mode;

        vertical_justify(&mut ft, &spec, false, &d.footnote_options, &[], &[]);

        let moved = ft.lines[anchor].baseline - baseline;
        let limit = ft.notes[0].rect.y0 - d.footnote_options.space_before;
        assert!(moved > 0.01);
        assert!(bottom + moved <= limit + 0.01, "fragment overlaps footnotes in {mode:?}");
    }
}

/// Center, Bottom and Justify place the text between its first baseline (where Top sets it) and
/// its last baseline: Bottom and Justify put the last baseline on the bottom inset, or higher when
/// the inset is smaller than the descent so the descenders stay inside the frame, and Center
/// leaves as much room under the last baseline as above the first line (#1999).
#[test]
fn vertical_justification_measures_to_the_last_baseline() {
    use designcraft_doc::VerticalJustification::{self, Bottom, Center, Justify, Top};
    let compose_inset = |mode: VerticalJustification, first: FirstBaseline, bottom_inset: f64| {
        let (mut d, sid, fid) = doc_with("Typography\ngypsy", Rect::new(0.0, 0.0, 200.0, 300.0), ParaAttrs::default());
        let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
        o.vertical_justification = mode;
        o.first_baseline = first;
        o.inset = [6.0, 6.0, bottom_inset, 6.0];
        let area = frame_specs(&d, sid)[0].area;
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        (area, all_lines(&cs).iter().map(|l| (l.baseline, l.descent)).collect::<Vec<_>>())
    };
    let compose_with = |mode, first| compose_inset(mode, first, 9.0);
    for first in [FirstBaseline::Ascent, FirstBaseline::CapHeight] {
        let (area, top) = compose_with(Top, first);
        assert!((area.y1 - 291.0).abs() < 1e-9, "the bottom inset bounds the text area: {area:?}");
        assert_eq!(top.len(), 2);
        let last = |v: &[(f64, f64)]| v[v.len() - 1];

        let (_, bottom) = compose_with(Bottom, first);
        assert!((last(&bottom).0 - area.y1).abs() < 1e-6, "{first:?}: Bottom puts the last baseline on the inset: {bottom:?}");
        assert!(last(&bottom).0 + last(&bottom).1 > area.y1 + 1.0, "{first:?}: the descenders reach into the inset");
        assert!((bottom[1].0 - bottom[0].0 - (top[1].0 - top[0].0)).abs() < 1e-6, "{first:?}: Bottom keeps the leading");

        let (_, justify) = compose_with(Justify, first);
        assert!((justify[0].0 - top[0].0).abs() < 1e-6, "{first:?}: Justify keeps the first baseline: {justify:?}");
        assert!((last(&justify).0 - area.y1).abs() < 1e-6, "{first:?}: Justify puts the last baseline on the inset: {justify:?}");

        let (_, center) = compose_with(Center, first);
        let shift = center[0].0 - top[0].0;
        assert!(shift > 1.0);
        assert!((center[1].0 - top[1].0 - shift).abs() < 1e-6, "{first:?}: Center moves every line alike");
        assert!((area.y1 - last(&center).0 - shift).abs() < 1e-6, "{first:?}: Center leaves equal room above and below: {center:?}");

        // A bottom inset smaller than the descent: the last baseline stays above the inset, so the
        // descenders end on the frame's bottom edge (300 pt).
        for inset in [0.0, 1.0] {
            for mode in [Bottom, Justify] {
                let (area, lines) = compose_inset(mode, first, inset);
                let (b, desc) = last(&lines);
                assert!(desc > inset + 0.5);
                assert!(b < area.y1 - 0.5, "{first:?} {mode:?} inset {inset}: last baseline at {b}, inset at {}", area.y1);
                assert!((b + desc - 300.0).abs() < 1e-6, "{first:?} {mode:?} inset {inset}: descenders end at {}, frame at 300", b + desc);
            }
            // Center still leaves as much room under the last baseline as above the first line.
            let (area, top) = compose_inset(Top, first, inset);
            let (_, center) = compose_inset(Center, first, inset);
            let shift = center[0].0 - top[0].0;
            assert!((area.y1 - last(&center).0 - shift).abs() < 1e-6, "{first:?} Center inset {inset}: {center:?}");
        }
    }
}

/// With tight leading an earlier line's descenders can reach below the last baseline: Bottom keeps
/// them inside the text area, and only the last line's descenders hang into the bottom inset.
#[test]
fn vertical_justification_keeps_earlier_descenders_inside() {
    use designcraft_doc::VerticalJustification::{self, Bottom, Center, Justify};
    let compose_with = |mode: VerticalJustification| {
        let (mut d, sid, fid) = doc_with("Big\nx", Rect::new(0.0, 0.0, 200.0, 300.0), ParaAttrs::default());
        let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
        o.vertical_justification = mode;
        o.inset = [6.0; 4];
        let st = d.story_mut(sid).unwrap();
        st.format_chars(0..3, |f| f.over.size = Some(48.0));
        st.format_chars(4..5, |f| f.over.leading = Some(designcraft_doc::Leading::Points(2.0)));
        let area = frame_specs(&d, sid)[0].area;
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines: Vec<(f64, f64)> = all_lines(&cs).iter().map(|l| (l.baseline, l.descent)).collect();
        assert_eq!(lines.len(), 2);
        if mode != Justify {
            assert!(lines[0].0 + lines[0].1 > lines[1].0 + 1.0, "the first line's ink reaches below the last baseline: {lines:?}");
        }
        (area, lines[0].0 + lines[0].1, lines[1].0)
    };
    // Bottom moves both lines until the first line's ink meets the text area's bottom.
    let (area, ink, _) = compose_with(Bottom);
    assert!((ink - area.y1).abs() < 1e-6, "Bottom: first line's ink ends at {ink}, text area at {}", area.y1);
    // Center moves both lines, as far as the first line's ink allows.
    let (area, ink, _) = compose_with(Center);
    assert!(ink <= area.y1 + 1e-6, "Center: first line's ink ends at {ink}, text area at {}", area.y1);
    // Justify leaves the first line where it is, so the last baseline still reaches the inset.
    let (area, _, last) = compose_with(Justify);
    assert!((last - area.y1).abs() < 1e-6, "Justify: last baseline at {last}, text area at {}", area.y1);
}

/// With Align to Baseline Grid, Center and Bottom move the lines by whole grid steps, so every
/// line stays on the grid: Bottom puts the last baseline on the lowest grid line above the bottom
/// inset that keeps its descenders inside the frame, and Center on the grid line nearest the centered place. Justify keeps the first and last
/// lines on the grid and spreads the lines between them.
#[test]
fn vertical_justification_keeps_grid_aligned_lines_on_the_grid() {
    use designcraft_doc::GridAlign;
    use designcraft_doc::VerticalJustification::{self, Bottom, Center, Justify, Top};
    let compose_with = |mode: VerticalJustification, align: GridAlign| {
        let mut area = Rect::ZERO;
        let (lines, grid) = grid_doc("One\nTwo\nThree", ParaAttrs { grid_align: Some(align), ..Default::default() }, |d, sid| {
            let spec = frame_specs(d, sid).remove(0);
            area = spec.area;
            d.item_mut(spec.id).unwrap().text_frame_mut().unwrap().options.vertical_justification = mode;
        });
        (area, lines.iter().map(|l| l.baseline).collect::<Vec<_>>(), grid)
    };
    let (area, top, grid) = compose_with(Top, GridAlign::AllLines);
    let inc = grid.1;
    assert_eq!(top.len(), 3);
    assert!(top.iter().all(|&b| on_grid(b, grid)), "Top: {top:?}");
    assert!(!on_grid(area.y1, grid), "the bottom inset is between grid lines: {area:?}");
    // The frame has no bottom inset, so the last line's descenders end above the text area's
    // bottom.
    let desc = grid_doc("Three", ParaAttrs::default(), |_, _| {}).0[0].descent;
    assert!(desc > 1.0 && !on_grid(area.y1 - desc, grid), "descent {desc}");

    let (_, bottom, _) = compose_with(Bottom, GridAlign::AllLines);
    assert!(bottom.iter().all(|&b| on_grid(b, grid)), "Bottom keeps every line on the grid: {bottom:?}");
    let last = bottom[2];
    assert!(
        last + desc <= area.y1 + 1e-6 && last + desc > area.y1 - inc,
        "Bottom: last baseline {last} on the lowest grid line that keeps the descenders above {}",
        area.y1
    );
    assert!((bottom[1] - bottom[0] - (top[1] - top[0])).abs() < 1e-6, "Bottom keeps the leading");

    let (_, center, _) = compose_with(Center, GridAlign::AllLines);
    assert!(center.iter().all(|&b| on_grid(b, grid)), "Center keeps every line on the grid: {center:?}");
    let shift = center[0] - top[0];
    let ideal = (area.y1 - top[2]) / 2.0;
    assert!(shift > 1.0 && (shift - ideal).abs() <= inc / 2.0 + 1e-6, "Center: moved {shift}, centered at {ideal}");
    assert!(center[2] <= area.y1 + 1e-6);

    let (_, justify, _) = compose_with(Justify, GridAlign::AllLines);
    assert!((justify[0] - top[0]).abs() < 1e-6, "Justify keeps the first baseline: {justify:?}");
    assert!(on_grid(justify[2], grid), "Justify keeps the last line on the grid: {justify:?}");
    assert!(justify[2] + desc <= area.y1 + 1e-6 && justify[2] + desc > area.y1 - inc, "Justify: last baseline {} near {}", justify[2], area.y1);
    assert!((justify[1] - justify[0] - (justify[2] - justify[1])).abs() < 1e-6, "Justify spreads the lines evenly: {justify:?}");

    // First lines only: each paragraph here is one line, so Bottom keeps every line on the grid.
    let (_, first_only, _) = compose_with(Bottom, GridAlign::FirstLineOnly);
    assert!(first_only.iter().all(|&b| on_grid(b, grid)), "Bottom, first lines only: {first_only:?}");

    // Justify with a paragraph that wraps: with all lines aligned the last line lands on the grid;
    // with first lines only it is not a first line, so its descenders go down to the frame's
    // bottom.
    let wrapped = "The first line of this paragraph sits on the baseline grid, and the lines after it keep the leading they have.";
    let justify_wrapped = |align: GridAlign| {
        let (lines, _) = grid_doc(wrapped, ParaAttrs { grid_align: Some(align), ..Default::default() }, |d, sid| {
            let spec = frame_specs(d, sid).remove(0);
            d.item_mut(spec.id).unwrap().text_frame_mut().unwrap().options.vertical_justification = Justify;
        });
        lines.iter().map(|l| l.baseline).collect::<Vec<_>>()
    };
    let all = justify_wrapped(GridAlign::AllLines);
    assert!(all.len() >= 2, "the paragraph wraps: {all:?}");
    let last = all[all.len() - 1];
    assert!(on_grid(last, grid) && last + desc <= area.y1 + 1e-6 && last + desc > area.y1 - inc, "Justify, all lines: last baseline {last}");
    let first_lines = justify_wrapped(GridAlign::FirstLineOnly);
    assert!(first_lines.len() >= 2, "the paragraph wraps: {first_lines:?}");
    let last = first_lines[first_lines.len() - 1];
    assert!(
        (last + desc - area.y1).abs() < 1e-6 && !on_grid(last, grid),
        "Justify, first lines only: last baseline {last}, frame bottom at {}",
        area.y1
    );

    // Without grid alignment the last line's descenders go down to the frame's bottom.
    let (_, free, _) = compose_with(Bottom, GridAlign::None);
    assert!((free[2] + desc - area.y1).abs() < 1e-6, "Bottom without the grid: {free:?}");
}

/// A grid increment too small for the room to be counted in steps, or too large to double, leaves
/// a grid-aligned line at a finite place inside the text area with Bottom, Center and Justify.
#[test]
fn vertical_justification_with_an_extreme_grid_increment_stays_finite() {
    use designcraft_doc::GridAlign;
    use designcraft_doc::VerticalJustification::{self, Bottom, Center, Justify, Top};
    // The grid starts at the line's natural baseline, so the line sits on it before it moves.
    let (natural, grid) = grid_doc("One", ParaAttrs { grid_align: Some(GridAlign::None), ..Default::default() }, |_, _| {});
    let desc = natural[0].descent;
    let natural = natural[0].baseline;
    let start = natural - grid.0;
    let compose_with = |mode: VerticalJustification, inc: f64| {
        let mut area = Rect::ZERO;
        let (lines, _) = grid_doc("One", ParaAttrs { grid_align: Some(GridAlign::AllLines), ..Default::default() }, |d, sid| {
            let spec = frame_specs(d, sid).remove(0);
            area = spec.area;
            let opts = &mut d.item_mut(spec.id).unwrap().text_frame_mut().unwrap().options;
            opts.baseline_grid = Some(designcraft_doc::FrameBaselineGrid::new(start, inc));
            opts.vertical_justification = mode;
        });
        (area, lines[0].baseline)
    };
    for inc in [1e-310, 1e308] {
        let (_, top) = compose_with(Top, inc);
        assert!((top - natural).abs() < 1e-6, "Top with increment {inc:e}: baseline {top}, natural {natural}");
        for mode in [Bottom, Center, Justify] {
            let (area, b) = compose_with(mode, inc);
            assert!(b.is_finite() && b >= top - 1e-6 && b <= area.y1 + 1e-6, "{mode:?} with increment {inc:e}: baseline {b}, text area {area:?}");
        }
    }
    // A step far smaller than the room: Bottom takes the room as it does without a grid, down to
    // where the descenders meet the frame's bottom (no inset here).
    let (area, b) = compose_with(Bottom, 1e-310);
    assert!((b + desc - area.y1).abs() < 1e-6, "Bottom with a tiny increment: baseline {b}, text area {area:?}");
    // A step far larger than the room: the line does not move.
    let (_, b) = compose_with(Center, 1e308);
    assert!((b - natural).abs() < 1e-6, "Center with a huge increment: baseline {b}, natural {natural}");

    // A grid that starts away from the line, with a step too small to count the distance: the line
    // is placed as it is without a grid.
    for mode in [Top, Bottom, Center, Justify] {
        let mut area = Rect::ZERO;
        let (lines, _) = grid_doc("One", ParaAttrs { grid_align: Some(GridAlign::AllLines), ..Default::default() }, |d, sid| {
            let spec = frame_specs(d, sid).remove(0);
            area = spec.area;
            let opts = &mut d.item_mut(spec.id).unwrap().text_frame_mut().unwrap().options;
            opts.baseline_grid = Some(designcraft_doc::FrameBaselineGrid::new(start - 5.0, 1e-310));
            opts.vertical_justification = mode;
        });
        let b = lines[0].baseline;
        assert!(b.is_finite() && b >= natural - 1e-6 && b <= area.y1 + 1e-6, "{mode:?}, grid away from the line: baseline {b}, text area {area:?}");
        if mode == Top {
            assert!((b - natural).abs() < 1e-6, "Top, grid away from the line: baseline {b}, natural {natural}");
        }
    }

    // A grid whose first line is too far off to count the text area in its 0.7 pt steps: Bottom
    // takes the room as it does without a grid, down to where the descenders meet the frame's
    // bottom (no inset here).
    let mut area = Rect::ZERO;
    let (lines, _) = grid_doc("One", ParaAttrs { grid_align: Some(GridAlign::AllLines), ..Default::default() }, |d, sid| {
        let spec = frame_specs(d, sid).remove(0);
        area = spec.area;
        let opts = &mut d.item_mut(spec.id).unwrap().text_frame_mut().unwrap().options;
        opts.baseline_grid = Some(designcraft_doc::FrameBaselineGrid::new(-1.7e308, 0.7));
        opts.vertical_justification = Bottom;
    });
    let b = lines[0].baseline;
    assert!((b + desc - area.y1).abs() < 1e-6, "Bottom with a far-off grid: baseline {b}, text area {area:?}");
}

/// In a shaped frame that narrows and widens again, Align to Baseline Grid takes the grid step
/// nearest the place Bottom or Center would choose at which the line's slot fits the outline:
/// Bottom goes up past steps in the narrow part, and Center goes down a step when the step nearest
/// the middle is in the narrow part and the next one fits.
#[test]
fn vertical_justification_on_the_grid_skips_steps_that_leave_a_shaped_frame() {
    use designcraft_doc::GridAlign;
    use designcraft_doc::VerticalJustification::{self, Bottom, Center, Top};
    use designcraft_geom::{Anchor, PathData, Point, SubPath};
    // Full width down to 100 pt, a waist at 150 pt, full width again from 200 to 230 pt, then a
    // point at 300 pt.
    let pts = [(0.0, 0.0), (300.0, 0.0), (300.0, 100.0), (200.0, 150.0), (300.0, 200.0), (300.0, 230.0), (150.0, 300.0)];
    let pts: Vec<(f64, f64)> = pts.iter().copied().chain([(0.0, 230.0), (0.0, 200.0), (100.0, 150.0), (0.0, 100.0)]).collect();
    let compose_with = |mode: VerticalJustification, inc: f64| {
        let para = ParaAttrs { grid_align: Some(GridAlign::AllLines), ..Default::default() };
        let (mut d, sid, fid) = doc_with("Typography", Rect::new(0.0, 0.0, 300.0, 300.0), para);
        let it = d.item_mut(fid).unwrap();
        it.path = PathData::single(SubPath { anchors: pts.iter().map(|&(x, y)| Anchor::corner(Point::new(x, y))).collect(), closed: true });
        let o = &mut it.text_frame_mut().unwrap().options;
        o.inset = [0.0; 4];
        o.baseline_grid = Some(designcraft_doc::FrameBaselineGrid::new(0.0, inc));
        o.vertical_justification = mode;
        let grid = frame_specs(&d, sid)[0].grid.unwrap();
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let l = all_lines(&cs)[0];
        (grid, l.baseline, l.baseline - l.ascent)
    };
    let lower = |b: f64, band_top: f64| band_top >= 200.0 - 1e-6 && b <= 230.0 + 1e-6;

    // A 40 pt grid: the lowest room ends between 160 and 200 pt, and the steps above it down to
    // 120 pt put the line in the waist.
    let (grid, top, _) = compose_with(Top, 40.0);
    assert!(on_grid(top, grid), "Top: baseline {top} on the grid {grid:?}");
    let (_, b, band_top) = compose_with(Bottom, 40.0);
    assert!(on_grid(b, grid), "Bottom: baseline {b} on the grid {grid:?}");
    assert!(b <= 100.0 + 1e-6 || lower(b, band_top), "Bottom: the line's band {band_top}..{b} reaches into the narrow part");
    assert!(b > top, "Bottom moves the line down a grid step that fits: {b}, Top at {top}");

    // A 45 pt grid: the step nearest the middle puts the baseline at 180 pt, in the waist; the
    // step below it fits in the lower full-width part.
    let (grid, b, band_top) = compose_with(Center, 45.0);
    assert!(on_grid(b, grid), "Center: baseline {b} on the grid {grid:?}");
    assert!(lower(b, band_top), "Center: the line's band {band_top}..{b} is not in the lower full-width part");
}

/// A corner radius leaves a Cap Height first line where it sits in a rectangular frame, with Top
/// and with Center: a line's band above the text area isn't held to the frame's outline (#1999).
/// Center puts the last baseline halfway between where Top sets it and the bottom inset, also in
/// a frame too short for the descenders below it.
#[test]
fn a_corner_radius_keeps_a_cap_height_line_in_place() {
    use designcraft_doc::VerticalJustification::{self, Bottom, Center, Justify, Top};
    use designcraft_geom::corners::{CornerOptions, CornerShape};
    let mm = 72.0 / 25.4;
    let compose_tall = |height: f64, radius: f64, mode: VerticalJustification| {
        let rect = Rect::new(0.0, 0.0, 29.553 * mm, height);
        let (mut d, sid, fid) = doc_with("137mm", rect, ParaAttrs::default());
        let item = d.item_mut(fid).unwrap();
        item.corners = CornerOptions::uniform(CornerShape::Rounded, radius);
        let o = &mut item.text_frame_mut().unwrap().options;
        o.vertical_justification = mode;
        o.first_baseline = FirstBaseline::CapHeight;
        o.inset = [0.0; 4];
        d.story_mut(sid).unwrap().format_chars(0.."137mm".len(), |f| {
            f.over.size = Some(19.0);
            f.over.leading = Some(designcraft_doc::Leading::Points(19.0));
        });
        let spec = frame_specs(&d, sid).remove(0);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(!cs.is_overset());
        (spec.outline.is_some(), spec.area, cs.frames[0].lines[0].baseline)
    };
    let compose_with = |radius: f64, mode: VerticalJustification| compose_tall(9.593 * mm, radius, mode);
    let (square, area, top) = compose_with(0.0, Top);
    let (rounded, _, rounded_top) = compose_with(0.1 * mm, Top);
    assert!(!square && rounded, "only the radius gives the frame an outline");
    assert!((rounded_top - top).abs() < 1e-6, "Top: {rounded_top} with a radius, {top} without");
    let (_, _, center) = compose_with(0.0, Center);
    let (_, _, rounded_center) = compose_with(0.1 * mm, Center);
    assert!((center - (area.y1 + top) / 2.0).abs() < 1e-6, "Center: the last baseline halfway between {top} and {}: {center}", area.y1);
    assert!((rounded_center - center).abs() < 1e-6, "Center: {rounded_center} with a radius, {center} without");

    // Frames too short for the descenders under a centered last baseline.
    for height in [22.0, 20.0, 19.0] {
        let (_, area, top) = compose_tall(height, 0.0, Top);
        let (_, _, center) = compose_tall(height, 0.0, Center);
        assert!((center - (area.y1 + top) / 2.0).abs() < 1e-6, "{height} pt: Center at {center}, Top at {top}, inset at {}", area.y1);
        // A corner radius sets the line where the rectangular frame does.
        let (_, _, rounded_top) = compose_tall(height, 0.1 * mm, Top);
        assert!((rounded_top - top).abs() < 1e-6, "{height} pt: Top at {rounded_top} with a radius, {top} without");
    }

    // A corner radius doesn't change where Bottom and Justify put the last baseline: on the
    // bottom inset, as in a rectangular frame, with the descenders in the inset. Each radius is
    // smaller than the inset, so the rounded corner stays clear of the text area.
    for (insets, big) in [([6.0; 4], 4.0), ([0.0, 0.0, 12.0, 0.0], 6.0)] {
        for mode in [Bottom, Justify] {
            let compose_frame = |radius: f64| {
                let (mut d, sid, fid) = doc_with("Typography\ngypsy", Rect::new(0.0, 0.0, 200.0, 100.0), ParaAttrs::default());
                let item = d.item_mut(fid).unwrap();
                item.corners = CornerOptions::uniform(CornerShape::Rounded, radius);
                let o = &mut item.text_frame_mut().unwrap().options;
                o.vertical_justification = mode;
                o.inset = insets;
                let area = frame_specs(&d, sid)[0].area;
                let cs = compose_story(&d, sid, &ComposeOptions::default());
                (area, all_lines(&cs).iter().map(|l| l.baseline).collect::<Vec<_>>())
            };
            let (area, square) = compose_frame(0.0);
            for radius in [0.1 * mm, big] {
                let (_, rounded) = compose_frame(radius);
                assert_eq!(rounded.len(), square.len());
                for (r, s) in rounded.iter().zip(&square) {
                    assert!((r - s).abs() < 1e-6, "{mode:?} insets {insets:?} radius {radius}: {rounded:?} with a radius, {square:?} without");
                }
            }
            let last = square[square.len() - 1];
            assert!((last - area.y1).abs() < 1e-6, "{mode:?} insets {insets:?}: last baseline at {last}, inset at {}", area.y1);
        }
    }
}

/// A band that ends on a bottom edge of a shaped frame's outline is inside it, as one that starts
/// on a top edge is: down to the frame's bottom and down to a lobe's bottom.
#[test]
fn a_shaped_frame_holds_a_band_down_to_a_bottom_edge() {
    use designcraft_geom::BezPath;
    // A 100 pt square with a 50 pt wide lobe on the right down to 150 pt.
    let mut bp = BezPath::new();
    bp.move_to((0.0, 0.0));
    for p in [(100.0, 0.0), (100.0, 150.0), (50.0, 150.0), (50.0, 100.0), (0.0, 100.0)] {
        bp.line_to(p);
    }
    bp.close_path();
    let o = FrameOutline::new(&bp, 0.0).unwrap();
    assert_eq!(o.intervals(0.0, 100.0, 0.0, 20.0), vec![(0.0, 100.0)]);
    assert_eq!(o.intervals(0.0, 100.0, 80.0, 100.0), vec![(0.0, 100.0)]);
    assert_eq!(o.intervals(0.0, 100.0, 120.0, 150.0), vec![(50.0, 100.0)]);
    assert!(o.intervals(0.0, 100.0, 120.0, 150.5).is_empty());
}

/// At a corner where the outline steps in or out, a band keeps only the inside on its own side of
/// the corner: the side below it when the band starts there, the side above it when the band ends
/// there, and both sides when the band crosses it.
#[test]
fn a_shaped_frame_band_keeps_the_inside_on_its_side_of_a_corner() {
    use designcraft_geom::BezPath;
    let outline = |pts: &[(f64, f64)]| {
        let mut bp = BezPath::new();
        bp.move_to((0.0, 0.0));
        for &p in pts {
            bp.line_to(p);
        }
        bp.close_path();
        FrameOutline::new(&bp, 0.0).unwrap()
    };
    // A 100 pt square with a notch on the right from 50 pt down: 60 pt wide at 50 pt, widening to
    // 100 pt at the bottom.
    let notch = outline(&[(100.0, 0.0), (100.0, 50.0), (60.0, 50.0), (100.0, 100.0), (0.0, 100.0)]);
    assert_eq!(notch.intervals(0.0, 100.0, 50.0, 70.0), vec![(0.0, 60.0)]);
    assert_eq!(notch.intervals(0.0, 100.0, 40.0, 70.0), vec![(0.0, 60.0)]);
    assert_eq!(notch.intervals(0.0, 100.0, 20.0, 50.0), vec![(0.0, 100.0)]);
    // A 100 pt square whose right side narrows to 20 pt at 50 pt and steps back out to 100 pt there.
    let step = outline(&[(100.0, 0.0), (20.0, 50.0), (100.0, 50.0), (100.0, 100.0), (0.0, 100.0)]);
    assert_eq!(step.intervals(0.0, 100.0, 0.0, 100.0), vec![(0.0, 20.0)]);
    assert_eq!(step.intervals(0.0, 100.0, 0.0, 50.0), vec![(0.0, 20.0)]);
    assert_eq!(step.intervals(0.0, 100.0, 50.0, 100.0), vec![(0.0, 100.0)]);
}

/// In a shaped frame, Center, Bottom and Justify keep each moved line's slot inside the outline:
/// a triangle that narrows downward holds the lines where their slots still fit, and one that
/// widens downward lets Bottom and Justify put the last line's descenders on the frame's bottom.
/// The last line's descenders stay inside the outline where it narrows below them.
#[test]
fn vertical_justification_keeps_lines_inside_a_shaped_frame() {
    use designcraft_doc::VerticalJustification::{self, Bottom, Center, Justify};
    use designcraft_geom::{Anchor, PathData, Point, SubPath};
    let r = Rect::new(0.0, 0.0, 300.0, 300.0);
    let compose_with = |tri: [Point; 3], mode: VerticalJustification| {
        let (mut d, sid, fid) = doc_with("Typography\ngypsy", r, ParaAttrs::default());
        let it = d.item_mut(fid).unwrap();
        it.path = PathData::single(SubPath { anchors: tri.iter().map(|&p| Anchor::corner(p)).collect(), closed: true });
        let o = &mut it.text_frame_mut().unwrap().options;
        o.vertical_justification = mode;
        o.inset = [0.0; 4];
        let spec = frame_specs(&d, sid).remove(0);
        assert!(spec.outline.is_some());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines: Vec<Line> = all_lines(&cs).into_iter().cloned().collect();
        assert!(lines.len() >= 2, "{mode:?}: {lines:?}");
        (spec.area, lines)
    };
    // Narrowing downward: |x - 150| <= (300 - y) / 2 over each slot's band, from the line's top to
    // its baseline.
    let down = [Point::new(0.0, 0.0), Point::new(300.0, 0.0), Point::new(150.0, 300.0)];
    for mode in [Center, Bottom, Justify] {
        let (area, lines) = compose_with(down, mode);
        for (k, l) in lines.iter().enumerate() {
            let bottom = l.baseline;
            let top = (l.baseline - l.ascent).max(area.y0);
            for (x, y) in [(l.x0, top), (l.x1, top), (l.x0, bottom), (l.x1, bottom)] {
                assert!((x - 150.0).abs() <= (300.0 - y) / 2.0 + 1e-3, "{mode:?}: line {k} corner ({x}, {y}) outside the triangle: {lines:?}");
            }
        }
    }
    // Widening downward: moving down keeps every slot inside, so Bottom and Justify go down until
    // the last line's descenders reach the frame's bottom.
    let up = [Point::new(150.0, 0.0), Point::new(300.0, 300.0), Point::new(0.0, 300.0)];
    for mode in [Bottom, Justify] {
        let (area, lines) = compose_with(up, mode);
        let last = &lines[lines.len() - 1];
        assert!(last.descent > 1.0 && last.baseline < area.y1 - 1.0, "{mode:?}: {lines:?}");
        let ink = last.baseline + last.descent;
        assert!(ink <= area.y1 + 1e-6 && ink > area.y1 - 1e-3, "{mode:?}: descenders end at {ink}, frame bottom at {}: {lines:?}", area.y1);
    }

    // Narrowing at a waist, full width again from 200 to 260 pt, then a point: Bottom sets the
    // lines in the lower full-width part, past the waist.
    let pts = [(0.0, 0.0), (300.0, 0.0), (300.0, 100.0), (200.0, 150.0), (300.0, 200.0), (300.0, 260.0), (150.0, 300.0)];
    let pts: Vec<(f64, f64)> = pts.iter().copied().chain([(0.0, 260.0), (0.0, 200.0), (100.0, 150.0), (0.0, 100.0)]).collect();
    let (mut d, sid, fid) = doc_with("Typography\ngypsy", r, ParaAttrs::default());
    let it = d.item_mut(fid).unwrap();
    it.path = PathData::single(SubPath { anchors: pts.iter().map(|&(x, y)| Anchor::corner(Point::new(x, y))).collect(), closed: true });
    let o = &mut it.text_frame_mut().unwrap().options;
    o.vertical_justification = Bottom;
    o.inset = [0.0; 4];
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let (first, last) = (lines[0], lines[lines.len() - 1]);
    assert!(first.baseline - first.ascent >= 200.0 - 1e-6, "Bottom: first line top at {}", first.baseline - first.ascent);
    // The outline narrows below 260 pt, so the last line's descenders end there.
    let ink = last.baseline + last.descent;
    assert!(ink <= 260.0 + 1e-6 && ink > 260.0 - 1e-3, "Bottom: last baseline at {}, descenders end at {ink}", last.baseline);
}

/// The columns of a frame end on one baseline: a column whose last line Top already sets with
/// its descenders past the frame's bottom edge doesn't leave a shorter column higher.
#[test]
fn vertical_justification_ends_the_columns_on_one_baseline() {
    use designcraft_doc::VerticalJustification::{Bottom, Justify};
    for mode in [Bottom, Justify] {
        let (mut d, sid, fid) = doc_with(&["gypsy"; 7].join("\n"), Rect::new(0.0, 0.0, 300.0, 56.13), ParaAttrs::default());
        let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
        o.columns = 2;
        o.vertical_justification = mode;
        o.inset = [0.0; 4];
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        let last_of = |c: u32| lines.iter().filter(|l| l.column == c).map(|l| l.baseline).fold(f64::NEG_INFINITY, f64::max);
        assert!(lines.iter().any(|l| l.column == 1), "{mode:?}: {lines:?}");
        assert!((last_of(0) - last_of(1)).abs() < 1e-6, "{mode:?}: last baselines {} and {}", last_of(0), last_of(1));
    }
}

/// A column whose last line Top leaves with its descenders past the frame's bottom edge holds a
/// shorter column whose last line has a smaller descent: both end on the same baseline, so the
/// shorter column's descenders don't hang past the frame.
#[test]
fn vertical_justification_ends_columns_with_different_descents_on_one_baseline() {
    use designcraft_doc::VerticalJustification::{Bottom, Top};
    use designcraft_doc::{CharAttrs, CharFormat};
    let text = format!("gypsy{}x", designcraft_doc::story::COLUMN_BREAK);
    let compose_with = |mode, height: f64| {
        let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, height), ParaAttrs::default());
        let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
        o.columns = 2;
        o.vertical_justification = mode;
        o.inset = [0.0; 4];
        let s = d.story_mut(sid).unwrap();
        s.paras[0].chars = CharAttrs { size: Some(8.0), ..Default::default() };
        s.format_chars(0..5, |f: &mut CharFormat| f.over.size = Some(30.0));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).into_iter().cloned().collect::<Vec<Line>>()
    };
    let tall = compose_with(Top, 200.0);
    let first = tall.iter().find(|l| l.column == 0).unwrap();
    let second = tall.iter().find(|l| l.column == 1).unwrap();
    assert!(first.descent > second.descent + 1.0, "{tall:?}");
    // A frame 3 pt short of the first column's descenders under Top.
    let height = first.baseline + first.descent - 3.0;
    {
        let mode = Bottom;
        let lines = compose_with(mode, height);
        let base = |c: u32| lines.iter().filter(|l| l.column == c).map(|l| l.baseline).fold(f64::NEG_INFINITY, f64::max);
        assert!(lines.iter().any(|l| l.column == 1), "{mode:?}: {lines:?}");
        assert!((base(0) - base(1)).abs() < 1e-6, "{mode:?}: last baselines {} and {}", base(0), base(1));
        let low = lines.iter().filter(|l| l.column == 1).map(|l| l.baseline + l.descent).fold(f64::NEG_INFINITY, f64::max);
        assert!(low <= height + 1e-6, "{mode:?}: the shorter column's descenders end at {low}, frame bottom at {height}");
    }
}

/// A column whose last line Top leaves hanging a little past the frame's bottom edge holds another
/// column's last baseline, but not further than its own ink reaches: a last line with larger
/// descenders in the other column doesn't go lower than the held column's descenders.
#[test]
fn vertical_justification_does_not_pull_larger_descenders_past_the_held_columns_ink() {
    use designcraft_doc::VerticalJustification::{Bottom, Top};
    use designcraft_doc::{CharAttrs, CharFormat};
    let small = ["gypsy"; 9].join("\n");
    let text = format!("{small}{}gypsy", designcraft_doc::story::COLUMN_BREAK);
    let compose_with = |mode, height: f64| {
        let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, height), ParaAttrs::default());
        let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
        o.columns = 2;
        o.vertical_justification = mode;
        o.inset = [0.0; 4];
        let s = d.story_mut(sid).unwrap();
        s.paras[0].chars = CharAttrs { size: Some(8.0), ..Default::default() };
        let start = small.len() + designcraft_doc::story::COLUMN_BREAK.len_utf8();
        s.format_chars(start..start + 5, |f: &mut CharFormat| f.over.size = Some(30.0));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).into_iter().cloned().collect::<Vec<Line>>()
    };
    let ink_of = |lines: &[Line], c: u32| lines.iter().filter(|l| l.column == c).map(|l| l.baseline + l.descent).fold(f64::NEG_INFINITY, f64::max);
    let tall = compose_with(Top, 300.0);
    let first = tall.iter().rfind(|l| l.column == 0).unwrap();
    let second = tall.iter().find(|l| l.column == 1).unwrap();
    assert!(second.descent > first.descent + 1.0, "{tall:?}");
    // The first column's last line hangs 2 pt past the frame's bottom edge under Top.
    let height = first.baseline + first.descent - 2.0;
    assert!(second.baseline + second.descent < height, "{tall:?}");
    let lines = compose_with(Bottom, height);
    assert!(lines.iter().any(|l| l.column == 1), "{lines:?}");
    assert!(
        ink_of(&lines, 1) <= ink_of(&lines, 0) + 1e-6,
        "the larger descenders end at {}, the held column's at {}",
        ink_of(&lines, 1),
        ink_of(&lines, 0)
    );
}

/// In a shaped frame, each split sub-column's last line keeps its descenders inside the outline,
/// not only the last sub-column's: the lower left corner is cut off, and the first sub-column's
/// last line is set where its descenders still clear the cut.
#[test]
fn vertical_justification_keeps_split_sub_column_descenders_inside_a_shaped_frame() {
    use designcraft_doc::VerticalJustification::{Bottom, Justify};
    use designcraft_geom::{Anchor, PathData, Point, SubPath};
    let cfg = (2, 12.0, 0.0);
    let pts = [(0.0, 0.0), (300.0, 0.0), (300.0, 300.0), (60.0, 300.0), (0.0, 240.0)];
    for mode in [Bottom, Justify] {
        let (mut d, sid, fid, s) = split_doc(1, 0, Rect::new(0.0, 0.0, 300.0, 300.0), cfg);
        let it = d.item_mut(fid).unwrap();
        it.path = PathData::single(SubPath { anchors: pts.iter().map(|&(x, y)| Anchor::corner(Point::new(x, y))).collect(), closed: true });
        let o = &mut it.text_frame_mut().unwrap().options;
        o.columns = 2;
        o.vertical_justification = mode;
        o.inset = [0.0; 4];
        assert!(frame_specs(&d, sid)[0].outline.is_some());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let ft = &cs.frames[0];
        // The outline cuts the first sub-column's left side, so the sub-columns are told apart by their right edge.
        let subs = sub_columns(ft.columns[0], cfg);
        for (k, &(_, x1)) in subs.iter().enumerate() {
            let lines: Vec<&Line> = ft.lines.iter().filter(|l| l.para == s && (l.x1 - x1).abs() < 1e-6).collect();
            assert!(!lines.is_empty(), "{mode:?}: sub-column {k}");
            let last = lines.iter().max_by(|a, b| a.baseline.total_cmp(&b.baseline)).unwrap();
            let ink = last.baseline + last.descent;
            // The cut edge runs from (0, 240) to (60, 300): at the bottom of the descenders it is at x = ink - 240.
            assert!(ink < 240.0 || last.x0 >= ink - 240.0 - 1e-3, "{mode:?}: sub-column {k}: descenders end at {ink}, line starts at {}", last.x0);
            assert!(ink <= 300.0 + 1e-6, "{mode:?}: sub-column {k}: descenders end at {ink}");
        }
    }
}

/// A shaped frame whose bottom inset is smaller than the descent: the last line's descenders are
/// tested against the outline itself, so they reach into the outline's inset, as they reach into
/// the bottom inset of a rectangular frame.
#[test]
fn vertical_justification_lets_descenders_reach_into_a_shaped_frames_small_inset() {
    use designcraft_doc::VerticalJustification::{Bottom, Justify};
    use designcraft_geom::{Anchor, PathData, Point, SubPath};
    // Narrowing at a waist, full width again from 200 to 260 pt, then a point.
    let pts = [(0.0, 0.0), (300.0, 0.0), (300.0, 100.0), (200.0, 150.0), (300.0, 200.0), (300.0, 260.0), (150.0, 300.0)];
    let pts: Vec<(f64, f64)> = pts.iter().copied().chain([(0.0, 260.0), (0.0, 200.0), (100.0, 150.0), (0.0, 100.0)]).collect();
    for mode in [Bottom, Justify] {
        let (mut d, sid, fid) = doc_with("Typography\ngypsy", Rect::new(0.0, 0.0, 300.0, 300.0), ParaAttrs::default());
        let it = d.item_mut(fid).unwrap();
        it.path = PathData::single(SubPath { anchors: pts.iter().map(|&(x, y)| Anchor::corner(Point::new(x, y))).collect(), closed: true });
        let o = &mut it.text_frame_mut().unwrap().options;
        o.vertical_justification = mode;
        o.inset = [1.0; 4];
        assert!(frame_specs(&d, sid)[0].outline.is_some());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        let last = lines[lines.len() - 1];
        assert!(last.descent > 2.0, "{last:?}");
        // The outline narrows at 260 pt: the descenders reach below it, into the 1 pt inset, where
        // a check against the inset outline would stop them above it.
        let ink = last.baseline + last.descent;
        assert!(ink > 260.0 && ink <= 261.0 + 1e-6, "{mode:?}: last baseline at {}, descenders end at {ink}", last.baseline);
    }
}

/// In a shaped frame, Center and Bottom move every line until its slot reaches the outline at its
/// baseline: an earlier line's descenders may cross the outline, as the last line's do under
/// Center. A frame full width down to 20 pt and half width below it holds the first line's
/// baseline at 20 pt.
#[test]
fn vertical_justification_lets_earlier_descenders_cross_a_shaped_frame() {
    use designcraft_doc::VerticalJustification::{Bottom, Center};
    use designcraft_geom::{Anchor, PathData, Point, SubPath};
    let pts = [(0.0, 0.0), (300.0, 0.0), (300.0, 20.0), (150.0, 20.0), (150.0, 300.0), (0.0, 300.0)];
    for mode in [Center, Bottom] {
        let (mut d, sid, fid) = doc_with("Typography\ngypsy", Rect::new(0.0, 0.0, 300.0, 300.0), ParaAttrs::default());
        let it = d.item_mut(fid).unwrap();
        it.path = PathData::single(SubPath { anchors: pts.iter().map(|&(x, y)| Anchor::corner(Point::new(x, y))).collect(), closed: true });
        let o = &mut it.text_frame_mut().unwrap().options;
        o.vertical_justification = mode;
        o.inset = [0.0; 4];
        assert!(frame_specs(&d, sid)[0].outline.is_some());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        assert_eq!(lines.len(), 2, "{mode:?}: {lines:?}");
        let (first, last) = (lines[0], lines[1]);
        assert!((first.x1 - 300.0).abs() < 1e-6 && (last.x1 - 150.0).abs() < 1e-6, "{mode:?}: slots {lines:?}");
        assert!(first.descent > 1.0, "{mode:?}: {first:?}");
        assert!((first.baseline - 20.0).abs() < 1e-3, "{mode:?}: first baseline at {}, step at 20", first.baseline);
        assert!(last.baseline <= 300.0 + 1e-6, "{mode:?}: last baseline at {}", last.baseline);
    }
}

/// In a tall shaped frame, Bottom finds a band that the line fits in over less room than one step
/// of an even scan: in a frame that is half width from 40 pt down, apart from a full-width band
/// only 0.25 pt taller than the line with its descenders at 1,800 pt, the line moves into that
/// band.
#[test]
fn vertical_justification_finds_a_narrow_band_in_a_tall_shaped_frame() {
    use designcraft_doc::VerticalJustification::{self, Bottom, Top};
    use designcraft_geom::{Anchor, PathData, Point, SubPath};
    let compose_with = |pts: &[(f64, f64)], mode: VerticalJustification| -> Vec<Line> {
        let (mut d, sid, fid) = doc_with("Typography", Rect::new(0.0, 0.0, 300.0, 2000.0), ParaAttrs::default());
        let it = d.item_mut(fid).unwrap();
        if !pts.is_empty() {
            it.path = PathData::single(SubPath { anchors: pts.iter().map(|&(x, y)| Anchor::corner(Point::new(x, y))).collect(), closed: true });
        }
        let o = &mut it.text_frame_mut().unwrap().options;
        o.vertical_justification = mode;
        o.inset = [0.0; 4];
        assert_eq!(frame_specs(&d, sid)[0].outline.is_some(), !pts.is_empty());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(!cs.is_overset(), "{mode:?}");
        all_lines(&cs).into_iter().cloned().collect()
    };
    let (ascent, descent) = compose_with(&[], Top).first().map(|l| (l.ascent, l.descent)).unwrap();
    assert!(ascent > 1.0 && descent > 1.0, "ascent {ascent}, descent {descent}");
    let (y0, y1) = (1800.0, 1800.0 + ascent + descent + 0.25);
    let pts =
        [(0.0, 0.0), (300.0, 0.0), (300.0, 40.0), (150.0, 40.0), (150.0, y0), (300.0, y0), (300.0, y1), (150.0, y1), (150.0, 2000.0), (0.0, 2000.0)];
    let lines = compose_with(&pts, Bottom);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let l = &lines[0];
    assert!((l.x1 - 300.0).abs() < 1e-6, "slot {l:?}");
    assert!(l.baseline - l.ascent >= y0 - 1e-6 && l.baseline + l.descent <= y1 + 1e-6, "baseline at {}, band {y0}..{y1}", l.baseline);
}

/// In a shaped frame with a text wrap under the text, Center, Bottom and Justify keep the lines
/// inside the outline and out of the wrap together: in a triangle that widens downward, Bottom and
/// Justify put the last baseline on the wrap's top and Center moves half as far; in one that
/// narrows downward, the outline stops the lines above the wrap, where they stop without it.
#[test]
fn vertical_justification_keeps_a_shaped_frame_and_a_wrap_under_the_text_together() {
    use designcraft_doc::VerticalJustification::{self, Bottom, Center, Justify, Top};
    use designcraft_geom::{Anchor, PathData, Point, SubPath};
    let compose_with = |tri: [Point; 3], mode: VerticalJustification, bar: bool| {
        let (mut d, sid, fid) = doc_with("Typography\ngypsy", Rect::new(0.0, 0.0, 300.0, 300.0), ParaAttrs::default());
        let it = d.item_mut(fid).unwrap();
        it.path = PathData::single(SubPath { anchors: tri.iter().map(|&p| Anchor::corner(p)).collect(), closed: true });
        let o = &mut it.text_frame_mut().unwrap().options;
        o.vertical_justification = mode;
        o.inset = [0.0; 4];
        if bar {
            let lid = d.default_layer();
            let mut it = designcraft_doc::Item::new(
                ItemId(d.alloc()),
                lid,
                designcraft_doc::Shape::Rectangle,
                designcraft_geom::shapes::rectangle(Rect::new(0.0, 250.0, 300.0, 400.0)),
            );
            it.wrap.mode = WrapMode::JumpObject;
            d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(!cs.is_overset(), "{mode:?}");
        let lines: Vec<Line> = all_lines(&cs).into_iter().cloned().collect();
        assert!(lines.len() >= 2, "{mode:?}: {lines:?}");
        lines
    };
    let up = [Point::new(150.0, 0.0), Point::new(300.0, 300.0), Point::new(0.0, 300.0)];
    let top = compose_with(up, Top, true);
    let top_last = top[top.len() - 1].baseline;
    for mode in [Bottom, Justify] {
        let lines = compose_with(up, mode, true);
        let last = lines[lines.len() - 1].baseline;
        assert!((last - 250.0).abs() < 1e-3, "{mode:?}: last baseline at {last}, wrap top at 250: {lines:?}");
        for (k, l) in lines.iter().enumerate() {
            let bottom = l.baseline + l.descent;
            let top = l.baseline - l.ascent;
            for (x, y) in [(l.x0, top), (l.x1, top), (l.x0, bottom), (l.x1, bottom)] {
                assert!((x - 150.0).abs() <= y / 2.0 + 1e-3, "{mode:?}: line {k} corner ({x}, {y}) outside the triangle: {lines:?}");
            }
        }
    }
    let center = compose_with(up, Center, true);
    let center_last = center[center.len() - 1].baseline;
    assert!((center_last - (top_last + 250.0) / 2.0).abs() < 1e-3, "Center: last baseline at {center_last}, Top at {top_last}");

    let down = [Point::new(0.0, 0.0), Point::new(300.0, 0.0), Point::new(150.0, 300.0)];
    for mode in [Center, Bottom, Justify] {
        let with = compose_with(down, mode, true);
        let without = compose_with(down, mode, false);
        assert!(without[without.len() - 1].baseline < 250.0, "{mode:?}: {without:?}");
        assert_eq!(with.len(), without.len());
        for (a, b) in with.iter().zip(&without) {
            assert!((a.baseline - b.baseline).abs() < 1e-3, "{mode:?}: {with:?} with the wrap, {without:?} without");
        }
    }
}

#[test]
fn table_rows_clear_footnotes_and_continue_in_the_next_column() {
    for span in [false, true] {
        for row_height in [24.0, 150.0] {
            let (mut d, sid, fid) = doc_with("First paragraph.\nSecond paragraph.", Rect::new(0.0, 0.0, 420.0, 200.0), ParaAttrs::default());
            d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
            d.footnote_options.span_columns = span;
            let st = d.story_mut(sid).unwrap();
            st.insert_note(5, "First synthetic footnote.", ParaFormat::default());
            st.insert_note(25, "Second synthetic footnote.", ParaFormat::default());
            let mut table = designcraft_doc::Table::new(77, 8, 1, 0, 0, 180.0);
            for row in &mut table.rows {
                row.mode = designcraft_doc::RowHeightMode::Exactly;
                row.height = row_height;
            }
            st.insert_table(st.len(), table);
            let (next, _) =
                d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 220.0, 420.0, 1720.0), d.default_layer(), "", ParaFormat::default()).unwrap();
            d.thread(fid, next).unwrap();

            let cs = compose_story(&d, sid, &ComposeOptions::default());

            assert!(!cs.is_overset());
            let ft = cs.frame(fid).unwrap();
            assert_eq!(ft.notes.len(), 2);
            let top = ft.notes[0].rect.y0 - d.footnote_options.space_before;
            for frag in &ft.tables {
                if span || frag.column == 0 {
                    assert!(frag.cells.iter().all(|c| c.rect.y1 <= top + 0.01), "rows overlap footnotes: {:?}, top {top}", frag.rect);
                }
            }
            assert!(cs.frames.iter().skip(1).any(|f| !f.tables.is_empty()) || ft.tables.iter().any(|t| t.column == 1));
            let rows: Vec<_> = cs.frames.iter().flat_map(|f| &f.tables).flat_map(|t| &t.cells).filter(|c| !c.repeated).map(|c| c.row).collect();
            assert_eq!(rows, (0..8).collect::<Vec<_>>());
            if row_height == 150.0 {
                assert!(!ft.tables.iter().any(|t| t.column == 0), "the whole table moves when no row fits");
            }
        }
    }
}

#[test]
fn table_reports_overset_when_every_remaining_column_has_footnotes() {
    let (mut d, sid, fid) = doc_with("Reference.", Rect::new(0.0, 0.0, 420.0, 200.0), ParaAttrs::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 3;
    d.footnote_options.span_columns = true;
    d.footnote_options.space_before = 40.0;
    let st = d.story_mut(sid).unwrap();
    st.insert_note(5, "Synthetic spanning footnote.", ParaFormat::default());
    let mut table = designcraft_doc::Table::new(77, 2, 1, 0, 0, 100.0);
    for row in &mut table.rows {
        row.mode = designcraft_doc::RowHeightMode::Exactly;
        row.height = 90.0;
    }
    table.cells[0].row_span = 2;
    let anchor = st.insert_table(st.len(), table);

    let cs = compose_story(&d, sid, &ComposeOptions::default());

    assert!(cs.is_overset());
    assert_eq!(cs.overset_at, Some(anchor));
    let ft = cs.frame(fid).unwrap();
    assert_eq!(ft.notes.len(), 1);
    assert!(ft.notes[0].rect.y0 - d.footnote_options.space_before < 180.0);
    assert!(cs.frames.iter().all(|f| f.tables.is_empty()), "the unplaced row group must remain overset");
}

#[test]
fn table_cell_footnotes_fit_inside_the_row() {
    let (mut d, sid, _) = doc_with("", Rect::new(0.0, 0.0, 200.0, 200.0), ParaAttrs::default());
    let mut table = designcraft_doc::Table::new(77, 1, 1, 0, 0, 180.0);
    let cell = &mut table.cells[0];
    cell.text.insert(0, "Cell reference.");
    cell.text.insert_note(5, "Synthetic cell footnote.", ParaFormat::default());
    d.story_mut(sid).unwrap().insert_table(0, table);

    let cs = compose_story(&d, sid, &ComposeOptions::default());

    let cell = &cs.frames[0].tables[0].cells[0];
    assert!(!cell.overset);
    let frame = &cell.text.frames[0];
    assert_eq!(frame.notes.len(), 1);
    let note = &frame.notes[0];
    assert!(cell.origin.y + note.rect.y1 <= cell.clip.y1 + 0.01, "cell footnote must remain within the row");
    assert!(frame.lines.iter().all(|l| l.baseline + l.descent <= note.rect.y0 - d.footnote_options.space_before + 0.01));
}

#[test]
fn footnotes_stack_baseline_to_baseline() {
    // Single-line footnotes read as one text: consecutive baselines sit one leading (plus
    // Space Between Footnotes) apart, and only the last footnote's descent adds to the area.
    let text = format!("{LOREM} {LOREM} {LOREM} {LOREM}");
    for space_between in [0.0, 3.0] {
        let (mut d, sid, fid) = doc_with(&text, Rect::new(36.0, 36.0, 300.0, 236.0), ParaAttrs::default());
        d.footnote_options.space_between = space_between;
        d.footnote_options.space_before = 4.0;
        {
            let st = d.story_mut(sid).unwrap();
            for at in [60, 40, 20, 10] {
                st.insert_note(at, "Note.", ParaFormat::default());
            }
            st.check().unwrap();
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let ft = cs.frame(fid).unwrap();
        assert_eq!(ft.notes.len(), 4);
        let first_line = |n: &PlacedNote| {
            let lines = &n.text.frames[0].lines;
            assert_eq!(lines.len(), 1);
            lines[0].clone()
        };
        let baselines: Vec<f64> = ft.notes.iter().map(|n| n.origin.y + first_line(n).baseline).collect();
        let step = first_line(&ft.notes[1]).leading + space_between;
        for w in baselines.windows(2) {
            assert!((w[1] - w[0] - step).abs() < 1e-6, "baselines {baselines:?}, step {step}");
        }
        for w in ft.notes.windows(2) {
            assert!(w[0].rect.y1 <= w[1].rect.y0 + 1e-6, "rects stack in order");
        }
        // Area: first-baseline offset + (n - 1) steps + the last descent, ending at the column bottom.
        let col = ft.columns[0];
        let top = ft.notes[0].rect.y0;
        let (l0, l3) = (first_line(&ft.notes[0]), first_line(&ft.notes[3]));
        assert!((col.y1 - top - (l0.baseline + 3.0 * step + l3.descent)).abs() < 1e-6);
        assert!((ft.notes[3].rect.y1 - col.y1).abs() < 1e-6);
        // The body text fills the room left above the footnotes and their space before.
        let room = top - d.footnote_options.space_before;
        let last = ft.lines.last().unwrap();
        assert!(last.baseline + last.descent <= room + 0.01, "text clears the footnotes");
        assert!(last.baseline + last.leading + last.descent > room, "one more line wouldn't fit");
    }
}

#[test]
fn footnote_first_line_wraps_at_the_column_edge_after_its_number() {
    // InDesign sets the footnote number and separator as part of the first line: that line
    // wraps at the same right edge as the others, whatever the separator. A tab separator
    // reaches the footnote style's tab stop.
    let tab_at = |position: f64| {
        let stop = designcraft_doc::TabStop { position, align: TabAlign::Left, leader: String::new(), align_on: String::new() };
        ParaAttrs { tabs: Some(vec![stop]), ..Default::default() }
    };
    let right_edge = |l: &Line, source: &str| {
        let space = |g: &&PlacedGlyph| g.len > 0 && source.get(g.byte..).and_then(|s| s.chars().next()).is_some_and(char::is_whitespace);
        l.glyphs.iter().filter(|g| g.visible && !space(g)).map(|g| g.x + g.adv).fold(0.0, f64::max)
    };
    let cases =
        [("\t", tab_at(100.0)), ("\t", ParaAttrs::default()), (" ", ParaAttrs::default()), (".\u{2003}\u{2003}\u{2003}", ParaAttrs::default())];
    for (sep, para) in cases {
        let (mut d, sid, _) = doc_with("Short text.", Rect::new(36.0, 36.0, 300.0, 400.0), ParaAttrs::default());
        d.footnote_options.separator = sep.into();
        d.footnote_options.start_at = 1234;
        d.story_mut(sid).unwrap().insert_note(5, &LOREM.repeat(2), ParaFormat { para, ..Default::default() });
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let n = &cs.frames[0].notes[0];
        let width = n.rect.width();
        let lines = &n.text.frames[0].lines;
        assert!(lines.len() >= 3, "{sep:?}: {} lines", lines.len());
        for (i, l) in lines.iter().enumerate() {
            let right = right_edge(l, &n.source);
            assert!(right <= width + 0.01, "{sep:?}: line {i} ends at {right}, past the column's {width}");
        }
        assert!(lines[0].glyphs.first().is_some_and(|g| g.len == 0 && g.x < 1.0), "{sep:?}: the number leads line 0");
    }
    // The same holds for a tab in body text.
    let text = format!("Term\t{LOREM}");
    let (d, sid, _) = doc_with(&text, Rect::new(36.0, 36.0, 300.0, 400.0), tab_at(100.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let edge = cs.frames[0].columns[0].x1;
    assert!(right_edge(l, &text) <= edge + 0.01, "body line 0 ends at {}, past {edge}", right_edge(l, &text));
}

#[test]
fn footnote_line_at_column_top_still_sets() {
    // A note taller than the frame can't push its reference line forever.
    let (mut d, sid, _) = doc_with("Short text.", Rect::new(0.0, 0.0, 200.0, 40.0), ParaAttrs::default());
    let long = LOREM.repeat(3);
    d.story_mut(sid).unwrap().insert_note(5, &long, ParaFormat::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.frames[0].lines.is_empty());
    assert_eq!(cs.frames[0].notes.len(), 1);
}

#[test]
fn footnotes_span_columns_across_the_frame_bottom() {
    // Span Footnotes Across Columns: the note area runs under every column of the frame and each
    // column's text ends above it, also the columns before the one holding the reference.
    let text = [LOREM; 8].join(" ");
    let note = "A long footnote, long enough to wrap if it is set one column wide rather than across the frame.";
    let compose = |at: usize, span: bool| {
        let (mut d, sid, fid) = doc_with(&text, Rect::new(36.0, 36.0, 436.0, 236.0), ParaAttrs::default());
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
        d.footnote_options.span_columns = span;
        d.story_mut(sid).unwrap().insert_note(at, note, ParaFormat::default());
        let space_before = d.footnote_options.space_before;
        (compose_story(&d, sid, &ComposeOptions::default()), space_before)
    };
    let plain = compose(10, false).0;
    // A reference halfway down the second column.
    let in_col1 = plain.frames[0].lines.iter().filter(|l| l.column == 1).nth(5).unwrap().range.start + 5;
    for (at, ref_col) in [(10, 0), (in_col1, 1)] {
        let (cs, space_before) = compose(at, true);
        let ft = &cs.frames[0];
        let (c0, c1) = (ft.columns[0], ft.columns[1]);
        assert_eq!(ft.notes.len(), 1);
        let n = &ft.notes[0];
        assert_eq!(n.column, ref_col, "ref at {at}");
        assert!((n.rect.x0 - c0.x0).abs() < 1e-6 && (n.rect.x1 - c1.x1).abs() < 1e-6, "ref at {at}: note {:?} spans the frame", n.rect);
        assert!((n.rect.y1 - c0.y1).abs() < 1e-6, "ref at {at}: note ends at the frame bottom");
        for col in 0..2 {
            let last = ft.lines.iter().rfind(|l| l.column == col).unwrap();
            assert!(last.baseline + last.descent <= n.rect.y0 - space_before + 0.01, "ref at {at}: column {col} text clears the note");
        }
        assert!(n.text.frames[0].lines.iter().all(|l| l.x1 - l.x0 > c0.width() + 1.0), "ref at {at}: note set at the frame width");
    }
    // Off: the note stays in the column holding its reference.
    let n = &compose(in_col1, false).0.frames[0].notes[0];
    assert_eq!(n.column, 1);
    assert!((n.rect.x0 - plain.frames[0].columns[1].x0).abs() < 1e-6 && (n.rect.x1 - plain.frames[0].columns[1].x1).abs() < 1e-6);
}

#[test]
fn hj_severity_shades() {
    use crate::hj_severity;
    assert_eq!(hj_severity(1.0, 0.8, 1.33), 0);
    assert_eq!(hj_severity(1.4, 0.8, 1.33), 1);
    assert_eq!(hj_severity(1.6, 0.8, 1.33), 2);
    assert_eq!(hj_severity(2.5, 0.8, 1.33), 3);
    assert_eq!(hj_severity(0.6, 0.8, 1.33), 3);
}

#[test]
fn right_to_left_runs_are_ordered_visually() {
    // Hebrew between Latin words: the Hebrew letters read right to left.
    let text = "abc \u{5D0}\u{5D1}\u{5D2} def";
    let (d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 500.0, 200.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = all_lines(&cs)[0];
    let x_of = |byte: usize| l.glyphs.iter().find(|g| g.byte == byte).map(|g| g.x).unwrap();
    let (alef, bet, gimel) = (4, 6, 8);
    assert!(x_of(alef) > x_of(bet) && x_of(bet) > x_of(gimel), "Hebrew reversed");
    assert!(x_of(0) < x_of(gimel) && x_of(alef) < x_of(11), "Latin around it stays in place");
    // A right-to-left paragraph puts its first word on the right.
    let rtl = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), ..Default::default() };
    let (d, sid, _) = doc_with("\u{5D0}\u{5D1} abc", Rect::new(36.0, 36.0, 500.0, 200.0), rtl);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = all_lines(&cs)[0];
    let x_of = |byte: usize| l.glyphs.iter().find(|g| g.byte == byte).map(|g| g.x).unwrap();
    assert!(x_of(0) > x_of(5), "the Hebrew word (first in the text) is right of the Latin one");
    // Shaping keeps clusters in text order.
    let face = designcraft_fonts::FontDb::global().face(designcraft_fonts::DEFAULT_FAMILY, "Regular");
    let g = designcraft_fonts::shape(&face, "ab \u{5D0}\u{5D1}", &[], |c| c);
    assert!(g.windows(2).all(|w| w[0].cluster <= w[1].cluster), "{:?}", g.iter().map(|g| g.cluster).collect::<Vec<_>>());
}

/// #2884: tracking is space after the character in reading order. Right to left that is at its
/// left, between it and the character read after it, mirroring left to right.
#[test]
fn tracking_in_right_to_left_text_follows_the_character_in_reading_order() {
    use designcraft_doc::TextDirection;
    let lines = |text: &str, direction: TextDirection, align: Align, tracked: std::ops::Range<usize>| {
        let para = ParaAttrs { direction: Some(direction), align: Some(align), ..Default::default() };
        let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 500.0, 200.0), para);
        d.story_mut(sid).unwrap().format_chars(tracked, |f| f.over.tracking = Some(1000.0));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs)[0].clone()
    };
    let x_of = |l: &Line, byte: usize| l.glyphs.iter().find(|g| g.byte == byte && g.len > 0).map(|g| g.x).unwrap();
    let width = |l: &Line| l.glyphs.iter().map(|g| g.adv).sum::<f64>();
    // Alef, bet, gimel, dalet, he (two bytes each); tracking on bet.
    let text = "\u{5D0}\u{5D1}\u{5D2}\u{5D3}\u{5D4}";
    let bytes = [0, 2, 4, 6, 8];
    for align in [Align::Right, Align::Left] {
        let plain = lines(text, TextDirection::RightToLeft, align, 0..0);
        let tracked = lines(text, TextDirection::RightToLeft, align, 2..4);
        // Tracking 1000 is one em: what it adds to the line.
        let em = width(&tracked) - width(&plain);
        assert!(em > 1.0, "{align:?}: the tracking widens the line by {em}");
        // The space opens between bet and gimel (read after it); every other pair keeps its gap.
        for w in bytes.windows(2) {
            let gap = |l: &Line| x_of(l, w[0]) - x_of(l, w[1]);
            let want = if w[0] == 2 { gap(&plain) + em } else { gap(&plain) };
            assert!((gap(&tracked) - want).abs() < 0.01, "{align:?}: bytes {w:?} are {} apart, not {want}", gap(&tracked));
        }
        // Advances stay end to end on the line, so carets, selections and rules have no gap.
        let mut drawn: Vec<&PlacedGlyph> = tracked.glyphs.iter().filter(|g| g.len > 0).collect();
        drawn.sort_by(|a, b| a.x.total_cmp(&b.x));
        for w in drawn.windows(2) {
            assert!((w[0].x + w[0].adv - w[1].x).abs() < 0.01, "{align:?}: advances of bytes {} and {} don't meet", w[0].byte, w[1].byte);
        }
        // The caret after bet is at bet's left edge, the one before it at its right edge.
        assert!((crate::caret_x(&tracked, 4) - x_of(&tracked, 2)).abs() < 0.01, "{align:?}: caret after bet");
        assert!((crate::caret_x(&tracked, 2) - x_of(&tracked, 0)).abs() < 0.01, "{align:?}: caret before bet");
    }
    // Left to right, the same: the space opens between b and c.
    let plain = lines("abcde", TextDirection::LeftToRight, Align::Left, 0..0);
    let tracked = lines("abcde", TextDirection::LeftToRight, Align::Left, 1..2);
    let em = width(&tracked) - width(&plain);
    for (a, b) in [(0, 1), (1, 2), (2, 3), (3, 4)] {
        let gap = |l: &Line| x_of(l, b) - x_of(l, a);
        let want = if a == 1 { gap(&plain) + em } else { gap(&plain) };
        assert!((gap(&tracked) - want).abs() < 0.01, "left to right: bytes {a}, {b}");
    }
}

/// #2884 review: a justified line whose glyphs are scaled moves the tracking as scaled, so every
/// advance keeps the glyph's own share; and a right-to-left drop cap puts a letter's tracking at
/// its left, as the line does.
#[test]
fn right_to_left_tracking_follows_glyph_scaling_and_drop_caps() {
    use designcraft_doc::TextDirection;
    let rtl = |align: Align| ParaAttrs { direction: Some(TextDirection::RightToLeft), align: Some(align), ..Default::default() };
    let text = "\u{5D0}\u{5D1}\u{5D2}\u{5D3}\u{5D4}";
    // Two words, then a third the measure leaves for the next line.
    let words = format!("{text} \u{5D5}\u{5D6} {text}");
    let line = |para: ParaAttrs, width: f64, tracked: std::ops::Range<usize>| {
        let (mut d, sid, _) = doc_with(&words, Rect::new(0.0, 0.0, width, 200.0), para);
        d.story_mut(sid).unwrap().format_chars(tracked, |f| f.over.tracking = Some(1000.0));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs)[0].clone()
    };
    let glyph = |l: &Line, byte: usize| l.glyphs.iter().find(|g| g.byte == byte && g.len > 0).cloned().unwrap();
    // The first two words on a line of their own, justified by scaling their glyphs about a third
    // (the word space is fixed).
    let plain = line(rtl(Align::Right), 500.0, 2..4);
    let two: f64 = plain.glyphs.iter().filter(|g| g.byte < 15).map(|g| g.adv).sum();
    let scaled = ParaAttrs {
        glyph_scale_min: Some(1.0),
        glyph_scale_max: Some(2.0),
        word_space_max: Some(1.0),
        word_space_min: Some(1.0),
        ..rtl(Align::RightJustified)
    };
    let just = line(scaled, two * 1.3, 2..4);
    assert!(just.range.end <= 16, "the first two words are a line of their own: {:?}", just.range);
    for byte in [0, 2, 4, 6, 8, 11, 13] {
        let (p, j) = (glyph(&plain, byte), glyph(&just, byte));
        let k = j.sx / p.sx;
        assert!(k > 1.05, "byte {byte}: the glyph is scaled by {k}");
        assert!((j.adv - p.adv * k).abs() < 0.01, "byte {byte}: advance {} is not {} scaled by {k}", j.adv, p.adv);
    }
    // A two-letter drop cap with tracking on its first letter (alef): the space opens between alef
    // and bet, read after it, and their advances still meet.
    let cap = |tracked: std::ops::Range<usize>| {
        let para = ParaAttrs { drop_cap_lines: Some(2), drop_cap_chars: Some(2), ..rtl(Align::Right) };
        let (mut d, sid, _) = doc_with(&format!("{text} {}", "\u{5D5}".repeat(200)), Rect::new(0.0, 0.0, 300.0, 400.0), para);
        d.story_mut(sid).unwrap().format_chars(tracked, |f| f.over.tracking = Some(1000.0));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs)[0].clone()
    };
    let (untracked, tracked) = (cap(0..0), cap(0..2));
    let (a0, b0, a1, b1) = (glyph(&untracked, 0), glyph(&untracked, 2), glyph(&tracked, 0), glyph(&tracked, 2));
    assert!(a1.x > b1.x, "alef is right of bet");
    let em = (a1.x - b1.x) - (a0.x - b0.x);
    assert!(em > 1.0, "the tracking opens a space between alef and bet: {em}");
    assert!((b1.x + b1.adv - a1.x).abs() < 0.01, "bet's advance meets alef: {} vs {}", b1.x + b1.adv, a1.x);
    assert!((a1.adv - a0.adv).abs() < 0.01, "alef's advance is its own: {} vs {}", a1.adv, a0.adv);
}

#[test]
fn bidi_matches_the_reference_order() {
    use unicode_bidi::{BidiInfo, Level};
    let text = "English then \u{645}\u{631}\u{62D}\u{628}\u{627} \u{628}\u{627}\u{644}\u{639}\u{627}\u{644}\u{645} 123 and \u{5E9}\u{5DC}\u{5D5}\u{5DD} \u{5E2}\u{5D5}\u{5DC}\u{5DD} end.";
    for rtl in [false, true] {
        let dir = if rtl { designcraft_doc::TextDirection::RightToLeft } else { designcraft_doc::TextDirection::LeftToRight };
        let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 2000.0, 200.0), ParaAttrs { direction: Some(dir), ..Default::default() });
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let l = all_lines(&cs)[0];
        // Characters by glyph x (one glyph per character in this text).
        let mut gs: Vec<_> = l.glyphs.iter().filter(|g| g.len > 0).collect();
        gs.sort_by(|a, b| a.x.total_cmp(&b.x));
        let ours: String = gs.iter().map(|g| text[g.byte..].chars().next().unwrap()).collect();
        let info = BidiInfo::new(text, Some(if rtl { Level::rtl() } else { Level::ltr() }));
        let reference = info.reorder_line(&info.paragraphs[0], 0..text.len()).to_string();
        assert_eq!(ours, reference, "rtl={rtl}");
    }
}

#[test]
fn carets_in_right_to_left_text_follow_the_drawing() {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    // "abc" then an Arabic word, in a left-to-right paragraph.
    let text = "abc سلام";
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 400.0, 200.0), lid, text, ParaFormat::default()).unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let ar = text.find('س').unwrap();
    assert!(l.glyphs.iter().filter(|g| g.len > 0 && g.byte >= ar).all(|g| g.rtl));
    assert!(l.glyphs.iter().filter(|g| g.byte < 3).all(|g| !g.rtl));
    let x = |p: usize| caret(&cs, p).unwrap().1;
    // The Arabic word starts at its right edge and runs left.
    let after = ar + 'س'.len_utf8();
    assert!(x(after) < x(ar), "{} {}", x(after), x(ar));
    assert!(x(text.len()) < x(ar));
    // Arrow keys move as drawn: the word's start is at its right edge, so Left steps into it.
    assert_eq!(visual_step(&cs, ar, true), Some(after));
    assert_eq!(visual_step(&cs, after, false), Some(ar));
    // Latin text has no right-to-left glyphs.
    let (_, s2) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 300.0, 400.0, 400.0), lid, "abc", ParaFormat::default()).unwrap();
    assert_eq!(visual_step(&compose_story(&d, s2, &ComposeOptions::default()), 1, true), None);
    // A click at the word's right edge puts the caret at its start.
    let hx = x(ar) - 0.1;
    assert_eq!(hit(&cs, 0, Point::new(hx, l.baseline)), Some(ar));
}

#[test]
fn kashidas_stretch_justified_arabic_before_spaces() {
    check_kashida_justification(FontDb::global(), false);
}

#[test]
fn kashidas_without_tatweel_fall_back_to_spaces() {
    // A private database excludes host fonts without mutating the global database
    // used by parallel tests. Bundled Latin/Japanese fonts have no tatweel.
    let db = FontDb::with_font_dirs(Vec::new());
    db.set_system_fallback(false);
    check_kashida_justification(&db, true);
}

fn check_kashida_justification(db: &FontDb, require_fallback: bool) {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let text = "بسم الله الرحمن الرحيم الحمد لله رب العالمين الرحمن الرحيم مالك يوم الدين اياك نعبد واياك نستعين";
    let pf = ParaFormat {
        para: ParaAttrs { align: Some(Align::RightJustified), direction: Some(designcraft_doc::TextDirection::RightToLeft), ..Default::default() },
        ..Default::default()
    };
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 260.0, 400.0), lid, text, pf).unwrap();
    // The Arabic is drawn from a fallback font when the database has one.
    d.settings.glyph_fallback = true;
    let composed = |d: &Document| compose_with_db(d, d.story(sid).unwrap(), &frame_specs(d, sid), &ComposeOptions::default(), db);
    let first = |d: &Document| composed(d).frames[0].lines[0].clone();
    let with = first(&d);
    assert!(composed(&d).frames[0].lines.len() > 1);
    let lacks_tatweel = with.glyphs.iter().all(|g| g.face.glyph_for('\u{0640}') == 0);
    if require_fallback {
        assert!(lacks_tatweel);
    }
    // Spaces keep (about) their natural width; the joins took the extra length.
    let space_w = |l: &Line| l.glyphs.iter().filter(|g| g.len > 0 && text[g.byte..].starts_with(' ')).map(|g| g.adv).fold(0.0, f64::max);
    d.story_mut(sid).unwrap().paras[0].para.kashidas = Some(false);
    let without = first(&d);
    if lacks_tatweel {
        // No legal elongation can be drawn: enabling kashidas must preserve
        // the same space justification as disabling them.
        assert_eq!(with.glyphs.len(), without.glyphs.len());
        for (a, b) in with.glyphs.iter().zip(&without.glyphs) {
            assert_eq!((a.byte, a.gid, a.x, a.adv), (b.byte, b.gid, b.x, b.adv));
        }
    } else {
        assert!(space_w(&with) < space_w(&without) - 0.5, "{} {}", space_w(&with), space_w(&without));
    }
    // Both fill the measure: the line's (visually last) glyph reaches the left edge either way.
    let left = |l: &Line| l.glyphs.iter().filter(|g| g.len > 0).map(|g| g.x).fold(f64::MAX, f64::min);
    assert!((left(&with) - left(&without)).abs() < 1.0, "{} {}", left(&with), left(&without));
    // Tatweels are drawn in the gaps when the font has one.
    if with.glyphs.iter().any(|g| g.len == 0 && g.gid != 0) {
        assert!(with.glyphs.len() > without.glyphs.len());
    }
}

#[test]
fn digits_option_draws_figures_in_another_script() {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 400.0, 200.0), lid, "No. 2024", ParaFormat::default()).unwrap();
    let plain = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.clone();
    d.story_mut(sid).unwrap().format_chars(0..8, |f| f.over.digits = Some(designcraft_doc::Digits::Hindi));
    let hindi = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.clone();
    // One glyph per digit, each still mapped to its own source character.
    let digits: Vec<_> = hindi.iter().filter(|g| g.byte >= 4 && g.len > 0).collect();
    assert_eq!(digits.iter().map(|g| (g.byte, g.len)).collect::<Vec<_>>(), [(4, 1), (5, 1), (6, 1), (7, 1)]);
    // The letters are untouched; the digits are other glyphs.
    assert_eq!(plain[0].gid, hindi[0].gid);
    let gid = |gs: &[PlacedGlyph], b: usize| gs.iter().find(|g| g.byte == b).map(|g| g.gid);
    assert_ne!(gid(&plain, 4), gid(&hindi, 4));
}

/// A font without a non-breaking hyphen of its own draws it as its hyphen-minus (not .notdef), and
/// the line still doesn't break there.
#[test]
fn a_non_breaking_hyphen_the_font_lacks_is_drawn_as_its_hyphen() {
    use designcraft_fonts::testing::font_mapping;
    let glyphs = [('1', '1'), ('K', 'K'), ('a', 'a'), ('n', 'n'), ('l', 'l'), ('-', '-'), (' ', ' ')];
    designcraft_fonts::FontDb::global().add_font(font_mapping("DC Test No NB Hyphen", &glyphs).unwrap());
    let compose = |text: &str, width: f64| {
        let (mut d, sid, _) = doc_with(text, Rect::new(100.0, 100.0, 100.0 + width, 300.0), ParaAttrs::default());
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some("DC Test No NB Hyphen".into()));
        compose_story(&d, sid, &ComposeOptions::default())
    };
    let gid = |cs: &ComposedStory, b: usize| cs.frames[0].lines[0].glyphs.iter().find(|g| g.byte == b).map(|g| g.gid);
    let nb = compose("1\u{2011}Kanal", 300.0);
    let plain = compose("1-Kanal", 300.0);
    assert_ne!(gid(&nb, 1), Some(0), "not the .notdef box");
    assert_eq!(gid(&nb, 1), gid(&plain, 1), "the font's own hyphen");
    // "Kanal 1‑Kanal" in a frame too narrow for it: the hyphen (byte 7) and the "K" after it (byte
    // 10) stay on one line, where a hyphen-minus would allow a break between them.
    let narrow = compose("Kanal 1\u{2011}Kanal", 40.0);
    let line_of = |b: usize| narrow.frames.iter().flat_map(|f| &f.lines).position(|l| l.glyphs.iter().any(|g| g.byte == b));
    assert!(narrow.frames.iter().map(|f| f.lines.len()).sum::<usize>() > 1, "the frame is narrow enough to break the line");
    assert_eq!(line_of(7), line_of(10));
}

/// Generated text (here a section marker) with a non-breaking hyphen the font lacks: drawn as its
/// hyphen-minus too, the glyph's generated text keeping the original character.
#[test]
fn a_generated_non_breaking_hyphen_the_font_lacks_is_drawn_as_its_hyphen() {
    use designcraft_fonts::testing::font_mapping;
    let glyphs = [('1', '1'), ('K', 'K'), ('-', '-'), (' ', ' ')];
    designcraft_fonts::FontDb::global().add_font(font_mapping("DC Test No NB Hyphen Marker", &glyphs).unwrap());
    let text = format!("K {}", story::SECTION_MARKER);
    let (mut d, sid, _) = doc_with(&text, Rect::new(100.0, 100.0, 400.0, 200.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some("DC Test No NB Hyphen Marker".into()));
    let opts = ComposeOptions { section_marker: Some("1\u{2011}K".into()), ..Default::default() };
    let glyphs = compose_story(&d, sid, &opts).frames[0].lines[0].glyphs.clone();
    let marker: Vec<_> = glyphs.iter().filter(|g| g.byte == 2).collect();
    assert_eq!(marker.len(), 3, "{marker:?}");
    assert!(marker.iter().all(|g| g.gid != 0), "no .notdef box: {marker:?}");
    let texts: Vec<_> = marker.iter().map(|g| g.generated_text.as_deref().unwrap_or("")).collect();
    assert_eq!(texts.concat(), "1\u{2011}K");
    let plain = ComposeOptions { section_marker: Some("1-K".into()), ..Default::default() };
    let hyphen = compose_story(&d, sid, &plain).frames[0].lines[0].glyphs.iter().filter(|g| g.byte == 2).nth(1).map(|g| g.gid);
    assert_eq!(Some(marker[1].gid), hyphen, "the font's own hyphen");
}

/// The stand-in hyphen is shaped in its run, in story and generated text alike: kerning against its
/// neighbours and spaces come out exactly as for a typed hyphen-minus.
#[test]
fn a_stand_in_hyphen_composes_like_a_typed_hyphen() {
    use designcraft_fonts::testing::font_mapping;
    let glyphs = [('T', 'T'), ('A', 'A'), ('V', 'V'), ('o', 'o'), ('-', '-'), (' ', ' ')];
    designcraft_fonts::FontDb::global().add_font(font_mapping("DC Test No NB Hyphen Run", &glyphs).unwrap());
    let compose = |story: &str, marker: &str| {
        let text = format!("{story} {}", story::SECTION_MARKER);
        let (mut d, sid, _) = doc_with(&text, Rect::new(100.0, 100.0, 500.0, 200.0), ParaAttrs::default());
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some("DC Test No NB Hyphen Run".into()));
        let opts = ComposeOptions { section_marker: Some(marker.into()), ..Default::default() };
        let line = compose_story(&d, sid, &opts).frames[0].lines[0].clone();
        line.glyphs.iter().map(|g| (g.gid, (g.x * 1000.0).round(), (g.adv * 1000.0).round(), g.upright)).collect::<Vec<_>>()
    };
    let typed = compose("T-A Vo-V", "T-A V-o");
    let nb = compose("T\u{2011}A Vo\u{2011}V", "T\u{2011}A V\u{2010}o");
    assert_eq!(nb, typed);
}

/// Offsets map between the original text and the stand-in text in both directions, for every character
/// start and the end; an offset inside a character stays as it is.
#[test]
fn stand_in_offsets_map_both_ways() {
    use crate::shape::stand_in_offset;
    // "a‑b": a at 0, ‑ at 1..4, b at 4, end 5; in "a-b": 0, 1, 2, end 3.
    let starts = [(0, 0), (1, 1), (4, 2), (5, 3)];
    for (s, d) in starts {
        assert_eq!(stand_in_offset(Some(&starts), s, true), d);
        assert_eq!(stand_in_offset(Some(&starts), d, false), s);
    }
    assert_eq!(stand_in_offset(Some(&starts), 2, true), 2, "inside a character");
    assert_eq!(stand_in_offset(None, 7, true), 7, "no stand-in");
}

/// In a vertical frame with Rotate Roman, a stand-in hyphen keeps its own orientation: U+2011 isn't a
/// half-width roman character, so it is set sideways like it, not upright like `-`.
#[test]
fn a_stand_in_hyphen_keeps_its_orientation_in_vertical_text() {
    use designcraft_fonts::testing::font_mapping;
    let glyphs = [('1', '1'), ('K', 'K'), ('-', '-')];
    designcraft_fonts::FontDb::global().add_font(font_mapping("DC Test No NB Hyphen Vertical", &glyphs).unwrap());
    let upright = |text: &str| {
        let (mut d, sid, _) = doc_with(text, Rect::new(100.0, 100.0, 200.0, 400.0), ParaAttrs::default());
        let st = d.story_mut(sid).unwrap();
        st.vertical = true;
        st.paras[0].para.rotate_roman = Some(true);
        st.format_chars(0..text.len(), |f| f.over.font_family = Some("DC Test No NB Hyphen Vertical".into()));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        cs.frames[0].lines[0].glyphs.iter().find(|g| g.byte == 1).map(|g| (g.upright, g.gid))
    };
    let (typed_up, typed_gid) = upright("1-K").unwrap();
    let (nb_up, nb_gid) = upright("1\u{2011}K").unwrap();
    assert!(typed_up, "Rotate Roman stands `-` upright");
    assert!(!nb_up, "U+2011 keeps its own (sideways) orientation");
    assert_eq!(nb_gid, typed_gid, "drawn with the font's hyphen");
}

#[test]
fn page_numbers_take_the_digits_option() {
    use designcraft_fonts::testing::font_mapping;
    // Draws ١ as X, every other character as itself.
    let glyphs = [('N', 'N'), ('o', 'o'), ('.', '.'), (' ', ' '), ('1', '1'), ('\u{661}', 'X')];
    designcraft_fonts::FontDb::global().add_font(font_mapping("DC Test Page Digits", &glyphs).unwrap());
    // The glyph drawn at byte 4: the page number, or a typed Arabic-Indic one.
    let fourth = |text: &str| {
        let (mut d, sid, _) = doc_with(text, Rect::new(100.0, 100.0, 400.0, 200.0), ParaAttrs::default());
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
            f.over.font_family = Some("DC Test Page Digits".into());
            f.over.digits = Some(designcraft_doc::Digits::Hindi);
        });
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        cs.frames[0].lines[0].glyphs.iter().find(|g| g.byte == 4).map(|g| g.gid).unwrap()
    };
    assert_eq!(fourth(&format!("No. {}", story::PAGE_NUMBER)), fourth("No. \u{661}"));
}

/// A footnote reference is drawn in the Digits of its character style, as the number before the
/// footnote text already was. The marker in the body text was always drawn with Western digits,
/// so an Arabic document with Hindi digits showed 1 above and ١ below (#1510).
#[test]
fn footnote_references_take_the_digits_of_their_character_style() {
    use designcraft_fonts::testing::font_mapping;
    // Draws ١ as X, every other character as itself.
    let glyphs = [('N', 'N'), ('o', 'o'), ('.', '.'), (' ', ' '), ('1', '1'), ('\u{661}', 'X')];
    designcraft_fonts::FontDb::global().add_font(font_mapping("DC Test Note Digits", &glyphs).unwrap());
    let font = |d: &mut Document, sid| {
        let st = d.story_mut(sid).unwrap();
        let n = st.text.len();
        st.format_chars(0..n, |f| f.over.font_family = Some("DC Test Note Digits".into()));
    };
    // The glyph drawn at byte 4 of the first line.
    let fourth = |cs: &ComposedStory| cs.frames[0].lines[0].glyphs.iter().find(|g| g.byte == 4).map(|g| g.gid).unwrap();
    let rect = Rect::new(100.0, 100.0, 400.0, 300.0);
    // A typed Arabic-Indic one, in Hindi digits so it isn't drawn as a Western 1.
    let (mut d, sid, _) = doc_with("No. \u{661}", rect, ParaAttrs::default());
    font(&mut d, sid);
    d.story_mut(sid).unwrap().format_chars(0..7, |f| f.over.digits = Some(designcraft_doc::Digits::Hindi));
    let typed = fourth(&compose_story(&d, sid, &ComposeOptions::default()));
    let (mut d, sid, _) = doc_with("No. 1", rect, ParaAttrs::default());
    font(&mut d, sid);
    assert_ne!(typed, fourth(&compose_story(&d, sid, &ComposeOptions::default())), "١ and 1 are different glyphs");
    // The first footnote's reference, whose character style alone sets Hindi digits.
    let (mut d, sid, _) = doc_with("No. ", rect, ParaAttrs::default());
    d.story_mut(sid).unwrap().insert_note(4, "Note.", ParaFormat::default());
    font(&mut d, sid);
    let chars = designcraft_doc::CharAttrs { digits: Some(designcraft_doc::Digits::Hindi), ..Default::default() };
    std::sync::Arc::make_mut(&mut d.styles).character.push(designcraft_doc::CharacterStyle {
        name: "Note Reference".into(),
        based_on: None,
        chars,
        shortcut: String::new(),
    });
    d.footnote_options.ref_char_style = "Note Reference".into();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(fourth(&cs), typed, "the reference is drawn as ١");
}

#[test]
fn digits_option_draws_page_numbers_and_list_numbers_in_that_script() {
    use designcraft_doc::{Digits, ListType};
    let gids = |text: &str, list: Option<ListType>, digits: Option<Digits>| {
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs { list_type: list, ..Default::default() });
        if let Some(dg) = digits {
            let n = text.len();
            d.story_mut(sid).unwrap().format_chars(0..n, |f| f.over.digits = Some(dg));
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs)[0].glyphs.iter().map(|g| g.gid).collect::<Vec<_>>()
    };
    let pn = story::PAGE_NUMBER.to_string();
    assert_ne!(gids(&pn, None, None), gids(&pn, None, Some(Digits::Farsi)), "page number marker");
    // Digits set on the text (not on the paragraph style) reach the list number too.
    assert_ne!(gids("Item", Some(ListType::Numbers), None), gids("Item", Some(ListType::Numbers), Some(Digits::Farsi)), "list number");
}

#[test]
fn ruby_and_kenten_sit_over_their_text() {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 400.0, 200.0), lid, "漢字です", ParaFormat::default()).unwrap();
    let base_n = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.len();
    let kanji = 0.."漢字".len();
    d.story_mut(sid).unwrap().format_chars(kanji.clone(), |f| f.over.ruby = Some("かんじ".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let ruby: Vec<_> = l.glyphs[base_n..].iter().collect();
    assert_eq!(ruby.len(), 3, "one glyph per kana");
    let size = cs.styles[l.glyphs[0].style as usize].size;
    let (x0, x1) = (l.glyphs[0].x, l.glyphs[1].x + l.glyphs[1].adv);
    // Above the base, half size, within the base's width (shorter: spread 1-2-1).
    assert!(ruby.iter().all(|g| g.y < -size * 0.8 && g.len == 0 && (g.sx - l.glyphs[0].sx * 0.5).abs() < 1e-9));
    assert!(ruby[0].x > x0 && ruby[2].x + ruby[2].adv < x1 + 1e-6, "{x0} {x1} {:?}", ruby.iter().map(|g| g.x).collect::<Vec<_>>());
    // Caret positions ignore them.
    assert_eq!(caret(&cs, "漢字".len()).unwrap().1, l.glyphs[2].x);
    // Kenten: a dot over each character.
    d.story_mut(sid).unwrap().format_chars(kanji.end..kanji.end + "で".len(), |f| f.over.kenten = Some(true));
    let l = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].clone();
    assert_eq!(l.glyphs.len(), base_n + 4);
    let dot = l.glyphs.last().unwrap();
    let de = &l.glyphs[2];
    assert!((dot.x + dot.adv / 2.0 - (de.x + de.adv / 2.0)).abs() < 1.0 && dot.y < 0.0);
}

#[test]
fn ruby_adjusts_leading_only_when_asked() {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d
        .add_text_frame(
            SpreadRef::Doc(0),
            Rect::new(100.0, 100.0, 120.0, 600.0),
            lid,
            "漢字です。漢字です。漢字です。漢字です。",
            ParaFormat::default(),
        )
        .unwrap();
    let base = compose_story(&d, sid, &ComposeOptions::default());
    let base_lines = &base.frames[0].lines;
    assert!(base_lines.len() >= 2, "the text needs to wrap: {}", base_lines.len());
    let (base_gap, base_asc0, base_asc1, base_desc0) =
        (base_lines[1].baseline - base_lines[0].baseline, base_lines[0].ascent, base_lines[1].ascent, base_lines[0].descent);
    let (first, second) = (base_lines[0].range.clone(), base_lines[1].range.clone());
    // A reading far enough from the line to need room of its own, above or below it.
    let ruby = |d: &mut Document, range: std::ops::Range<usize>, below: bool, on: bool| {
        d.story_mut(sid).unwrap().format_chars(range, |f| {
            f.over.ruby = Some("かんじ".into());
            f.over.ruby_y_offset = Some(20.0);
            f.over.ruby_adjust_leading = Some(on);
            f.over.ruby_position =
                Some(if below { designcraft_doc::ruby::RubyPosition::BelowLeft } else { designcraft_doc::ruby::RubyPosition::AboveRight });
        });
    };
    // Ruby above the second line: that line's ascent and the gap from the first line grow.
    ruby(&mut d, second.clone(), false, true);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &cs.frames[0].lines;
    assert!(lines.len() >= 2);
    assert!(lines[1].ascent > base_asc1 + 10.0, "ascent {} did not grow from {base_asc1}", lines[1].ascent);
    let gap = lines[1].baseline - lines[0].baseline;
    assert!(gap > base_gap + 10.0, "leading {gap} did not grow from {base_gap}");
    assert!((lines[0].ascent - base_asc0).abs() < 1e-9, "the first line grew too: {}", lines[0].ascent);
    // The same ruby with the setting off leaves every line metric as it was.
    ruby(&mut d, second.clone(), false, false);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &cs.frames[0].lines;
    assert!((lines[1].ascent - base_asc1).abs() < 1e-9, "{} {base_asc1}", lines[1].ascent);
    assert!((lines[1].baseline - lines[0].baseline - base_gap).abs() < 1e-9);
    // Ruby below the first line: that line's descent and the gap to the second line grow.
    ruby(&mut d, first, true, true);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &cs.frames[0].lines;
    assert!(lines.len() >= 2);
    assert!(lines[0].descent > base_desc0 + 10.0, "descent {} did not grow from {base_desc0}", lines[0].descent);
    let gap = lines[1].baseline - lines[0].baseline;
    assert!(gap > base_gap + 10.0, "leading {gap} did not grow from {base_gap}");
}

#[test]
fn ruby_adjusts_leading_under_aki_below() {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d
        .add_text_frame(
            SpreadRef::Doc(0),
            Rect::new(100.0, 100.0, 120.0, 600.0),
            lid,
            "漢字です。漢字です。漢字です。漢字です。",
            ParaFormat { para: ParaAttrs { composer: Some(Composer::Japanese), ..Default::default() }, ..Default::default() },
        )
        .unwrap();
    let len = d.story(sid).unwrap().len();
    d.story_mut(sid).unwrap().format_chars(0..len, |f| f.over.leading_model = Some(designcraft_doc::cjk::LeadingModel::AkiBelow));
    let base = compose_story(&d, sid, &ComposeOptions::default());
    let base_lines = &base.frames[0].lines;
    assert!(base_lines.len() >= 2, "the text needs to wrap: {}", base_lines.len());
    let (base_gap, base_desc0) = (base_lines[1].baseline - base_lines[0].baseline, base_lines[0].descent);
    let first = base_lines[0].range.clone();
    d.story_mut(sid).unwrap().format_chars(first, |f| {
        f.over.ruby = Some("かんじ".into());
        f.over.ruby_y_offset = Some(20.0);
        f.over.ruby_adjust_leading = Some(true);
        f.over.ruby_position = Some(designcraft_doc::ruby::RubyPosition::BelowLeft);
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &cs.frames[0].lines;
    assert!(lines.len() >= 2);
    assert!(lines[0].descent > base_desc0 + 10.0, "descent {} did not grow from {base_desc0}", lines[0].descent);
    // Aki Below sets the gap from the upper line's leading: the room below it still goes on top.
    let gap = lines[1].baseline - lines[0].baseline;
    assert!(gap > base_gap + 10.0, "leading {gap} did not grow from {base_gap}");
}

#[test]
fn above_ruby_adjusts_the_current_gap_under_aki_below() {
    let (mut d, sid, _) = doc_with("漢字です。漢字です。漢字です。漢字です。", Rect::new(0.0, 0.0, 40.0, 600.0), ParaAttrs::default());
    let len = d.story(sid).unwrap().len();
    d.story_mut(sid).unwrap().format_chars(0..len, |f| f.over.leading_model = Some(designcraft_doc::cjk::LeadingModel::AkiBelow));
    let base = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &base.frames[0].lines;
    assert!(lines.len() >= 3);
    let second = lines[1].range.clone();
    let gap = lines[1].baseline - lines[0].baseline;
    let following_gap = lines[2].baseline - lines[1].baseline;
    d.story_mut(sid).unwrap().format_chars(second, |f| {
        f.over.ruby = Some("かんじ".into());
        f.over.ruby_y_offset = Some(20.0);
        f.over.ruby_adjust_leading = Some(true);
        f.over.ruby_position = Some(designcraft_doc::ruby::RubyPosition::AboveRight);
    });
    let adjusted = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &adjusted.frames[0].lines;
    assert!(lines[1].baseline - lines[0].baseline > gap + 10.0, "above ruby needs room under Aki Below");
    let after = lines[2].baseline - lines[1].baseline;
    assert!((after - following_gap).abs() < 1e-6, "above ruby must not also enlarge the following gap: {following_gap} -> {after}");
}

#[test]
fn ascent_first_baseline_makes_room_for_above_ruby() {
    use designcraft_doc::FirstBaseline;
    let (mut d, sid, fid) = doc_with("漢字です", Rect::new(0.0, 0.0, 300.0, 200.0), ParaAttrs::default());
    let tf = d.item_mut(fid).unwrap().text_frame_mut().unwrap();
    tf.options.inset = [10.0, 10.0, 10.0, 10.0];
    tf.options.first_baseline = FirstBaseline::Ascent;
    let base = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].baseline;
    // Ruby far enough above the parent to outgrow the typographic ascender the first baseline
    // otherwise sits at.
    d.story_mut(sid).unwrap().format_chars(0.."漢字".len(), |f| {
        f.over.ruby = Some("かんじ".into());
        f.over.ruby_y_offset = Some(20.0);
        f.over.ruby_adjust_leading = Some(true);
        f.over.ruby_position = Some(designcraft_doc::ruby::RubyPosition::AboveRight);
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = &cs.frames[0].lines[0];
    assert!(line.baseline > base + 10.0, "the first baseline did not move down for its ruby: {} {base}", line.baseline);
    assert!(line.baseline - line.ascent >= 10.0 - 0.01, "the ruby top {} is above the column top 10", line.baseline - line.ascent);
    // With the setting off the first baseline stays where it was.
    d.story_mut(sid).unwrap().format_chars(0.."漢字".len(), |f| f.over.ruby_adjust_leading = Some(false));
    let line = &compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0];
    assert!((line.baseline - base).abs() < 1e-9, "the first baseline moved with the setting off: {} {base}", line.baseline);
}

/// `text` on one line, composed plain and then with the ruby attributes `set` on `range`: the
/// plain glyphs, and the ruby line (its ruby glyphs follow the text's) with its story.
fn ruby_compose(text: &str, range: std::ops::Range<usize>, set: impl Fn(&mut designcraft_doc::CharAttrs)) -> (Vec<PlacedGlyph>, Line, ComposedStory) {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 400.0, 200.0), lid, text, ParaFormat::default()).unwrap();
    let plain = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.clone();
    d.story_mut(sid).unwrap().format_chars(range, |f| set(&mut f.over));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = cs.frames[0].lines[0].clone();
    (plain, line, cs)
}

#[test]
fn group_ruby_spreads_1_2_1_over_the_word_and_mono_ruby_sits_over_each_character() {
    let kanji = 0.."漢字".len();
    // Group: three kana over two kanji, half a gap at each end (JIS 1-2-1).
    let (plain, l, _) = ruby_compose("漢字です", kanji.clone(), |a| a.ruby = Some("かんじ".into()));
    let ruby = &l.glyphs[plain.len()..];
    assert_eq!(ruby.len(), 3);
    let (x0, x1) = (l.glyphs[0].x, l.glyphs[1].x + l.glyphs[1].adv);
    let w: f64 = ruby.iter().map(|g| g.adv).sum();
    assert!(w < x1 - x0);
    let gap = (x1 - x0 - w) / 3.0;
    let mut x = x0 + gap / 2.0;
    for g in ruby {
        assert!((g.x - x).abs() < 1e-6, "{} != {x}", g.x);
        x += g.adv + gap;
    }
    // Mono: かん over 漢 and じ centred on 字; the U+3000 separator isn't drawn.
    let (plain, l, _) = ruby_compose("漢字です", kanji, |a| {
        a.ruby = Some("かん\u{3000}じ".into());
        a.ruby_type = Some(designcraft_doc::ruby::RubyType::PerCharacter);
    });
    let ruby = &l.glyphs[plain.len()..];
    assert_eq!(ruby.len(), 3);
    let (kan, ji) = (&l.glyphs[0], &l.glyphs[1]);
    assert!((ruby[0].x - kan.x).abs() < 1e-6 && ruby[1].x + ruby[1].adv <= ji.x + 1e-6);
    assert!((ruby[2].x + ruby[2].adv / 2.0 - (ji.x + ji.adv / 2.0)).abs() < 1e-6);
}

#[test]
fn longer_ruby_overhangs_kana_and_spaces_out_kanji() {
    let ji = "漢".len().."漢字".len();
    // Over 字 before a kana: the ruby starts flush with 字 (never over the kanji before it) and
    // hangs over で by one ruby character, so nothing moves.
    let (plain, l, _) = ruby_compose("漢字で", ji.clone(), |a| a.ruby = Some("かんじ".into()));
    let ruby = &l.glyphs[plain.len()..];
    let w: f64 = ruby.iter().map(|g| g.adv).sum();
    let parent = &l.glyphs[1];
    assert!(w > parent.adv);
    assert!((ruby[0].x - parent.x).abs() < 1e-6, "{} != {}", ruby[0].x, parent.x);
    assert!((l.glyphs[2].x - plain[2].x).abs() < 1e-6, "で stays");
    assert!(ruby[2].x + ruby[2].adv > l.glyphs[2].x, "over で");
    // Between kanji there is nothing to overhang: 字 gets the difference as space on both sides
    // and the ruby spans it.
    let (plain, l, _) = ruby_compose("漢字漢", ji, |a| a.ruby = Some("かんじ".into()));
    let ruby = &l.glyphs[plain.len()..];
    let w: f64 = ruby.iter().map(|g| g.adv).sum();
    let grow = l.glyphs[2].x - plain[2].x;
    assert!((grow - (w - plain[1].adv)).abs() < 1e-6, "{grow} vs {w}");
    assert!((l.glyphs[1].dx - grow / 2.0).abs() < 1e-6);
    assert!((ruby[0].x - (l.glyphs[1].x - l.glyphs[1].dx)).abs() < 1e-6);
}

#[test]
fn ruby_is_half_size_by_default_and_can_sit_below_in_its_own_colour() {
    let kanji = 0.."漢字".len();
    let (plain, l, cs) = ruby_compose("漢字です", kanji.clone(), |a| {
        a.ruby = Some("かんじ".into());
        a.ruby_position = Some(designcraft_doc::ruby::RubyPosition::BelowLeft);
    });
    let ruby = &l.glyphs[plain.len()..];
    let size = cs.styles[l.glyphs[0].style as usize].size;
    assert!(ruby.iter().all(|g| g.y > size * 0.12), "below the parent's em box");
    assert!(ruby.iter().all(|g| (g.sy - l.glyphs[0].sy * 0.5).abs() < 1e-9), "half size");
    assert!((cs.styles[ruby[0].style as usize].size - size * 0.5).abs() < 1e-9);
    // Its own size and fill; the parent keeps its colour.
    let (plain, l, cs) = ruby_compose("漢字です", kanji, |a| {
        a.ruby = Some("かんじ".into());
        a.ruby_font_size = Some(Some(4.0));
        a.ruby_fill = Some("[Paper]".into());
    });
    let r = &l.glyphs[plain.len()];
    assert!(r.y < -size * 0.8);
    assert!((r.sy - l.glyphs[0].sy * 4.0 / size).abs() < 1e-9);
    assert_eq!(cs.styles[r.style as usize].fill, "[Paper]");
    assert_eq!(cs.styles[l.glyphs[0].style as usize].fill, "[Black]");
}

#[test]
fn ruby_moves_out_past_kenten_on_the_same_side() {
    use designcraft_doc::cjk_settings::KentenPosition;
    use designcraft_doc::ruby::RubyPosition;
    let kanji = 0.."漢字".len();
    // The ruby glyphs' baseline, and the outer edge of the kenten's em box (y down).
    let compose = |ruby: RubyPosition, kenten: Option<KentenPosition>| {
        let (plain, l, cs) = ruby_compose("漢字です", kanji.clone(), |a| {
            a.ruby = Some("かんじ".into());
            a.ruby_position = Some(ruby);
            if let Some(k) = kenten {
                a.kenten = Some(true);
                a.kenten_size = Some(Some(6.0));
                a.kenten_distance = Some(1.0);
                a.kenten_position = Some(k);
            }
        });
        let parent = &l.glyphs[0];
        let marks = cs.styles[parent.style as usize].kenten_mark.as_ref().map(|m| m.style);
        let ruby: Vec<PlacedGlyph> = l.glyphs[plain.len()..].iter().filter(|g| Some(g.style) != marks).cloned().collect();
        assert_eq!(ruby.len(), 3);
        let (top, bottom) = parent.face.em_box();
        let edge = match kenten {
            Some(KentenPosition::BelowLeft) => parent.y - bottom * parent.sy + 1.0 + 6.0,
            _ => parent.y - top * parent.sy - 1.0 - 6.0,
        };
        (ruby, edge)
    };
    for (position, kenten) in [(RubyPosition::AboveRight, KentenPosition::AboveRight), (RubyPosition::BelowLeft, KentenPosition::BelowLeft)] {
        let (alone, _) = compose(position, None);
        let (ruby, edge) = compose(position, Some(kenten));
        for (r, a) in ruby.iter().zip(&alone) {
            let (top, bottom) = r.face.em_box();
            if position == RubyPosition::AboveRight {
                assert!(r.y - bottom * r.sy <= edge + 1e-6, "the ruby's em box ends where the marks' starts");
                assert!(r.y < a.y, "moved up");
            } else {
                assert!(r.y - top * r.sy >= edge - 1e-6, "the ruby's em box starts where the marks' ends");
                assert!(r.y > a.y, "moved down");
            }
        }
    }
    // Kenten on the other side leave the ruby where it was.
    let (alone, _) = compose(RubyPosition::AboveRight, None);
    let (ruby, _) = compose(RubyPosition::AboveRight, Some(KentenPosition::BelowLeft));
    assert!(ruby.iter().zip(&alone).all(|(r, a)| (r.y - a.y).abs() < 1e-9));
}

#[test]
fn ruby_and_kenten_overprint_their_own_run_styles() {
    use designcraft_doc::cjk_settings::AdornmentOverprint as O;
    let kanji = 0.."漢字".len();
    let (plain, l, cs) = ruby_compose("漢字です", kanji, |a| {
        a.ruby = Some("かんじ".into());
        a.ruby_overprint_stroke = Some(O::On);
        a.kenten = Some(true);
        a.kenten_overprint_fill = Some(O::On);
    });
    let parent = &cs.styles[l.glyphs[0].style as usize];
    assert!(!parent.overprint_fill && !parent.overprint_stroke, "the text itself doesn't overprint");
    let marks = parent.kenten_mark.as_ref().unwrap().style;
    let mark = &cs.styles[marks as usize];
    assert!(mark.overprint_fill && !mark.overprint_stroke);
    let ruby = l.glyphs[plain.len()..].iter().find(|g| g.style != marks).unwrap();
    let ruby = &cs.styles[ruby.style as usize];
    assert!(!ruby.overprint_fill && ruby.overprint_stroke);
}

#[test]
fn longer_ruby_never_overhangs_a_line_edge_or_more_than_its_neighbours_take() {
    // Four 6 pt ruby characters over one 12 pt kanji: 12 pt longer, which the kana on each side
    // take (one ruby character, 6 pt, each). A line edge takes none, so the group stays on the
    // line of each kana it overhangs.
    let text = "かな字".repeat(12);
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 190.0, 500.0), lid, &text, ParaFormat::default()).unwrap();
    for (k, _) in text.match_indices('字') {
        d.story_mut(sid).unwrap().format_chars(k..k + "字".len(), |f| f.over.ruby = Some("じじじじ".into()));
    }
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &cs.frames[0].lines;
    assert!(lines.len() > 2, "the text wraps");
    for l in lines {
        let parents: Vec<&PlacedGlyph> = l.glyphs.iter().filter(|g| g.len > 0 && g.visible).collect();
        let x0 = parents.iter().map(|g| g.x - g.dx).fold(f64::MAX, f64::min);
        let x1 = parents.iter().map(|g| g.x - g.dx + g.adv).fold(f64::MIN, f64::max);
        for p in parents.iter().filter(|g| text.get(g.byte..).is_some_and(|t| t.starts_with('字'))) {
            let ruby: Vec<&PlacedGlyph> = l.glyphs.iter().filter(|g| g.len == 0 && g.byte == p.byte).collect();
            assert_eq!(ruby.len(), 4);
            let r0 = ruby.iter().map(|g| g.x).fold(f64::MAX, f64::min);
            let r1 = ruby.iter().map(|g| g.x + g.adv).fold(f64::MIN, f64::max);
            assert!(r0 >= x0 - 1e-6 && r1 <= x1 + 1e-6, "inside the line: {r0}..{r1} in {x0}..{x1}");
            let (p0, p1) = (p.x - p.dx, p.x - p.dx + p.adv);
            assert!(p0 - r0 <= 6.0 + 1e-6 && r1 - p1 <= 6.0 + 1e-6, "at most one ruby character over each kana: {r0}..{r1} over {p0}..{p1}");
        }
    }
}

#[test]
fn warichu_stacks_the_run_inside_the_line_and_closes_up() {
    let text = "ABCDEFGHZ";
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 500.0, 200.0), lid, text, ParaFormat::default()).unwrap();
    let plain = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.clone();
    let z0 = plain.iter().find(|g| g.byte == 8 && g.len > 0).unwrap().x;
    let sx0 = plain.iter().find(|g| g.byte == 0 && g.len > 0).unwrap().sx;
    d.story_mut(sid).unwrap().format_chars(0..8, |f| {
        f.over.warichu = Some(true);
        f.over.warichu_alignment = Some(designcraft_doc::cjk::WarichuAlignment::Left);
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let run: Vec<_> = l.glyphs.iter().filter(|g| g.byte < 8 && g.len > 0).collect();
    assert_eq!(run.len(), 8, "the note keeps one glyph per letter");
    let size = cs.styles[run[0].style as usize].size;
    assert!((run[0].sx - sx0 * 0.5).abs() < 1e-6, "half the parent size");
    let y_of = |slice: &[&PlacedGlyph]| slice.iter().map(|g| g.y).sum::<f64>() / slice.len() as f64;
    let (y_top, y_bot) = (y_of(&run[..4]), y_of(&run[4..]));
    assert!((y_bot - y_top - size * 0.5).abs() < 0.05 * size, "two lines one small em apart: {y_top} {y_bot} {size}");
    assert!((run[0].x - run[4].x).abs() < 1e-6, "left alignment shares the start");
    let z = l.glyphs.iter().find(|g| g.byte == 8 && g.len > 0).unwrap();
    let right = run.iter().map(|g| g.x + g.adv).fold(f64::MIN, f64::max);
    assert!((z.x - right).abs() < 1e-3, "the next character follows the note: {} {right}", z.x);
    assert!(z.x < z0 - 1.0, "the note is narrower than the full-size run: {} {z0}", z.x);
    assert!((l.end_x - (z.x + z.adv)).abs() < 1e-3, "the line-end caret follows the close-up");
}

#[test]
fn warichu_line_spacing_from_a_document_stays_finite() {
    for spacing in [1e308, -1e308, f64::INFINITY, f64::NAN] {
        let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
        let lid = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 500.0, 200.0), lid, "ABCDEFGHZ", ParaFormat::default()).unwrap();
        d.story_mut(sid).unwrap().format_chars(0..8, |f| {
            f.over.warichu = Some(true);
            f.over.warichu_lines = Some(16);
            f.over.warichu_line_spacing = Some(spacing);
        });
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let l = &cs.frames[0].lines[0];
        assert!(
            l.glyphs.iter().all(|g| g.x.is_finite() && g.y.is_finite() && g.y.abs() < 1e4),
            "{spacing}: {:?}",
            l.glyphs.iter().map(|g| g.y).collect::<Vec<_>>()
        );
    }
}

#[test]
fn warichu_break_minimum_keeps_a_short_run_on_one_line() {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 500.0, 200.0), lid, "ABCD", ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().format_chars(0..4, |f| {
        f.over.warichu = Some(true);
        f.over.warichu_lines = Some(2);
        f.over.warichu_chars_before_break = Some(3);
        f.over.warichu_chars_after_break = Some(3);
    });
    let l = &compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0];
    let run: Vec<_> = l.glyphs.iter().filter(|g| g.len > 0 && g.byte < 4).collect();
    assert_eq!(run.len(), 4);
    let y0 = run[0].y;
    assert!(run.iter().all(|g| (g.y - y0).abs() < 1e-6), "not enough characters to break");
}

#[test]
fn warichu_break_minimums_apply_to_the_first_and_last_line() {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 500.0, 200.0), lid, "ABCDEFGH", ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().format_chars(0..8, |f| {
        f.over.warichu = Some(true);
        f.over.warichu_lines = Some(2);
        f.over.warichu_alignment = Some(designcraft_doc::cjk::WarichuAlignment::Left);
        f.over.warichu_chars_before_break = Some(1);
        f.over.warichu_chars_after_break = Some(5);
    });
    let l = &compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0];
    let run: Vec<_> = l.glyphs.iter().filter(|g| g.len > 0 && g.byte < 8).collect();
    let y0 = run[0].y;
    let first = run.iter().filter(|g| (g.y - y0).abs() < 1e-6).count();
    let second = run.len() - first;
    assert_eq!(first + second, run.len());
    assert!(first >= 1 && second >= 5, "before 1 and after 5 on eight letters: {first} {second}");
}

#[test]
fn warichu_rows_balance_by_width() {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 500.0, 200.0), lid, "IIIIWWWW", ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().format_chars(0..8, |f| {
        f.over.warichu = Some(true);
        f.over.warichu_lines = Some(2);
        f.over.warichu_alignment = Some(designcraft_doc::cjk::WarichuAlignment::Left);
    });
    let l = &compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0];
    let run: Vec<_> = l.glyphs.iter().filter(|g| g.len > 0 && g.byte < 8).collect();
    let y0 = run[0].y;
    let width = |pred: bool| run.iter().filter(|g| ((g.y - y0).abs() < 1e-6) == pred).map(|g| g.adv).sum::<f64>();
    let (top, bot) = (width(true), width(false));
    let widest = run.iter().map(|g| g.adv).fold(0.0_f64, f64::max);
    assert!((top - bot).abs() <= widest + 0.05, "rows differ by at most one glyph: {top} {bot}");
}

#[test]
fn warichu_negative_spacing_tightens_the_rows() {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 500.0, 200.0), lid, "ABCDEFGH", ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().format_chars(0..8, |f| {
        f.over.warichu = Some(true);
        f.over.warichu_alignment = Some(designcraft_doc::cjk::WarichuAlignment::Left);
        f.over.warichu_line_spacing = Some(-1.0);
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let run: Vec<_> = l.glyphs.iter().filter(|g| g.len > 0 && g.byte < 8).collect();
    let size = cs.styles[run[0].style as usize].size;
    let gap = run[4].y - run[0].y;
    assert!((gap - (size * 0.5 - 1.0)).abs() < 0.05, "one point tighter than a small em: {gap} {size}");
}

#[test]
fn warichu_tab_leaders_stay_in_the_gap() {
    let frame = |warichu: bool| {
        let mut doc = Document::new(&designcraft_doc::build::NewDocument::default());
        let lid = doc.default_layer();
        let pf = ParaFormat {
            para: ParaAttrs {
                tabs: Some(vec![designcraft_doc::TabStop {
                    position: 200.0,
                    align: designcraft_doc::TabAlign::Right,
                    leader: ".".into(),
                    align_on: String::new(),
                }]),
                ..Default::default()
            },
            ..Default::default()
        };
        let (_, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 100.0), lid, "Intro\tABCDEFGH", pf).unwrap();
        if warichu {
            let at = "Intro\t".len();
            doc.story_mut(sid).unwrap().format_chars(at..at + 8, |f| {
                f.over.warichu = Some(true);
                f.over.warichu_alignment = Some(designcraft_doc::cjk::WarichuAlignment::Left);
            });
        }
        let cs = compose_story(&doc, sid, &ComposeOptions::default());
        let line = cs.frames[0].lines[0].clone();
        let dots: Vec<f64> = line.glyphs.iter().filter(|g| g.len == 0 && g.visible).map(|g| g.x).collect();
        (dots, line)
    };
    let (plain, _) = frame(false);
    let (noted, line) = frame(true);
    assert!(plain.len() > 5 && plain.len() == noted.len(), "the leader is not rebuilt or dropped: {} {}", plain.len(), noted.len());
    for (a, b) in plain.iter().zip(&noted) {
        assert!((a - b).abs() < 1e-6, "a leader before the note stays put: {a} {b}");
    }
    let note_x = line.glyphs.iter().filter(|g| g.len > 0 && g.byte >= "Intro\t".len()).map(|g| g.x).fold(f64::INFINITY, f64::min);
    assert!(noted.iter().all(|x| *x < note_x), "leaders stay ahead of the note");
}

#[test]
fn warichu_hit_caret_and_selection_follow_each_row() {
    let text = "ABCDEFGHZ";
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 500.0, 200.0), lid, text, ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().format_chars(0..8, |f| {
        f.over.warichu = Some(true);
        f.over.warichu_alignment = Some(designcraft_doc::cjk::WarichuAlignment::Left);
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let at = |byte: usize| l.glyphs.iter().find(|g| g.byte == byte && g.len > 0).unwrap();
    let top = at(0);
    let bot = at(4);
    let z = at(8);
    let (_, _, y0, asc, _) = caret(&cs, 0).unwrap();
    let (_, _, y4, _, _) = caret(&cs, 4).unwrap();
    let (_, x_end, y_end, _, _) = caret(&cs, text.len()).unwrap();
    assert!((y0 - (l.baseline + top.y)).abs() < 1e-6 && (y4 - (l.baseline + bot.y)).abs() < 1e-6, "caret sits on the row");
    assert!(asc < l.ascent * 0.8, "the row caret is shorter than the parent line");
    assert!((y_end - l.baseline).abs() < 1e-6 && (x_end - l.end_x).abs() < 1e-3, "the line end stays on the parent baseline");
    let click = |g: &PlacedGlyph| hit(&cs, 0, designcraft_geom::Point::new(g.x + g.adv * 0.25, l.baseline + g.y)).unwrap();
    assert_eq!(click(top), 0);
    assert_eq!(click(bot), 4);
    assert_eq!(hit(&cs, 0, designcraft_geom::Point::new(z.x + z.adv * 0.25, l.baseline)).unwrap(), 8);
    let up = adjacent_row(l, bot.x + bot.adv * 0.25, l.baseline + bot.y, true).unwrap();
    assert!(hit(&cs, 0, designcraft_geom::Point::new(bot.x + bot.adv * 0.25, up)).unwrap() < 4);
    assert!(adjacent_row(l, top.x + 0.1, l.baseline + top.y, true).is_none(), "the top row does not move up inside the note");
    assert!(adjacent_row(l, z.x + 0.1, l.baseline, false).is_none(), "the character after the note is not inside a row");
    let quads = highlight_quads(l, 0, 8, false);
    assert_eq!(quads.len(), 2, "one band per row");
    let mid_y = |q: &[designcraft_geom::Point; 4]| (q[0].y + q[2].y) / 2.0;
    assert!(mid_y(&quads[0]) < l.baseline && mid_y(&quads[1]) > l.baseline, "the bands sit on either side of the parent baseline");
    let style = &cs.styles[top.style as usize];
    assert!((rule_baseline(style, l, top) - (l.baseline + top.y)).abs() < 1e-9);
    let z_style = &cs.styles[z.style as usize];
    assert!(!z_style.warichu && (rule_baseline(z_style, l, z) - l.baseline).abs() < 1e-9);
}

#[test]
fn tate_chu_yoko_sets_digits_across_one_em() {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 200.0, 400.0), lid, "令和12年", ParaFormat::default()).unwrap();
    let at = "令和".len();
    d.story_mut(sid).unwrap().format_chars(at..at + 2, |f| f.over.tate_chu_yoko = Some(true));
    let glyphs = |d: &Document| compose_story(d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.clone();
    // Horizontal text ignores it.
    assert!(glyphs(&d).iter().all(|g| g.tcy.is_none()));
    d.story_mut(sid).unwrap().vertical = true;
    let gs = glyphs(&d);
    let digits: Vec<_> = gs.iter().filter(|g| g.tcy.is_some()).collect();
    assert_eq!(digits.len(), 2);
    let em = digits[0].tcy.unwrap()[2];
    // The pair takes one em along the line, so the next ideograph follows an em after it.
    assert!((digits.iter().map(|g| g.adv).sum::<f64>() - em).abs() < 1e-6);
    let nen = gs.iter().find(|g| g.byte == at + 2).unwrap();
    assert!((nen.x - (digits[0].x + em)).abs() < 1e-6, "{} {}", nen.x, digits[0].x);
    // Both turn about the same centre and sit side by side across it.
    let [a0, x0, _] = digits[0].tcy.unwrap();
    let [a1, x1, _] = digits[1].tcy.unwrap();
    assert!(((digits[0].x + a0) - (digits[1].x + a1)).abs() < 1e-6);
    assert!(x0 < 0.0 && x1 > x0 && x1 < em, "{x0} {x1}");
    // Offsets move the turned group: the Y offset along the line, the X offset across it.
    let origin = |d: &Document| {
        let cs = compose_story(d, sid, &ComposeOptions::default());
        let line = &cs.frames[0].lines[0];
        let g = line.glyphs.iter().find(|g| g.tcy.is_some()).unwrap();
        g.vertical_xf(line.baseline).unwrap() * Point::new(g.x, line.baseline + g.y)
    };
    let plain = origin(&d);
    d.story_mut(sid).unwrap().format_chars(at..at + 2, |f| {
        f.over.tate_chu_yoko_x_offset = Some(2.0);
        f.over.tate_chu_yoko_y_offset = Some(3.0);
    });
    let moved = origin(&d);
    assert!(((moved.x - plain.x) - 3.0).abs() < 1e-6 && ((moved.y - plain.y).abs() - 2.0).abs() < 1e-6, "{plain:?} {moved:?}");
}

#[test]
fn vertical_frames_compose_in_the_turned_box() {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (fid, sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 200.0, 400.0), lid, "縦書きの文章です。Latin", ParaFormat::default()).unwrap();
    if let Some(tf) = d.item_mut(fid).and_then(|i| i.text_frame_mut()) {
        tf.options.inset = [0.0; 4];
    }
    d.story_mut(sid).unwrap().vertical = true;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let ft = &cs.frames[0];
    assert!(ft.vertical);
    // The line runs along the frame's height (300 pt), so it all fits on one line.
    assert_eq!(ft.lines.len(), 1);
    let l = &ft.lines[0];
    assert!(l.x1 - l.x0 > 290.0, "{} {}", l.x0, l.x1);
    assert!(l.glyphs.iter().filter(|g| g.len > 0).take(5).all(|g| g.upright));
    assert!(!l.glyphs.iter().rev().find(|g| g.len > 0).unwrap().upright, "Latin turns");
    // Text space → frame: the first line sits at the right edge and runs down.
    let xf = d.text_xf(d.item(fid).unwrap());
    let p0 = xf * designcraft_geom::Point::new(l.glyphs[0].x, l.baseline);
    let p1 = xf * designcraft_geom::Point::new(l.glyphs[3].x, l.baseline);
    assert!(p0.x > 150.0 && p1.y > p0.y && (p1.x - p0.x).abs() < 1e-6, "{p0:?} {p1:?}");
}

#[test]
fn cjk_text_breaks_between_characters_with_kinsoku() {
    use crate::breaker::cjk_break_between;
    assert!(cjk_break_between('日', '本'));
    assert!(!cjk_break_between('す', '。'), "no line starts with a full stop");
    assert!(!cjk_break_between('「', '日'), "no line ends with an opening bracket");
    assert!(!cjk_break_between('a', 'b'));
    let text = "日本語の文章は単語の間に空白を入れずに書くので、文字と文字の間で改行します。";
    let (d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 156.0, 400.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!(lines.len() > 1, "wraps");
    for l in &lines {
        assert!(l.end_x <= l.x1 + 0.5, "line fits: {} > {}", l.end_x, l.x1);
        let first = text[l.range.clone()].chars().next().unwrap_or(' ');
        assert!(!"、。".contains(first), "kinsoku: {:?}", &text[l.range.clone()]);
    }
}

#[test]
fn only_english_text_gets_english_hyphenation() {
    let text = "internationalization internationalization internationalization internationalization";
    let narrow = Rect::new(36.0, 36.0, 120.0, 700.0);
    let hyphenated = |d: &Document, sid| all_lines(&compose_story(d, sid, &ComposeOptions::default())).iter().filter(|l| l.hyphenated).count();
    let (d, sid, _) = doc_with(text, narrow, ParaAttrs::default());
    assert!(hyphenated(&d, sid) > 0, "English hyphenates");
    // A language without bundled patterns isn't hyphenated with English rules.
    let in_language = |lang: &str| {
        let mut d2 = d.clone();
        let st = d2.story_mut(sid).unwrap();
        let n = st.len();
        st.format_chars(0..n, |f| f.over.language = Some(lang.into()));
        hyphenated(&d2, sid)
    };
    assert_eq!(in_language("Swedish"), 0, "Swedish isn't hyphenated with English rules");
    // French and Italian hyphenate with their own patterns.
    assert!(in_language("French") > 0, "French hyphenates (hyph-fr)");
    assert!(in_language("Italian") > 0, "Italian hyphenates (hyph-it)");
}

#[test]
fn a_foreign_paragraph_leaves_its_english_neighbours_hyphenated() {
    let para = "internationalization internationalization internationalization";
    let text = format!("{para}\n{para}\n{para}");
    let (mut d, sid, _) = doc_with(&text, Rect::new(36.0, 36.0, 120.0, 700.0), ParaAttrs::default());
    let second = para.len() + 1..2 * para.len() + 1;
    d.story_mut(sid).unwrap().format_chars(second.clone(), |f| f.over.language = Some("Swedish".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let hyphenated = |r: &Range<usize>| all_lines(&cs).iter().filter(|l| l.hyphenated && r.contains(&l.range.start)).count();
    assert!(hyphenated(&(0..second.start)) > 0, "the English paragraph before hyphenates");
    assert_eq!(hyphenated(&second), 0, "Swedish isn't hyphenated with English rules");
    assert!(hyphenated(&(second.end..text.len())) > 0, "the English paragraph after hyphenates");
}

#[test]
fn story_runs_are_checked_for_language_once_per_composition() {
    let para = "Some words in italic and the rest in roman.";
    let text = vec![para; 30].join("\n");
    let (mut d, sid, _) = doc_with(&text, Rect::new(36.0, 36.0, 576.0, 2000.0), ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    for i in 0..30 {
        let at = i * (para.len() + 1) + 11;
        st.format_chars(at..at + 6, |f| f.over.font_style = Some("Italic".into()));
    }
    for language in [None, Some("Swedish")] {
        if let Some(language) = language {
            d.story_mut(sid).unwrap().format_chars(0..4, |f| f.over.language = Some(language.into()));
        }
        PLAIN_ENGLISH_SCANS.with(|n| n.set(0));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(!cs.is_overset() && cs.line_count() >= 30, "every paragraph is composed");
        assert_eq!(PLAIN_ENGLISH_SCANS.with(|n| n.get()), 1, "{language:?}");
    }
    // A paragraph whose own language isn't English never asks.
    d.story_mut(sid).unwrap().format_paras(0..text.len(), |p| p.chars.language = Some("Swedish".into()));
    PLAIN_ENGLISH_SCANS.with(|n| n.set(0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset() && cs.line_count() >= 30, "every paragraph is composed");
    assert_eq!(PLAIN_ENGLISH_SCANS.with(|n| n.get()), 0, "Swedish paragraphs");
}

// A text frame's bottom inset constrains its last baseline. The full font descent
// still belongs to the line metrics, caret geometry and measured content height.
fn baseline_fit_doc(text: &str, height: f64) -> (Document, StoryId, ItemId) {
    let (mut d, sid, fid) = doc_with(text, Rect::new(0.0, 0.0, 200.0, height), ParaAttrs::default());
    let tf = d.item_mut(fid).unwrap().text_frame_mut().unwrap();
    tf.options.first_baseline = FirstBaseline::Fixed;
    tf.options.first_baseline_min = 10.0;
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
        f.over.font_family = Some("Source Serif 4".into());
        f.over.size = Some(8.0);
        f.over.leading = Some(designcraft_doc::Leading::Points(11.0));
    });
    (d, sid, fid)
}

#[test]
fn horizontal_text_fits_its_baseline_at_the_bottom_inset() {
    // Include spaces, a nonprinting anchor and real descenders, rather than only capitals.
    let text = format!("{}Map gaps ", designcraft_doc::ANCHOR_MARK);
    let (d, sid, _) = baseline_fit_doc(&text, 10.0);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let line = &cs.frames[0].lines[0];
    assert_eq!(line.baseline, 10.0);
    assert!(line.descent > 0.0);
    assert!(cs.frames[0].content_height > 10.0, "measured content must retain descenders");
    assert!(line.glyphs.iter().any(|g| g.visible && text[g.byte..].starts_with('g')));
}

#[test]
fn bottom_baseline_fit_preserves_leading_and_paragraph_spacing() {
    let text = "Heading\nFirst line\u{2028}Second line\u{2028}Last line.";
    let (mut d, sid, fid) = baseline_fit_doc(text, 65.5);
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.inset = [9.0; 4];
    d.story_mut(sid).unwrap().paras[0].para.space_after = Some(4.5);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    assert_eq!(cs.frames[0].lines.iter().map(|l| l.baseline).collect::<Vec<_>>(), [19.0, 34.5, 45.5, 56.5]);
    assert_eq!(cs.frames[0].columns[0].y1, 56.5);
    assert_eq!(cs.frames[0].range.end, text.len());
}

#[test]
fn baseline_beyond_bottom_still_oversets_and_threads() {
    let text = "First\u{2028}Second";
    let (mut d, sid, f1) = baseline_fit_doc(text, 20.75);
    let before = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(before.line_count(), 1);
    assert_eq!(before.overset_at, Some("First\u{2028}".len()));
    let lid = d.default_layer();
    let (f2, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 50.0, 200.0, 60.0), lid, "", ParaFormat::default()).unwrap();
    let options = d.item(f1).unwrap().text_frame().unwrap().options.clone();
    d.item_mut(f2).unwrap().text_frame_mut().unwrap().options = options;
    d.thread(f1, f2).unwrap();
    let after = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!after.is_overset());
    assert_eq!(after.frames.iter().map(|f| f.lines.len()).collect::<Vec<_>>(), [1, 1]);
    assert_eq!(after.frames[0].lines[0].baseline, before.frames[0].lines[0].baseline);
}

#[test]
fn vertical_text_keeps_its_full_cross_line_extent() {
    let (mut d, sid, fid) = baseline_fit_doc("Map", 200.0);
    let it = d.item_mut(fid).unwrap();
    it.path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 200.0));
    d.story_mut(sid).unwrap().vertical = true;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(cs.is_overset());
    assert_eq!(cs.line_count(), 0);
}

#[test]
fn inline_objects_still_clear_the_bottom_edge() {
    let (mut d, sid, _) = baseline_fit_doc("Text", 10.0);
    let it = designcraft_doc::Item::new(
        ItemId(d.alloc()),
        d.default_layer(),
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 6.0, 6.0)),
    );
    d.story_mut(sid).unwrap().insert_object(0, designcraft_doc::AnchoredObject::new(it, designcraft_doc::AnchorPosition::Inline { y_offset: -3.0 }));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(cs.is_overset());
    assert_eq!(cs.line_count(), 0);
}

/// An inline object is bidi-neutral, as U+FFFC is: in a right-to-left paragraph it keeps its place
/// in the reading order between Latin text and the Arabic after it. Its private-use mark is a
/// strong left-to-right character, which joined it to the Latin run before it, so it was drawn on
/// the far side of that run.
#[test]
fn an_inline_object_keeps_its_place_in_right_to_left_text() {
    let text = "ab  \u{0628}";
    let para = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), ..Default::default() };
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), para);
    d.settings.glyph_fallback = true;
    let it = designcraft_doc::Item::new(
        ItemId(d.alloc()),
        d.default_layer(),
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 6.0, 6.0)),
    );
    let at = 3;
    d.story_mut(sid).unwrap().insert_object(at, designcraft_doc::AnchoredObject::new(it, designcraft_doc::AnchorPosition::Inline { y_offset: 0.0 }));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = &cs.frames[0].lines[0];
    let x = |byte: usize| line.glyphs.iter().find(|g| g.byte == byte).map(|g| g.x).unwrap();
    let beh = text.find('\u{0628}').unwrap() + designcraft_doc::OBJECT_MARK.len_utf8();
    let (latin, object, arabic) = (x(0), x(at), x(beh));
    // Read right to left: the Latin text, the object, then the Arabic letter.
    assert!(arabic < object && object < latin, "arabic {arabic}, object {object}, latin {latin}");
}

#[test]
fn custom_anchors_do_not_change_bottom_baseline_fitting() {
    let (mut d, sid, _) = baseline_fit_doc("Text", 10.0);
    let it = designcraft_doc::Item::new(
        ItemId(d.alloc()),
        d.default_layer(),
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 6.0, 6.0)),
    );
    let pos = designcraft_doc::AnchorPosition::Custom {
        x_relative: Default::default(),
        y_relative: Default::default(),
        x_offset: 0.0,
        y_offset: 0.0,
        object_point: 0,
        ref_point: 0,
        keep_within_column: false,
        spine_relative: false,
    };
    d.story_mut(sid).unwrap().insert_object(0, designcraft_doc::AnchoredObject::new(it, pos));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    assert_eq!(cs.line_count(), 1);
    assert_eq!(cs.frames[0].objects.len(), 1);
}

#[test]
fn baseline_shift_keeps_its_metrics_and_glyph_offset_at_bottom() {
    let (mut d, sid, _) = baseline_fit_doc("Map", 10.0);
    let plain = compose_story(&d, sid, &ComposeOptions::default());
    d.story_mut(sid).unwrap().format_chars(0..3, |f| f.over.baseline_shift = Some(-3.0));
    let shifted = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!plain.is_overset() && !shifted.is_overset());
    let (p, s) = (&plain.frames[0].lines[0], &shifted.frames[0].lines[0]);
    assert_eq!(p.baseline, s.baseline);
    assert!((s.descent - p.descent - 3.0).abs() < 1e-6);
    assert!((s.glyphs[0].y - p.glyphs[0].y - 3.0).abs() < 1e-6);
}

#[test]
fn path_text_keeps_the_original_vertical_fit_limit() {
    // A path's synthetic layout area is not an ordinary text frame: admitting a
    // second line would paint both lines on the same path, regardless of leading.
    for separator in ['\n', designcraft_doc::story::FORCED_LINE_BREAK] {
        for leading in [8.0, 10.0] {
            let text = format!("HELLO{separator}WORLD");
            let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 200.0, 100.0), ParaAttrs::default());
            let it = d.item_mut(fid).unwrap();
            it.shape = designcraft_doc::Shape::Path;
            it.path = designcraft_geom::shapes::line(Point::ZERO, Point::new(200.0, 0.0));
            it.text_frame_mut().unwrap().options.path =
                Some(designcraft_doc::PathType { start: 0.0, end: None, flip: false, align: designcraft_doc::PathAlign::Baseline });
            d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
                f.over.font_family = Some("Source Serif 4".into());
                f.over.size = Some(20.0);
                f.over.leading = Some(designcraft_doc::Leading::Points(leading));
            });
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            assert_eq!(cs.line_count(), 1, "{separator:?}, leading {leading}");
            assert_eq!(cs.overset_at, Some("HELLO".len() + separator.len_utf8()));
        }
    }
}

/// A path whose length is NaN (a NaN point from a damaged file) composes without panicking on the
/// end bracket's clamp.
#[test]
fn path_text_with_a_nan_length_composes() {
    let (mut d, sid, fid) = doc_with("HELLO", Rect::new(0.0, 0.0, 200.0, 100.0), ParaAttrs::default());
    let it = d.item_mut(fid).unwrap();
    it.shape = designcraft_doc::Shape::Path;
    it.path = designcraft_geom::shapes::line(Point::ZERO, Point::new(f64::NAN, 0.0));
    it.text_frame_mut().unwrap().options.path =
        Some(designcraft_doc::PathType { start: 0.0, end: Some(50.0), flip: false, align: designcraft_doc::PathAlign::Baseline });
    let _ = compose_story(&d, sid, &ComposeOptions::default());
}

fn two_keep_frames(text: &str) -> (Document, StoryId, ItemId, ItemId) {
    let (mut d, sid, first) = baseline_fit_doc(text, 48.0);
    d.item_mut(first).unwrap().path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 75.0, 48.0));
    let lid = d.default_layer();
    let (second, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 0.0, 210.0, 69.0), lid, "", ParaFormat::default()).unwrap();
    let options = d.item(first).unwrap().text_frame().unwrap().options.clone();
    d.item_mut(second).unwrap().text_frame_mut().unwrap().options = options;
    d.thread(first, second).unwrap();
    (d, sid, first, second)
}

#[test]
fn keep_chain_spanning_frames_does_not_empty_its_top_column() {
    let a = "One\u{2028}Two\u{2028}Three\u{2028}Four\u{2028}Five\u{2028}Six";
    let b = "Seven\u{2028}Eight\u{2028}Nine\u{2028}Ten";
    let text = format!("{a}\n{b}\nEnd");
    let (mut d, sid, first, second) = two_keep_frames(&text);
    let paras = &mut d.story_mut(sid).unwrap().paras;
    paras[0].para.keep_with_next = Some(2);
    paras[0].para.space_after = Some(2.0);
    paras[1].para.keep_with_next = Some(2);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    // The keep chain cannot fit in either column. Fall back to flowing it, rather
    // than moving a paragraph already at a column top and throwing that column away.
    assert_eq!(cs.frame(first).unwrap().lines.len(), 4);
    assert_eq!(cs.frame(second).unwrap().lines.len(), 6);
    assert_eq!(cs.overset_at, Some(a.len() + b.len() + 2));
}

#[test]
fn satisfiable_keep_chain_still_moves_together_to_the_next_frame() {
    let text = "One\u{2028}Two\nHeading\nSubheading\nBody";
    let (mut d, sid, first, second) = two_keep_frames(text);
    let paras = &mut d.story_mut(sid).unwrap().paras;
    paras[1].para.keep_with_next = Some(1);
    paras[2].para.keep_with_next = Some(1);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    assert_eq!(cs.frame(first).unwrap().lines.len(), 2);
    assert_eq!(cs.frame(second).unwrap().lines.iter().map(|l| l.para).collect::<Vec<_>>(), [1, 2, 3]);
}

/// OS/2 field offsets: sTypoAscender, sTypoDescender, the high half of ulCodePageRange1, sxHeight,
/// sCapHeight.
const TYPO_ASCENDER: usize = 68;
const TYPO_DESCENDER: usize = 70;
const CODE_PAGES_HIGH: usize = 78;
const X_HEIGHT: usize = 86;
const CAP_HEIGHT: usize = 88;

/// Source Sans 3 Regular (1000 units per em; OS/2 typo ascender = hhea ascender = 1000, cap height
/// 660, x height 486) renamed to `family` (13 characters, the length of "Source Sans 3"), with the
/// OS/2 fields at the given offsets set, or without an OS/2 table for `None`.
fn test_font(family: &str, os2_fields: Option<&[(usize, i16)]>) -> Vec<u8> {
    let mut b = designcraft_fonts::bundled()[0].to_vec();
    assert_eq!(family.len(), "Source Sans 3".len());
    let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>();
    for (from, to) in [(utf16("Source Sans 3"), utf16(family)), (b"Source Sans 3".to_vec(), family.as_bytes().to_vec())] {
        let mut i = 0;
        while let Some(p) = b[i..].windows(from.len()).position(|w| w == from.as_slice()) {
            b[i + p..i + p + to.len()].copy_from_slice(&to);
            i += p + to.len();
        }
    }
    let tables = u16::from_be_bytes([b[4], b[5]]) as usize;
    let rec = (0..tables).map(|t| 12 + 16 * t).find(|&r| &b[r..r + 4] == b"OS/2").unwrap();
    match os2_fields {
        Some(fields) => {
            let os2 = u32::from_be_bytes(b[rec + 8..rec + 12].try_into().unwrap()) as usize;
            for &(at, v) in fields {
                b[os2 + at..os2 + at + 2].copy_from_slice(&v.to_be_bytes());
            }
        }
        // Still sorted between its neighbours, so the table directory stays valid.
        None => b[rec..rec + 4].copy_from_slice(b"OS/1"),
    }
    b
}

/// [`test_font`] with OS/2 `sTypoAscender` set to `typo_ascender`, or without OS/2 for `None`.
fn typo_test_font(family: &str, typo_ascender: Option<i16>) -> Vec<u8> {
    test_font(family, typo_ascender.map(|v| [(TYPO_ASCENDER, v)]).as_ref().map(|f| f.as_slice()))
}

/// First baseline (frame space) of a 20 pt line in `family` in a frame at y = 36 with a 4 pt top
/// inset, set up by `opts`.
fn first_baseline_in(family: &str, opts: impl Fn(&mut designcraft_doc::TextFrameOptions)) -> f64 {
    first_baseline_in_dir(family, false, opts)
}

/// [`first_baseline_in`] in a vertical story when `vertical`.
fn first_baseline_in_dir(family: &str, vertical: bool, opts: impl Fn(&mut designcraft_doc::TextFrameOptions)) -> f64 {
    let (mut d, sid, fid) = doc_with("Hxg Hxg", Rect::new(36.0, 36.0, 300.0, 300.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..7, |f| {
        f.over.font_family = Some(family.into());
        f.over.font_style = Some("Regular".into());
        f.over.size = Some(20.0);
    });
    d.story_mut(sid).unwrap().vertical = vertical;
    let tf = d.item_mut(fid).unwrap().text_frame_mut().unwrap();
    tf.options.inset = [4.0, 0.0, 0.0, 0.0];
    opts(&mut tf.options);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    cs.frames[0].lines[0].baseline
}

#[test]
fn ascent_first_baseline_uses_the_typographic_ascender() {
    use designcraft_doc::FirstBaseline;
    let db = designcraft_fonts::FontDb::global();
    db.add_font(typo_test_font("TypoAscent 07", Some(700)));
    let face = db.face("TypoAscent 07", "Regular");
    assert_eq!(face.family, "TypoAscent 07");
    assert_eq!((face.ascent, face.typo_ascent), (1000.0, 700.0), "hhea 1 em, typo 0.7 em");
    let top = 36.0 + 4.0;
    let at = |kind: FirstBaseline, min: f64| {
        first_baseline_in("TypoAscent 07", |o| {
            o.first_baseline = kind;
            o.first_baseline_min = min;
        })
    };
    let close = |a: f64, b: f64| (a - b).abs() < 0.01;
    // Ascent: top + typo ascender (0.7 em of 20 pt), not the hhea ascender (1 em).
    assert!(close(at(FirstBaseline::Ascent, 0.0), top + 14.0), "{}", at(FirstBaseline::Ascent, 0.0));
    // The minimum offset still wins when it is larger.
    assert!(close(at(FirstBaseline::Ascent, 18.0), top + 18.0));
    assert!(close(at(FirstBaseline::Ascent, 10.0), top + 14.0));
    // The other kinds don't use it.
    assert!(close(at(FirstBaseline::CapHeight, 0.0), top + 0.660 * 20.0));
    assert!(close(at(FirstBaseline::XHeight, 0.0), top + 0.486 * 20.0));
    assert!(close(at(FirstBaseline::Leading, 0.0), top + 24.0));
    assert!(close(at(FirstBaseline::Fixed, 0.0), top));
    // A mixed first line takes its tallest typographic ascender: 0.7 × 20 pt beats 1 em × 10 pt …
    let (mut d, sid, fid) = doc_with("Hxg Hxg", Rect::new(36.0, 36.0, 300.0, 300.0), ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    st.format_chars(0..3, |f| {
        f.over.font_family = Some("TypoAscent 07".into());
        f.over.size = Some(20.0);
    });
    st.format_chars(3..7, |f| {
        f.over.font_family = Some("Source Sans 3".into());
        f.over.size = Some(10.0);
    });
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.inset = [4.0, 0.0, 0.0, 0.0];
    let first = |d: &Document| compose_story(d, sid, &ComposeOptions::default()).frames[0].lines[0].baseline;
    assert!(close(first(&d), top + 14.0), "{}", first(&d));
    // … and 1 em × 16 pt beats it.
    d.story_mut(sid).unwrap().format_chars(3..7, |f| f.over.size = Some(16.0));
    assert!(close(first(&d), top + 16.0), "{}", first(&d));
}

/// A frame whose insets fill its height has a text area with no height, and no line fits in it,
/// with a fixed first baseline of 0 as with the other first baselines: the text is overset. A
/// line set there had its baseline on the top inset and its descenders below the frame.
#[test]
fn a_text_area_with_no_height_sets_no_line() {
    use designcraft_doc::FirstBaseline;
    for inset in [[299.0, 0.0, 2.0, 0.0], [270.0, 0.0, 30.0, 0.0], [0.0, 0.0, 310.0, 0.0]] {
        for kind in [FirstBaseline::Fixed, FirstBaseline::Ascent, FirstBaseline::Leading] {
            let (mut d, sid, fid) = doc_with("One", Rect::new(0.0, 0.0, 200.0, 300.0), ParaAttrs::default());
            let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
            o.inset = inset;
            o.first_baseline = kind;
            o.first_baseline_min = 0.0;
            assert_eq!(d.item(fid).unwrap().text_area().height(), 0.0, "{inset:?}");
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            assert!(
                all_lines(&cs).is_empty(),
                "{inset:?} {kind:?}: {:?}",
                all_lines(&cs).iter().map(|l| (l.baseline, l.descent)).collect::<Vec<_>>()
            );
            assert_eq!(cs.overset_at, Some(0), "{inset:?} {kind:?}");
        }
    }
    // A text area 1 pt tall still holds the line at its top with a fixed first baseline of 0.
    let (mut d, sid, fid) = doc_with("One", Rect::new(0.0, 0.0, 200.0, 300.0), ParaAttrs::default());
    let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
    o.inset = [289.0, 0.0, 10.0, 0.0];
    o.first_baseline = FirstBaseline::Fixed;
    o.first_baseline_min = 0.0;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert_eq!(lines.len(), 1);
    assert!((lines[0].baseline - 289.0).abs() < 1e-6, "baseline {}", lines[0].baseline);
    assert_eq!(cs.overset_at, None);
}

#[test]
fn em_box_first_baseline_follows_base_then_the_typo_box_or_the_cap_height() {
    use designcraft_doc::FirstBaseline;
    let db = designcraft_fonts::FontDb::global();
    // [`test_font`] (typo descender -326, cap height 660), with or without its `BASE` table, whose
    // em box bottom (`ideo`) is at -170 units.
    let add = |family: &str, base: bool, fields: &[(usize, i16)]| {
        let mut b = test_font(family, Some(fields));
        if !base {
            let tables = u16::from_be_bytes([b[4], b[5]]) as usize;
            let rec = (0..tables).map(|t| 12 + 16 * t).find(|&r| &b[r..r + 4] == b"BASE").unwrap();
            // Still sorted between its neighbours, so the table directory stays valid.
            b[rec..rec + 4].copy_from_slice(b"BASX");
        }
        db.add_font(b);
        db.face(family, "Regular").declared_em_box()
    };
    // Typo ascender − descender = 1 em in a CJK font (JIS code page, bit 17): the typo ascender is
    // the top.
    let typo = [(TYPO_ASCENDER, 850), (TYPO_DESCENDER, -150)];
    assert_eq!(add("EmBoxTypo 850", false, &[typo[0], typo[1], (CODE_PAGES_HIGH, 1 << 1)]), Some((850.0, -150.0)));
    // In a Latin font the cap height decides: 0.5 em + 660 / 2.
    assert_eq!(add("EmBoxLatn 850", false, &typo), Some((830.0, -170.0)));
    // Otherwise the em box is centred on half the cap height: 0.5 em + 600 / 2.
    assert_eq!(add("EmBoxCapH 600", false, &[(TYPO_ASCENDER, 700), (CAP_HEIGHT, 600)]), Some((800.0, -200.0)));
    // No OS/2 cap height: the H glyph's top, 656.
    assert_eq!(add("EmBoxGlyphH 0", false, &[(TYPO_ASCENDER, 700), (CAP_HEIGHT, 0)]), Some((828.0, -172.0)));
    // A `BASE` em box comes first.
    assert_eq!(add("EmBoxBase 850", true, &[(TYPO_ASCENDER, 850), (TYPO_DESCENDER, -150)]), Some((830.0, -170.0)));
    let (mut d, sid, fid) = doc_with("Hxg Hxg", Rect::new(36.0, 36.0, 300.0, 300.0), ParaAttrs::default());
    let mut first = |family: &str, sizes: [f64; 2], kind: FirstBaseline| {
        let st = d.story_mut(sid).unwrap();
        for (range, size) in [(0..4, sizes[0]), (4..7, sizes[1])] {
            st.format_chars(range, |f| {
                f.over.font_family = Some(family.into());
                f.over.font_style = Some("Regular".into());
                f.over.size = Some(size);
            });
        }
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.first_baseline = kind;
        compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].baseline - 36.0
    };
    let close = |a: f64, b: f64| (a - b).abs() < 0.01;
    let asc = first("EmBoxCapH 600", [10.0; 2], FirstBaseline::Ascent);
    assert!(close(asc, 7.0), "{asc}");
    for (family, top) in [("EmBoxTypo 850", 8.5), ("EmBoxLatn 850", 8.3), ("EmBoxCapH 600", 8.0), ("EmBoxGlyphH 0", 8.28), ("EmBoxBase 850", 8.3)] {
        let emb = first(family, [10.0; 2], FirstBaseline::EmboxHeight);
        assert!(close(emb, top), "{family}: {emb}");
    }
    // A mixed first line takes its largest size.
    let emb = first("EmBoxCapH 600", [10.0, 20.0], FirstBaseline::EmboxHeight);
    assert!(close(emb, 16.0), "{emb}");
}

#[test]
fn em_box_first_baseline_in_a_latin_font_with_a_one_em_typo_box_follows_the_cap_height() {
    use designcraft_doc::FirstBaseline;
    // DejaVu Serif: 2048 units per em, typo ascender 1556 and descender -492 (one em), cap height
    // 1493. Read from the system fonts; the test skips where it isn't installed.
    let Some(bytes) = designcraft_fonts::system_font_dirs().iter().find_map(|dir| {
        ["truetype/dejavu/DejaVuSerif.ttf", "dejavu/DejaVuSerif.ttf", "DejaVuSerif.ttf"].iter().find_map(|p| std::fs::read(dir.join(p)).ok())
    }) else {
        eprintln!("skipped: DejaVu Serif isn't installed");
        return;
    };
    let db = designcraft_fonts::FontDb::global();
    db.add_font(bytes);
    let face = db.face("DejaVu Serif", "Book");
    assert_eq!(face.family, "DejaVu Serif");
    let (mut d, sid, fid) = doc_with("Hxg Hxg", Rect::new(36.0, 36.0, 300.0, 300.0), ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    let n = st.len();
    st.format_chars(0..n, |f| {
        f.over.font_family = Some("DejaVu Serif".into());
        f.over.font_style = Some("Book".into());
        f.over.size = Some(10.0);
    });
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.first_baseline = FirstBaseline::EmboxHeight;
    let first = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].baseline - 36.0;
    // 0.5 em + cap height / 2, not the 1556-unit typo ascender (7.60 pt).
    let expected = 5.0 + 1493.0 / 2048.0 * 5.0;
    assert!((first - expected).abs() < 0.01, "{first}, expected {expected}");
}

#[test]
fn em_box_first_baseline_ignores_baseline_shift() {
    use designcraft_doc::FirstBaseline;
    let db = designcraft_fonts::FontDb::global();
    // Source Sans 3's `BASE` em box tops 0.83 em above the baseline.
    db.add_font(test_font("EmBoxShft 830", Some(&[])));
    let (mut d, sid, fid) = doc_with("Hxg Hxg", Rect::new(36.0, 36.0, 300.0, 300.0), ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    st.format_chars(0..7, |f| {
        f.over.font_family = Some("EmBoxShft 830".into());
        f.over.font_style = Some("Regular".into());
        f.over.size = Some(10.0);
    });
    st.format_chars(4..7, |f| f.over.baseline_shift = Some(1.0));
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.first_baseline = FirstBaseline::EmboxHeight;
    let frames = compose_story(&d, sid, &ComposeOptions::default()).frames;
    let line = &frames[0].lines[0];
    // The unshifted run's baseline stays 8.3 pt below the frame top; the shifted run is drawn 1 pt
    // higher.
    assert!((line.baseline - 36.0 - 8.3).abs() < 0.01, "{}", line.baseline);
    let ys: Vec<f64> = line.glyphs.iter().map(|g| g.y).collect();
    assert_eq!(ys.len(), 7, "{ys:?}");
    assert!(ys[..3].iter().all(|y| y.abs() < 0.01), "{ys:?}");
    assert!(ys[4..].iter().all(|y| (y + 1.0).abs() < 0.01), "{ys:?}");
}

#[test]
fn ascent_first_baseline_falls_back_to_the_ascent_without_a_usable_typo_ascender() {
    let db = designcraft_fonts::FontDb::global();
    // No OS/2 table, a negative and an absurd typo ascender: the (hhea) ascent, 1 em.
    for (family, typo) in [("TypoAscentNoO", None), ("TypoAscentNeg", Some(-300)), ("TypoAscentBig", Some(i16::MAX))] {
        db.add_font(typo_test_font(family, typo));
        let face = db.face(family, "Regular");
        assert_eq!(face.family, family);
        assert_eq!(face.typo_ascent, face.ascent, "{family}");
        let b = first_baseline_in(family, |_| {});
        assert!((b - (36.0 + 4.0 + 20.0)).abs() < 0.01, "{family}: {b}");
    }
}

#[test]
fn vertical_frames_keep_the_ascent_first_baseline() {
    let db = designcraft_fonts::FontDb::global();
    db.add_font(typo_test_font("TypoAscentVrt", Some(700)));
    let b = first_baseline_in_dir("TypoAscentVrt", true, |o| {
        o.inset = [0.0; 4];
    });
    // Composed in the turned box (no inset): the hhea ascent, 1 em of 20 pt.
    assert!((b - 20.0).abs() < 0.01, "{b}");
}

#[test]
fn a_visible_frame_stroke_insets_the_text() {
    use designcraft_doc::{Stroke, StrokeAlign};
    let line = |stroke: Option<(StrokeAlign, &str)>| {
        let (mut d, sid, fid) = doc_with("Hxg", Rect::new(36.0, 36.0, 300.0, 300.0), ParaAttrs::default());
        let it = d.item_mut(fid).unwrap();
        if let Some((align, swatch)) = stroke {
            it.stroke = Stroke { weight: 4.0, align, swatch: swatch.into(), ..Stroke::default() };
        }
        it.text_frame_mut().unwrap().options.inset = [4.0; 4];
        let l = &compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0];
        (l.baseline, l.x0, l.x1)
    };
    let black = designcraft_color::swatch::BLACK;
    let (b, x0, x1) = line(None);
    // The part of the 4 pt stroke inside the frame: half of it centred, all of it inside, none
    // outside or without a colour; on the left and right as on the top.
    for (stroke, d) in [
        ((StrokeAlign::Center, black), 2.0),
        ((StrokeAlign::Inside, black), 4.0),
        ((StrokeAlign::Outside, black), 0.0),
        ((StrokeAlign::Inside, designcraft_color::swatch::NONE), 0.0),
    ] {
        let (sb, sx0, sx1) = line(Some(stroke));
        assert!((sb - (b + d)).abs() < 1e-6, "{stroke:?}: baseline {sb} vs {b}");
        assert!((sx0 - (x0 + d)).abs() < 1e-6 && (sx1 - (x1 - d)).abs() < 1e-6, "{stroke:?}: {sx0}..{sx1} vs {x0}..{x1}");
    }
}

#[test]
fn list_labels_do_not_raise_the_ascent_first_baseline() {
    use designcraft_doc::{CharAttrs, ListType};
    // The paragraph's own character size (the label's) is 40 pt; its text is 10 pt (Source Sans 3:
    // typo ascender 1 em).
    let line = |text: &str, list: ListType| {
        let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 300.0, 300.0), ParaAttrs { list_type: Some(list), ..Default::default() });
        let st = d.story_mut(sid).unwrap();
        for p in &mut st.paras {
            p.chars = CharAttrs { font_family: Some("Source Sans 3".into()), size: Some(40.0), ..Default::default() };
        }
        st.format_chars(0..text.len(), |f| f.over.size = Some(10.0));
        let l = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].clone();
        (l.baseline, l.ascent, l.leading)
    };
    let (b, asc, lead) = line("Hxg Hxg", ListType::None);
    // 1 em of the 10 pt text below the frame top.
    assert!((b - 46.0).abs() < 0.01, "{b}");
    for list in [ListType::Bullets, ListType::Numbers] {
        let (lb, lasc, llead) = line("Hxg Hxg", list);
        assert!((lb - b).abs() < 1e-6, "{list:?}: {lb} vs {b}");
        // The 40 pt label still sets the line's ascent, but the 10 pt text sets its leading:
        // lines are spaced by the text (12 pt), not by the label (which would be 48 pt).
        assert!(lasc > asc + 20.0 && (llead - 12.0).abs() < 1e-6 && (lead - 12.0).abs() < 1e-6, "{list:?}: {lasc} {asc} {llead} {lead}");
    }
    // An empty bulleted paragraph sits like an empty paragraph.
    let (eb, _, _) = line("", ListType::None);
    let (ebl, _, _) = line("", ListType::Bullets);
    assert!((ebl - eb).abs() < 1e-6, "{ebl} vs {eb}");
}

#[test]
fn bulleted_lines_space_by_the_text_not_the_label() {
    use designcraft_doc::ListType;
    // Three bulleted paragraphs whose text is 8 pt (auto leading 8 × 1.2 = 9.6), while each
    // label is shaped from the paragraph's 12 pt character style (auto leading 14.4). Lines
    // must be spaced by the text, not by the label.
    let text = "one\ntwo\nthree";
    let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 300.0, 300.0), ParaAttrs { list_type: Some(ListType::Bullets), ..Default::default() });
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.size = Some(8.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert_eq!(lines.len(), 3, "one line per paragraph");
    for w in lines.windows(2) {
        let gap = w[1].baseline - w[0].baseline;
        assert!((gap - 9.6).abs() < 1e-6, "gap {gap}: expected the 8 pt text's leading 9.6, not the 12 pt label's 14.4");
    }
}

/// A bulleted paragraph under Aki Below whose label is much larger than its text: the label sets
/// the first line's leading reference (its em box top), while the leading now comes from the text.
/// The reference difference must not be added on top of that text leading, or the wrapped second
/// line climbs above the first.
#[test]
fn a_larger_list_label_does_not_lift_the_wrapped_text_under_aki_below() {
    use designcraft_doc::cjk::LeadingModel;
    use designcraft_doc::{CharAttrs, ListType};
    let text = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen";
    let para = ParaAttrs { list_type: Some(ListType::Bullets), ..japanese() };
    let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 300.0, 400.0), para);
    let st = d.story_mut(sid).unwrap();
    // The label is shaped from the paragraph's base characters: 32 pt under Aki Below. The text
    // itself is 8 pt (auto leading 9.6).
    st.paras[0].chars = CharAttrs { size: Some(32.0), leading_model: Some(LeadingModel::AkiBelow), ..Default::default() };
    st.format_chars(0..text.len(), |f| f.over.size = Some(8.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!(lines.len() >= 2, "{} lines", lines.len());
    for w in lines.windows(2) {
        let gap = w[1].baseline - w[0].baseline;
        assert!(gap > 0.0, "line 2 sits {gap} above line 1: wrapped text must stay below the line it wraps from");
        assert!((gap - 9.6).abs() < 1e-6, "gap {gap}: expected the 8 pt text's leading 9.6");
    }
}

#[test]
fn spaces_count_toward_the_ascent_first_baseline() {
    // 10 pt text with a 40 pt space between its words (Source Sans 3: typo ascender 1 em).
    let (mut d, sid, _) = doc_with("Hxg Hxg", Rect::new(36.0, 36.0, 300.0, 300.0), ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    st.format_chars(0..7, |f| {
        f.over.font_family = Some("Source Sans 3".into());
        f.over.size = Some(10.0);
    });
    st.format_chars(3..4, |f| f.over.size = Some(40.0));
    let l = &compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0];
    assert!((l.baseline - (36.0 + 40.0)).abs() < 0.01, "{}", l.baseline);
}

#[test]
fn vertical_scale_does_not_move_the_ascent_first_baseline() {
    let db = designcraft_fonts::FontDb::global();
    db.add_font(typo_test_font("TypoAscentVSc", Some(700)));
    let line = |v_scale: f64| {
        let (mut d, sid, fid) = doc_with("Hxg", Rect::new(36.0, 36.0, 300.0, 300.0), ParaAttrs::default());
        d.story_mut(sid).unwrap().format_chars(0..3, |f| {
            f.over.font_family = Some("TypoAscentVSc".into());
            f.over.size = Some(20.0);
            f.over.v_scale = Some(v_scale);
        });
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.inset = [4.0, 0.0, 0.0, 0.0];
        let l = &compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0];
        (l.baseline, l.ascent)
    };
    let ((b100, a100), (b200, a200)) = (line(1.0), line(2.0));
    // The typo ascender of the nominal size (0.7 × 20 pt) at 100 % and at 200 %.
    assert!((b100 - (36.0 + 4.0 + 14.0)).abs() < 0.01, "{b100}");
    assert!((b200 - b100).abs() < 0.01, "{b200} vs {b100}");
    // The line box keeps the scaled ascent.
    assert!((a100 - 20.0).abs() < 0.01 && (a200 - 40.0).abs() < 0.01, "{a100} {a200}");
}

#[test]
fn cap_height_and_x_height_first_baselines_use_the_fonts_cap_and_x_heights() {
    use designcraft_doc::FirstBaseline;
    let db = designcraft_fonts::FontDb::global();
    db.add_font(test_font("CapXHeight 01", Some(&[(CAP_HEIGHT, 500), (X_HEIGHT, 300)])));
    let face = db.face("CapXHeight 01", "Regular");
    assert_eq!(face.family, "CapXHeight 01");
    assert_eq!((face.ascent, face.cap_height, face.x_height), (1000.0, 500.0, 300.0));
    let top = 36.0 + 4.0;
    let at = |kind: FirstBaseline, min: f64| {
        first_baseline_in("CapXHeight 01", |o| {
            o.first_baseline = kind;
            o.first_baseline_min = min;
        })
    };
    let close = |a: f64, b: f64| (a - b).abs() < 0.01;
    // Cap height 0.5 em and x height 0.3 em of 20 pt, not 0.72 / 0.5 of the 1 em ascent.
    assert!(close(at(FirstBaseline::CapHeight, 0.0), top + 10.0), "{}", at(FirstBaseline::CapHeight, 0.0));
    assert!(close(at(FirstBaseline::XHeight, 0.0), top + 6.0), "{}", at(FirstBaseline::XHeight, 0.0));
    // The minimum offset still wins when it is larger.
    assert!(close(at(FirstBaseline::CapHeight, 12.0), top + 12.0));
    assert!(close(at(FirstBaseline::XHeight, 5.0), top + 6.0));
    // Vertical scale and a raised baseline count, as for the ascent.
    let (mut d, sid, fid) = doc_with("Hxg Hxg", Rect::new(36.0, 36.0, 300.0, 300.0), ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    st.format_chars(0..7, |f| {
        f.over.font_family = Some("CapXHeight 01".into());
        f.over.size = Some(20.0);
        f.over.v_scale = Some(1.5);
    });
    st.format_chars(4..5, |f| f.over.baseline_shift = Some(1.0));
    let tf = d.item_mut(fid).unwrap().text_frame_mut().unwrap();
    tf.options.inset = [4.0, 0.0, 0.0, 0.0];
    tf.options.first_baseline = FirstBaseline::CapHeight;
    let first = |d: &Document| compose_story(d, sid, &ComposeOptions::default()).frames[0].lines[0].baseline;
    assert!(close(first(&d), top + 15.0 + 1.0), "{}", first(&d));
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.first_baseline = FirstBaseline::XHeight;
    assert!(close(first(&d), top + 9.0 + 1.0), "{}", first(&d));
}

#[test]
fn cap_height_and_x_height_fall_back_without_usable_os2_values() {
    use designcraft_doc::FirstBaseline;
    let db = designcraft_fonts::FontDb::global();
    // No OS/2 table, zero / negative and absurd values: the top of the H (0.656 em) and of the x
    // (0.486 em).
    let zero: &[(usize, i16)] = &[(CAP_HEIGHT, 0), (X_HEIGHT, -40)];
    let big: &[(usize, i16)] = &[(CAP_HEIGHT, i16::MAX), (X_HEIGHT, i16::MAX)];
    for (family, fields) in [("CapXHeightNoO", None), ("CapXHeightNeg", Some(zero)), ("CapXHeightBig", Some(big))] {
        db.add_font(test_font(family, fields));
        let face = db.face(family, "Regular");
        assert_eq!(face.family, family);
        assert_eq!((face.cap_height, face.x_height), (656.0, 486.0), "{family}");
        let cap = first_baseline_in(family, |o| o.first_baseline = FirstBaseline::CapHeight);
        let x = first_baseline_in(family, |o| o.first_baseline = FirstBaseline::XHeight);
        assert!((cap - (40.0 + 13.12)).abs() < 0.01 && (x - (40.0 + 9.72)).abs() < 0.01, "{family}: {cap} {x}");
    }
}

#[test]
fn vertical_frames_keep_the_cap_height_and_x_height_first_baselines() {
    use designcraft_doc::FirstBaseline;
    let db = designcraft_fonts::FontDb::global();
    db.add_font(test_font("CapXHeightVrt", Some(&[(CAP_HEIGHT, 500), (X_HEIGHT, 300)])));
    let at = |kind: FirstBaseline| {
        first_baseline_in_dir("CapXHeightVrt", true, |o| {
            o.first_baseline = kind;
            o.inset = [0.0; 4];
        })
    };
    // 0.72 and 0.5 of the 1 em ascent of 20 pt.
    assert!((at(FirstBaseline::CapHeight) - 14.4).abs() < 0.01, "{}", at(FirstBaseline::CapHeight));
    assert!((at(FirstBaseline::XHeight) - 10.0).abs() < 0.01, "{}", at(FirstBaseline::XHeight));
}

// ---------- drop caps ----------

/// `text` set 10 pt on 12 pt leading in a 300 pt measure, with `para` on top.
fn drop_doc(text: &str, para: ParaAttrs) -> (Document, StoryId, ItemId) {
    drop_doc_in(text, Rect::new(0.0, 0.0, 300.0, 1000.0), para)
}

fn drop_doc_in(text: &str, rect: Rect, para: ParaAttrs) -> (Document, StoryId, ItemId) {
    let (mut d, sid, fid) = doc_with(text, rect, para);
    for p in &mut d.story_mut(sid).unwrap().paras {
        p.chars = designcraft_doc::CharAttrs { size: Some(10.0), leading: Some(designcraft_doc::Leading::Points(12.0)), ..Default::default() };
    }
    (d, sid, fid)
}

fn drop_cap(lines: u32, chars: u32) -> ParaAttrs {
    ParaAttrs { drop_cap_lines: Some(lines), drop_cap_chars: Some(chars), ..Default::default() }
}

/// Cap height of a placed glyph, in points.
fn cap_of(g: &PlacedGlyph) -> f64 {
    g.face.cap_height * g.sy
}

/// x of the first glyph of `l` set from story byte `from` on.
fn text_x(l: &Line, from: usize) -> f64 {
    l.glyphs.iter().find(|g| g.len > 0 && g.byte >= from).map(|g| g.x).unwrap()
}

/// Vertical justification moves the drop cap's box with its line.
#[test]
fn drop_cap_box_follows_vertical_justification() {
    let (mut d, sid, fid) = drop_doc_in(&[LOREM; 2].join(" "), Rect::new(0.0, 0.0, 300.0, 400.0), drop_cap(3, 1));
    let top = compose_story(&d, sid, &ComposeOptions::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = designcraft_doc::VerticalJustification::Bottom;
    let bottom = compose_story(&d, sid, &ComposeOptions::default());
    let (a, b) = (&top.frame(fid).unwrap().lines[0], &bottom.frame(fid).unwrap().lines[0]);
    let dy = b.baseline - a.baseline;
    assert!(dy > 1.0);
    let (da, db) = (a.drop_cap.unwrap(), b.drop_cap.unwrap());
    assert!((db.baseline - da.baseline - dy).abs() < 1e-6);
    assert!((db.rect.y0 - da.rect.y0 - dy).abs() < 1e-6 && (db.rect.y1 - da.rect.y1 - dy).abs() < 1e-6);
}

/// Ink top and bottom of a placed glyph on a line at `baseline`, y-down.
fn ink_span(g: &PlacedGlyph, baseline: f64) -> (f64, f64) {
    let ink = designcraft_geom::Shape::bounding_box(&*designcraft_fonts::FontDb::global().outline(&g.face, g.gid));
    (baseline + g.y + ink.y0 * g.sy, baseline + g.y + ink.y1 * g.sy)
}

/// Hangul has no cap height: a Hangul drop cap scaled by the cap height comes out too large and
/// runs into the line below its last one.
#[test]
fn a_hangul_drop_cap_is_sized_by_its_ink() {
    // 가 is drawn as g (ink below the baseline, none up to the cap line), the text after it as H.
    let mut map = vec![('가', 'g'), (' ', ' ')];
    map.extend("나다라마바사".chars().map(|c| (c, 'H')));
    let font = designcraft_fonts::testing::font_mapping("DC Test Drop Hangul", &map).unwrap();
    designcraft_fonts::FontDb::global().add_font(font);
    let text = ["가나다라 마바사"; 30].join(" ");
    let (mut d, sid, _) = drop_doc(&text, drop_cap(3, 1));
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some("DC Test Drop Hangul".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let dc = &lines[0].glyphs[0];
    assert_eq!((dc.byte, dc.len), (0, '가'.len_utf8()));
    let (top, bottom) = ink_span(dc, lines[0].baseline);
    let body = lines[0].glyphs.iter().find(|g| g.byte == '가'.len_utf8()).unwrap();
    // Its ink runs from the ink top of the text on line 1 down to the ink bottom of the text on
    // line 3 (its 가s, drawn as g), not past it into line 4.
    let text_bottom = lines[2].glyphs.iter().map(|g| ink_span(g, lines[2].baseline)).filter(|(t, b)| b > t).map(|(_, b)| b).fold(f64::MIN, f64::max);
    assert!(text_bottom > lines[2].baseline + 1.0, "line 3's text is inked below its baseline");
    assert!((bottom - text_bottom).abs() < 0.01, "ink bottom {bottom}, line 3's text {text_bottom}");
    assert!((top - ink_span(body, lines[0].baseline).0).abs() < 0.01, "ink top {top}");
    // A one-line drop cap keeps its size and its baseline.
    let (mut d, sid, _) = drop_doc(&text, drop_cap(1, 1));
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some("DC Test Drop Hangul".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = all_lines(&cs)[0];
    let (dc, body) = (&line.glyphs[0], line.glyphs.iter().find(|g| g.byte == '가'.len_utf8()).unwrap());
    assert!((dc.sy - body.sy).abs() < 1e-9 && dc.y.abs() < 1e-9, "one-line drop cap: sy {} vs {}, y {}", dc.sy, body.sy, dc.y);
}

/// A three-line drop cap of 가 drawn as `glyph` (font `family`), the text after it (no 가) as H,
/// after `edit` (given the story and its text's length).
fn hangul_drop_cap(family: &str, glyph: char, edit: impl FnOnce(&mut designcraft_doc::Story, usize)) -> ComposedStory {
    hangul_drop_cap_of(family, glyph, 'H', "가", edit)
}

/// A three-line drop cap of `cap` (its 가 drawn as `glyph`), the text after it drawn as `body`.
fn hangul_drop_cap_of(family: &str, glyph: char, body: char, cap: &str, edit: impl FnOnce(&mut designcraft_doc::Story, usize)) -> ComposedStory {
    let mut map = vec![
        ('가', glyph),
        (' ', ' '),
        ('\u{A0}', ' '),
        ('\u{202F}', ' '),
        ('Ａ', 'A'),
        ('１', '1'),
        ('“', '"'),
        ('"', '"'),
        ('(', '('),
        ('「', '('),
        ('（', '('),
        ('、', ','),
    ];
    map.extend("나다라마바사".chars().map(|c| (c, body)));
    let font = designcraft_fonts::testing::font_mapping(family, &map).unwrap();
    designcraft_fonts::FontDb::global().add_font(font);
    let text = format!("{cap}{}", ["나다라 마바사"; 30].join(" "));
    let (mut d, sid, _) = drop_doc(&text, drop_cap(3, cap.chars().count() as u32));
    let story = d.story_mut(sid).unwrap();
    story.format_chars(0..text.len(), |f| f.over.font_family = Some(family.into()));
    edit(story, text.len());
    compose_story(&d, sid, &ComposeOptions::default())
}

/// CJK text is inked below its baseline too: a CJK drop cap is fitted ink to ink, its ink bottom
/// on the text's ink bottom on its last line, not on the baseline above it.
#[test]
fn a_cjk_drop_cap_ends_at_the_ink_bottom_of_the_text_beside_it() {
    // The text after the drop cap is drawn as p (ink below the baseline).
    let cs = hangul_drop_cap_of("DC Test Drop Hangul Inked Text", 'g', 'p', "가", |_, _| {});
    let lines = all_lines(&cs);
    let dc = &lines[0].glyphs[0];
    let (top, bottom) = ink_span(dc, lines[0].baseline);
    let body = |l: usize| {
        let line = lines[l];
        // The first inked glyph of the text (spaces have no ink).
        let inked = line.glyphs.iter().filter(|g| g.byte > 0).map(|g| ink_span(g, line.baseline)).find(|(t, b)| b > t);
        inked.unwrap()
    };
    assert!(body(2).1 > lines[2].baseline + 1.0, "the text is inked below its baseline");
    assert!((bottom - body(2).1).abs() < 0.01, "ink bottom {bottom}, the text's on line 3 {}", body(2).1);
    assert!((top - body(0).0).abs() < 0.01, "ink top {top}, the text's on line 1 {}", body(0).0);
}

/// The text's ink is measured on its first CJK characters (up to 16) and stands for every line:
/// line N isn't set until the cap's size is known, so its own characters don't move the cap. With
/// shallow text first and deep text only later (and the other way round), the cap's ink bottom
/// sits the sample's depth below line 3's baseline, not at line 3's own ink bottom.
#[test]
fn a_cjk_drop_cap_is_fitted_to_the_ink_of_the_first_characters_after_it() {
    // 나 is drawn as H (no ink below the baseline), 다 as p (ink below it).
    let map = [('가', 'g'), ('나', 'H'), ('다', 'p'), (' ', ' ')];
    let font = designcraft_fonts::testing::font_mapping("DC Test Drop Hangul Sample", &map).unwrap();
    designcraft_fonts::FontDb::global().add_font(font);
    for (first, later) in [('나', '다'), ('다', '나')] {
        // 16 characters of `first` (the sample), then `later` to the end.
        let word = |c: char| c.to_string().repeat(4);
        let mut words = vec![word(first); 4];
        words.extend(std::iter::repeat_n(word(later), 60));
        let text = format!("가{}", words.join(" "));
        let (mut d, sid, _) = drop_doc(&text, drop_cap(3, 1));
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some("DC Test Drop Hangul Sample".into()));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        let (_, bottom) = ink_span(&lines[0].glyphs[0], lines[0].baseline);
        let depth = |l: usize, c: char| {
            let line = lines[l];
            let of_c = |g: &&PlacedGlyph| g.byte > 0 && text.get(g.byte..).is_some_and(|s| s.starts_with(c));
            line.glyphs.iter().filter(of_c).map(|g| ink_span(g, line.baseline).1 - line.baseline).fold(f64::MIN, f64::max)
        };
        let sample = depth(0, first);
        let line_3 = depth(2, later);
        assert!(line_3 > f64::MIN, "{first}…{later}: line 3 holds {later}");
        assert!((sample - line_3).abs() > 1.0, "{first}…{later}: line 3's ink depth {line_3} differs from the sample's {sample}");
        assert!(
            (bottom - (lines[2].baseline + sample)).abs() < 0.01,
            "{first}…{later}: ink bottom {bottom}, the sample's depth below line 3's baseline {}",
            lines[2].baseline + sample
        );
    }
}

/// A space among a CJK drop cap's characters (가 and a space, two characters) keeps it CJK.
#[test]
fn a_space_in_a_cjk_drop_cap_keeps_it_sized_by_its_ink() {
    let cs = hangul_drop_cap_of("DC Test Drop Hangul Space", 'g', 'H', "가 ", |_, _| {});
    let lines = all_lines(&cs);
    let dc = &lines[0].glyphs[0];
    let (_, bottom) = ink_span(dc, lines[0].baseline);
    assert!((bottom - lines[2].baseline).abs() < 0.01, "ink bottom {bottom}, line 3 {}", lines[2].baseline);
}

/// A nonbreaking space among a CJK drop cap's characters keeps it CJK, as a space does.
#[test]
fn a_nonbreaking_space_in_a_cjk_drop_cap_keeps_it_sized_by_its_ink() {
    let cs = hangul_drop_cap_of("DC Test Drop Hangul Nbsp", 'g', 'H', "가\u{A0}", |_, _| {});
    let lines = all_lines(&cs);
    let dc = &lines[0].glyphs[0];
    let (_, bottom) = ink_span(dc, lines[0].baseline);
    assert!((bottom - lines[2].baseline).abs() < 0.01, "ink bottom {bottom}, line 3 {}", lines[2].baseline);
}

/// Punctuation and a narrow no-break space among a CJK drop cap's characters keep it CJK: only a
/// letter or a digit that isn't CJK makes it mixed. Nor do they count toward its ink, CJK
/// punctuation (「, （, 、) included: its CJK letter runs from the text's ink top on line 1 to its
/// ink bottom on line 3, however far a quote or a bracket reaches.
#[test]
fn punctuation_in_a_cjk_drop_cap_keeps_it_sized_by_its_ink() {
    for (family, cap) in [
        ("DC Test Drop Hangul Curly Quote", "“가"),
        ("DC Test Drop Hangul Quote", "\"가"),
        ("DC Test Drop Hangul Paren", "(가"),
        ("DC Test Drop Hangul Narrow Nbsp", "가\u{202F}"),
        ("DC Test Drop Hangul Corner Bracket", "「가"),
        ("DC Test Drop Hangul Fullwidth Paren", "（가"),
        ("DC Test Drop Hangul Ideographic Comma", "가、"),
    ] {
        let cs = hangul_drop_cap_of(family, 'g', 'H', cap, |_, _| {});
        let lines = all_lines(&cs);
        let ga = cap.find('가').unwrap();
        let dc = lines[0].glyphs.iter().find(|g| g.byte == ga).unwrap();
        let (top, bottom) = ink_span(dc, lines[0].baseline);
        assert!((bottom - lines[2].baseline).abs() < 0.01, "{cap}: ink bottom {bottom}, line 3 {}", lines[2].baseline);
        let body = lines[0].glyphs.iter().find(|g| g.byte > cap.len()).unwrap();
        assert!((top - ink_span(body, lines[0].baseline).0).abs() < 0.01, "{cap}: ink top {top}, the text's {}", ink_span(body, lines[0].baseline).0);
    }
}

/// Text inked only below its baseline still has ink to measure: a CJK drop cap beside it is sized
/// by that ink, not by the cap height.
#[test]
fn a_cjk_drop_cap_beside_text_inked_below_its_baseline_is_sized_by_its_ink() {
    // The text after the drop cap is drawn as _ (ink only below the baseline).
    let cs = hangul_drop_cap_of("DC Test Drop Hangul Underscore Text", 'g', '_', "가", |_, _| {});
    let lines = all_lines(&cs);
    let dc = &lines[0].glyphs[0];
    let (top, bottom) = ink_span(dc, lines[0].baseline);
    let body = |l: usize| {
        let line = lines[l];
        line.glyphs.iter().filter(|g| g.byte > 0).map(|g| ink_span(g, line.baseline)).find(|(t, b)| b > t).unwrap()
    };
    assert!(body(0).0 > lines[0].baseline, "the text is inked only below its baseline");
    assert!((bottom - body(2).1).abs() < 0.01, "ink bottom {bottom}, the text's on line 3 {}", body(2).1);
    assert!((top - body(0).0).abs() < 0.01, "ink top {top}, the text's on line 1 {}", body(0).0);
}

/// A fullwidth Latin letter or digit (Ａ, １) is a Latin letter or a digit: with one, a CJK drop
/// cap is a mixed cap, sized by the cap height and set on its last line's baseline.
#[test]
fn a_fullwidth_letter_or_digit_makes_a_cjk_drop_cap_mixed() {
    for (family, cap) in [("DC Test Drop Hangul Fullwidth A", "가Ａ"), ("DC Test Drop Hangul Fullwidth 1", "가１")] {
        let cs = hangul_drop_cap_of(family, 'g', 'H', cap, |_, _| {});
        let lines = all_lines(&cs);
        let dc = &lines[0].glyphs[0];
        assert!((lines[0].baseline + dc.y - lines[2].baseline).abs() < 1e-6, "{cap}: drop cap baseline {}", lines[0].baseline + dc.y);
    }
}

/// Many CJK letters have no ink below the baseline (二, へ, ハ, and 으 in some Hangul fonts): a
/// drop cap of one is lowered so its ink bottom still sits on its last line's baseline.
#[test]
fn a_cjk_drop_cap_inked_above_the_baseline_is_lowered_onto_it() {
    // ^ is inked from 0.28 em up to 0.67 em, none of it below the baseline.
    let cs = hangul_drop_cap("DC Test Drop Hangul Above", '^', |_, _| {});
    let lines = all_lines(&cs);
    let (dc, body) = (&lines[0].glyphs[0], lines[0].glyphs.iter().find(|g| g.byte == '가'.len_utf8()).unwrap());
    let (top, bottom) = ink_span(dc, lines[0].baseline);
    assert!((bottom - lines[2].baseline).abs() < 0.01, "ink bottom {bottom}, line 3 {}", lines[2].baseline);
    assert!((top - ink_span(body, lines[0].baseline).0).abs() < 0.01, "ink top {top}");
}

/// A flat CJK cap (一, ー, 〜) is a stroke, not a letter-sized shape: sized by its ink it would be
/// blown up to fill the drop. It keeps the cap-height sizing.
#[test]
fn a_flat_cjk_drop_cap_is_sized_by_the_cap_height() {
    // ~ is inked from 0.26 em up to 0.4 em.
    let cs = hangul_drop_cap("DC Test Drop Hangul Flat", '~', |_, _| {});
    let lines = all_lines(&cs);
    let (dc, body) = (&lines[0].glyphs[0], lines[0].glyphs.iter().find(|g| g.byte == '가'.len_utf8()).unwrap());
    assert!((lines[0].baseline + dc.y - lines[2].baseline).abs() < 1e-6, "drop cap baseline {}", lines[0].baseline + dc.y);
    let top = lines[2].baseline - cap_of(dc);
    assert!((top - (lines[0].baseline - cap_of(body))).abs() < 0.01, "cap top {top}");
}

/// A CJK drop cap is fitted to the unshifted text, as a Latin one is to its cap height: a baseline
/// shift on the drop cap moves it by that shift, one on the text beside it leaves it alone.
#[test]
fn a_cjk_drop_cap_is_fitted_before_baseline_shift() {
    let family = "DC Test Drop Hangul Shift";
    // The drop cap's ink bottom (relative to line 3's baseline) and its scale.
    let fit = |cs: &ComposedStory| {
        let lines = all_lines(cs);
        let dc = &lines[0].glyphs[0];
        (ink_span(dc, lines[0].baseline).1 - lines[2].baseline, dc.sy)
    };
    let plain = fit(&hangul_drop_cap(family, 'g', |_, _| {}));
    let cap = '가'.len_utf8();
    let raised = fit(&hangul_drop_cap(family, 'g', |s, _| s.format_chars(0..cap, |f| f.over.baseline_shift = Some(2.0))));
    assert!((raised.0 - (plain.0 - 2.0)).abs() < 1e-6 && (raised.1 - plain.1).abs() < 1e-9, "{raised:?} vs {plain:?}");
    let text = fit(&hangul_drop_cap(family, 'g', |s, n| s.format_chars(cap..n, |f| f.over.baseline_shift = Some(2.0))));
    assert!((text.0 - plain.0).abs() < 1e-6 && (text.1 - plain.1).abs() < 1e-9, "{text:?} vs {plain:?}");
}

#[test]
fn drop_cap_spans_lines_and_indents_them() {
    let text = [LOREM; 2].join(" ");
    let (plain, psid, _) = drop_doc(&text, ParaAttrs::default());
    let plain = compose_story(&plain, psid, &ComposeOptions::default());
    let (d, sid, _) = drop_doc(&text, drop_cap(3, 1));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let pl = all_lines(&plain);
    assert!(lines.len() > 4);
    // Baselines don't move.
    for (k, l) in lines.iter().enumerate() {
        assert!((l.baseline - (pl[0].baseline + 12.0 * k as f64)).abs() < 1e-6, "line {k} at {}", l.baseline);
    }
    // The drop cap: the first glyph, on line 1, its baseline on line 3's and its cap top on line 1's.
    let dc = &lines[0].glyphs[0];
    assert_eq!((dc.byte, dc.len), (0, 1));
    assert!((lines[0].baseline + dc.y - lines[2].baseline).abs() < 1e-6, "drop cap baseline {}", lines[0].baseline + dc.y);
    let body = lines[0].glyphs.iter().find(|g| g.byte == 1).unwrap();
    let top = lines[2].baseline - cap_of(dc);
    assert!((top - (lines[0].baseline - cap_of(body))).abs() < 0.01, "cap top {top}");
    assert!(dc.sy > body.sy * 3.0);
    // Lines 1–3 start after it, line 4 at the frame edge.
    let right = dc.x + dc.adv;
    assert!(right > 20.0);
    for l in &lines[..3] {
        assert!(text_x(l, 1) >= right - 1e-6, "{} < {right}", text_x(l, 1));
        assert!(l.end_x <= l.x1 + 0.5);
    }
    assert!(text_x(lines[3], 1) < 0.5);
    // The text stays in order: the drop cap starts line 1 (exports and caret read it there).
    assert_eq!(lines[0].range.start, 0);
}

#[test]
fn tab_beside_a_drop_cap_is_measured_from_the_drop_cap() {
    // The line breaker measures a tab from where the line starts, which beside a drop cap is
    // after the drop cap: measured from the frame edge, the tab looks wider and the line breaks
    // a word early.
    let stop = designcraft_doc::TabStop { position: 100.0, align: TabAlign::Left, leader: String::new(), align_on: String::new() };
    let para = ParaAttrs { tabs: Some(vec![stop]), hyphenate: Some(false), ..drop_cap(3, 1) };
    let text = format!("Wort\t{LOREM}");
    let (d, sid, _) = drop_doc(&text, para);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let space = |g: &PlacedGlyph| g.len > 0 && text.get(g.byte..).and_then(|s| s.chars().next()).is_some_and(char::is_whitespace);
    let right = lines[0].glyphs.iter().filter(|g| g.visible && !space(g)).map(|g| g.x + g.adv).fold(0.0, f64::max);
    assert!(right <= lines[0].x1 + 0.01, "line 1 ends at {right}, past {}", lines[0].x1);
    let word: f64 = lines[1].glyphs.iter().filter(|g| g.len > 0).take_while(|g| !space(g)).map(|g| g.adv).sum();
    assert!(right + word + 4.0 > lines[0].x1, "line 2's first word ({word} pt) fits after line 1's end at {right} (edge {})", lines[0].x1);
}

#[test]
fn warichu_on_a_drop_cap_line_leaves_the_drop_cap_alone() {
    let text = format!("WABCDEFGH {LOREM}");
    let (mut d, sid, _) = drop_doc(&text, drop_cap(3, 1));
    let plain = compose_story(&d, sid, &ComposeOptions::default());
    let plain_dc = plain.frames[0].lines[0].glyphs[0].clone();
    // A plain drop cap line has no stacked rows: one selection band, caret on the line.
    let pl = &plain.frames[0].lines[0];
    assert_eq!(highlight_quads(pl, 0, 12, false).len(), 1);
    assert_eq!(caret(&plain, 1).map(|c| (c.2, c.3)), Some((pl.baseline, pl.ascent)));
    d.story_mut(sid).unwrap().format_chars(1..9, |f| {
        f.over.warichu = Some(true);
        f.over.warichu_alignment = Some(designcraft_doc::cjk::WarichuAlignment::Left);
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let dc = &l.glyphs[0];
    assert_eq!((dc.byte, dc.x, dc.y, dc.sy), (0, plain_dc.x, plain_dc.y, plain_dc.sy), "the drop cap is not part of the note");
    let at = |byte: usize| l.glyphs.iter().find(|g| g.byte == byte && g.len > 0).unwrap();
    let (top, bot, after) = (at(1), at(5), at(10));
    assert!(bot.y - top.y > 1.0, "the note is stacked in two rows");
    assert!(top.x >= dc.x + dc.adv - 1e-6, "the note starts after the drop cap");
    assert!((after.x - (at(8).x + at(8).adv + at(9).adv)).abs() < 1e-3, "the line closes up after the note");
    // The caret: in the drop cap as tall as it, on a note row that row's baseline, after the
    // note the parent line's.
    let dc_box = l.drop_cap.unwrap();
    assert_eq!(caret(&cs, 0).map(|c| c.2), Some(dc_box.baseline));
    assert!((caret(&cs, 1).unwrap().2 - (l.baseline + top.y)).abs() < 1e-6);
    assert_eq!(caret(&cs, 10).map(|c| (c.2, c.3)), Some((l.baseline, l.ascent)));
    let click = |g: &PlacedGlyph| hit(&cs, 0, designcraft_geom::Point::new(g.x + g.adv * 0.25, l.baseline + g.y)).unwrap();
    assert_eq!((click(top), click(bot), click(after)), (1, 5, 10));
    // Selecting the drop cap and the note: the drop cap's band and one per row.
    assert_eq!(highlight_quads(l, 0, 9, false).len(), 3);
}

#[test]
fn drop_cap_of_two_characters_as_a_local_override() {
    let (d, sid, _) = drop_doc(LOREM, drop_cap(2, 2));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let (a, b) = (&lines[0].glyphs[0], &lines[0].glyphs[1]);
    assert_eq!((a.byte, b.byte), (0, 1));
    let body = lines[0].glyphs.iter().find(|g| g.byte == 2).unwrap();
    for g in [a, b] {
        assert!((lines[0].baseline + g.y - lines[1].baseline).abs() < 1e-6);
        assert!(g.sy > body.sy * 1.5);
    }
    assert!((b.x - (a.x + a.adv)).abs() < 1e-6, "the drop cap characters sit side by side");
    let right = b.x + b.adv;
    assert!(text_x(lines[0], 2) >= right - 1e-6 && text_x(lines[1], 2) >= right - 1e-6);
    assert!(text_x(lines[2], 2) < 0.5);
}

#[test]
fn short_paragraph_keeps_its_drop_cap_and_the_next_paragraph_is_not_indented() {
    let (mut d, sid, _) = drop_doc(&format!("Short.\n{LOREM}"), drop_cap(3, 1));
    d.story_mut(sid).unwrap().paras[1].para = ParaAttrs::default();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert_eq!(lines.iter().filter(|l| l.para == 0).count(), 1);
    let dc = &lines[0].glyphs[0];
    // Still three lines tall (it may overlap the next paragraph, which isn't indented).
    assert!((dc.y - 24.0).abs() < 1e-6, "{}", dc.y);
    assert!(text_x(lines[1], 7) < 0.5);
}

#[test]
fn drop_cap_counts_code_points_without_splitting_clusters_and_clamps_to_the_paragraph() {
    // Four characters: a letter, its combining mark, another letter and a no-break space.
    let (d, sid, _) = drop_doc("A\u{301}B\u{a0}rest of the words", drop_cap(2, 4));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let big: Vec<usize> = l.glyphs.iter().filter(|g| g.len > 0 && g.y > 1.0).map(|g| g.byte).collect();
    assert!(big.contains(&0) && big.contains(&3), "{big:?}");
    assert!(big.iter().all(|b| *b < 6), "the r isn't part of it: {big:?}");
    // One character that has a combining mark after it takes the mark too.
    let (d, sid, _) = drop_doc("e\u{301}tude and more words", drop_cap(2, 1));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let big: Vec<usize> = l.glyphs.iter().filter(|g| g.y > 1.0).map(|g| g.byte).collect();
    assert!(!big.is_empty() && big.iter().all(|b| *b < 3), "{big:?}");
    assert!(l.glyphs.iter().any(|g| g.byte == 0 && g.y > 1.0));
    // More characters than the paragraph has: all of them, and nothing of the next paragraph.
    let (mut d, sid, _) = drop_doc("Hi\nNext", drop_cap(2, 50));
    d.story_mut(sid).unwrap().paras[1].para = ParaAttrs::default();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!(lines[0].glyphs.iter().filter(|g| g.len > 0).all(|g| g.y > 1.0));
    assert!(lines[1].glyphs.iter().all(|g| g.y.abs() < 1e-6));
}

#[test]
fn hostile_drop_cap_values_do_not_panic() {
    for (lines, chars) in [(u32::MAX, u32::MAX), (1_000_000, 1), (2, 0), (0, 3)] {
        let (d, sid, _) = drop_doc(LOREM, drop_cap(lines, chars));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let g = &cs.frames[0].lines[0].glyphs[0];
        assert!(g.y.is_finite() && g.sy.is_finite() && g.y <= 12.0 * 25.0, "{lines}/{chars}: {}", g.y);
    }
    // No lines or no characters: no drop cap.
    let (d, sid, _) = drop_doc(LOREM, drop_cap(0, 3));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(cs.frames[0].lines[0].glyphs[0].y.abs() < 1e-6);
}

#[test]
fn one_line_drop_cap_is_not_enlarged() {
    let (d, sid, _) = drop_doc(LOREM, drop_cap(1, 1));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let (dc, body) = (&l.glyphs[0], l.glyphs.iter().find(|g| g.byte == 1).unwrap());
    assert!((cap_of(dc) - cap_of(body)).abs() < 0.01 && dc.y.abs() < 1e-6);
}

#[test]
fn drop_cap_stays_with_the_first_line_across_a_column_break() {
    // Two lines fit a column: line 3 starts the second column, at its edge.
    let (mut d, sid, fid) = drop_doc_in(&[LOREM; 2].join(" "), Rect::new(0.0, 0.0, 400.0, 30.0), drop_cap(3, 1));
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let ft = &cs.frames[0];
    let col1: Vec<&Line> = ft.lines.iter().filter(|l| l.column == 1).collect();
    assert_eq!(ft.lines.iter().filter(|l| l.column == 0).count(), 2, "{:?}", ft.lines.iter().map(|l| l.column).collect::<Vec<_>>());
    let dc = &ft.lines[0].glyphs[0];
    assert!((dc.y - 24.0).abs() < 1e-6, "{}", dc.y);
    assert!(text_x(&ft.lines[1], 1) >= dc.x + dc.adv - 1e-6);
    assert!((text_x(col1[0], 1) - ft.columns[1].x0).abs() < 0.5);
}

#[test]
fn drop_cap_in_right_to_left_paragraphs_is_on_the_right() {
    let para = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::Right), ..drop_cap(2, 1) };
    let (d, sid, _) = drop_doc(LOREM, para);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let dc = lines[0].glyphs.iter().find(|g| g.byte == 0).unwrap();
    assert!((dc.x + dc.adv - 300.0).abs() < 0.5, "{}", dc.x + dc.adv);
    for l in &lines[..2] {
        assert!(l.glyphs.iter().filter(|g| g.byte > 0 && g.visible).all(|g| g.x + g.adv <= dc.x + 0.5));
    }
    assert!(lines[2].end_x > 299.0 || lines[2].glyphs.iter().any(|g| g.x + g.adv > 299.0));
}

#[test]
fn hebrew_drop_word_aligns_ink_tops_with_the_first_body_line() {
    const FAMILY: &str = "DC Test Hebrew Drop Height";
    let db = designcraft_fonts::FontDb::global();
    // Lowercase z has a flat horizontal top below the font's declared Latin cap height.
    db.add_font(designcraft_fonts::testing::font_with_glyph(FAMILY, &['ה', 'ד', ' '], 'z').unwrap());
    let text = "הדה הדה הדה ".repeat(30);
    let para = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::Right), ..drop_cap(2, 3) };
    let (mut d, sid, _) = drop_doc(&text, para);
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(FAMILY.into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = &all_lines(&cs)[0];
    let dropped = line.glyphs.iter().find(|g| g.byte == 0).unwrap();
    let body = line.glyphs.iter().find(|g| g.byte == "הדה ".len()).unwrap();
    let top = |g: &PlacedGlyph| {
        let ink = designcraft_geom::Shape::bounding_box(&*db.outline(&g.face, g.gid));
        assert!(-ink.y0 < g.face.cap_height, "the fixture must be shorter than Latin capitals");
        g.y + ink.y0 * g.sy
    };
    assert!((top(dropped) - top(body)).abs() < 0.01, "drop top {}, body top {}", top(dropped), top(body));
}

#[test]
fn hebrew_body_height_skips_a_quote_in_a_latin_only_face() {
    const FAMILY: &str = "DC Test Hebrew Quoted Body";
    const LATIN: &str = "DC Test Latin Body Quote";
    let db = designcraft_fonts::FontDb::global();
    let Some(hebrew) = designcraft_fonts::testing::font_with_glyph(FAMILY, &['ה', 'ד', ' '], 'z') else { return };
    let Some(latin) = designcraft_fonts::testing::font_with_glyph(LATIN, &['"'], 'H') else { return };
    db.add_font(hebrew);
    db.add_font(latin);
    let compose = |quote: &str| {
        let text = format!("הדה {quote}{}", "הדה הדה ".repeat(20));
        let para = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::Right), ..drop_cap(2, 3) };
        let (mut d, sid, _) = drop_doc(&text, para);
        let story = d.story_mut(sid).unwrap();
        story.format_chars(0..text.len(), |f| f.over.font_family = Some(FAMILY.into()));
        if !quote.is_empty() {
            let start = "הדה ".len();
            story.format_chars(start..start + quote.len(), |f| f.over.font_family = Some(LATIN.into()));
        }
        compose_story(&d, sid, &ComposeOptions::default())
    };
    let plain = compose("");
    let quoted = compose("\"");
    let plain_line = all_lines(&plain)[0];
    let quoted_line = all_lines(&quoted)[0];
    let quote = quoted_line.glyphs.iter().find(|g| g.byte == "הדה ".len()).unwrap();
    assert_eq!(quote.face.family, LATIN);
    assert_eq!(quote.face.glyph_for('ה'), 0);
    let first = plain_line.glyphs.iter().find(|g| g.byte == 0).unwrap();
    let after_quote = quoted_line.glyphs.iter().find(|g| g.byte == 0).unwrap();
    assert!((first.sy - after_quote.sy).abs() < 1e-6, "plain scale {}, quoted scale {}", first.sy, after_quote.sy);
    assert!((first.y - after_quote.y).abs() < 0.01);
}

#[test]
fn hebrew_drop_word_aligns_with_latin_body_cap_height() {
    const FAMILY: &str = "DC Test Hebrew Drop Latin Body";
    let db = designcraft_fonts::FontDb::global();
    db.add_font(designcraft_fonts::testing::font_with_glyph(FAMILY, &['ה', 'ד', ' ', 'a'], 'z').unwrap());
    let text = format!("הדה {}", "aaa aaa ".repeat(30));
    let para = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::Right), ..drop_cap(2, 3) };
    let (mut d, sid, _) = drop_doc(&text, para);
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(FAMILY.into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = &all_lines(&cs)[0];
    let dropped = line.glyphs.iter().find(|g| g.byte == 0).unwrap();
    let body = line.glyphs.iter().find(|g| g.byte == "הדה ".len()).unwrap();
    let top = |g: &PlacedGlyph| g.y + designcraft_geom::Shape::bounding_box(&*db.outline(&g.face, g.gid)).y0 * g.sy;
    let body_cap_top = body.y - body.face.cap_height * body.sy;
    assert!((top(dropped) - body_cap_top).abs() < 0.01, "drop top {}, body cap top {body_cap_top}", top(dropped));
    assert!((top(dropped) - top(body)).abs() > 0.1, "the body's ink top must differ from its declared cap height");
}

#[test]
fn hebrew_presentation_form_drop_word_aligns_ink_tops_with_the_first_body_line() {
    const FAMILY: &str = "DC Test Hebrew Presentation Drop Height";
    let db = designcraft_fonts::FontDb::global();
    db.add_font(designcraft_fonts::testing::font_with_glyph(FAMILY, &['\u{FB2E}', 'ה', 'ד', ' '], 'z').unwrap());
    let text = format!("\u{FB2E}דה {}", "הדה הדה הדה ".repeat(30));
    let para = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::Right), ..drop_cap(2, 3) };
    let (mut d, sid, _) = drop_doc(&text, para);
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(FAMILY.into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = &all_lines(&cs)[0];
    let dropped = line.glyphs.iter().find(|g| g.byte == 0).unwrap();
    let body = line.glyphs.iter().find(|g| g.byte == "\u{FB2E}דה ".len()).unwrap();
    let top = |g: &PlacedGlyph| {
        let ink = designcraft_geom::Shape::bounding_box(&*db.outline(&g.face, g.gid));
        assert!(-ink.y0 < g.face.cap_height, "the fixture must be shorter than Latin capitals");
        g.y + ink.y0 * g.sy
    };
    assert!((top(dropped) - top(body)).abs() < 0.01, "drop top {}, body top {}", top(dropped), top(body));
}

#[test]
fn hebrew_drop_word_aligns_top_strokes_instead_of_serifs() {
    use designcraft_geom::kurbo::{Line as OutlineLine, ParamCurve as _};

    const FAMILY: &str = "DC Test Hebrew Drop Stroke";
    let db = designcraft_fonts::FontDb::global();
    // v's sides rise above its centre, standing in for serifs above a horizontal stroke.
    db.add_font(designcraft_fonts::testing::font_with_glyph(FAMILY, &['ה', 'ד', ' '], 'v').unwrap());
    let text = "הדה הדה הדה ".repeat(30);
    let para = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::Right), ..drop_cap(2, 3) };
    let (mut d, sid, _) = drop_doc(&text, para);
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(FAMILY.into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = &all_lines(&cs)[0];
    let dropped = line.glyphs.iter().find(|g| g.byte == 0).unwrap();
    let body = line.glyphs.iter().find(|g| g.byte == "הדה ".len()).unwrap();
    let top = |g: &PlacedGlyph| {
        let outline = db.outline(&g.face, g.gid);
        let ink = designcraft_geom::Shape::bounding_box(&*outline);
        let x = (ink.x0 + ink.x1) / 2.0;
        let column = OutlineLine::new((x, ink.y0 - 1.0), (x, ink.y1 + 1.0));
        let top_y = outline
            .segments()
            .flat_map(|seg| seg.intersect_line(column).into_iter().map(move |hit| seg.eval(hit.segment_t).y))
            .filter(|y| y.is_finite())
            .min_by(f64::total_cmp)
            .unwrap();
        assert!(top_y - ink.y0 > 1.0, "the fixture's centre top must be below its ink top");
        g.y + top_y * g.sy
    };
    let ink_top = |g: &PlacedGlyph| g.y + designcraft_geom::Shape::bounding_box(&*db.outline(&g.face, g.gid)).y0 * g.sy;
    assert!((top(dropped) - top(body)).abs() < 0.01, "drop stroke {}, body stroke {}", top(dropped), top(body));
    assert!((ink_top(dropped) - ink_top(body)).abs() > 0.1, "ink tops must differ when strokes align");
}

#[test]
fn hebrew_drop_cap_height_skips_leading_punctuation() {
    const FAMILY: &str = "DC Test Hebrew Quoted Drop";
    let db = designcraft_fonts::FontDb::global();
    db.add_font(designcraft_fonts::testing::font_with_glyph(FAMILY, &['ה', 'ד', ' ', '"'], 'z').unwrap());
    let compose = |prefix: &str, chars| {
        let text = format!("{prefix}{}", "הדה הדה הדה ".repeat(30));
        let para = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::Right), ..drop_cap(2, chars) };
        let (mut d, sid, _) = drop_doc(&text, para);
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(FAMILY.into()));
        compose_story(&d, sid, &ComposeOptions::default())
    };
    let plain = compose("", 3);
    let quoted = compose("\"", 4);
    let plain_lines = all_lines(&plain);
    let quoted_lines = all_lines(&quoted);
    let first = plain_lines[0].glyphs.iter().find(|g| g.byte == 0).unwrap();
    let after_quote = quoted_lines[0].glyphs.iter().find(|g| g.byte == 1).unwrap();
    assert_eq!(after_quote.face.family, FAMILY);
    assert!((first.sy - after_quote.sy).abs() < 1e-6);
    assert!((first.y - after_quote.y).abs() < 0.01);
}

#[test]
fn hebrew_drop_cap_height_skips_a_quote_in_a_latin_only_face() {
    const FAMILY: &str = "DC Test Hebrew Quoted Drop Latin";
    const LATIN: &str = "DC Test Latin Drop Quote";
    let db = designcraft_fonts::FontDb::global();
    let Some(hebrew) = designcraft_fonts::testing::font_with_glyph(FAMILY, &['ה', 'ד', ' '], 'z') else { return };
    let Some(latin) = designcraft_fonts::testing::font_with_glyph(LATIN, &['"'], 'H') else { return };
    db.add_font(hebrew);
    db.add_font(latin);
    let compose = |prefix: &str, chars| {
        let text = format!("{prefix}{}", "הדה הדה הדה ".repeat(30));
        let para = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::Right), ..drop_cap(2, chars) };
        let (mut d, sid, _) = drop_doc(&text, para);
        let story = d.story_mut(sid).unwrap();
        story.format_chars(0..text.len(), |f| f.over.font_family = Some(FAMILY.into()));
        if !prefix.is_empty() {
            story.format_chars(0..prefix.len(), |f| f.over.font_family = Some(LATIN.into()));
        }
        compose_story(&d, sid, &ComposeOptions::default())
    };
    let plain = compose("", 3);
    let quoted = compose("\"", 4);
    let plain_lines = all_lines(&plain);
    let quoted_lines = all_lines(&quoted);
    let quote = quoted_lines[0].glyphs.iter().find(|g| g.byte == 0).unwrap();
    assert_eq!(quote.face.family, LATIN);
    assert_eq!(quote.face.glyph_for('ה'), 0);
    let first = plain_lines[0].glyphs.iter().find(|g| g.byte == 0).unwrap();
    let after_quote = quoted_lines[0].glyphs.iter().find(|g| g.byte == 1).unwrap();
    assert_eq!(after_quote.face.family, FAMILY);
    assert!((first.sy - after_quote.sy).abs() < 1e-6, "plain scale {}, quoted scale {}", first.sy, after_quote.sy);
    assert!((first.y - after_quote.y).abs() < 0.01);
}

#[test]
fn hebrew_drop_cap_scale_ignores_a_larger_quote_after_it() {
    const FAMILY: &str = "DC Test Hebrew Drop Big Quote";
    designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_with_glyph(FAMILY, &['ה', 'ד', ' ', '"'], 'z').unwrap());
    let compose = |quote: Option<f64>| {
        let text = format!("הדה{}{}", if quote.is_some() { "\"" } else { "" }, "הדה הדה הדה ".repeat(30));
        let para = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::Right), ..drop_cap(2, 3) };
        let (mut d, sid, _) = drop_doc(&text, para);
        let story = d.story_mut(sid).unwrap();
        story.format_chars(0..text.len(), |f| {
            f.over.font_family = Some(FAMILY.into());
            f.over.size = Some(10.0);
        });
        if let Some(size) = quote {
            let at = "הדה".len();
            story.format_chars(at..at + 1, |f| f.over.size = Some(size));
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs)[0].glyphs.iter().find(|g| g.byte == 0).map(|g| g.sy).unwrap()
    };
    let same = compose(None);
    let with_quote = compose(Some(20.0));
    assert!((same - with_quote).abs() < 1e-6 * same.abs().max(1.0), "plain scale {same}, with larger quote {with_quote}");
}

/// A Hebrew drop cap whose bet carries a sheva (drawn as Source Sans 3's n and combining dot
/// below), in a paragraph of `direction`: its first line.
fn pointed_drop_cap(direction: designcraft_doc::TextDirection) -> (ComposedStory, &'static str) {
    const FAMILY: &str = "DC Test Hebrew Pointed Drop";
    designcraft_fonts::FontDb::global()
        .add_font(designcraft_fonts::testing::font_mapping(FAMILY, &[('ב', 'n'), ('\u{5B0}', '\u{323}'), (' ', ' ')]).unwrap());
    let first = "ב\u{5B0}";
    let text = format!("{first}{}", " בבב".repeat(60));
    let para = ParaAttrs { direction: Some(direction), align: Some(Align::Right), ..drop_cap(3, 1) };
    let (mut d, sid, _) = drop_doc_in(&text, Rect::new(0.0, 0.0, 120.0, 1000.0), para);
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(FAMILY.into()));
    (compose_story(&d, sid, &ComposeOptions::default()), first)
}

/// A placed glyph's ink in frame space, on a line at `baseline`.
fn ink_of(g: &PlacedGlyph, baseline: f64) -> Rect {
    let ink = designcraft_geom::Shape::bounding_box(&*designcraft_fonts::FontDb::global().outline(&g.face, g.gid));
    Rect::new(g.x + ink.x0 * g.sx, baseline + g.y + ink.y0 * g.sy, g.x + ink.x1 * g.sx, baseline + g.y + ink.y1 * g.sy)
}

/// A vowel point under a drop cap hangs below the lines it drops: the line under them is set
/// beside it too, clear of the point.
#[test]
fn hebrew_drop_cap_point_below_it_keeps_the_next_line_clear() {
    let (cs, first) = pointed_drop_cap(designcraft_doc::TextDirection::RightToLeft);
    let lines = all_lines(&cs);
    assert!(lines.len() > 5);
    let point = lines[0]
        .glyphs
        .iter()
        .filter(|g| g.byte < first.len() && g.adv == 0.0)
        .map(|g| ink_of(g, lines[0].baseline))
        .find(|r| r.width() > 0.0)
        .unwrap();
    let tops = lines[3].glyphs.iter().filter(|g| g.visible).map(|g| ink_of(g, lines[3].baseline).y0).fold(f64::INFINITY, f64::min);
    assert!(point.y1 > tops, "the point must reach down past the tops of line 4's letters");
    for l in &lines[3..5] {
        for g in l.glyphs.iter().filter(|g| g.byte >= first.len() && g.visible) {
            let ink = ink_of(g, l.baseline);
            let overlaps = ink.x0 < point.x1 && point.x0 < ink.x1 && ink.y0 < point.y1 && point.y0 < ink.y1;
            assert!(!overlaps, "glyph at byte {} {ink:?} overlaps the point {point:?}", g.byte);
        }
    }
}

/// Align Left Edge measures a Hebrew drop cap's letter, not a vowel point the shaper sets before
/// it, so in a left-to-right paragraph the letter starts at the frame edge.
#[test]
fn pointed_hebrew_drop_cap_starts_inside_a_left_to_right_frame() {
    let (cs, first) = pointed_drop_cap(designcraft_doc::TextDirection::LeftToRight);
    let line = &all_lines(&cs)[0];
    let letter = line.glyphs.iter().find(|g| g.byte < first.len() && g.adv > 0.0).unwrap();
    let ink = ink_of(letter, line.baseline);
    assert!(ink.x0 >= -0.01 && ink.x0 < 0.5, "the letter's ink starts at {}", ink.x0);
}

/// A drop cap `first` (one cluster: a letter and a spacing mark that has an advance, as in an AAT
/// font) set from a copy of the fixture font without its GDEF table, so no glyph is classed as a
/// mark. `letters` maps the characters to Source Sans 3 glyphs.
fn unclassed_drop_cap(family: &str, first: &str, letters: &[(char, char)]) -> ComposedStory {
    let font = designcraft_fonts::testing::font_mapping(family, letters).unwrap();
    designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::without_table(&font, *b"GDEF").unwrap());
    let text = format!("{first}{}", " n".repeat(120));
    let para = ParaAttrs { direction: Some(designcraft_doc::TextDirection::LeftToRight), align: Some(Align::Left), ..drop_cap(3, 1) };
    let (mut d, sid, _) = drop_doc_in(&text, Rect::new(0.0, 0.0, 120.0, 1000.0), para);
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(family.into()));
    compose_story(&d, sid, &ComposeOptions::default())
}

/// Without glyph classes the letter, not a mark of the same width after it, is the cluster's base:
/// the letter's own descender doesn't widen the lines set beside the drop cap.
#[test]
fn drop_cap_in_an_unclassed_font_keeps_its_letters_descender_out_of_the_indent() {
    let cs = unclassed_drop_cap("DC Test Unclassed Tie", "क\u{903}", &[('क', 'p'), ('\u{903}', 'd'), ('n', 'n'), (' ', ' ')]);
    let lines = all_lines(&cs);
    let cluster: Vec<_> = lines[0].glyphs.iter().filter(|g| g.byte == 0).collect();
    assert_eq!(cluster.len(), 2);
    assert!((cluster[0].adv - cluster[1].adv).abs() < 1e-9, "the letter and the mark tie in width");
    let beside = |l: &Line| l.glyphs.iter().filter(|g| g.byte > 0 && g.visible).map(|g| g.x).fold(f64::INFINITY, f64::min);
    assert!(beside(lines[3]) < 1.0, "line 4 starts at {}, beside the drop cap", beside(lines[3]));
}

#[test]
fn hebrew_drop_cap_box_ignores_the_spaces_after_it() {
    const FAMILY: &str = "DC Test Hebrew Drop Spaced";
    const OTHER: &str = "DC Test Hebrew Drop Spaced Tall";
    let db = designcraft_fonts::FontDb::global();
    db.add_font(designcraft_fonts::testing::font_with_glyph(FAMILY, &['ה', 'ד', ' '], 'z').unwrap());
    db.add_font(designcraft_fonts::testing::font_with_glyph(OTHER, &['ה', ' '], 'H').unwrap());
    let compose = |spaced: bool| {
        let text = format!("הדה{}{}", if spaced { " " } else { "" }, "הדה הדה הדה ".repeat(30));
        let para = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::Right), ..drop_cap(2, 3) };
        let (mut d, sid, _) = drop_doc(&text, para);
        let story = d.story_mut(sid).unwrap();
        story.format_chars(0..text.len(), |f| f.over.font_family = Some(FAMILY.into()));
        if spaced {
            let at = "הדה".len();
            story.format_chars(at..at + 1, |f| {
                f.over.font_family = Some(OTHER.into());
                f.over.size = Some(40.0);
            });
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let line = &all_lines(&cs)[0];
        let rect = line.drop_cap.unwrap().rect;
        (line.baseline - rect.y0, line.glyphs.iter().find(|g| g.byte == 0).map(|g| g.sy).unwrap())
    };
    let (plain_top, plain_scale) = compose(false);
    let (spaced_top, spaced_scale) = compose(true);
    assert!((plain_scale - spaced_scale).abs() < 1e-6, "{plain_scale} vs {spaced_scale}");
    assert!((plain_top - spaced_top).abs() < 0.01, "box rises {plain_top} without the space, {spaced_top} with it");
}

#[test]
fn right_to_left_drop_cap_keeps_marks_on_their_letters() {
    const FAMILY: &str = "DC Test Hebrew Drop Marks";
    designcraft_fonts::FontDb::global().add_font(
        designcraft_fonts::testing::font_with(
            FAMILY,
            &[
                'ה', 'ע', 'מ', 'ו', 'ד', 'ר', 'א', 'ש', 'ן', 'ל', 'ס', 'פ', '\u{5B8}', '\u{5B7}', '\u{5BC}', '\u{5B4}', '\u{5C1}', '\u{5B9}',
                '\u{5B6}', '\u{5B5}', ' ',
            ],
        )
        .unwrap(),
    );
    let first_word = "הָעַמּוּד";
    let text = "הָעַמּוּד הָרִאשׁוֹן שֶׁל הַסֵּפֶר ".repeat(20);
    let compose = |cap| {
        let para = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::Right), ..cap };
        let (mut d, sid, _) = drop_doc(&text, para);
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(FAMILY.into()));
        compose_story(&d, sid, &ComposeOptions::default())
    };
    let plain = compose(ParaAttrs::default());
    let dropped = compose(drop_cap(2, 9));
    let plain_lines = all_lines(&plain);
    let lines = all_lines(&dropped);
    assert!(plain_lines.len() > 2 && lines.len() > 2, "the paragraph wraps beside the drop cap");
    let plain_glyphs = &plain_lines[0].glyphs;
    let glyphs = &lines[0].glyphs;
    let marks: Vec<_> = glyphs
        .iter()
        .enumerate()
        .filter(|(_, g)| {
            g.byte < first_word.len() && (g.adv == 0.0 || first_word.get(g.byte..).is_some_and(|s| s.starts_with(['\u{5B8}', '\u{5B7}', '\u{5BC}'])))
        })
        .collect();
    assert!(!marks.is_empty(), "the synthetic font must shape marks in their base clusters");
    for (i, mark_dc) in marks {
        let base_dc = glyphs.iter().find(|g| g.byte == mark_dc.byte && g.adv > 0.0).unwrap();
        let cluster_index = glyphs[..i].iter().filter(|g| g.byte == mark_dc.byte).count();
        let mark_plain = plain_glyphs.iter().filter(|g| g.byte == mark_dc.byte).nth(cluster_index).unwrap();
        let base_plain = plain_glyphs.iter().find(|g| g.byte == mark_dc.byte && g.adv > 0.0).unwrap();
        assert_eq!(mark_dc.face.family, FAMILY);
        assert_ne!(mark_dc.gid, 0);
        let k = base_dc.sx / base_plain.sx;
        let rel = mark_plain.x - base_plain.x;
        let rel_dc = mark_dc.x - base_dc.x;
        assert!((rel_dc - rel * k).abs() < 0.01 * k, "byte {}: drop-cap mark offset {rel_dc}, expected {} (scale {k})", mark_dc.byte, rel * k);
    }
    let rect = lines[0].drop_cap.unwrap().rect;
    for g in glyphs.iter().filter(|g| g.byte < first_word.len()) {
        assert!(g.x >= rect.x0 - 0.01 && g.x <= rect.x1 + 0.01, "byte {}: x {} outside {rect:?}", g.byte, g.x);
    }
}

#[test]
fn vertical_frames_set_no_drop_cap() {
    let (mut d, sid, _) = drop_doc(LOREM, drop_cap(3, 1));
    d.story_mut(sid).unwrap().vertical = true;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(cs.frames[0].lines[0].glyphs[0].y.abs() < 1e-6);
}

#[test]
fn drop_cap_takes_its_character_style_and_nested_styles_count_it() {
    let (mut d, sid, _) = drop_doc(LOREM, ParaAttrs { drop_cap_style: Some("Initial".into()), ..drop_cap(2, 3) });
    for (name, fill) in [("Initial", "Initial Red"), ("Lead", "Lead Blue")] {
        std::sync::Arc::make_mut(&mut d.styles).character.push(designcraft_doc::CharacterStyle {
            name: name.into(),
            based_on: None,
            chars: designcraft_doc::CharAttrs { fill: Some(fill.into()), ..Default::default() },
            shortcut: String::new(),
        });
    }
    let fill = |cs: &ComposedStory, g: &PlacedGlyph| cs.styles[g.style as usize].fill.clone();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let at = |b: usize| l.glyphs.iter().find(|g| g.byte == b).unwrap();
    assert_eq!(fill(&cs, at(0)), "Initial Red");
    assert_eq!(fill(&cs, at(2)), "Initial Red");
    assert_eq!(fill(&cs, at(3)), "[Black]");
    // The drop cap's style is a leading "through 1 drop cap" nested style: the nested styles start
    // after the drop cap.
    let one = designcraft_doc::NestedStyle { style: "Lead".into(), through: true, count: 1, until: designcraft_doc::NestedUntil::Characters };
    d.story_mut(sid).unwrap().paras[0].para.nested_styles = Some(vec![one]);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let at = |b: usize| l.glyphs.iter().find(|g| g.byte == b).unwrap();
    assert_eq!(fill(&cs, at(0)), "Initial Red");
    assert_eq!((fill(&cs, at(3)), fill(&cs, at(4))), ("Lead Blue".to_string(), "[Black]".to_string()));
    // A nested style "through 1 drop cap" covers the drop cap; the next one starts after it.
    let ns = |style: &str, until: designcraft_doc::NestedUntil| designcraft_doc::NestedStyle { style: style.into(), through: true, count: 1, until };
    d.story_mut(sid).unwrap().paras[0].para = ParaAttrs {
        nested_styles: Some(vec![ns("Lead", designcraft_doc::NestedUntil::Dropcap), ns("Initial", designcraft_doc::NestedUntil::Words)]),
        ..drop_cap(2, 3)
    };
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let at = |b: usize| l.glyphs.iter().find(|g| g.byte == b).unwrap();
    assert_eq!(fill(&cs, at(0)), "Lead Blue");
    assert_eq!(fill(&cs, at(2)), "Lead Blue");
    assert_eq!(fill(&cs, at(3)), "Initial Red", "the second nested style starts after the drop cap");
    let first_space = LOREM.find(' ').unwrap();
    assert_eq!(fill(&cs, at(first_space + 1)), "[Black]");
}

#[test]
fn drop_cap_caret_and_hit_testing() {
    let (d, sid, _) = drop_doc(LOREM, drop_cap(3, 1));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let dc = lines[0].glyphs[0].clone();
    let drop_box = lines[0].drop_cap.unwrap().rect;
    assert!(drop_box.y1 > lines[2].baseline - 0.01 && drop_box.y0 < lines[0].baseline - 5.0, "{drop_box:?}");
    // A click on the lower half of the big letter (beside line 3) is at the drop cap.
    let y = lines[2].baseline - 2.0;
    assert_eq!(hit(&cs, 0, Point::new(dc.x + dc.adv * 0.25, y)), Some(0));
    assert_eq!(hit(&cs, 0, Point::new(dc.x + dc.adv * 0.75, y)), Some(1));
    // A double click there is on the drop cap's character, not on line 3's text.
    assert_eq!(hit_char(&cs, 0, Point::new(dc.x + dc.adv * 0.5, y)), Some(0));
    // The caret before the drop cap is as tall as it; after it, beside line 1's text.
    let (_, x, bl, asc, _) = caret(&cs, 0).unwrap();
    assert!((x - dc.x).abs() < 1e-6 && (bl - lines[2].baseline).abs() < 1e-6 && asc > 24.0, "{x} {bl} {asc}");
    let (_, x, bl, _, _) = caret(&cs, 1).unwrap();
    assert!(x >= dc.x + dc.adv - 1e-6 && (bl - lines[0].baseline).abs() < 1e-6);
}

#[test]
fn drop_cap_on_a_baseline_grid_reaches_down_by_grid_steps() {
    // Lines on a 15 pt baseline grid (not the 12 pt leading): the drop cap reaches down two grid
    // steps, to line 3.
    let (mut d, sid, _) = drop_doc(LOREM, ParaAttrs { grid_align: Some(designcraft_doc::GridAlign::AllLines), ..drop_cap(3, 1) });
    d.settings.baseline_grid.increment = 15.0;
    d.settings.baseline_grid.start = 0.0;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!((lines[1].baseline - lines[0].baseline - 15.0).abs() < 1e-6);
    let dc = &lines[0].glyphs[0];
    assert!((lines[0].baseline + dc.y - lines[2].baseline).abs() < 1e-6);
    let b = lines[0].drop_cap.unwrap();
    assert!((b.baseline - lines[2].baseline).abs() < 1e-6 && b.rect.y1 > lines[2].baseline);
    // Scaled to the grid's line pitch: its cap top is still line 1's.
    let body = lines[0].glyphs.iter().find(|g| g.byte == 1).unwrap();
    assert!((lines[2].baseline - cap_of(dc) - (lines[0].baseline - cap_of(body))).abs() < 0.01);
}

/// A grid the lines can't count in steps (its first line too far off for a 0.7 pt step) is no grid
/// for the drop cap either: it reaches down to line 3 at the 12 pt leading the lines are set at.
#[test]
fn drop_cap_skips_a_grid_the_lines_skip() {
    let (d, sid, _) = drop_doc(LOREM, ParaAttrs { grid_align: Some(designcraft_doc::GridAlign::AllLines), ..drop_cap(3, 1) });
    let mut specs = frame_specs(&d, sid);
    specs[0].grid = Some((-1.7e308, 0.7));
    let cs = compose(&d, d.story(sid).unwrap(), &specs, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!((lines[2].baseline - lines[0].baseline - 24.0).abs() < 1e-6, "{} {}", lines[0].baseline, lines[2].baseline);
    let dc = &lines[0].glyphs[0];
    assert!((lines[0].baseline + dc.y - lines[2].baseline).abs() < 1e-6, "drop cap baseline {} below line 1", dc.y);
    let b = lines[0].drop_cap.unwrap();
    assert!((b.baseline - lines[2].baseline).abs() < 1e-6, "{}", b.baseline);
}

/// A line with a larger auto leading doesn't move the drop cap: it reaches down `lines − 1`
/// leadings of the text after it, not to where line N is set.
#[test]
fn drop_cap_reaches_down_by_the_text_leading_past_a_line_with_larger_leading() {
    use designcraft_doc::{CharAttrs, Composer, Leading};
    let text = [LOREM; 2].join(" ");
    let para = ParaAttrs { composer: Some(Composer::SingleLine), ..drop_cap(3, 1) };
    let (mut d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, 1000.0), para);
    d.story_mut(sid).unwrap().paras[0].chars = CharAttrs { size: Some(12.0), leading: Some(Leading::Auto), ..Default::default() };
    // A larger word starts line 2, so lines 2 and 3 are set further down than 2 × 14.4 pt.
    let start2 = all_lines(&compose_story(&d, sid, &ComposeOptions::default()))[1].range.start;
    d.story_mut(sid).unwrap().format_chars(start2..start2 + 3, |f| f.over.size = Some(20.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert_eq!(lines[1].range.start, start2);
    assert!(lines[2].baseline - lines[0].baseline > 2.0 * 14.4 + 5.0, "{} {}", lines[0].baseline, lines[2].baseline);
    let dc = &lines[0].glyphs[0];
    assert!((dc.y - 2.0 * 14.4).abs() < 1e-6, "drop cap baseline {} below line 1", dc.y);
    let b = lines[0].drop_cap.unwrap();
    assert!((b.baseline - (lines[0].baseline + 2.0 * 14.4)).abs() < 1e-6, "{}", b.baseline);
}

/// A space after the drop cap is set at its size on its baseline and doesn't widen the indent: the
/// lines beside it start where its characters end.
#[test]
fn space_after_a_drop_cap_does_not_widen_the_indent() {
    let (d, sid, _) = drop_doc(&format!("In 2003 {LOREM}"), drop_cap(2, 2));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let (i, n) = (&lines[0].glyphs[0], &lines[0].glyphs[1]);
    assert_eq!((i.byte, n.byte), (0, 1));
    let end = n.x + n.adv;
    for l in &lines[..2] {
        assert!((text_x(l, 3) - end).abs() < 1e-6, "{} vs {end}", text_x(l, 3));
    }
    let space = lines[0].glyphs.iter().find(|g| g.byte == 2).unwrap();
    assert!((space.sy - n.sy).abs() < 1e-9 && (space.y - n.y).abs() < 1e-9, "the space is set like the drop cap");
    assert_eq!(lines[0].drop_cap.unwrap().end, 3);
}

/// A one-line drop cap keeps its characters' own size (a smaller verse number stays smaller), and
/// the tabs in it advance to the paragraph's tab stops.
#[test]
fn one_line_drop_cap_keeps_its_size_and_sets_its_tabs() {
    let stop = |position, align| designcraft_doc::TabStop { position, align, leader: String::new(), align_on: String::new() };
    let para = ParaAttrs { tabs: Some(vec![stop(30.0, TabAlign::Right), stop(40.0, TabAlign::Left)]), ..drop_cap(1, 3) };
    let (mut d, sid, _) = drop_doc(&format!("\t7\t{LOREM}"), para);
    d.story_mut(sid).unwrap().format_chars(0..3, |f| f.over.size = Some(8.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let at = |b: usize| l.glyphs.iter().find(|g| g.byte == b).unwrap();
    let (seven, body) = (at(1), at(3));
    assert!((seven.sy / body.sy - 0.8).abs() < 1e-9, "{} vs {}", seven.sy, body.sy);
    assert!(seven.y.abs() < 1e-9);
    assert!((seven.x + seven.adv - 30.0).abs() < 1e-6, "the number ends at the right tab: {}", seven.x + seven.adv);
    assert!((text_x(l, 3) - 40.0).abs() < 1e-6, "the text starts at the left tab: {}", text_x(l, 3));
}

/// Right to left, the tabs in a drop cap advance to tab stops measured from the column's right
/// edge.
#[test]
fn right_to_left_drop_cap_sets_its_tabs_from_the_right_edge() {
    let stop = |position, align| designcraft_doc::TabStop { position, align, leader: String::new(), align_on: String::new() };
    let para = ParaAttrs {
        direction: Some(designcraft_doc::TextDirection::RightToLeft),
        align: Some(Align::Right),
        tabs: Some(vec![stop(30.0, TabAlign::Right), stop(40.0, TabAlign::Left)]),
        ..drop_cap(1, 3)
    };
    let (d, sid, _) = drop_doc(&format!("\t7\t{LOREM}"), para);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let seven = l.glyphs.iter().find(|g| g.byte == 1).unwrap();
    // The 300 pt column's right edge is at 300: the number's far (left) end is 30 pt from it.
    assert!((seven.x - 270.0).abs() < 1e-6, "the number ends at the right tab: {}", seven.x);
    // The text beside it starts at the left tab, 40 pt from the edge.
    let right = l.glyphs.iter().filter(|g| g.byte >= 3 && g.visible).map(|g| g.x + g.adv).fold(f64::NEG_INFINITY, f64::max);
    assert!(right <= 260.0 + 1e-6 && right > 255.0, "text ends at {right}");
}

/// The cap's point size scales it, as in InDesign: at the body's size (10 pt) it fills its lines
/// exactly; set larger or smaller it is scaled by its size over the body's, keeping its baseline,
/// so it rises above the first line (or falls short of it). The body's lines don't move, and the
/// cap's box (highlight, caret) reaches the top of a cap that rises above its line.
#[test]
fn drop_cap_scales_with_its_point_size() {
    let set = |size: f64| {
        let (mut d, sid, _) = drop_doc(&[LOREM; 2].join(" "), drop_cap(3, 1));
        d.story_mut(sid).unwrap().format_chars(0..1, |f| f.over.size = Some(size));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).into_iter().cloned().collect::<Vec<Line>>()
    };
    let base = set(10.0);
    let (b0, b2) = (base[0].baseline, base[2].baseline);
    let body = base[0].glyphs.iter().find(|g| g.byte == 1).unwrap();
    let fitted = cap_of(&base[0].glyphs[0]);
    assert!((b2 - fitted - (b0 - cap_of(body))).abs() < 0.01, "at the body's size the cap fills its lines");
    for (size, scale) in [(15.0, 1.5), (7.5, 0.75)] {
        let l = set(size);
        let dc = &l[0].glyphs[0];
        for (a, b) in l.iter().zip(&base) {
            assert!((a.baseline - b.baseline).abs() < 1e-6, "{size} pt: the lines stay where they were");
        }
        assert!((l[0].baseline + dc.y - b2).abs() < 1e-6, "{size} pt: the cap sits on line 3's baseline");
        assert!((cap_of(dc) - fitted * scale).abs() < 0.01, "{size} pt: cap height {} vs {}", cap_of(dc), fitted * scale);
        let top = (l[0].baseline - l[0].ascent).min(b2 - cap_of(dc));
        assert!((l[0].drop_cap.unwrap().rect.y0 - top).abs() < 1e-6, "{size} pt: the box starts at the line's or the cap's top");
    }
    assert!(b2 - fitted * 1.5 < b0 - base[0].ascent, "a 15 pt cap rises above the first line");
}

/// Paragraph Rules › Type: a wavy, dashed or dotted rule is drawn as its shape (filled paths in
/// the rule's box), a striped one as its bands; Gap Color goes under it. Keep In Frame keeps a rule
/// above the first line inside the frame.
#[test]
fn paragraph_rules_have_a_type_a_gap_colour_and_keep_in_frame() {
    use designcraft_doc::{Rule, StrokeType};
    let rule = |kind: StrokeType| Rule { on: true, weight: 4.0, kind, ..Default::default() };
    let decos = |r: Rule| {
        let para = ParaAttrs { rule_below: Some(r), ..Default::default() };
        let (d, sid, fid) = doc_with("Recipe Categories", Rect::new(0.0, 0.0, 300.0, 200.0), para);
        compose_story(&d, sid, &ComposeOptions::default()).frame(fid).unwrap().decos.clone()
    };
    let solid = decos(rule(StrokeType::Solid));
    assert!(solid.len() == 1 && solid[0].path.is_none());
    let wavy = decos(rule(StrokeType::Wavy));
    let p = wavy[0].path.as_ref().expect("a wavy rule is a shape");
    assert!(designcraft_geom::Shape::area(p).abs() > 0.0 && (wavy[0].rect.height() - 4.0).abs() < 1e-9);
    let subpaths = |p: &designcraft_geom::BezPath| p.elements().iter().filter(|e| matches!(e, designcraft_geom::PathEl::MoveTo(_))).count();
    let dashed = decos(rule(StrokeType::Dashed { pattern: vec![12.0, 4.0] }));
    assert!(subpaths(dashed[0].path.as_ref().unwrap()) > 5, "one box per dash");
    let dotted = decos(rule(StrokeType::Dotted));
    assert!(subpaths(dotted[0].path.as_ref().unwrap()) > 10, "one dot per 2 weights");
    let gap = decos(Rule { gap_color: "[Black]".into(), gap_tint: 0.3, ..rule(StrokeType::Dotted) });
    assert_eq!((gap.len(), gap[0].color.as_str(), gap[0].tint, gap[0].path.is_none()), (2, "[Black]", 0.3, true), "the gap colour under the dots");
    assert_eq!(decos(Rule { gap_color: "[Black]".into(), ..rule(StrokeType::Solid) }).len(), 1, "a solid rule has no gaps");
    // A gap in Text Color takes the text's colour, whatever swatch the rule itself has.
    let gap = decos(Rule { color: "[Paper]".into(), gap_color: designcraft_doc::TEXT_COLOR.into(), ..rule(StrokeType::Dotted) });
    assert_eq!((gap[0].color.as_str(), gap[1].color.as_str()), ("[Black]", "[Paper]"));
    // Keep In Frame: a rule above raised out of the frame comes back to its top.
    let above = |keep: bool| {
        let r = Rule { on: true, weight: 2.0, offset: 30.0, keep_in_frame: keep, ..Default::default() };
        let para = ParaAttrs { rule_above: Some(r), ..Default::default() };
        let (d, sid, fid) = doc_with("Title", Rect::new(0.0, 50.0, 300.0, 200.0), para);
        compose_story(&d, sid, &ComposeOptions::default()).frame(fid).unwrap().decos[0].rect
    };
    assert!(above(false).y0 < 50.0, "{:?}", above(false));
    assert!((above(true).y0 - 50.0).abs() < 1e-6, "{:?}", above(true));
    // With a top inset the rule may still rise into it: raised out of the frame, it comes back
    // to the frame's edge, not to the text area's below the inset.
    let r = Rule { on: true, weight: 2.0, offset: 60.0, keep_in_frame: true, ..Default::default() };
    let para = ParaAttrs { rule_above: Some(r), ..Default::default() };
    let (mut d, sid, fid) = doc_with("Title", Rect::new(0.0, 50.0, 300.0, 200.0), para);
    if let Some(tf) = d.item_mut(fid).and_then(|it| it.text_frame_mut()) {
        tf.options.inset = [20.0, 0.0, 0.0, 0.0];
    }
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let rule = cs.frame(fid).unwrap().decos[0].rect;
    assert!((rule.y0 - 50.0).abs() < 1e-6, "kept at the frame's top, in the inset: {rule:?}");
}

/// A rule in Text Color takes the colour of the paragraph's text: the first character's for the
/// rule above, the last character's for the rule below. A swatch colour is used as is.
#[test]
fn text_color_rules_follow_the_text() {
    use designcraft_doc::{CharAttrs, CharFormat, Rule, TEXT_COLOR};
    let rule = Rule { on: true, weight: 2.0, ..Default::default() };
    let para = ParaAttrs { rule_above: Some(rule.clone()), rule_below: Some(rule.clone()), ..Default::default() };
    let (mut d, sid, fid) = doc_with("Red then blue", Rect::new(0.0, 0.0, 300.0, 200.0), para);
    {
        let s = d.story_mut(sid).unwrap();
        s.format_chars(0..3, |f: &mut CharFormat| f.over.merge(&CharAttrs { fill: Some("Red".into()), fill_tint: Some(0.5), ..Default::default() }));
        s.format_chars(9..13, |f: &mut CharFormat| f.over.fill = Some("Blue".into()));
    }
    let decos = |d: &Document| {
        let cs = compose_story(d, sid, &ComposeOptions::default());
        let mut v: Vec<(f64, String, f32)> = cs.frame(fid).unwrap().decos.iter().map(|dc| (dc.rect.y0, dc.color.clone(), dc.tint)).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.into_iter().map(|(_, c, t)| (c, t)).collect::<Vec<_>>()
    };
    assert_eq!(rule.color, TEXT_COLOR);
    assert_eq!(decos(&d), vec![("Red".to_string(), 0.5), ("Blue".to_string(), 1.0)]);
    let swatch = Rule { color: "[Black]".into(), tint: 0.3, ..rule };
    d.story_mut(sid).unwrap().paras[0].para.rule_above = Some(swatch);
    assert_eq!(decos(&d)[0], ("[Black]".to_string(), 0.3));
}

/// Align Left Edge (InDesign's default): the drop cap's origin moves left by its first letter's
/// left side bearing so its ink starts at the indent, and the lines beside it start where its
/// advance ends. Measured case: 14/18 text, two lines, one character.
#[test]
fn drop_cap_aligns_its_left_edge() {
    let text = format!("Once {LOREM}");
    let compose = |align: Option<bool>| {
        let para = ParaAttrs { left_indent: Some(10.0), drop_cap_align_left: align, ..drop_cap(2, 1) };
        let (mut d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, 1000.0), para);
        d.story_mut(sid).unwrap().paras[0].chars =
            designcraft_doc::CharAttrs { size: Some(14.0), leading: Some(designcraft_doc::Leading::Points(18.0)), ..Default::default() };
        compose_story(&d, sid, &ComposeOptions::default())
    };
    use designcraft_geom::Shape as _;
    let ink_left = |g: &PlacedGlyph| g.x + designcraft_fonts::FontDb::global().outline(g.face.get(), g.gid).bounding_box().x0 * g.sx;
    for align in [None, Some(true), Some(false)] {
        let cs = compose(align);
        let lines = all_lines(&cs);
        let dc = &lines[0].glyphs[0];
        assert_eq!(dc.byte, 0);
        let lsb = ink_left(dc) - dc.x;
        assert!(lsb > 0.5, "the O has a visible side bearing at this size: {lsb}");
        if align != Some(false) {
            assert!((ink_left(dc) - 10.0).abs() < 1e-6, "{align:?}: ink at {}", ink_left(dc));
        } else {
            assert!((dc.x - 10.0).abs() < 1e-6, "origin at {}", dc.x);
        }
        for l in &lines[..2] {
            assert!((text_x(l, 1) - (dc.x + dc.adv)).abs() < 1e-6, "{align:?}: {} vs {}", text_x(l, 1), dc.x + dc.adv);
        }
        assert!((text_x(lines[2], 1) - 10.0).abs() < 1e-6);
    }
}

#[test]
fn caret_follows_spaces_typed_at_the_end() {
    let x_at_end = |text: &str| {
        let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let end_x = cs.frames[0].lines[0].end_x;
        (caret(&cs, text.len()).unwrap().1, end_x)
    };
    let (word, word_end) = x_at_end("Word");
    let (one, one_end) = x_at_end("Word ");
    let (two, _) = x_at_end("Word  ");
    assert!(one > word + 1.0 && two > one + 1.0, "{word} {one} {two}");
    // The spaces don't count for the line's own length (alignment, justification).
    assert!((one_end - word_end).abs() < 1e-9);
    // Wrapped lines keep their spaces too: a caret between two spaces at a line end sits after
    // the first one.
    let text = "Lorem ipsum dolor sit amet  consectetur";
    let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 140.0, 100.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l0 = &cs.frames[0].lines[0];
    if l0.range.end == text.find("consectetur").unwrap() {
        let mid = text.find("  ").unwrap() + 1;
        assert!(caret(&cs, mid).unwrap().1 > l0.end_x, "between the trailing spaces");
    }
}

#[test]
fn colour_change_keeps_kerning_and_ligatures_keep_colour() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 400.0, 200.0), lid, "ayay", ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().format_chars(0..4, |f| f.over.font_style = Some("Bold".into()));
    let line = |d: &Document| compose_story(d, sid, &ComposeOptions::default()).frames[0].lines[0].clone();
    let xs = |l: &Line| l.glyphs.iter().map(|g| (g.x, g.adv)).collect::<Vec<_>>();
    let kerned = line(&d);
    // The font kerns "ay" (otherwise this test proves nothing).
    d.story_mut(sid).unwrap().format_chars(0..4, |f| f.over.kerning = Some(designcraft_doc::Kerning::None));
    assert_ne!(xs(&line(&d)), xs(&kerned), "Source Serif 4 Bold kerns a–y");
    d.story_mut(sid).unwrap().format_chars(0..4, |f| f.over.kerning = Some(designcraft_doc::Kerning::Metrics));
    // Colour the first "a": positions are unchanged, only its style differs.
    d.story_mut(sid).unwrap().format_chars(0..1, |f| f.over.fill = Some("Cyan".into()));
    let coloured = line(&d);
    assert_eq!(xs(&coloured), xs(&kerned), "a colour change must not change spacing");
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let fill = |l: &Line, i: usize| cs.styles[l.glyphs[i].style as usize].fill.clone();
    assert_eq!(fill(&coloured, 0), "Cyan");
    assert_ne!(fill(&coloured, 1), "Cyan");

    // A ligature never swallows a differently coloured letter: the "i" of "fi" keeps its colour.
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 300.0, 400.0, 400.0), lid, "fifi", ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().format_chars(1..2, |f| f.over.fill = Some("Cyan".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let at = |b: usize| l.glyphs.iter().find(|g| g.len > 0 && g.byte <= b && b < g.byte + g.len).map(|g| cs.styles[g.style as usize].fill.clone());
    assert_eq!(at(1).as_deref(), Some("Cyan"));
    assert_ne!(at(2).as_deref(), Some("Cyan"));
}

/// The emphasis mark drawn over the text only paints: a change of kenten character keeps the
/// kerning across it.
#[test]
fn kenten_character_change_keeps_kerning() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 400.0, 200.0), lid, "ayay", ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().format_chars(0..4, |f| {
        f.over.font_style = Some("Bold".into());
        f.over.kenten = Some(true);
    });
    let xs = |d: &Document| {
        let cs = compose_story(d, sid, &ComposeOptions::default());
        cs.frames[0].lines[0].glyphs.iter().filter(|g| g.len > 0).map(|g| (g.byte, g.x, g.adv)).collect::<Vec<_>>()
    };
    let kerned = xs(&d);
    d.story_mut(sid).unwrap().format_chars(0..4, |f| f.over.kerning = Some(designcraft_doc::Kerning::None));
    assert_ne!(xs(&d), kerned, "Source Serif 4 Bold kerns a–y");
    d.story_mut(sid).unwrap().format_chars(0..4, |f| f.over.kerning = Some(designcraft_doc::Kerning::Metrics));
    d.story_mut(sid).unwrap().format_chars(0..1, |f| f.over.kenten_character = Some("●".into()));
    assert_eq!(xs(&d), kerned, "a kenten character change must not change spacing");
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let mark = |b: usize| {
        cs.frames[0].lines[0]
            .glyphs
            .iter()
            .find(|g| g.len > 0 && g.byte == b)
            .and_then(|g| cs.styles[g.style as usize].kenten_mark.as_ref().map(|m| m.text.clone()))
    };
    // The default kind (sesame dot) draws a stored character, else its own mark.
    assert_eq!((mark(0).as_deref(), mark(1).as_deref()), (Some("●"), Some("\u{FE45}")));
}

#[test]
fn empty_paragraph_takes_its_marks_format() {
    // Paragraph style text is 12 pt (auto leading 14.4); every character, including the empty
    // paragraph's mark, is 6 pt with 8 pt leading: the empty line must advance 8, not 14.4.
    let text = "One\n\nTwo";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 200.0, 200.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
        f.over.size = Some(6.0);
        f.over.leading = Some(designcraft_doc::Leading::Points(8.0));
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert_eq!(lines.len(), 3);
    assert!((lines[1].baseline - lines[0].baseline - 8.0).abs() < 1e-6, "{} {}", lines[0].baseline, lines[1].baseline);
    assert!((lines[2].baseline - lines[1].baseline - 8.0).abs() < 1e-6, "{} {}", lines[1].baseline, lines[2].baseline);
}

#[test]
fn empty_paragraph_uses_its_own_mark_not_the_previous_one() {
    // "One\n" is 20 pt; the empty paragraph's mark (byte 4) and "Two" are 6 pt with 8 pt leading.
    // The format run boundary sits exactly at the empty paragraph's start: its line must take the
    // 8 pt leading of its own mark, not the previous paragraph's 20 pt (auto 24) mark.
    let text = "One\n\nTwo";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 200.0, 200.0), ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    st.format_chars(0..4, |f| f.over.size = Some(20.0));
    st.format_chars(4..text.len(), |f| {
        f.over.size = Some(6.0);
        f.over.leading = Some(designcraft_doc::Leading::Points(8.0));
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert_eq!(lines.len(), 3);
    assert!((lines[1].baseline - lines[0].baseline - 8.0).abs() < 1e-6, "{} {}", lines[0].baseline, lines[1].baseline);
}

/// Under a leading model an empty paragraph keeps the leading like any other line: its line
/// measures from its paragraph mark's em box, as in InDesign. It used to measure from its
/// baseline, so the empty line moved by the em box's offset and the line after it back by as
/// much. The other composers set lines baseline to baseline whatever the model.
#[test]
fn an_empty_paragraph_keeps_the_leading_under_a_leading_model() {
    use designcraft_doc::cjk::LeadingModel;
    let text = "Aaa\n\nBbb\nCcc";
    for model in [LeadingModel::AkiBelow, LeadingModel::AkiAbove, LeadingModel::Center] {
        for para in [japanese(), ParaAttrs::default()] {
            let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 300.0), para);
            d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
                f.over.leading = Some(designcraft_doc::Leading::Points(16.0));
                f.over.leading_model = Some(model);
            });
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            let base: Vec<f64> = all_lines(&cs).iter().map(|l| l.baseline).collect();
            assert_eq!(base.len(), 4, "{model:?}");
            for w in base.windows(2) {
                assert!((w[1] - w[0] - 16.0).abs() < 1e-6, "{model:?}: {base:?}");
            }
        }
    }
}

/// Baselines of `text` set in a Hangul test font under the Japanese composer with Aki Below and
/// 20 pt leading.
fn hangul_lines(text: &str) -> Vec<f64> {
    let chars: Vec<char> = "가나".chars().collect();
    let font = designcraft_fonts::testing::font_with("DC Test Korean Lines", &chars).unwrap();
    designcraft_fonts::FontDb::global().add_font(font);
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 500.0), japanese());
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
        f.over.font_family = Some("DC Test Korean Lines".into());
        f.over.language = Some("Korean".into());
        f.over.leading = Some(designcraft_doc::Leading::Points(20.0));
        f.over.leading_model = Some(designcraft_doc::cjk::LeadingModel::AkiBelow);
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    all_lines(&cs).iter().map(|l| l.baseline).collect()
}

/// Hangul text under Aki Below: an empty paragraph between two lines keeps the leading, so the
/// baselines match those of three lines of text. The empty paragraph rose and the line after it
/// dropped back by as much.
#[test]
fn an_empty_hangul_paragraph_keeps_the_leading_under_aki_below() {
    let (text, empty) = (hangul_lines("가나\n가나\n가나"), hangul_lines("가나\n\n가나"));
    assert_eq!(empty.len(), 3);
    for (a, b) in text.iter().zip(&empty) {
        assert!((a - b).abs() < 1e-6, "{text:?} vs {empty:?}");
    }
}

/// The empty line a trailing forced line break leaves measures from its paragraph mark's em box,
/// like an empty paragraph, so it keeps the leading too. It measured from the paragraph style's
/// characters: text formatted with a leading model the style doesn't have moved that line by the
/// em box's offset from the baseline, and the line after it back by as much.
#[test]
fn a_trailing_forced_line_breaks_empty_line_keeps_the_leading_under_a_leading_model() {
    use designcraft_doc::cjk::LeadingModel;
    use designcraft_doc::story::FORCED_LINE_BREAK;
    let text = format!("Aaa{FORCED_LINE_BREAK}\nBbb\nCcc");
    for model in [LeadingModel::AkiBelow, LeadingModel::AkiAbove, LeadingModel::Center] {
        let (mut d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, 300.0), japanese());
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
            f.over.leading = Some(designcraft_doc::Leading::Points(16.0));
            f.over.leading_model = Some(model);
        });
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let base: Vec<f64> = all_lines(&cs).iter().map(|l| l.baseline).collect();
        assert_eq!(base.len(), 4, "{model:?}");
        for w in base.windows(2) {
            assert!((w[1] - w[0] - 16.0).abs() < 1e-6, "{model:?}: {base:?}");
        }
    }
}

/// An empty line whose paragraph mark is larger than the text around it takes its auto leading
/// from the mark: an empty paragraph's line, and the line a trailing forced line break leaves.
/// The line after it goes back to the text's own leading.
#[test]
fn an_empty_line_takes_its_auto_leading_from_a_larger_paragraph_mark() {
    use designcraft_doc::story::FORCED_LINE_BREAK;
    for text in ["Aaa\n\nBbb".to_string(), format!("Aaa{FORCED_LINE_BREAK}\nBbb")] {
        let (mut d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, 300.0), ParaAttrs::default());
        let mark = text.find("\nB").unwrap();
        let story = d.story_mut(sid).unwrap();
        story.format_chars(0..text.len(), |f| f.over.size = Some(10.0));
        story.format_chars(mark..mark + 1, |f| f.over.size = Some(20.0));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let base: Vec<f64> = all_lines(&cs).iter().map(|l| l.baseline).collect();
        assert_eq!(base.len(), 3, "{text:?}: {base:?}");
        assert!((base[1] - base[0] - 24.0).abs() < 1e-6, "{text:?}: {base:?}");
        assert!((base[2] - base[1] - 12.0).abs() < 1e-6, "{text:?}: {base:?}");
    }
}

/// A paragraph that holds only a drop cap is left with an empty line once the drop cap is split
/// off: that line takes its auto leading from the paragraph mark, as an empty paragraph's does. It
/// read the format of the paragraph's first character, the drop cap.
#[test]
fn a_drop_cap_only_paragraph_takes_its_leading_from_the_mark() {
    let text = "Aaa\nW\nBbb";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 300.0), ParaAttrs::default());
    let cap = text.find('W').unwrap();
    let story = d.story_mut(sid).unwrap();
    story.format_chars(0..text.len(), |f| f.over.size = Some(10.0));
    story.format_chars(cap..cap + 1, |f| f.over.size = Some(40.0));
    story.format_chars(cap + 1..cap + 2, |f| f.over.size = Some(20.0));
    story.paras[1].para.drop_cap_lines = Some(2);
    story.paras[1].para.drop_cap_chars = Some(1);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let base: Vec<f64> = all_lines(&cs).iter().map(|l| l.baseline).collect();
    assert!(base.len() >= 2, "{base:?}");
    // The 20 pt mark's auto leading (24 pt), not the 40 pt drop cap's (48 pt).
    assert!((base[1] - base[0] - 24.0).abs() < 1e-6, "{base:?}");
}

/// Under a leading model the lines of `text` (all formatted by `format`, with a 16 pt leading)
/// are 16 pt apart, empty lines included.
fn assert_leading_kept(text: &str, mut d: Document, sid: StoryId, format: impl Fn(&mut designcraft_doc::CharFormat)) {
    use designcraft_doc::cjk::LeadingModel;
    for model in [LeadingModel::AkiBelow, LeadingModel::AkiAbove, LeadingModel::Center] {
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
            format(f);
            f.over.leading = Some(designcraft_doc::Leading::Points(16.0));
            f.over.leading_model = Some(model);
        });
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let base: Vec<f64> = all_lines(&cs).iter().map(|l| l.baseline).collect();
        assert_eq!(base.len(), 4, "{model:?}");
        for w in base.windows(2) {
            assert!((w[1] - w[0] - 16.0).abs() < 1e-6, "{model:?}: {base:?}");
        }
    }
}

/// A superscript or subscript paragraph mark is shaped at the Advanced Type size, like the text
/// around it: an empty line measures from that em box, so it keeps the leading. It measured from
/// the em box at the full size, so it moved against the superscript lines beside it.
#[test]
fn an_empty_superscript_paragraph_keeps_the_leading_under_a_leading_model() {
    use designcraft_doc::Position;
    let text = "Aaa\n\nBbb\nCcc";
    for position in [Position::Superscript, Position::Subscript] {
        let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 300.0), japanese());
        assert_leading_kept(text, d, sid, |f| f.over.position = Some(position));
    }
}

/// A paragraph mark in a composite font is measured with the composite font's entry (its font,
/// relative size and vertical scale), as shaping sets the text around it, so an empty line keeps
/// the leading. It measured the composite font's name, a substitute face, at the plain size.
#[test]
fn an_empty_paragraph_in_a_composite_font_keeps_the_leading_under_a_leading_model() {
    use designcraft_doc::cjk::{CompositeFont, CompositeFontEntry};
    let text = "Aaa\n\nBbb\nCcc";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 300.0), japanese());
    std::sync::Arc::make_mut(&mut d.styles).composite_fonts.push(CompositeFont {
        name: "Scaled".into(),
        entries: vec![CompositeFontEntry {
            family: designcraft_fonts::DEFAULT_FAMILY.into(),
            relative_size: 1.5,
            vertical_scale: 1.2,
            ..Default::default()
        }],
    });
    assert_leading_kept(text, d, sid, |f| f.over.font_family = Some("CompositeFont/Scaled".into()));
}

/// In a vertical frame an empty paragraph measures from the upright em box (the font's
/// ideographic em box), as the upright characters around it do. It measured from the font's
/// ascender and descender, so it moved against the lines beside it.
#[test]
fn an_empty_paragraph_keeps_the_leading_under_a_leading_model_in_vertical_text() {
    use designcraft_doc::cjk::LeadingModel;
    let family = vertical_test_font();
    let text = "一\n\n二\n日";
    for model in [LeadingModel::AkiBelow, LeadingModel::AkiAbove, LeadingModel::Center] {
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 300.0), japanese());
        d.story_mut(sid).unwrap().vertical = true;
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
            f.over.font_family = Some(family.into());
            f.over.leading = Some(designcraft_doc::Leading::Points(16.0));
            f.over.leading_model = Some(model);
        });
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(cs.frames[0].vertical);
        let base: Vec<f64> = all_lines(&cs).iter().map(|l| l.baseline).collect();
        assert_eq!(base.len(), 4, "{model:?}");
        for w in base.windows(2) {
            assert!((w[1] - w[0] - 16.0).abs() < 1e-6, "{model:?}: {base:?}");
        }
    }
}

#[test]
fn german_2006_text_gets_german_hyphenation() {
    let text = "Silbentrennung Fußgänger Bäcker Fenster Donaudampfschifffahrt Silbentrennung";
    let de = hyphen::Lang::for_language("German: 2006 Reform").unwrap();
    for composer in [Composer::Paragraph, Composer::SingleLine] {
        for language in ["German: 2006 Reform", "de_DE_2006"] {
            let para = ParaAttrs { composer: Some(composer), ..Default::default() };
            let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 96.0, 700.0), para);
            d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.language = Some(language.into()));
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            assert!(!cs.is_overset(), "{composer:?}, {language}");
            let lines = all_lines(&cs);
            assert!(lines.iter().any(|l| l.hyphenated), "{composer:?}, {language}: German text hyphenates");
            for line in lines.iter().filter(|l| l.hyphenated) {
                // Check the actual character offset in the original word, including when the
                // word spans more than two lines; UTF-8 byte offsets must not become char counts.
                let end = line.range.end;
                let start = text[..end].rfind(' ').map_or(0, |at| at + 1);
                let word = text[start..].split_whitespace().next().unwrap();
                let point = text[start..end].chars().count();
                assert!(hyphen::hyphen_points_in(word, &hyphen::Limits::default(), de).contains(&point), "{word} at {point}");
            }
            // The existing paragraph switch must still disable automatic German hyphenation.
            d.story_mut(sid).unwrap().format_paras(0..text.len(), |f| f.para.hyphenate = Some(false));
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            assert!(all_lines(&cs).iter().all(|l| !l.hyphenated));
        }
    }
}

#[test]
fn estonian_text_gets_estonian_hyphenation() {
    let text = "õpetamine raamatukogu tähelepanu küsimused tööpäev õpetamine raamatukogu";
    for composer in [Composer::Paragraph, Composer::SingleLine] {
        for language in ["Estonian", "et_EE", "$ID/Estonian"] {
            let para = ParaAttrs { composer: Some(composer), ..Default::default() };
            let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 76.0, 700.0), para);
            d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.language = Some(language.into()));
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            assert!(!cs.is_overset(), "{composer:?}, {language}");
            let lines = all_lines(&cs);
            assert!(lines.iter().any(|l| l.hyphenated), "{composer:?}, {language}: Estonian text hyphenates");
            for line in lines.iter().filter(|l| l.hyphenated) {
                // The source ranges are bytes, while allowed break positions count characters.
                let end = line.range.end;
                let start = text[..end].rfind(' ').map_or(0, |at| at + 1);
                let word = text[start..].split_whitespace().next().unwrap();
                let allowed: &[usize] = match word {
                    "õpetamine" => &[3, 5, 7],
                    "raamatukogu" => &[3, 5, 7, 9],
                    "tähelepanu" => &[2, 4, 6, 8],
                    "küsimused" => &[2, 4, 6],
                    "tööpäev" => &[3],
                    _ => panic!("unexpected fixture word: {word}"),
                };
                let point = text[start..end].chars().count();
                assert!(allowed.contains(&point), "{composer:?}, {language}: {word} at {point}");
            }
            d.story_mut(sid).unwrap().format_paras(0..text.len(), |f| f.para.hyphenate = Some(false));
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            assert!(all_lines(&cs).iter().all(|l| !l.hyphenated), "{composer:?}, {language}: hyphenation can be disabled");
        }
    }
}

#[test]
fn spanish_text_gets_spanish_hyphenation() {
    let text = "La transición democrática fue una construcción colectiva extraordinariamente compleja y desesperadamente necesaria.";
    let narrow = Rect::new(36.0, 36.0, 120.0, 700.0);
    let (mut d, sid, _) = doc_with(text, narrow, ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    let n = st.len();
    st.format_chars(0..n, |f| f.over.language = Some("Spanish".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let hy: Vec<&str> = lines.iter().filter(|l| l.hyphenated).map(|l| text[l.range.clone()].trim_end()).collect();
    assert!(!hy.is_empty(), "Spanish hyphenates");
    for l in &hy {
        let last: String = l.chars().rev().take_while(|c| c.is_alphabetic()).collect::<Vec<_>>().into_iter().rev().collect();
        let whole = text[text.find(l).unwrap() + l.len() - last.len()..].split(|c: char| !c.is_alphabetic()).next().unwrap();
        let es = hyphen::Lang::for_language("Spanish").unwrap();
        let pts = hyphen::hyphen_points_in(whole, &hyphen::Limits::default(), es);
        assert!(pts.contains(&last.chars().count()), "break {last}- in {whole} is a Bezos point");
    }
}

#[test]
fn portuguese_text_gets_portuguese_hyphenation() {
    let text = "matemática matemática matemática matemática matemática matemática";
    let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 76.0, 700.0), ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    let n = st.len();
    st.format_chars(0..n, |f| f.over.language = Some("Portuguese: Brazilian".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let breaks: Vec<&str> = all_lines(&cs).into_iter().filter(|l| l.hyphenated).map(|l| text[l.range.clone()].trim_end()).collect();
    assert!(!breaks.is_empty(), "Portuguese text is hyphenated");
    // Portuguese syllables: ma-te-má-tica.
    for b in breaks {
        let tail = b.rsplit(' ').next().unwrap_or(b);
        assert!(["ma", "mate", "matemá"].contains(&tail), "{b:?}");
    }
}

#[test]
fn norwegian_text_gets_norwegian_hyphenation() {
    let text = "sirkulasjonen beveger nedsynkningen kaller overflaten bilde";
    let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 76.0, 700.0), ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    let n = st.len();
    st.format_chars(0..n, |f| f.over.language = Some("Norwegian: Bokmål".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let breaks: Vec<&str> = all_lines(&cs).into_iter().filter(|l| l.hyphenated).map(|l| text[l.range.clone()].trim_end()).collect();
    assert!(!breaks.is_empty(), "Norwegian text is hyphenated");
    for b in breaks {
        let tail = b.rsplit(' ').next().unwrap_or(b);
        let whole = text[text.find(b).unwrap() + b.len() - tail.len()..].split(|c: char| !c.is_alphabetic()).next().unwrap_or("");
        let nb = hyphen::Lang::for_language("Norwegian: Bokmål").unwrap();
        let pts = hyphen::hyphen_points_in(whole, &hyphen::Limits::default(), nb);
        assert!(pts.contains(&tail.chars().count()), "break {tail}- in {whole} is a hyph-no point");
    }
}

/// Croatian text in a narrow frame composes with automatic hyphenation, and every line-ending
/// break is a hyph-hr point. Without the croatian feature the language resolves to nothing.
#[test]
fn croatian_text_gets_croatian_hyphenation() {
    let text = "udžbenik njegovati rastavljanje hrvatski ljubav najbolji izvor";
    let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 76.0, 700.0), ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    let n = st.len();
    st.format_chars(0..n, |f| f.over.language = Some("Croatian".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let breaks: Vec<&str> = all_lines(&cs).into_iter().filter(|l| l.hyphenated).map(|l| text[l.range.clone()].trim_end()).collect();
    assert!(!breaks.is_empty(), "Croatian text is hyphenated");
    for b in breaks {
        let tail = b.rsplit(' ').next().unwrap_or(b);
        let whole = text[text.find(b).unwrap() + b.len() - tail.len()..].split(|c: char| !c.is_alphabetic()).next().unwrap_or("");
        let hr = hyphen::Lang::for_language("Croatian").unwrap();
        let pts = hyphen::hyphen_points_in(whole, &hyphen::Limits::default(), hr);
        assert!(pts.contains(&tail.chars().count()), "break {tail}- in {whole} is a hyph-hr point");
    }
}

/// Hindi and Malayalam text set in its language hyphenates between syllables, never inside a
/// conjunct: each hyphenated line ends in a prefix the patterns allow, with no hyphen drawn
/// after it (Indian scripts split words at a line end without one).
#[test]
fn indian_language_text_hyphenates_between_syllables() {
    for (language, word, prefixes) in [("Hindi", "विद्यार्थी", &["वि", "विद्या"][..]), ("Malayalam", "വിദ്യാർത്ഥി", &["വി", "വിദ്യാർ"][..])]
    {
        let text = [word; 8].join(" ");
        let (mut d, sid, _) = doc_with(&text, Rect::new(36.0, 36.0, 76.0, 700.0), ParaAttrs::default());
        let st = d.story_mut(sid).unwrap();
        let n = st.len();
        st.format_chars(0..n, |f| f.over.language = Some(language.into()));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        // The part of the word before each hyphenated line end: a line can start inside the word
        // (वि / द्या / र्थी), so it is read from the word's start, not the line's.
        let breaks: Vec<&str> = all_lines(&cs)
            .into_iter()
            .filter(|l| l.hyphenated)
            .map(|l| {
                let end = text[..l.range.end].trim_end().len();
                &text[text[..end].rfind(' ').map_or(0, |s| s + 1)..end]
            })
            .collect();
        assert!(!breaks.is_empty(), "{language} text is hyphenated");
        for b in breaks {
            assert!(prefixes.contains(&b), "{language}: {b:?} is a syllable prefix of {word}");
        }
        for l in all_lines(&cs).into_iter().filter(|l| l.hyphenated) {
            assert!(l.glyphs.iter().all(|g| g.rendered_char != '-'), "{language}: no hyphen drawn on {:?}", &text[l.range.clone()]);
        }
    }
}

/// With hyphenation across columns off, no column of Hindi text ends in a hyphenated break. The
/// break goes after a syllable's last glyph, which has no bytes of its own (the vowel sign of वि
/// is drawn before the consonant), so the rejected break is recorded at its cluster's end.
#[test]
fn hyphenate_across_column_off_holds_for_indian_scripts() {
    let text = ["विद्यार्थी विश्वविद्यालय अंतरराष्ट्रीय प्रधानमंत्री स्वतंत्रता"; 6].join(" ");
    let ends = |across: bool, composer: designcraft_doc::Composer| {
        let mut ends = 0;
        for h in (20..240).step_by(3) {
            let para = ParaAttrs {
                align: Some(Align::Left),
                hyph_weight: Some(0.0),
                hyph_across_column: Some(across),
                composer: Some(composer),
                ..Default::default()
            };
            let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 120.0, h as f64), para);
            d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
            let st = d.story_mut(sid).unwrap();
            let n = st.len();
            st.format_chars(0..n, |f| f.over.language = Some("Hindi".into()));
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            let col0: Vec<&Line> = all_lines(&cs).into_iter().filter(|l| l.column == 0).collect();
            ends += usize::from(col0.last().is_some_and(|l| l.hyphenated));
        }
        ends
    };
    for c in [designcraft_doc::Composer::Paragraph, designcraft_doc::Composer::SingleLine] {
        assert!(ends(true, c) > 0, "{c:?}: Hindi columns end in hyphenated breaks with it on");
        assert_eq!(ends(false, c), 0, "{c:?}");
    }
}

/// Latin text keeps its hyphen at a hyphenated line end.
#[test]
fn latin_text_still_draws_its_hyphen() {
    let text = "internationalization internationalization internationalization";
    let (d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 106.0, 700.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let hyphenated: Vec<&Line> = all_lines(&cs).into_iter().filter(|l| l.hyphenated).collect();
    assert!(!hyphenated.is_empty(), "English text is hyphenated");
    for l in hyphenated {
        assert_eq!(l.glyphs.iter().rev().find(|g| g.visible).map(|g| g.rendered_char), Some('-'), "{:?}", &text[l.range.clone()]);
    }
}

#[test]
fn cjk_aki_adds_space_without_scaling_outlines() {
    let (mut d, sid, _) = doc_with("AB", Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
    let old = compose_story(&d, sid, &ComposeOptions::default());
    d.story_mut(sid).unwrap().format_chars(0..2, |f| {
        f.over.leading_aki = Some(Some(0.25));
        f.over.trailing_aki = Some(Some(0.5));
    });
    let new = compose_story(&d, sid, &ComposeOptions::default());
    let a = &old.frames[0].lines[0];
    let b = &new.frames[0].lines[0];
    assert!((b.end_x - a.end_x - 18.0).abs() < 1e-6);
    assert_eq!(a.glyphs[0].sx, b.glyphs[0].sx);
    assert!((b.glyphs[0].x - a.glyphs[0].x - 3.0).abs() < 1e-6);
}

#[test]
fn cjk_jidori_sets_group_width_and_survives_narrow_frames() {
    for composer in [designcraft_doc::Composer::SingleLine, designcraft_doc::Composer::Paragraph] {
        let (mut d, sid, _) = doc_with(
            "AB",
            Rect::new(0.0, 0.0, 30.0, 150.0),
            ParaAttrs { composer: Some(composer), glyph_scale_desired: Some(1.2), letter_space_desired: Some(0.2), ..Default::default() },
        );
        d.story_mut(sid).unwrap().format_chars(0..2, |f| f.over.jidori = Some(4));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        assert_eq!(lines.len(), 1, "an indivisible jidori group must not be emergency-split");
        assert!((lines[0].end_x - lines[0].x0 - 48.0).abs() < 1e-6);
        assert_eq!(lines[0].range, 0..2);
    }
}

#[test]
fn cjk_tsume_removes_sidebearings_without_collapsing_ink() {
    let (mut d, sid, _) = doc_with("HH", Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
    let old = compose_story(&d, sid, &ComposeOptions::default());
    d.story_mut(sid).unwrap().format_chars(0..2, |f| f.over.tsume = Some(1.0));
    let new = compose_story(&d, sid, &ComposeOptions::default());
    let a = &old.frames[0].lines[0];
    let b = &new.frames[0].lines[0];
    let g = &b.glyphs[0];
    let outline = designcraft_fonts::FontDb::global().outline(&g.face, g.gid);
    let ink_width = designcraft_geom::Shape::bounding_box(&*outline).width() * g.sx;
    assert!(ink_width > 0.0);
    assert!((b.end_x - b.x0 - 2.0 * ink_width).abs() < 1e-6);
    assert!(b.end_x < a.end_x);
    assert_eq!(a.glyphs[0].sx, g.sx);
}

#[test]
fn cjk_composite_font_selects_entries_before_shaping() {
    use designcraft_doc::cjk::{CompositeFont, CompositeFontEntry};
    let (mut d, sid, _) = doc_with("A1B", Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
    std::sync::Arc::make_mut(&mut d.styles).composite_fonts.push(CompositeFont {
        name: "Mixed".into(),
        entries: vec![
            CompositeFontEntry { family: "Source Serif 4".into(), ..Default::default() },
            CompositeFontEntry { characters: "0123456789".into(), family: "Source Sans 3".into(), relative_size: 0.5, ..Default::default() },
        ],
    });
    d.story_mut(sid).unwrap().format_chars(0..3, |f| f.over.font_family = Some("CompositeFont/Mixed".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = &cs.frames[0].lines[0];
    let a = line.glyphs.iter().find(|g| g.byte == 0).unwrap();
    let n = line.glyphs.iter().find(|g| g.byte == 1).unwrap();
    assert_ne!(a.face.id(), n.face.id());
    assert_eq!(cs.styles[a.style as usize].size, 12.0);
    assert_eq!(cs.styles[n.style as usize].size, 6.0);
    assert!(!cs.styles.iter().any(|s| s.missing_font));
}

#[test]
fn cjk_bunri_does_not_split_double_dash() {
    for composer in [designcraft_doc::Composer::SingleLine, designcraft_doc::Composer::Paragraph] {
        let (d, sid, _) =
            doc_with("--", Rect::new(0.0, 0.0, 5.0, 100.0), ParaAttrs { composer: Some(composer), bunri_kinshi: Some(true), ..Default::default() });
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert_eq!(all_lines(&cs).len(), 1);
    }
}

#[test]
fn cjk_custom_kinsoku_disables_selected_breaks() {
    let (mut d, sid, _) = doc_with(
        "甲乙丙丁",
        Rect::new(0.0, 0.0, 25.0, 200.0),
        ParaAttrs {
            composer: Some(designcraft_doc::Composer::SingleLine),
            kinsoku: Some(Some(designcraft_doc::cjk::Kinsoku { name: "Test".into(), no_start: "乙丙丁".into(), ..Default::default() })),
            ..Default::default()
        },
    );
    d.story_mut(sid).unwrap().format_chars(0.."甲乙丙丁".len(), |f| f.over.size = Some(12.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(all_lines(&cs).len(), 1);
}

fn japanese() -> ParaAttrs {
    ParaAttrs { composer: Some(Composer::Japanese), ..Default::default() }
}

#[test]
fn cjk_center_leading_measures_em_centers_across_different_sizes() {
    let lines_with = |para: ParaAttrs| {
        let (mut d, sid, _) = doc_with("A\nB", Rect::new(0.0, 0.0, 300.0, 200.0), para);
        d.story_mut(sid).unwrap().format_chars(0..3, |f| {
            f.over.leading = Some(designcraft_doc::Leading::Points(30.0));
            f.over.leading_model = Some(designcraft_doc::cjk::LeadingModel::Center);
        });
        d.story_mut(sid).unwrap().format_chars(0..1, |f| f.over.size = Some(24.0));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).into_iter().cloned().collect::<Vec<_>>()
    };
    let lines = lines_with(japanese());
    assert_eq!(lines.len(), 2);
    let center = |l: &Line| {
        let g = &l.glyphs[0];
        l.baseline + em_top_of(g) + g.face.units_per_em() * g.sy / 2.0
    };
    assert!((center(&lines[1]) - center(&lines[0]) - 30.0).abs() < 1e-6);
    assert!((lines[1].baseline - lines[0].baseline - 30.0).abs() > 0.1);
    // The other composers set lines baseline to baseline.
    let lines = lines_with(ParaAttrs::default());
    assert!((lines[1].baseline - lines[0].baseline - 30.0).abs() < 1e-6);
}

#[test]
fn cjk_aki_below_sets_the_upper_lines_leading_below_it() {
    let lines_with = |para: ParaAttrs| {
        let (mut d, sid, _) = doc_with("A\nB", Rect::new(0.0, 0.0, 300.0, 200.0), para);
        let st = d.story_mut(sid).unwrap();
        st.format_chars(0..3, |f| f.over.leading_model = Some(designcraft_doc::cjk::LeadingModel::AkiBelow));
        st.format_chars(0..2, |f| {
            f.over.size = Some(24.0);
            f.over.leading = Some(designcraft_doc::Leading::Points(40.0));
        });
        st.format_chars(2..3, |f| {
            f.over.size = Some(12.0);
            f.over.leading = Some(designcraft_doc::Leading::Points(20.0));
        });
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).into_iter().cloned().collect::<Vec<_>>()
    };
    let lines = lines_with(japanese());
    assert_eq!(lines.len(), 2);
    // Aki Below measures from the em box tops: the lower line's sits the upper line's leading
    // below the upper line's.
    let em_top = |l: &Line| {
        let g = &l.glyphs[0];
        l.baseline + em_top_of(g)
    };
    let gap = em_top(&lines[1]) - em_top(&lines[0]);
    assert!((gap - 40.0).abs() < 1e-6, "{gap}");
    // The other composers advance by the lower line's leading, baseline to baseline.
    let lines = lines_with(ParaAttrs::default());
    assert!((lines[1].baseline - lines[0].baseline - 20.0).abs() < 1e-6);
}

#[test]
fn cjk_aki_below_measures_em_tops_and_aki_above_em_bottoms() {
    use designcraft_doc::cjk::LeadingModel;
    for (model, top) in [(LeadingModel::AkiBelow, true), (LeadingModel::AkiAbove, false)] {
        let (mut d, sid, _) = doc_with("A\nB", Rect::new(0.0, 0.0, 300.0, 200.0), japanese());
        d.story_mut(sid).unwrap().format_chars(0..3, |f| {
            f.over.leading = Some(designcraft_doc::Leading::Points(30.0));
            f.over.leading_model = Some(model);
        });
        d.story_mut(sid).unwrap().format_chars(0..1, |f| f.over.size = Some(24.0));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        assert_eq!(lines.len(), 2);
        // The em box edge below the baseline (y down): its top, or its bottom one em lower.
        let edge = |l: &Line| {
            let g = &l.glyphs[0];
            let em = g.face.units_per_em() * g.sy;
            let em_top = l.baseline + em_top_of(g);
            if top { em_top } else { em_top + em }
        };
        assert!((edge(lines[1]) - edge(lines[0]) - 30.0).abs() < 1e-6, "{model:?}");
    }
}

#[test]
fn cjk_em_center_alignment_moves_small_characters() {
    let line_with = |para: ParaAttrs| {
        let (mut d, sid, _) = doc_with("AB", Rect::new(0.0, 0.0, 300.0, 100.0), para);
        d.story_mut(sid).unwrap().format_chars(0..1, |f| f.over.size = Some(24.0));
        d.story_mut(sid).unwrap().format_chars(0..2, |f| f.over.character_alignment = Some(designcraft_doc::cjk::CharacterAlignment::EmCenter));
        compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].clone()
    };
    let line = line_with(japanese());
    // Em box centre (y down): the font's BASE em box, else 0.88/-0.12 em.
    let center = |g: &PlacedGlyph| {
        let upem = g.face.units_per_em();
        let (top, bottom) = g.face.declared_em_box().unwrap_or((upem * 0.88, upem * -0.12));
        g.y - (top + bottom) / 2.0 * g.sy
    };
    assert!((center(&line.glyphs[0]) - center(&line.glyphs[1])).abs() < 1e-6);
    // The other composers keep every character on the baseline.
    let line = line_with(ParaAttrs::default());
    assert!(line.glyphs.iter().all(|g| g.y.abs() < 1e-9), "{:?}", line.glyphs.iter().map(|g| g.y).collect::<Vec<_>>());
}

#[test]
fn smaller_cjk_run_aligns_to_the_line_em_box_centre() {
    use designcraft_doc::cjk::CharacterAlignment;
    let text = "Ab 甲乙 cd";
    let run = "Ab ".len().."Ab 甲乙".len();
    // Em box centre (y down) of a placed glyph: its font's BASE em box, else 0.88/-0.12 em.
    let centre = |l: &Line, g: &PlacedGlyph| {
        let upem = g.face.units_per_em();
        let (top, bottom) = g.face.declared_em_box().unwrap_or((upem * 0.88, upem * -0.12));
        l.baseline + g.y - (top + bottom) / 2.0 * g.sy
    };
    for alignment in [CharacterAlignment::EmCenter, CharacterAlignment::Baseline] {
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), japanese());
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
            f.over.size = Some(10.0);
            f.over.character_alignment = Some(alignment);
        });
        d.story_mut(sid).unwrap().format_chars(run.clone(), |f| f.over.size = Some(6.0));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let line = &cs.frames[0].lines[0];
        let latin = &line.glyphs[0];
        let cjk: Vec<&PlacedGlyph> = line.glyphs.iter().filter(|g| run.contains(&g.byte)).collect();
        assert_eq!(cjk.len(), 2);
        assert!(latin.y.abs() < 1e-9);
        for g in cjk {
            match alignment {
                CharacterAlignment::EmCenter => {
                    assert!((centre(line, g) - centre(line, latin)).abs() < 0.01, "{} vs {}", centre(line, g), centre(line, latin));
                    assert!(g.y < -1.0, "a 6 pt run rises in a 10 pt line: {}", g.y);
                }
                _ => assert!(g.y.abs() < 1e-9, "Roman baseline keeps the run on the baseline: {}", g.y),
            }
        }
    }
}

#[test]
fn cjk_hanging_punctuation_uses_frame_edge_without_changing_glyph_size() {
    let k = designcraft_doc::cjk::Kinsoku { name: "Test".into(), no_start: ",".into(), hanging: ",".into(), ..Default::default() };
    let (mut d, sid, fid) = doc_with(
        "AB,",
        Rect::new(0.0, 0.0, 300.0, 100.0),
        ParaAttrs {
            composer: Some(designcraft_doc::Composer::SingleLine),
            kinsoku: Some(Some(k)),
            kinsoku_hang: Some(designcraft_doc::cjk::KinsokuHang::Regular),
            ..Default::default()
        },
    );
    let initial = compose_story(&d, sid, &ComposeOptions::default());
    let line = &initial.frames[0].lines[0];
    let text_w = line.glyphs.iter().take(2).map(|g| g.adv).sum::<f64>();
    // A fresh frame whose measure fits the letters, but not the comma.
    let frame = d.item_mut(fid).unwrap();
    frame.path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, text_w + 1.0, 100.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(all_lines(&cs).len(), 1);
    assert_eq!(cs.frames[0].lines[0].glyphs.last().unwrap().sx, line.glyphs.last().unwrap().sx);
}

#[test]
fn cjk_fullwidth_space_obeys_the_paragraph_spacing_switch() {
    let text = "A　B";
    let (mut d, sid, _) = doc_with(
        text,
        Rect::new(0.0, 0.0, 300.0, 100.0),
        ParaAttrs { word_space_desired: Some(2.0), treat_ideographic_space_as_space: Some(false), ..Default::default() },
    );
    let fixed = compose_story(&d, sid, &ComposeOptions::default());
    d.story_mut(sid).unwrap().paras[0].para.treat_ideographic_space_as_space = Some(true);
    let elastic = compose_story(&d, sid, &ComposeOptions::default());
    let space = fixed.frames[0].lines[0].glyphs.iter().find(|g| g.byte == 1).unwrap().adv;
    assert!((elastic.frames[0].lines[0].end_x - fixed.frames[0].lines[0].end_x - space).abs() < 1e-6);
}

#[test]
fn arabic_bidi_keeps_paragraph_context_across_forced_lines() {
    let text = "مرحبا\u{2028}123 - 456";
    let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 600.0, 200.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert_eq!(lines.len(), 2);
    let mut gs: Vec<_> = lines[1].glyphs.iter().filter(|g| g.len > 0).collect();
    gs.sort_by(|a, b| a.x.total_cmp(&b.x));
    let actual: String = gs.iter().map(|g| text[g.byte..].chars().next().unwrap()).collect();
    let info = unicode_bidi::BidiInfo::new(text, Some(unicode_bidi::Level::ltr()));
    let start = text.find('1').unwrap();
    let expected = info.reorder_line(&info.paragraphs[0], start..text.len()).to_string();
    assert_eq!(actual, expected);
    assert_ne!(actual, "123 - 456", "the previous Arabic strong character affects number ordering");
}

#[test]
fn arabic_character_direction_override_survives_line_layout() {
    let text = "abc 123 def";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 600.0, 200.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(4..7, |f| f.over.character_direction = Some(designcraft_doc::arabic::CharacterDirection::RightToLeft));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = all_lines(&cs)[0];
    let x = |byte| line.glyphs.iter().find(|g| g.byte == byte).unwrap().x;
    assert!(x(4) > x(5) && x(5) > x(6));
    assert!(x(0) < x(6) && x(4) < x(8));
}

#[test]
fn arabic_fallback_marks_stay_with_bases_and_custom_offsets_move_only_marks() {
    let db = designcraft_fonts::FontDb::global();
    let Some(face) = db.fallback_for('ب', db.face(designcraft_fonts::DEFAULT_FAMILY, "Regular").id(), None) else { return };
    if !face.covers('ُ') {
        return;
    }
    let text = "بُبَ";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 600.0, 200.0), ParaAttrs::default());
    d.settings.glyph_fallback = true;
    let plain = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.clone();
    assert!(plain.iter().all(|g| g.face.id() == face.id()), "fallback must not split Arabic marks into the Latin face");
    assert!(plain.iter().all(|g| g.gid != 0));
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
        f.over.diacritic_x_offset = Some(200.0);
        f.over.diacritic_y_offset = Some(-100.0);
    });
    let shifted = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.clone();
    let mut marks = 0;
    for (a, b) in plain.iter().zip(&shifted) {
        assert_eq!(a.gid, b.gid);
        assert_eq!(a.adv, b.adv);
        if face.glyph_is_mark(a.gid) {
            marks += 1;
            assert!((b.x - a.x - 2.4).abs() < 1e-6);
            assert!((b.y - a.y - 1.2).abs() < 1e-6);
        } else {
            assert!((a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6);
        }
    }
    assert!(marks > 0);
}

#[test]
fn tracking_keeps_joined_arabic_letters_together() {
    let db = designcraft_fonts::FontDb::global();
    if db.fallback_for('ب', db.face(designcraft_fonts::DEFAULT_FAMILY, "Regular").id(), None).is_none() {
        return;
    }
    // Two joined behs, a dal (joins the beh before it, not the space after it), a space, a beh.
    let text = "ببد ب";
    let glyphs = |tracking: f64| {
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 600.0, 200.0), ParaAttrs::default());
        d.settings.glyph_fallback = true;
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
            f.over.size = Some(20.0);
            f.over.tracking = Some(tracking);
        });
        compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.clone()
    };
    // 500/1000 em at 20 pt.
    let (plain, tracked, extra) = (glyphs(0.0), glyphs(500.0), 10.0);
    let at = |g: &[PlacedGlyph], byte: usize| g.iter().find(|g| g.byte == byte && g.len > 0).map(|g| (g.x, g.adv)).unwrap();
    // Where the letter at `a` sits from the letter after it, at `b` (right-to-left: to its right).
    let apart = |g: &[PlacedGlyph], a: usize, b: usize| at(g, a).0 - at(g, b).0;
    let (beh1, beh2, dal, beh3) = (0, 2, 4, 7);
    // Joined letters stay where they were, also the dal that has tracking after it.
    assert!((apart(&tracked, beh1, beh2) - apart(&plain, beh1, beh2)).abs() < 1e-6, "beh-beh parted");
    assert!((apart(&tracked, beh2, dal) - apart(&plain, beh2, dal)).abs() < 1e-6, "beh-dal parted");
    assert!((at(&tracked, beh1).1 - at(&plain, beh1).1).abs() < 1e-6 && (at(&tracked, beh2).1 - at(&plain, beh2).1).abs() < 1e-6);
    // The tracking after the dal and after the space falls between the two words.
    assert!((apart(&tracked, dal, beh3) - apart(&plain, dal, beh3) - 2.0 * extra).abs() < 1e-6, "tracking between the words");
}

#[test]
fn untracked_paragraph_skips_arabic_join_lookups() {
    use designcraft_doc::Kerning;

    let text = "word ".repeat(30);
    let (d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 600.0, 400.0), ParaAttrs::default());
    let _ = crate::shape::take_join_lookup_steps();
    let _ = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(crate::shape::take_join_lookup_steps(), 0);

    // Tracking and manual kerning that cancel to 0 also need no join check.
    let (mut d_cancel, sid_cancel, _) = doc_with(&text, Rect::new(0.0, 0.0, 600.0, 400.0), ParaAttrs::default());
    d_cancel.story_mut(sid_cancel).unwrap().format_chars(0..text.len(), |f| {
        f.over.tracking = Some(100.0);
        f.over.kerning = Some(Kerning::Manual(-100.0));
    });
    let _ = crate::shape::take_join_lookup_steps();
    let _ = compose_story(&d_cancel, sid_cancel, &ComposeOptions::default());
    assert_eq!(crate::shape::take_join_lookup_steps(), 0);
}

#[test]
fn tracked_paragraph_join_lookups_scale_subquadratically() {
    let steps_for = |words: usize| -> usize {
        let text = "word ".repeat(words);
        let (mut d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 600.0, 400.0), ParaAttrs::default());
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
            f.over.tracking = Some(50.0);
        });
        let _ = crate::shape::take_join_lookup_steps();
        let _ = compose_story(&d, sid, &ComposeOptions::default());
        crate::shape::take_join_lookup_steps()
    };
    let steps_n = steps_for(16);
    let steps_8n = steps_for(128);
    assert!(steps_n > 0, "tracked paragraph should perform join lookups");
    assert!(steps_8n < steps_n * 20, "join lookups grew too fast from n to 8n: {steps_n} -> {steps_8n}");
}

#[test]
fn arabic_joining_context_crosses_character_style_boundaries() {
    let text = "ببب";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 600.0, 200.0), ParaAttrs::default());
    d.settings.glyph_fallback = true;
    let plain = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.clone();
    if plain.iter().any(|g| g.gid == 0) {
        return;
    }
    d.story_mut(sid).unwrap().format_chars(2..4, |f| f.over.fill = Some("Paper".into()));
    let split = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.clone();
    assert_eq!(plain.iter().map(|g| (g.byte, g.gid)).collect::<Vec<_>>(), split.iter().map(|g| (g.byte, g.gid)).collect::<Vec<_>>());
}

#[test]
fn arabic_character_kashida_switch_prevents_insertion() {
    let text = "بسم الله الرحمن الرحيم الحمد لله رب العالمين";
    let (mut d, sid, _) = doc_with(
        text,
        Rect::new(0.0, 0.0, 160.0, 300.0),
        ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::RightJustified), ..Default::default() },
    );
    d.settings.glyph_fallback = true;
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.allow_kashidas = Some(false));
    let off = compose_story(&d, sid, &ComposeOptions::default());
    assert!(all_lines(&off).iter().all(|l| l.glyphs.iter().all(|g| g.len > 0 || g.face.glyph_for('\u{0640}') != g.gid)));
}

#[test]
fn arabic_indic_digit_conversion_retains_original_utf8_ranges() {
    let text = "١٢٣";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 200.0, 100.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.digits = Some(designcraft_doc::Digits::Arabic));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let gs = &cs.frames[0].lines[0].glyphs;
    assert_eq!(gs.iter().map(|g| (g.byte, g.len)).collect::<Vec<_>>(), [(0, 2), (2, 2), (4, 2)]);
    for (g, c) in gs.iter().zip("123".chars()) {
        assert_eq!(g.gid, g.face.glyph_for(c));
    }
}

#[test]
fn arabic_contextual_digits_follow_strong_text_across_style_changes() {
    let text = "ب 12 A 34";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
    d.settings.glyph_fallback = true;
    let arabic_digits = text.find('1').unwrap();
    d.story_mut(sid).unwrap().format_chars(arabic_digits..arabic_digits + 2, |f| f.over.fill = Some("Paper".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let gs = &cs.frames[0].lines[0].glyphs;
    let g = gs.iter().find(|g| g.byte == arabic_digits).unwrap();
    assert_eq!(g.gid, g.face.glyph_for('١'));
    let g = gs.iter().find(|g| g.byte == text.find('3').unwrap()).unwrap();
    assert_eq!(g.gid, g.face.glyph_for('3'));
}

#[test]
fn arabic_story_direction_flows_right_column_first() {
    let text = format!("first{}second", designcraft_doc::story::COLUMN_BREAK);
    let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, 200.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().direction = designcraft_doc::TextDirection::RightToLeft;
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert_eq!(lines.len(), 2);
    assert!(lines[0].x0 > lines[1].x0);
    assert!(cs.frames[0].columns[0].x0 > cs.frames[0].columns[1].x0);
}

#[test]
fn arabic_rtl_table_keeps_logical_indices_and_merged_cell_hit_testing() {
    let mut t = designcraft_doc::Table::new(987, 2, 3, 0, 0, 240.0);
    t.options.direction = designcraft_doc::TextDirection::RightToLeft;
    t.cell_mut(0, 0).unwrap().text = designcraft_doc::Story::with_text(StoryId(0), "Right", ParaFormat::default());
    t.cell_mut(0, 2).unwrap().text = designcraft_doc::Story::with_text(StoryId(0), "Left", ParaFormat::default());
    t.merge(designcraft_doc::CellRange::new(1, 0, 1, 1)).unwrap();
    let (d, sid, _) = table_doc(Rect::new(0.0, 0.0, 400.0, 400.0), t);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let (_, _, right) = table::find_cell(&cs, 987, 0, 0).unwrap();
    let (_, _, left) = table::find_cell(&cs, 987, 0, 2).unwrap();
    assert!(right.rect.x0 > left.rect.x0);
    let (_, _, merged) = table::find_cell(&cs, 987, 1, 0).unwrap();
    assert!((merged.rect.width() - 160.0).abs() < 1e-6);
    assert_eq!(table::hit_cell(&cs, 0, right.rect.center()).map(|(_, r, c, _)| (r, c)), Some((0, 0)));
}

#[test]
fn arabic_kashida_moves_marks_with_their_cluster_and_respects_nonjoiners() {
    let text = "بُسْمِ بُسْمِ";
    let (mut d, sid, _) = doc_with(
        text,
        Rect::new(0.0, 0.0, 180.0, 100.0),
        ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::FullyJustified), ..Default::default() },
    );
    d.settings.glyph_fallback = true;
    let with = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.clone();
    if with.iter().any(|g| g.gid == 0) {
        return;
    }
    assert!(with.iter().any(|g| g.len == 0 && g.gid == g.face.glyph_for('\u{0640}')));
    d.story_mut(sid).unwrap().paras[0].para.kashidas = Some(false);
    let without = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.clone();
    for (a, b) in with.iter().zip(&without) {
        assert_eq!((a.gid, a.byte), (b.gid, b.byte));
        let first_a = with.iter().find(|g| g.byte == a.byte).unwrap();
        let first_b = without.iter().find(|g| g.byte == b.byte).unwrap();
        assert!(((a.x - first_a.x) - (b.x - first_b.x)).abs() < 1e-6, "marks detached from their cluster");
    }
    let text = "ب\u{200C}ب ب\u{200C}ب";
    let (mut d, sid, _) = doc_with(
        text,
        Rect::new(0.0, 0.0, 180.0, 100.0),
        ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::FullyJustified), ..Default::default() },
    );
    d.settings.glyph_fallback = true;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(cs.frames[0].lines[0].glyphs.iter().all(|g| g.gid != g.face.glyph_for('\u{0640}') || g.len > 0));
}

#[test]
fn rtl_fully_justified_last_line_without_tab_ends_at_the_right_edge() {
    let right_edge = |direction| {
        let pa = ParaAttrs { direction: Some(direction), align: Some(Align::FullyJustified), ..Default::default() };
        let (d, sid, _) = doc_with("Name", Rect::new(0.0, 0.0, 200.0, 100.0), pa);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let g = cs.frames[0].lines[0].glyphs.iter().filter(|g| g.visible && g.adv > 0.0).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap().clone();
        g.x + g.adv
    };
    let rtl = right_edge(designcraft_doc::TextDirection::RightToLeft);
    let ltr = right_edge(designcraft_doc::TextDirection::LeftToRight);
    assert!((rtl - 200.0).abs() < 2.0, "an RTL last line without a tab ends at the right edge, got {rtl}");
    assert!(ltr < rtl - 100.0, "an LTR last line starts at the left edge: ltr={ltr} rtl={rtl}");
}

#[test]
fn rtl_fully_justified_with_non_left_tab_keeps_tab_stop_fixed() {
    let pa = ParaAttrs {
        direction: Some(designcraft_doc::TextDirection::RightToLeft),
        align: Some(Align::FullyJustified),
        tabs: Some(vec![designcraft_doc::TabStop { position: 100.0, align: TabAlign::Right, leader: String::new(), align_on: String::new() }]),
        ..Default::default()
    };
    let (d, sid, _) = doc_with("Name\t42", Rect::new(0.0, 0.0, 200.0, 100.0), pa);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let last_g = l.glyphs.iter().filter(|g| g.visible && g.adv > 0.0).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
    let right_edge = last_g.x + last_g.adv;
    assert!((right_edge - 100.0).abs() < 2.0, "right tab stop should remain near 100.0, got right_edge={right_edge}");
}

#[test]
fn rtl_fully_justified_with_left_tab_keeps_tab_stop_fixed() {
    let pa = ParaAttrs {
        direction: Some(designcraft_doc::TextDirection::RightToLeft),
        align: Some(Align::FullyJustified),
        tabs: Some(vec![designcraft_doc::TabStop { position: 100.0, align: TabAlign::Left, leader: String::new(), align_on: String::new() }]),
        ..Default::default()
    };
    let (d, sid, _) = doc_with("Name\t42", Rect::new(0.0, 0.0, 200.0, 100.0), pa);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let after_tab: Vec<_> = l.glyphs.iter().filter(|g| g.visible && g.adv > 0.0 && g.x >= 95.0).collect();
    assert!(!after_tab.is_empty(), "expected glyphs after left tab near 100.0, got {:?}", l.glyphs.iter().map(|g| g.x).collect::<Vec<_>>());
    let tab_x = after_tab.iter().map(|g| g.x).reduce(f64::min).unwrap();
    assert!((tab_x - 100.0).abs() < 2.0, "left tab stop should remain near 100.0, got tab_x={tab_x}");
}

#[test]
fn arabic_explicit_isolated_forms_disable_contextual_joining() {
    let text = "بب";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 180.0, 100.0), ParaAttrs::default());
    d.settings.glyph_fallback = true;
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.positional_form = Some("Isolated".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let gs = &cs.frames[0].lines[0].glyphs;
    for g in gs {
        assert_eq!(g.gid, g.face.glyph_for('ب'));
    }
}

#[test]
fn arabic_character_overrides_mirror_brackets_using_final_levels() {
    use designcraft_doc::arabic::CharacterDirection as D;
    for (text, direction, mirrored) in [("(123)", D::RightToLeft, true), ("(ب)", D::LeftToRight, false)] {
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.character_direction = Some(direction));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let gs = &cs.frames[0].lines[0].glyphs;
        for (byte, ch) in [(0, '('), (text.len() - 1, ')')] {
            let g = gs.iter().find(|g| g.byte == byte).unwrap();
            let expected = if mirrored { unicode_bidi_mirroring::get_mirrored(ch).unwrap() } else { ch };
            assert_eq!(g.gid, g.face.glyph_for(expected), "{text:?} {direction:?} byte {byte}");
        }
    }
}

#[test]
fn language_picks_localized_forms_through_the_word_cache() {
    // Source Serif 4 has a Turkish `locl` form of `i`; the same words in English and Turkish
    // (both shaped word by word through the cache) keep their own forms.
    let text = "in in in in";
    let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 500.0, 200.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(6..text.len(), |f| f.over.language = Some("Turkish".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let gid_at = |byte: usize| all_lines(&cs).iter().flat_map(|l| l.glyphs.iter()).find(|g| g.byte == byte).map(|g| g.gid).unwrap();
    assert_eq!(gid_at(0), gid_at(3), "English i");
    assert_eq!(gid_at(6), gid_at(9), "Turkish i");
    assert_ne!(gid_at(0), gid_at(6), "Turkish i takes its localized form");
    // A single word is shaped directly, in its language too.
    let (mut d, sid, _) = doc_with("i", Rect::new(36.0, 36.0, 500.0, 200.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..1, |f| f.over.language = Some("Turkish".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(all_lines(&cs)[0].glyphs[0].gid, gid_at(6), "Turkish i, shaped on its own");
}

#[test]
fn chinese_and_japanese_take_their_localized_forms() {
    // Noto Sans CJK SC (craft-fonts) draws 直 differently for Japanese (`locl`).
    let Some(noto) = designcraft_fonts::CRAFT_FONTS.iter().find(|f| f.family == "Noto Sans CJK SC") else { return };
    FontDb::global().add_font(noto.bytes.to_vec());
    let gid = |language: &str| {
        let (mut d, sid, _) = doc_with("直", Rect::new(36.0, 36.0, 300.0, 100.0), ParaAttrs::default());
        d.story_mut(sid).unwrap().format_chars(0.."直".len(), |f| {
            f.over.font_family = Some(noto.family.into());
            f.over.language = Some(language.into());
        });
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let g = &all_lines(&cs)[0].glyphs[0];
        assert_eq!(g.face.family, noto.family);
        g.gid
    };
    let chinese = gid("Chinese: Simplified");
    assert_eq!(chinese, FontDb::global().face(noto.family, noto.style).glyph_for('直'));
    assert_ne!(gid("Japanese"), chinese, "Japanese 直");
}

#[test]
fn cjk_fallback_follows_the_language() {
    use designcraft_fonts::testing::font_with;
    // Stand-ins for Hiragino Mincho ProN (the Japanese chain's first system font) and Songti SC
    // (first in the Simplified Chinese chain); the real ones when installed.
    let db = designcraft_fonts::FontDb::global();
    db.add_font(font_with("Hiragino Mincho ProN", &['直']).unwrap());
    db.add_font(font_with("Songti SC", &['直']).unwrap());
    // (face of the Latin letter, face of the ideograph)
    let faces_of = |language: &str| {
        let (mut d, sid, _) = doc_with("a直", Rect::new(36.0, 36.0, 300.0, 100.0), ParaAttrs::default());
        d.settings.glyph_fallback = true;
        d.story_mut(sid).unwrap().format_chars(0..4, |f| f.over.language = Some(language.into()));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let face_at = |byte: usize| all_lines(&cs).iter().flat_map(|l| l.glyphs.iter()).find(|g| g.byte == byte).map(|g| g.face).unwrap();
        (face_at(0), face_at(1))
    };
    assert_eq!(faces_of("Chinese: Simplified").1.family, "Songti SC");
    // Japanese: the craft-fonts faces lead the chain (Mincho first), then the system fonts.
    let japanese = designcraft_fonts::japanese_document_fonts().first().map_or("Hiragino Mincho ProN", |f| f.family);
    assert_eq!(faces_of("Japanese").1.family, japanese);
    // Without a CJK language, the language-blind search.
    let (primary, han) = faces_of("English: USA");
    assert_eq!(Some(han.family.clone()), db.fallback_for('直', primary.id(), None).map(|f| f.family.clone()));
}

#[test]
fn malayalam_falls_back_to_a_font_that_forms_its_conjuncts() {
    // Run against the installed fonts: on macOS the first file mapping Malayalam is Arial
    // Unicode MS, which leaves ക്ഷ as three glyphs.
    let db = designcraft_fonts::FontDb::global();
    if !["Malayalam Sangam MN", "Malayalam MN", "Nirmala UI", "Noto Sans Malayalam"].iter().any(|f| db.has_family(f)) {
        return;
    }
    let text = "ക്ഷ";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
    d.settings.glyph_fallback = true;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let glyphs: Vec<_> = all_lines(&cs).iter().flat_map(|l| l.glyphs.iter()).map(|g| (g.face.family.clone(), g.gid)).collect();
    assert_eq!(glyphs.len(), 1, "one conjunct: {glyphs:?}");
    assert_ne!(glyphs[0].1, 0);
}

#[test]
fn missing_glyphs_are_the_fonts_box_unless_fallback_is_on() {
    use designcraft_fonts::testing::font_with;
    // Some font draws 語 when fallback fonts are allowed (a system CJK font, or this stand-in).
    designcraft_fonts::FontDb::global().add_font(font_with("DC Test Missing Glyph Helper", &['語']).unwrap());
    let text = "a語";
    let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 300.0, 100.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.language = Some("Japanese".into()));
    let glyph_at = |d: &Document, byte: usize| {
        let cs = compose_story(d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().flat_map(|l| l.glyphs.iter()).find(|g| g.byte == byte).map(|g| (g.face, g.gid, g.adv)).unwrap()
    };
    assert!(!d.settings.glyph_fallback, "new documents draw missing glyphs as InDesign does");
    let (face, gid, adv) = glyph_at(&d, 1);
    assert_eq!((face.family.as_str(), gid), (designcraft_fonts::DEFAULT_FAMILY, 0), "Source Serif 4's .notdef");
    assert!((adv - face.advance(0) * 12.0 / face.upem).abs() < 1e-6, "its advance: {adv}");
    d.settings.glyph_fallback = true;
    let (face, gid, _) = glyph_at(&d, 1);
    assert_ne!(face.family, designcraft_fonts::DEFAULT_FAMILY);
    assert_ne!(gid, 0, "a fallback font draws it");
}

/// A missing font's substitute draws what it lacks from fallback fonts whatever the setting, also
/// in text shaped as one piece across a colour change.
#[test]
fn a_missing_fonts_substitute_takes_fallback_fonts() {
    use designcraft_fonts::testing::font_with;
    designcraft_fonts::FontDb::global().add_font(font_with("DC Test Missing Glyph Helper", &['語']).unwrap());
    let text = "a語b語";
    let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 300.0, 100.0), ParaAttrs::default());
    {
        let s = d.story_mut(sid).unwrap();
        s.format_chars(0..text.len(), |f| {
            f.over.language = Some("Japanese".into());
            f.over.font_family = Some("DC Test No Such Family".into());
        });
        s.format_chars("a語".len()..text.len(), |f| f.over.fill = Some("Red".into()));
    }
    assert!(!d.settings.glyph_fallback);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let glyphs: Vec<&PlacedGlyph> = all_lines(&cs).into_iter().flat_map(|l| l.glyphs.iter()).filter(|g| text[g.byte..].starts_with('語')).collect();
    assert_eq!(glyphs.len(), 2);
    for g in glyphs {
        assert_ne!(g.face.family, designcraft_fonts::DEFAULT_FAMILY, "byte {}", g.byte);
        assert_ne!(g.gid, 0, "byte {}: a fallback font draws it", g.byte);
    }
}

#[test]
fn a_mark_starting_a_run_is_shaped_with_its_base() {
    use designcraft_fonts::testing::font_with;
    const HEBREW: &str = "DC Test Hebrew Points";
    designcraft_fonts::FontDb::global().add_font(font_with(HEBREW, &['ש', '\u{5C2}', 'ל']).unwrap());
    // Shin, then sin dot and lamed in a run that only turns ligatures off.
    let text = "ש\u{5C2}ל";
    let mark = "ש".len();
    let glyphs = |family: &str, mark_family: Option<&str>| {
        let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 300.0, 100.0), ParaAttrs::default());
        let story = d.story_mut(sid).unwrap();
        story.format_chars(0..text.len(), |f| f.over.font_family = Some(family.into()));
        story.format_chars(mark..text.len(), |f| {
            f.over.ligatures = Some(false);
            if let Some(m) = mark_family {
                f.over.font_family = Some(m.into());
            }
        });
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().flat_map(|l| l.glyphs.iter()).map(|g| (g.face, g.gid, g.byte)).collect::<Vec<_>>()
    };
    // A missing font: its substitute lacks both, so the letter comes from a fallback font, and the
    // mark from the same font, in its letter's cluster.
    // Which fallback font that is depends on the fonts loaded so far (other tests load system
    // fonts): one that has the pointed letter as a glyph of its own draws the two as one.
    let g = glyphs("DC Test No Such Family", None);
    let base = g[0];
    assert_ne!(base.1, 0, "{g:?}");
    let lamed = mark + '\u{5C2}'.len_utf8();
    for part in g.iter().filter(|x| x.2 < lamed) {
        assert_eq!((part.0.family.as_str(), part.2), (base.0.family.as_str(), 0), "the sin dot goes with its shin: {g:?}");
        assert_ne!(part.1, 0, "{g:?}");
    }
    // The run's own font lacks the mark: its box, whatever font the letter before it has.
    let g = glyphs(HEBREW, Some(designcraft_fonts::DEFAULT_FAMILY));
    let dot = g.iter().find(|x| x.2 == mark).unwrap();
    assert_eq!((dot.0.family.as_str(), dot.1), (designcraft_fonts::DEFAULT_FAMILY, 0), "{g:?}");
}

#[test]
fn kenten_missing_from_the_font_are_its_box_unless_fallback_is_on() {
    use designcraft_fonts::testing::font_with;
    // Some font draws the sesame dot when fallback fonts are allowed (a system font, or this one).
    designcraft_fonts::FontDb::global().add_font(font_with("DC Test Kenten Helper", &['\u{FE45}']).unwrap());
    let (mut d, sid, _) = doc_with("ab", Rect::new(36.0, 36.0, 300.0, 100.0), ParaAttrs::default());
    let plain = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.len();
    d.story_mut(sid).unwrap().format_chars(0..2, |f| f.over.kenten = Some(true));
    let marks = |d: &Document| {
        let cs = compose_story(d, sid, &ComposeOptions::default());
        cs.frames[0].lines[0].glyphs[plain..].iter().map(|g| (g.face.family.clone(), g.gid)).collect::<Vec<_>>()
    };
    let missing = marks(&d);
    assert_eq!(missing.len(), 2);
    assert!(missing.iter().all(|(family, gid)| family == designcraft_fonts::DEFAULT_FAMILY && *gid == 0), "{missing:?}");
    d.settings.glyph_fallback = true;
    let drawn = marks(&d);
    assert_eq!(drawn.len(), 2);
    assert!(drawn.iter().all(|(family, gid)| family != designcraft_fonts::DEFAULT_FAMILY && *gid != 0), "{drawn:?}");
}

#[test]
fn each_document_shapes_words_in_its_own_fonts() {
    use designcraft_fonts::testing::font_with_glyph;
    const FAMILY: &str = "DocFont Word Cache";
    // Two documents' fonts of one name: the same words, drawn as `X` in one and `O` in the other.
    let root = std::env::temp_dir().join(format!("dc-compose-docfonts-{}", std::process::id()));
    let mut scopes = Vec::new();
    for (name, glyph) in [("x", 'X'), ("o", 'O')] {
        let folder = root.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("word.ttf"), font_with_glyph(FAMILY, &['a', 'b', ' '], glyph).unwrap()).unwrap();
        scopes.push((designcraft_fonts::FontDb::global().load_document_fonts(&folder, &|_| Ok(())).scope, glyph));
    }
    let text = "ab ab ab ab";
    let mut faces = Vec::new();
    for (scope, glyph) in scopes {
        let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 300.0, 100.0), ParaAttrs::default());
        d.font_scope = scope;
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(FAMILY.into()));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let glyphs: Vec<&PlacedGlyph> =
            all_lines(&cs).into_iter().flat_map(|l| l.glyphs.iter()).filter(|g| text[g.byte..].starts_with('a')).collect();
        assert_eq!(glyphs.len(), 4);
        let face = glyphs[0].face;
        let drawn = designcraft_fonts::FontDb::global().face(designcraft_fonts::FALLBACK_FAMILY, "Regular").glyph_for(glyph);
        assert!(glyphs.iter().all(|g| g.face == face && g.gid == drawn), "scope {scope}: {glyph}");
        faces.push(face);
    }
    assert!(faces[0] != faces[1] && faces.iter().all(|f| f.family == FAMILY));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn composite_fonts_draw_from_the_documents_fonts() {
    use designcraft_doc::cjk::{CompositeFont, CompositeFontEntry};
    use designcraft_fonts::testing::font_with_glyph;
    const FAMILY: &str = "DocFont Composite Member";
    // A composite font whose digits come from a font only the document has.
    let folder = std::env::temp_dir().join(format!("dc-compose-composite-docfont-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("digits.ttf"), font_with_glyph(FAMILY, &['1'], 'X').unwrap()).unwrap();
    let scope = FontDb::global().load_document_fonts(&folder, &|_| Ok(())).scope;
    let (mut d, sid, _) = doc_with("A1B", Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
    d.font_scope = scope;
    std::sync::Arc::make_mut(&mut d.styles).composite_fonts.push(CompositeFont {
        name: "Mixed".into(),
        entries: vec![
            CompositeFontEntry { family: designcraft_fonts::DEFAULT_FAMILY.into(), ..Default::default() },
            CompositeFontEntry { characters: "0123456789".into(), family: FAMILY.into(), ..Default::default() },
        ],
    });
    d.story_mut(sid).unwrap().format_chars(0..3, |f| f.over.font_family = Some("CompositeFont/Mixed".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let digit = cs.frames[0].lines[0].glyphs.iter().find(|g| g.byte == 1).unwrap();
    assert_eq!(digit.face.family, FAMILY);
    assert_ne!(digit.gid, 0);
    assert!(!cs.styles.iter().any(|s| s.missing_font), "the document's font isn't missing");
    let _ = std::fs::remove_dir_all(&folder);
}

const KO_WORDS: &str = "한국어 문장은 띄어쓰기 단위로 줄을 바꿉니다 한국어 문장은 띄어쓰기 단위로 줄을 바꿉니다";
const KO_HANJA: &str = "大韓民國 憲法은 國民의 權利를 保障한다 大韓民國 憲法은 國民의 權利를 保障한다";
const KO_PUNCT: &str = "가나다라마。바사아자차」카타파하가、나다라마바。사아자차카」타파하가나、다라마바사。아자차카타」파하가나다、";
/// Syllables for words wider than the frame.
const KO_LONG: &str = "가나다라마바사아자차카타파하」";

/// A Korean paragraph in a narrow frame (70 pt), set in a stand-in font covering the samples.
fn korean_doc(text: &str, language: &str, para: ParaAttrs) -> (Document, StoryId) {
    let chars: Vec<char> = [KO_WORDS, KO_HANJA, KO_PUNCT, KO_LONG].concat().chars().collect();
    let font = designcraft_fonts::testing::font_with("DC Test Korean", &chars).unwrap();
    designcraft_fonts::FontDb::global().add_font(font);
    let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 106.0, 400.0), para);
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
        f.over.font_family = Some("DC Test Korean".into());
        f.over.language = Some(language.into());
    });
    (d, sid)
}

/// The lines (after the first) that start inside a space-separated word.
fn lines_starting_mid_word(d: &Document, sid: StoryId, text: &str) -> Vec<String> {
    let cs = compose_story(d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!(lines.len() > 2, "wraps: {} lines", lines.len());
    lines.iter().skip(1).filter(|l| !text[..l.range.start].ends_with(' ')).map(|l| text[l.range.clone()].to_string()).collect()
}

#[test]
fn korean_breaks_at_spaces() {
    for composer in [designcraft_doc::Composer::Paragraph, designcraft_doc::Composer::SingleLine] {
        for align in [Align::Left, Align::LeftJustified] {
            let para = ParaAttrs { composer: Some(composer), align: Some(align), ..Default::default() };
            // By script: Hangul is set word by word whatever the language.
            for language in ["Korean", "English: USA"] {
                let (d, sid) = korean_doc(KO_WORDS, language, para.clone());
                let mid = lines_starting_mid_word(&d, sid, KO_WORDS);
                assert!(mid.is_empty(), "{composer:?} {align:?} {language}: {mid:?}");
            }
        }
    }
}

#[test]
fn korean_breaks_at_spaces_under_a_kinsoku_set() {
    let set = designcraft_doc::cjk::Kinsoku::named("KoreanKinsoku");
    assert!(set.is_some());
    for composer in [designcraft_doc::Composer::Paragraph, designcraft_doc::Composer::SingleLine] {
        let para = ParaAttrs { composer: Some(composer), kinsoku: Some(set.clone()), ..Default::default() };
        let (d, sid) = korean_doc(KO_WORDS, "Korean", para.clone());
        let mid = lines_starting_mid_word(&d, sid, KO_WORDS);
        assert!(mid.is_empty(), "{composer:?}: {mid:?}");
        let (d, sid) = korean_doc(KO_WORDS, "Korean", ParaAttrs { korean_char_breaks: Some(true), ..para });
        assert!(!lines_starting_mid_word(&d, sid, KO_WORDS).is_empty(), "{composer:?}: breaks between syllables on request");
    }
}

#[test]
fn korean_character_breaks_on_request() {
    let para = ParaAttrs { korean_char_breaks: Some(true), composer: Some(designcraft_doc::Composer::SingleLine), ..Default::default() };
    let (d, sid) = korean_doc(KO_WORDS, "Korean", para);
    assert!(!lines_starting_mid_word(&d, sid, KO_WORDS).is_empty(), "breaks between syllables");
}

#[test]
fn korean_by_its_locale_code_breaks_at_spaces() {
    let para = ParaAttrs { composer: Some(designcraft_doc::Composer::SingleLine), ..Default::default() };
    let (d, sid) = korean_doc(KO_HANJA, "ko_KR", para);
    let mid = lines_starting_mid_word(&d, sid, KO_HANJA);
    assert!(mid.is_empty(), "{mid:?}");
}

#[test]
fn hanja_in_korean_text_breaks_at_spaces() {
    let para = ParaAttrs { composer: Some(designcraft_doc::Composer::SingleLine), ..Default::default() };
    let (d, sid) = korean_doc(KO_HANJA, "Korean", para.clone());
    let mid = lines_starting_mid_word(&d, sid, KO_HANJA);
    assert!(mid.is_empty(), "{mid:?}");
    // Han in Japanese text breaks between characters.
    let (d, sid) = korean_doc(KO_HANJA, "Japanese", para);
    assert!(!lines_starting_mid_word(&d, sid, KO_HANJA).is_empty());
}

#[test]
fn korean_lines_keep_kinsoku() {
    // Words of 9 to 14 syllables and a closing bracket: in one of them the bracket is what
    // overflows the frame.
    let syllables: Vec<char> = KO_LONG.chars().collect();
    let long = (9..=14).map(|n| format!("{}」 가나", syllables[..n].iter().collect::<String>()));
    for text in std::iter::once(KO_PUNCT.to_string()).chain(long) {
        let text = text.as_str();
        for char_breaks in [false, true] {
            for composer in [designcraft_doc::Composer::Paragraph, designcraft_doc::Composer::SingleLine] {
                let para = ParaAttrs { korean_char_breaks: Some(char_breaks), composer: Some(composer), ..Default::default() };
                let (d, sid) = korean_doc(text, "Korean", para);
                let cs = compose_story(&d, sid, &ComposeOptions::default());
                let lines = all_lines(&cs);
                assert!(lines.len() > 1, "wraps");
                let texts: Vec<&str> = lines.iter().map(|l| &text[l.range.clone()]).collect();
                assert!(texts.iter().all(|t| !t.starts_with(['、', '。', '」'])), "kinsoku ({char_breaks}, {composer:?}): {texts:?}");
            }
        }
    }
}

/// A synthetic font for vertical text: Source Sans 3 glyphs (CJK characters drawn as Latin ones)
/// with vertical metrics, every glyph one em down the line and 120 units below its vertical
/// origin, except ヸ (drawn as O): 1.024 em. No vertical forms. Added to the global database once.
fn vertical_test_font() -> &'static str {
    use designcraft_fonts::testing::{font_mapping, with_vmtx};
    const FAMILY: &str = "DC Test Vertical";
    static ADDED: std::sync::Once = std::sync::Once::new();
    ADDED.call_once(|| {
        let glyphs = [('一', 'X'), ('二', 'X'), ('日', 'X'), ('本', 'X'), ('ま', 'o'), ('ヸ', 'O'), ('、', ','), ('A', 'A'), ('b', 'b')];
        let base = font_mapping(FAMILY, &glyphs).unwrap();
        let scratch = designcraft_fonts::FontDb::with_font_dirs(vec![]);
        scratch.add_font(base.clone());
        let wi = u16::try_from(scratch.face(FAMILY, "Regular").glyph_for('ヸ')).unwrap();
        designcraft_fonts::FontDb::global().add_font(with_vmtx(&base, (1000, 120), &[(wi, 1024, 100)]).unwrap());
    });
    FAMILY
}

/// Shippori Mincho (vertical forms, `vpal`) when built with craft-fonts; else `None`, with a note.
fn shippori() -> Option<&'static str> {
    if !designcraft_fonts::japanese_fonts().any(|f| f.family == "Shippori Mincho") {
        eprintln!("skipped Shippori Mincho: built without craft-fonts (set CRAFT_FONTS_DIR to a checkout)");
        return None;
    }
    Some("Shippori Mincho")
}

/// The fonts vertical layout is checked in: the synthetic one, and Shippori Mincho with craft-fonts.
fn vertical_families() -> Vec<&'static str> {
    std::iter::once(vertical_test_font()).chain(shippori()).collect()
}

/// A vertical frame (no inset) with `text` in `family` at 20 pt (and `over`), and its first line
/// with the frame's first column.
fn vertical_line(family: &str, text: &str, over: impl Fn(&mut designcraft_doc::CharFormat)) -> (Line, Rect) {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (fid, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 200.0, 500.0), lid, text, ParaFormat::default()).unwrap();
    if let Some(tf) = d.item_mut(fid).and_then(|i| i.text_frame_mut()) {
        tf.options.inset = [0.0; 4];
    }
    d.story_mut(sid).unwrap().vertical = true;
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
        f.over.font_family = Some(family.into());
        f.over.size = Some(20.0);
        over(f);
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let ft = &cs.frames[0];
    assert!(ft.vertical);
    let line = ft.lines[0].clone();
    assert!(line.glyphs.iter().all(|g| g.face.family == family), "{family}: {:?}", line.glyphs.iter().map(|g| &g.face.family).collect::<Vec<_>>());
    (line, ft.columns[0])
}

/// Text-space bounds of a glyph's ink as drawn in a vertical frame.
fn vertical_ink(g: &PlacedGlyph, baseline: f64) -> Rect {
    use designcraft_geom::{Affine, Shape};
    let ink = designcraft_fonts::FontDb::global().outline(&g.face, g.gid).bounding_box();
    let mut a = Affine::translate((g.x, baseline + g.y)) * Affine::scale_non_uniform(g.sx, g.sy);
    if let Some(turn) = g.vertical_xf(baseline) {
        a = turn * a;
    }
    a.transform_rect_bbox(ink)
}

/// The em box in text space: along the line from x (page down), across from its top (text -y,
/// page right) to its bottom → (right, left, centre).
fn em_across(l: &Line, g: &PlacedGlyph) -> (f64, f64, f64) {
    let (top, bottom) = g.face.em_box();
    let right = l.baseline + g.y - top * g.sy;
    let left = l.baseline + g.y - bottom * g.sy;
    (right, left, (right + left) / 2.0)
}

#[test]
fn upright_glyphs_hang_on_the_line_centre() {
    for family in vertical_families() {
        let (l, _) = vertical_line(family, "一", |_| {});
        let ichi = &l.glyphs[0];
        assert!(ichi.upright, "{family}");
        // An ideograph is centred across the line and inside its em along it.
        let (_, _, centre) = em_across(&l, ichi);
        let ink = vertical_ink(ichi, l.baseline);
        assert!(((ink.y0 + ink.y1) / 2.0 - centre).abs() < 0.05 * 20.0, "{family}: {ink:?} {centre}");
        assert!(ink.x0 > ichi.x && ink.x1 < ichi.x + ichi.adv, "{family}: {ink:?}");
    }
    // The synthetic glyph's top is its top side bearing (120 units) below its vertical origin.
    let (l, _) = vertical_line(vertical_test_font(), "一", |_| {});
    let ink = vertical_ink(&l.glyphs[0], l.baseline);
    assert!((ink.x0 - l.glyphs[0].x - 2.4).abs() < 1e-6, "{ink:?} {}", l.glyphs[0].x);
}

#[test]
fn upright_punctuation_takes_its_vertical_form_and_place() {
    // A font with vertical forms: Shippori Mincho.
    let Some(family) = shippori() else { return };
    let (l, _) = vertical_line(family, "一、", |_| {});
    let comma = &l.glyphs[1];
    assert!(comma.upright);
    assert_ne!(comma.gid, comma.face.glyph_for('、'), "vertical form (vert)");
    let (right, _, centre) = em_across(&l, comma);
    // The comma's ink sits in the upper right quarter of its em box on the page.
    let ink = vertical_ink(comma, l.baseline);
    assert!(ink.x0 >= comma.x - 1e-6 && ink.x1 < comma.x + comma.adv / 2.0, "upper half: {ink:?} {} {}", comma.x, comma.adv);
    assert!(ink.y0 >= right - 1e-6 && ink.y1 < centre, "right half: {ink:?} {right} {centre}");
}

#[test]
fn latin_in_vertical_text_turns_as_a_run() {
    // Shippori Mincho's `vrt2` has turned Latin forms; a turned run must not use them.
    for family in vertical_families() {
        let (l, _) = vertical_line(family, "日本Ab", |_| {});
        let latin: Vec<_> = l.glyphs.iter().filter(|g| g.byte >= "日本".len()).collect();
        let face = latin[0].face;
        assert_eq!(latin.iter().map(|g| g.gid).collect::<Vec<_>>(), [face.glyph_for('A'), face.glyph_for('b')], "{family}");
        assert!(latin.iter().all(|g| !g.upright && g.vertical_xf(l.baseline).is_none()), "{family}");
        assert!((latin[0].adv - face.advance(latin[0].gid) * latin[0].sx).abs() < 1e-9, "{family}: horizontal advance");
    }
}

#[test]
fn upright_glyphs_advance_by_their_vertical_metrics() {
    // ヸ is 1.024 em tall in both fonts.
    for family in vertical_families() {
        let (l, _) = vertical_line(family, "一ヸ一", |_| {});
        let g = &l.glyphs;
        assert_eq!(g[1].face.v_advance(g[1].gid), 1024.0, "{family}");
        assert!((g[1].x - g[0].x - 20.0).abs() < 1e-9, "{family}");
        assert!((g[2].x - g[1].x - 20.48).abs() < 1e-9, "{family}: {} {}", g[1].x, g[2].x);
    }
    let Some(family) = shippori() else { return };
    // Shippori's ヸ is an em wide.
    let (l, _) = vertical_line(family, "ヸ", |_| {});
    assert_eq!(l.glyphs[0].face.advance(l.glyphs[0].gid), 1000.0);
    // Proportional vertical metrics (`vpal`): ま takes 0.974 em.
    let (l, _) = vertical_line(family, "まま", |f| f.over.otf_features = Some(vec!["vpal".into()]));
    assert!((l.glyphs[1].x - l.glyphs[0].x - 19.48).abs() < 1e-9, "{:?}", l.glyphs.iter().map(|g| g.x).collect::<Vec<_>>());
    let (l, _) = vertical_line(family, "まま", |_| {});
    assert!((l.glyphs[1].x - l.glyphs[0].x - 20.0).abs() < 1e-9);
}

#[test]
fn vertical_lines_fit_the_em_box() {
    // First baseline at the ascent: an upright line's ascent is its em box top, so the em box
    // touches the frame's right edge. The synthetic font's em box is Source Sans 3's BASE one
    // (0.83 em, -0.17 em); Shippori Mincho's its OS/2 typo metrics (0.88 em, -0.12 em).
    let expected = [(vertical_test_font(), 16.6, 3.4)].into_iter().chain(shippori().map(|f| (f, 17.6, 2.4)));
    for (family, ascent, descent) in expected {
        let (l, col) = vertical_line(family, "一二", |_| {});
        assert!((l.ascent - ascent).abs() < 1e-9 && (l.descent - descent).abs() < 1e-9, "{family}: {} {}", l.ascent, l.descent);
        assert!((l.baseline - col.y0 - ascent).abs() < 1e-9, "{family}: {} {}", l.baseline, col.y0);
    }
}

/// A drop cap set in one of the document's own fonts measures its side bearing in that font.
#[test]
fn drop_cap_in_a_document_font_aligns_its_left_edge() {
    use designcraft_geom::Shape as _;
    const FAMILY: &str = "DocFont Drop Cap";
    let text = format!("Once {LOREM}");
    let mut chars: Vec<char> = text.chars().collect();
    chars.sort_unstable();
    chars.dedup();
    let folder = std::env::temp_dir().join(format!("dc-compose-dropcap-docfont-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("dropcap.ttf"), designcraft_fonts::testing::font_with_glyph(FAMILY, &chars, 'O').unwrap()).unwrap();
    let scope = designcraft_fonts::FontDb::global().load_document_fonts(&folder, &|_| Ok(())).scope;
    let para = ParaAttrs { left_indent: Some(10.0), ..drop_cap(2, 1) };
    let (mut d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, 1000.0), para);
    d.font_scope = scope;
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(FAMILY.into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let dc = &all_lines(&cs)[0].glyphs[0];
    assert_eq!(dc.face.family, FAMILY);
    let ink_left = dc.x + designcraft_fonts::FontDb::global().outline(dc.face.get(), dc.gid).bounding_box().x0 * dc.sx;
    assert!(ink_left - dc.x > 0.5, "the O has a visible side bearing");
    assert!((ink_left - 10.0).abs() < 1e-6, "ink at {ink_left}");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn embedded_text_frames_compose_and_footnotes_retain_object_sources() {
    use designcraft_doc::{AnchorPosition, AnchoredObject};
    let (mut d, body, _) = doc_with("Body", Rect::new(20.0, 20.0, 400.0, 600.0), ParaAttrs::default());
    let (fid, child) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 80.0, 40.0), d.default_layer(), "Embedded", ParaFormat::default()).unwrap();
    let item = d.item(fid).unwrap().clone();
    d.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|i| i.id != fid);
    let story = d.story_mut(body).unwrap();
    story.insert_note(4, "Note", ParaFormat::default());
    Arc::make_mut(&mut story.notes[0]).text.insert_object(0, AnchoredObject::new(item, AnchorPosition::Inline { y_offset: 0.0 }));
    d.check().unwrap();
    let child_cs = compose_story(&d, child, &ComposeOptions::default());
    assert!(!child_cs.is_overset());
    assert!(!child_cs.frame(fid).unwrap().lines.is_empty());
    let cs = compose_story(&d, body, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let note = &cs.frames[0].notes[0];
    assert_eq!(note.text.story, StoryId(0));
    assert_eq!(note.text.frames[0].objects[0].object.item.id, fid);

    let cache = Cache::new();
    assert!(!cache.get(&d, child, None).is_overset());
    let note = Arc::make_mut(&mut d.story_mut(body).unwrap().notes[0]);
    let anchor = Arc::make_mut(&mut note.text.objects[0]);
    let original_path = anchor.item.path.clone();
    anchor.item.path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 80.0, 1.0));
    assert!(cache.get(&d, child, None).is_overset(), "embedded frame geometry must invalidate cached composition");
    Arc::make_mut(&mut Arc::make_mut(&mut d.story_mut(body).unwrap().notes[0]).text.objects[0]).item.path = original_path;

    // A reference back into the owning story must be rejected before rendering.
    let mut cycle = d.anchored_item(fid).unwrap().clone();
    cycle.id = ItemId(d.alloc());
    cycle.text_frame_mut().unwrap().story = body;
    d.story_mut(body).unwrap().frames.push(cycle.id);
    d.story_mut(child).unwrap().insert_object(0, AnchoredObject::new(cycle, AnchorPosition::Inline { y_offset: 0.0 }));
    assert!(d.check().unwrap_err().to_string().contains("cyclic"));
}

#[test]
fn inline_object_only_line_does_not_reserve_phantom_font_descent() {
    use designcraft_doc::{AnchorPosition, AnchoredObject, Item, Shape};
    let (mut d, sid, _) = doc_with("", Rect::new(0.0, 0.0, 10.0, 15.0), ParaAttrs::default());
    let item = Item::new(ItemId(d.alloc()), d.default_layer(), Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 7.0, 9.0)));
    d.story_mut(sid).unwrap().insert_object(0, AnchoredObject::new(item, AnchorPosition::Inline { y_offset: 5.0 }));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    assert_eq!(cs.frames[0].objects.len(), 1);
    assert_eq!(cs.frames[0].lines[0].descent, 0.0);
    // Genuine geometric overflow must still be reported.
    d.story_mut(sid).unwrap().objects[0] =
        Arc::new(AnchoredObject::new(cs.frames[0].objects[0].object.item.clone(), AnchorPosition::Inline { y_offset: 7.0 }));
    assert!(compose_story(&d, sid, &ComposeOptions::default()).is_overset());
}

/// A story threaded over frames on pages 1 and 2, with a text frame anchored in the text that
/// flows into the second frame: the anchored frame is on page 2, where it is placed, and its page
/// number reads 2 (not the page of the host story's first frame).
#[test]
fn an_anchored_text_frame_in_a_later_frame_is_on_that_frames_page() {
    use designcraft_doc::{AnchorPosition, AnchoredObject, story::FRAME_BREAK};
    let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, ..Default::default() });
    let lid = d.default_layer();
    let text = format!("One{FRAME_BREAK}Two ");
    let (first, host) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 336.0, 436.0), lid, &text, ParaFormat::default()).unwrap();
    let (second, _) = d.add_text_frame(SpreadRef::Doc(1), Rect::new(36.0, 36.0, 336.0, 436.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(first, second).unwrap();
    assert_eq!(d.story(host).unwrap().frames, vec![first, second]);
    // A text frame showing a page number, anchored at the end of the host's text (in its second frame).
    let (fid, sid) = d
        .add_text_frame(
            SpreadRef::Doc(0),
            Rect::new(0.0, 0.0, 150.0, 40.0),
            lid,
            &designcraft_doc::story::PAGE_NUMBER.to_string(),
            ParaFormat::default(),
        )
        .unwrap();
    let item = d.item(fid).unwrap().clone();
    d.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|i| i.id != fid);
    let st = d.story_mut(host).unwrap();
    let n = st.len();
    st.insert_object(n, AnchoredObject::new(item, AnchorPosition::Inline { y_offset: 0.0 }));
    d.check().unwrap();
    let placed = placed::placements(&d, sid, &mut |h| Arc::new(compose_story(&d, h, &ComposeOptions::default())));
    let spec = &frame_specs_placed(&d, sid, &placed)[0];
    assert_eq!((spec.page_name.as_deref(), spec.page), (Some("2"), Some(1)));
    let cs = Cache::new().get(&d, sid, None);
    let g = cs.frames[0].lines[0].glyphs.iter().find(|g| g.visible).unwrap();
    assert_eq!(g.gid, g.face.get().glyph_for('2'), "the page number of page 2");
}

#[test]
fn composite_metrics_and_character_mappings_apply_inside_footnotes() {
    use designcraft_doc::cjk::{CompositeFont, CompositeFontEntry};
    let (mut d, sid, _) = doc_with("Body", Rect::new(0.0, 0.0, 300.0, 300.0), ParaAttrs::default());
    d.styles_mut().composite_fonts.push(CompositeFont {
        name: "Mixed".into(),
        entries: vec![
            CompositeFontEntry { family: "Source Serif 4".into(), ..Default::default() },
            CompositeFontEntry {
                characters: "12".into(),
                family: "Source Sans 3".into(),
                relative_size: 0.8,
                horizontal_scale: 0.9,
                vertical_scale: 1.1,
                baseline_shift: 0.1,
                scale_option: false,
                ..Default::default()
            },
            CompositeFontEntry { characters: "2".into(), family: "Inter".into(), ..Default::default() },
        ],
    });
    let story = d.story_mut(sid).unwrap();
    story.insert_note(4, "A12", ParaFormat::default());
    let note = Arc::make_mut(&mut story.notes[0]);
    note.text.format_chars(0..3, |f| f.over.font_family = Some("CompositeFont/Mixed".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let note = &cs.frames[0].notes[0];
    let glyphs = &note.text.frames[0].lines[0].glyphs;
    let a = glyphs.iter().find(|g| g.byte == 0 && g.len > 0).unwrap();
    let one = glyphs.iter().find(|g| g.byte == 1 && g.len > 0).unwrap();
    let two = glyphs.iter().find(|g| g.byte == 2 && g.len > 0).unwrap();
    assert_eq!(a.face.family, "Source Serif 4");
    assert_eq!(one.face.family, "Source Sans 3");
    assert_eq!(two.face.family, "Inter");
    let style = &note.text.styles[one.style as usize];
    assert!((style.size - 9.6).abs() < 1e-8);
    assert!(!note.text.styles.iter().any(|s| s.missing_font));
}

#[test]
fn generated_note_labels_resolve_composite_components_and_keep_one_anchor() {
    use designcraft_doc::cjk::{CompositeFont, CompositeFontEntry};
    let (mut d, sid, _) = doc_with("Body", Rect::new(0.0, 0.0, 300.0, 300.0), ParaAttrs::default());
    d.styles_mut().composite_fonts.push(CompositeFont {
        name: "Generated Mixed".into(),
        entries: vec![
            CompositeFontEntry { family: "Source Serif 4".into(), ..Default::default() },
            CompositeFontEntry { characters: "[]".into(), family: "Inter".into(), relative_size: 0.8, ..Default::default() },
        ],
    });
    d.footnote_options.affix_in = designcraft_doc::notes::AffixIn::Both;
    d.footnote_options.prefix = "[".into();
    d.footnote_options.suffix = "]".into();
    let story = d.story_mut(sid).unwrap();
    story.insert_note(4, "Note", ParaFormat::default());
    story.format_chars(4..7, |f| f.over.font_family = Some("Generated Mixed".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let glyphs: Vec<_> = cs.frames[0].lines.iter().flat_map(|l| &l.glyphs).filter(|g| g.byte == 4).collect();
    assert_eq!(glyphs.iter().filter(|g| g.len > 0).count(), 1);
    assert_eq!(glyphs.iter().map(|g| g.rendered_char).collect::<String>(), "[1]");
    assert!(glyphs.iter().all(|g| g.gid != 0));
    assert!(glyphs.iter().filter(|g| matches!(g.rendered_char, '[' | ']')).all(|g| g.face.family == "Inter"));
    assert_eq!(glyphs.iter().find(|g| g.rendered_char == '1').unwrap().face.family, "Source Serif 4");
    assert_eq!(cs.frames[0].notes.len(), 1);
}

#[test]
fn generated_note_labels_use_coverage_fallback() {
    let font = designcraft_fonts::testing::font_with("Generated Label Coverage", &['\u{E888}']).unwrap();
    designcraft_fonts::FontDb::global().add_font(font);
    let (mut d, sid, _) = doc_with("Body", Rect::new(0.0, 0.0, 300.0, 300.0), ParaAttrs::default());
    d.footnote_options.affix_in = designcraft_doc::notes::AffixIn::Both;
    d.footnote_options.prefix = "\u{E888}".into();
    d.footnote_options.suffix = "".into();
    d.settings.glyph_fallback = true;
    d.story_mut(sid).unwrap().insert_note(4, "Note", ParaFormat::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let glyph = cs.frames[0].lines.iter().flat_map(|l| &l.glyphs).find(|g| g.rendered_char == '\u{E888}').unwrap();
    assert_ne!(glyph.gid, 0);
    assert_eq!(glyph.face.family, "Generated Label Coverage");
}

#[test]
fn mojikumi_custom_pairs_change_positions_and_breaks_without_font_scaling() {
    use designcraft_doc::cjk::{MojikumiAki, MojikumiTable};
    let (mut d, sid, _) = doc_with(
        "A1A1A1",
        Rect::new(0.0, 0.0, 55.0, 300.0),
        ParaAttrs { hyphenate: Some(false), composer: Some(Composer::SingleLine), ..Default::default() },
    );
    let before = compose_story(&d, sid, &ComposeOptions::default());
    Arc::make_mut(&mut d.styles).mojikumi_tables.push(MojikumiTable {
        name: "Synthetic".into(),
        based_on: "SimpChineseDefault".into(),
        overrides: vec![
            MojikumiAki { target_class: 18, side_class: 25, after: true, minimum: 1.0, desired: 1.0, maximum: 1.0, ..Default::default() },
            MojikumiAki { target_class: 25, side_class: 18, after: true, minimum: 1.0, desired: 1.0, maximum: 1.0, ..Default::default() },
        ],
    });
    d.story_mut(sid).unwrap().paras[0].para.mojikumi = Some("MojikumiTable/Synthetic".into());
    let after = compose_story(&d, sid, &ComposeOptions::default());
    assert!(all_lines(&after).len() > all_lines(&before).len());
    let a = &all_lines(&after)[0].glyphs;
    let b = &all_lines(&before)[0].glyphs;
    assert!((a[1].x - b[1].x - 12.0).abs() < 0.001);
    assert_eq!(a[0].sx, b[0].sx);
    assert!(all_lines(&after).iter().all(|l| l.end_x <= l.x1 + 0.01));
}

#[test]
fn mojikumi_paragraph_indent_adds_to_paragraph_settings_and_rounds_no_glyphs() {
    use designcraft_doc::cjk::{MojikumiAki, MojikumiTable};
    let (mut d, sid, _) = doc_with(
        "ABC",
        Rect::new(0.0, 0.0, 200.0, 100.0),
        ParaAttrs { first_line_indent: Some(7.0), mojikumi: Some("MojikumiTable/Indent".into()), ..Default::default() },
    );
    Arc::make_mut(&mut d.styles).mojikumi_tables.push(MojikumiTable {
        name: "Indent".into(),
        based_on: "SimpChineseDefault".into(),
        overrides: vec![MojikumiAki {
            target_class: 18,
            side_class: 23,
            after: false,
            minimum: 2.0,
            desired: 2.0,
            maximum: 2.0,
            ..Default::default()
        }],
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = all_lines(&cs)[0];
    assert!((line.glyphs[0].x - 31.0).abs() < 0.001, "{}", line.glyphs[0].x);
    assert_eq!(line.glyphs.len(), 3);
}

#[test]
fn mojikumi_justifies_cjk_without_spaces_and_respects_fixed_spacing() {
    use designcraft_doc::cjk::{MojikumiAki, MojikumiTable};
    let (mut d, sid, _) = doc_with(
        "A1A1",
        Rect::new(0.0, 0.0, 100.0, 100.0),
        ParaAttrs { align: Some(Align::FullyJustified), mojikumi: Some("MojikumiTable/Elastic".into()), ..Default::default() },
    );
    Arc::make_mut(&mut d.styles).mojikumi_tables.push(MojikumiTable {
        name: "Elastic".into(),
        based_on: "SimpChineseDefault".into(),
        overrides: vec![MojikumiAki {
            target_class: 18,
            side_class: 25,
            after: true,
            minimum: 0.0,
            desired: 0.0,
            maximum: 5.0,
            priority: 1,
            ..Default::default()
        }],
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!((all_lines(&cs)[0].end_x - 100.0).abs() < 0.001, "{}", all_lines(&cs)[0].end_x);
}

#[test]
fn a_justified_cjk_paragraph_fills_its_lines_from_the_first() {
    // No line holds a whole number of characters, so each full line has to open its characters a
    // little. Rated all alike, such lines left the breaks to chance: a first line of a few
    // characters spread across the measure, then full lines.
    let counts = |align| {
        let (d, sid, _) = doc_with(&"あ".repeat(50), Rect::new(0.0, 0.0, 233.3, 200.0), ParaAttrs { align: Some(align), ..Default::default() });
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().map(|l| l.glyphs.len()).collect::<Vec<_>>()
    };
    let ragged = counts(Align::Left);
    assert!(ragged.len() > 1 && ragged[0] > ragged[ragged.len() - 1], "{ragged:?}");
    assert_eq!(counts(Align::LeftJustified), ragged);
}

#[test]
fn mojikumi_fixed_pairs_are_not_stretched_by_single_word_justification() {
    use designcraft_doc::cjk::{MojikumiAki, MojikumiTable};
    let (mut d, sid, _) = doc_with(
        "A1A1",
        Rect::new(0.0, 0.0, 150.0, 100.0),
        ParaAttrs { align: Some(Align::FullyJustified), mojikumi: Some("MojikumiTable/Fixed".into()), ..Default::default() },
    );
    Arc::make_mut(&mut d.styles).mojikumi_tables.push(MojikumiTable {
        name: "Fixed".into(),
        based_on: "SimpChineseDefault".into(),
        overrides: [(18, 25), (25, 18)]
            .into_iter()
            .map(|(target_class, side_class)| MojikumiAki {
                target_class,
                side_class,
                after: true,
                minimum: 0.25,
                desired: 0.25,
                maximum: 0.25,
                ..Default::default()
            })
            .collect(),
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = all_lines(&cs)[0];
    assert!(line.end_x < 100.0, "Fixed spacing was stretched: {}", line.end_x);
    d.story_mut(sid).unwrap().paras[0].para.align = Some(Align::Left);
    let ragged = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(line.end_x, all_lines(&ragged)[0].end_x);
}

#[test]
fn mojikumi_kinsoku_push_in_and_push_out_select_different_legal_breaks() {
    use designcraft_doc::cjk::{MojikumiAki, MojikumiTable};
    let text = "甲乙丙丁戊己庚辛";
    let (mut d, sid, _) = doc_with(
        text,
        Rect::new(0.0, 0.0, 45.0, 300.0),
        ParaAttrs {
            composer: Some(Composer::SingleLine),
            mojikumi: Some("MojikumiTable/Compress".into()),
            kinsoku_type: Some("KinsokuPushInFirst".into()),
            ..Default::default()
        },
    );
    Arc::make_mut(&mut d.styles).mojikumi_tables.push(MojikumiTable {
        name: "Compress".into(),
        based_on: "SimpChineseDefault".into(),
        overrides: vec![MojikumiAki {
            target_class: 12,
            side_class: 12,
            after: true,
            minimum: 0.0,
            desired: 1.0,
            maximum: 1.0,
            priority: 1,
            ..Default::default()
        }],
    });
    let inside = compose_story(&d, sid, &ComposeOptions::default());
    d.story_mut(sid).unwrap().paras[0].para.kinsoku_type = Some("KinsokuPushOutFirst".into());
    let outside = compose_story(&d, sid, &ComposeOptions::default());
    assert!(all_lines(&inside)[0].range.end > all_lines(&outside)[0].range.end);
    for cs in [&inside, &outside] {
        assert!(all_lines(cs).iter().all(|l| l.end_x <= l.x1 + 0.01));
    }
}

/// Push Out First with the paragraph composer (InDesign 20.4.1, observed with its default
/// mojikumi set in a measure of 10 ems): a line whose punctuation could close up to take the
/// full stop in is ended before it all the same, where Push In First takes the full stop in.
#[test]
fn push_out_first_pushes_out_where_the_line_could_be_squeezed() {
    use designcraft_fonts::testing::font_mapping;
    // Every character an em wide (the em dash's glyph), so the punctuation has its half-em blanks.
    let glyphs: Vec<(char, char)> = "国、。「」".chars().map(|c| (c, '\u{2014}')).collect();
    designcraft_fonts::FontDb::global().add_font(font_mapping("DC Test Kinsoku Em", &glyphs).unwrap());
    let face = designcraft_fonts::FontDb::global().face("DC Test Kinsoku Em", "Regular");
    let em = face.advance(designcraft_fonts::first_glyph(&face, &['国'])) / face.upem * 20.0;
    let first_line = |text: &str, kind: &str, align: Align| {
        let (mut d, sid, _) = doc_with(
            text,
            Rect::new(0.0, 0.0, 10.0 * em, 300.0),
            ParaAttrs { mojikumi: Some("LineEndAllOneHalfEmEnum".into()), kinsoku_type: Some(kind.into()), align: Some(align), ..Default::default() },
        );
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
            f.over.font_family = Some("DC Test Kinsoku Em".into());
            f.over.size = Some(20.0);
        });
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let l = all_lines(&cs)[0];
        (l.glyphs.len(), l.end_x)
    };
    // Brackets, and two commas: either line holds a full em of blanks to close up.
    for text in ["国国「国国」国国国国。国国国国", "国国国、国国、国国国。国国国国"] {
        for align in [Align::Left, Align::LeftJustified] {
            let (pushed_in, end) = first_line(text, "KinsokuPushInFirst", align);
            assert_eq!(pushed_in, 11, "{text} {align:?}");
            assert!((end - 10.0 * em).abs() < 0.01, "{text} {align:?}: {end}");
            let (pushed_out, end) = first_line(text, "KinsokuPushOutFirst", align);
            assert_eq!(pushed_out, 9, "{text} {align:?}");
            // The line pushed out is short in ragged text and stretched to the measure when justified.
            let expected = if align == Align::Left { 9.0 * em } else { 10.0 * em };
            assert!((end - expected).abs() < 0.01, "{text} {align:?}: {end}");
        }
    }
}

/// A paragraph that can compress: the Mojikumi table gives its ideographs shrinkable space, so
/// a line ending before a 禁則 boundary can be pulled in (追い込み) or pushed out (追い出し).
fn kinsoku_push_pull_doc(kind: Option<&str>) -> (Document, StoryId) {
    kinsoku_push_pull_doc_text("甲乙丙丁戊己庚辛", kind)
}

/// Same paragraph with a different body: used for the supplementary-plane ideographs, whose
/// CJK classification must match the breaker's Han set.
fn kinsoku_push_pull_doc_text(text: &str, kind: Option<&str>) -> (Document, StoryId) {
    use designcraft_doc::cjk::{MojikumiAki, MojikumiTable};
    let (mut d, sid, _) = doc_with(
        text,
        Rect::new(0.0, 0.0, 45.0, 300.0),
        ParaAttrs {
            composer: Some(Composer::SingleLine),
            mojikumi: Some("MojikumiTable/Compress".into()),
            kinsoku_type: kind.map(str::to_string),
            ..Default::default()
        },
    );
    Arc::make_mut(&mut d.styles).mojikumi_tables.push(MojikumiTable {
        name: "Compress".into(),
        based_on: "SimpChineseDefault".into(),
        overrides: vec![MojikumiAki {
            target_class: 12,
            side_class: 12,
            after: true,
            minimum: 0.0,
            desired: 1.0,
            maximum: 2.0,
            priority: 1,
            ..Default::default()
        }],
    });
    (d, sid)
}

fn first_line_end(cs: &ComposedStory) -> (usize, f64) {
    let line = all_lines(cs)[0];
    (line.range.end, line.end_x)
}

#[test]
fn default_kinsoku_type_composes_as_push_in_first() {
    // The empty value is InDesign's default (and what the UI's "Push In First" stores): it must
    // behave as push-in-first, not as the minimum-adjustment mode.
    let (d, sid) = kinsoku_push_pull_doc(None);
    let default = compose_story(&d, sid, &ComposeOptions::default());
    let (d, sid) = kinsoku_push_pull_doc(Some("KinsokuPushInFirst"));
    let push_in = compose_story(&d, sid, &ComposeOptions::default());
    let (d, sid) = kinsoku_push_pull_doc(Some("KinsokuPushOutFirst"));
    let push_out = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(first_line_end(&default).0, first_line_end(&push_in).0);
    assert!(first_line_end(&default).0 > first_line_end(&push_out).0, "{:?} vs {:?}", first_line_end(&default), first_line_end(&push_out));
}

#[test]
fn push_out_only_leaves_the_line_end_uncompressed() {
    // Push-out-only turns the 追い込み compression off: the line cannot be squeezed to reach a
    // break, so it ends earlier (and never past the measure).
    let (d, sid) = kinsoku_push_pull_doc(None);
    let push_in = compose_story(&d, sid, &ComposeOptions::default());
    let (d, sid) = kinsoku_push_pull_doc(Some("KinsokuPushOutOnly"));
    let push_out_only = compose_story(&d, sid, &ComposeOptions::default());
    assert!(first_line_end(&push_out_only).0 <= first_line_end(&push_in).0);
    for cs in [&push_in, &push_out_only] {
        for line in all_lines(cs) {
            assert!(line.end_x <= line.x1 + 0.01, "line end {} past the measure {}", line.end_x, line.x1);
        }
    }
    // Push-out-only's first line is not compressed to the measure: it ends short of it.
    let (_, short) = first_line_end(&push_out_only);
    let line = all_lines(&push_out_only)[0];
    assert!(line.x1 - short > 0.5, "no compression: end {short} vs measure {}", line.x1);
}

#[test]
fn supplementary_ideograph_paragraph_keeps_the_kinsoku_gate() {
    // Extension B 以降の漢字 (U+20000..) は breaker では Han として扱われる。段落全体の CJK 判定
    // (is_cjk_char) がそこを落とすと、補助面だけの段落で禁則の指定が効かなくなる。
    // 補助面だけの本文でも、追い込みと追い出しで行末が変わる (指定が効いている) こと。
    let first_end = |text: &str, kind: Option<&str>| {
        let (d, sid) = kinsoku_push_pull_doc_text(text, kind);
        first_line_end(&compose_story(&d, sid, &ComposeOptions::default())).0
    };
    let bmp = "甲乙丙丁戊己庚辛";
    let sup = "\u{20000}\u{20001}\u{20002}\u{20003}\u{20004}\u{20005}\u{20006}\u{20007}";
    // 対照: BMP の漢字だけの段落では、追い込みと追い出しで行末が変わる
    assert_ne!(first_end(bmp, None), first_end(bmp, Some("KinsokuPushOutOnly")), "BMP の対照で禁則の指定が効いていない");
    // 補助面だけの段落でも同じように効く (判定から漏れると、どちらも同じ行末になる)
    assert_ne!(first_end(sup, None), first_end(sup, Some("KinsokuPushOutOnly")), "補助面だけの段落で禁則の指定が効いていない");
    // 判定そのもの (Extension B の最初と最後、Ext G の終わり)
    assert!(is_cjk_char('\u{20000}'));
    assert!(is_cjk_char('\u{2A6DF}'));
    assert!(is_cjk_char('\u{3FFFF}'));
    assert!(!is_cjk_char('A'));
}

#[test]
fn hangul_jamo_extended_blocks_count_as_cjk() {
    // `is_cjk_char` takes Hangul from the breaker's classification, so the syllables and the
    // Jamo Extended-A/B blocks count as well: a Hangul-only paragraph keeps its 禁則 priority.
    for c in ['\u{A960}', '\u{A97F}', '\u{D7B0}', '\u{D7FF}'] {
        assert!(is_cjk_char(c), "U+{:04X} is Hangul", c as u32);
    }
    assert!(is_cjk_char('\u{3105}'), "bopomofo is still CJK");
}

/// Shape `text` as a one-paragraph story with the default font and styles: the glyph list the
/// composition classifies before `split_drop_cap` and `prepend_label`.
fn shape_for_script_test(text: &str) -> Vec<Glyph> {
    shape_for_script_test_with(text, &SubstCtx::default())
}

/// Same, with text variables resolved through `sub`.
fn shape_for_script_test_with(text: &str, sub: &SubstCtx) -> Vec<Glyph> {
    let db = designcraft_fonts::FontDb::global().scoped(0);
    let mut styles = Vec::new();
    let mut missing = std::collections::HashMap::new();
    let mut table = shape::StyleTable { styles: &mut styles, missing: &mut missing };
    let mut story = Story::new(StoryId(0));
    story.insert(0, text);
    let doc_styles = designcraft_doc::Styles::default();
    shape::shape_para(
        shape::ShapeInput {
            db: &db,
            styles: &doc_styles,
            story: &story,
            range: 0..text.len(),
            para_chars: &designcraft_doc::CharProps::default(),
            auto_leading: shape::TypeEnv { auto_leading: 1.2, adv: Default::default(), glyph_fallback: true, unjoined: false },
            sub,
            nested: &[],
            grep: &[],
            lines: &[],
            drop_cap: (0, ""),
        },
        &mut table,
    )
    .glyphs
}

#[test]
fn paragraph_script_counts_a_drop_cap_but_not_a_generated_label() {
    // The 禁則 gate reads the paragraph's own shaped glyphs. The drop cap has not been split off
    // yet, so a CJK one still makes the paragraph CJK.
    assert!(paragraph_is_cjk(&shape_for_script_test("漢abc")));
    // A generated list label is prepended after the gate, so it is not part of the paragraph.
    let mut glyphs = shape_for_script_test("abc");
    assert!(!paragraph_is_cjk(&glyphs));
    let db = designcraft_fonts::FontDb::global().scoped(0);
    let mut styles = Vec::new();
    let mut missing = std::collections::HashMap::new();
    let mut table = shape::StyleTable { styles: &mut styles, missing: &mut missing };
    let n = prepend_label(
        &db,
        &mut glyphs,
        "第1章",
        0,
        &designcraft_doc::CharProps::default(),
        shape::TypeEnv { auto_leading: 1.2, adv: Default::default(), glyph_fallback: true, unjoined: false },
        &mut table,
    );
    assert!(n > 0);
    // The label's glyphs are CJK, so a gate computed after prepend_label would flip the answer.
    assert!(glyphs.iter().take(n).any(|g| is_cjk_char(g.ch)));
}

#[test]
fn paragraph_script_reads_a_text_variable_replacement() {
    // A text variable's glyphs keep the source marker in `ch`; the paragraph shows the replacement,
    // so a CJK replacement makes it CJK text even though no source character is.
    let marker = designcraft_doc::vars::var_char(0).expect("variable 0");
    let text = format!("{marker}abc");
    let sub = SubstCtx { vars: Arc::new(vec!["漢字".into()]), ..Default::default() };
    let glyphs = shape_for_script_test_with(&text, &sub);
    assert!(!glyphs.iter().any(|g| is_cjk_char(g.ch)), "the source is only the marker and Latin text");
    assert!(glyphs.iter().any(|g| g.generated_text.as_deref().is_some_and(|t| t.chars().any(is_cjk_char))));
    assert!(paragraph_is_cjk(&glyphs), "the CJK replacement is the paragraph's text");
}

#[test]
fn kinsoku_priority_modes_map_to_breaker_policies() {
    let mut pp = ParaProps::default();
    let story = designcraft_doc::Story::new(designcraft_doc::StoryId::default());
    for (kind, priority) in [
        ("", 1u8),
        ("KinsokuPushInFirst", 1),
        ("KinsokuPushOutFirst", 2),
        ("KinsokuPushOutOnly", 3),
        ("KinsokuPrioritizeAdjustmentAmount", 0),
        ("KinsokuSomethingElse", 0),
    ] {
        pp.kinsoku_type = kind.to_string();
        let sp = spacing_for(&pp, 12.0, &story, true);
        assert_eq!(sp.kinsoku_priority, priority, "{kind}");
        assert!(sp.kinsoku_cjk, "{kind}");
        assert!(!spacing_for(&pp, 12.0, &story, false).kinsoku_cjk, "{kind}: Latin text is not biased");
    }
}

#[test]
fn latin_paragraphs_are_not_biased_by_the_kinsoku_priority() {
    // A justified Latin paragraph composes the same with push-in-first, push-out-first and
    // minimum adjustment: the policy is about CJK 禁則, and a Latin paragraph has none.
    let compose_with = |kind: &str| {
        let (mut d, sid, _) =
            doc_with(LOREM, Rect::new(0.0, 0.0, 200.0, 500.0), ParaAttrs { align: Some(Align::FullyJustified), ..Default::default() });
        d.story_mut(sid).unwrap().paras[0].para.kinsoku_type = Some(kind.to_string());
        compose_story(&d, sid, &ComposeOptions::default())
    };
    let ends = |cs: &ComposedStory| all_lines(cs).iter().map(|l| l.range.end).collect::<Vec<_>>();
    let push_in = ends(&compose_with(""));
    assert_eq!(ends(&compose_with("KinsokuPushInFirst")), push_in);
    assert_eq!(ends(&compose_with("KinsokuPushOutFirst")), push_in);
    assert_eq!(ends(&compose_with("KinsokuPrioritizeAdjustmentAmount")), push_in);
}

#[test]
fn mojikumi_priority_and_elastic_line_start_are_used_in_placement() {
    use designcraft_doc::cjk::{MojikumiAki, MojikumiTable};
    let (mut d, sid, _) = doc_with("A1B2", Rect::new(0.0, 0.0, 45.0, 100.0), ParaAttrs::default());
    let natural = compose_story(&d, sid, &ComposeOptions::default());
    let middle_gap = all_lines(&natural)[0].glyphs[2].x - all_lines(&natural)[0].glyphs[1].x;
    Arc::make_mut(&mut d.styles).mojikumi_tables.push(MojikumiTable {
        name: "Priority".into(),
        based_on: "SimpChineseDefault".into(),
        overrides: vec![
            MojikumiAki {
                target_class: 18,
                side_class: 25,
                after: true,
                minimum: 0.0,
                desired: 0.0,
                maximum: 10.0,
                priority: 1,
                ..Default::default()
            },
            MojikumiAki {
                target_class: 25,
                side_class: 18,
                after: true,
                minimum: 0.0,
                desired: 0.0,
                maximum: 10.0,
                priority: 2,
                ..Default::default()
            },
        ],
    });
    let para = &mut d.story_mut(sid).unwrap().paras[0].para;
    para.mojikumi = Some("MojikumiTable/Priority".into());
    para.align = Some(Align::FullyJustified);
    let result = compose_story(&d, sid, &ComposeOptions::default());
    let line = all_lines(&result)[0];
    assert!((line.end_x - 45.0).abs() < 0.001);
    assert!((line.glyphs[2].x - line.glyphs[1].x - middle_gap).abs() < 0.001, "Priority 2 was used before priority 1 was exhausted");

    let (mut d, sid, _) = doc_with(
        "A",
        Rect::new(0.0, 0.0, 30.0, 100.0),
        ParaAttrs { mojikumi: Some("MojikumiTable/Start".into()), align: Some(Align::FullyJustified), ..Default::default() },
    );
    Arc::make_mut(&mut d.styles).mojikumi_tables.push(MojikumiTable {
        name: "Start".into(),
        based_on: "SimpChineseDefault".into(),
        overrides: vec![MojikumiAki {
            target_class: 18,
            side_class: 23,
            after: false,
            minimum: 0.0,
            desired: 0.0,
            maximum: 5.0,
            priority: 1,
            ..Default::default()
        }],
    });
    let result = compose_story(&d, sid, &ComposeOptions::default());
    let line = all_lines(&result)[0];
    assert!((line.end_x - 30.0).abs() < 0.001);
    assert!(line.glyphs[0].x > 10.0, "Leading gap must move the first outline too");
}

#[test]
fn mojikumi_equal_priority_shares_leading_and_internal_space() {
    use designcraft_doc::cjk::{MojikumiAki, MojikumiTable};
    let (mut d, sid, _) = doc_with("A1", Rect::new(0.0, 0.0, 40.0, 100.0), ParaAttrs::default());
    let natural = compose_story(&d, sid, &ComposeOptions::default());
    let old = all_lines(&natural)[0];
    let extra = 40.0 - old.end_x;
    let old_second = old.glyphs[1].x;
    Arc::make_mut(&mut d.styles).mojikumi_tables.push(MojikumiTable {
        name: "Shared".into(),
        based_on: "SimpChineseDefault".into(),
        overrides: [(18, 23, false), (18, 25, true)]
            .into_iter()
            .map(|(target_class, side_class, after)| MojikumiAki {
                target_class,
                side_class,
                after,
                maximum: 10.0,
                priority: 1,
                ..Default::default()
            })
            .collect(),
    });
    let para = &mut d.story_mut(sid).unwrap().paras[0].para;
    para.mojikumi = Some("MojikumiTable/Shared".into());
    para.align = Some(Align::FullyJustified);
    let result = compose_story(&d, sid, &ComposeOptions::default());
    let line = all_lines(&result)[0];
    assert!((line.glyphs[0].x - extra / 2.0).abs() < 0.001);
    assert!((line.glyphs[1].x - old_second - extra).abs() < 0.001);
    assert!((line.end_x - 40.0).abs() < 0.001);
}

#[test]
fn mojikumi_nonfloating_and_leading_only_compression_fit_ragged_lines() {
    use designcraft_doc::cjk::{MojikumiAki, MojikumiTable};
    for composer in [Composer::SingleLine, Composer::Paragraph] {
        for leading in [true, false] {
            let (mut d, sid, _) = doc_with(
                "A",
                Rect::new(0.0, 0.0, 15.0, 100.0),
                ParaAttrs { composer: Some(composer), mojikumi: Some("MojikumiTable/Endpoint".into()), ..Default::default() },
            );
            Arc::make_mut(&mut d.styles).mojikumi_tables.push(MojikumiTable {
                name: "Endpoint".into(),
                based_on: "SimpChineseDefault".into(),
                overrides: vec![MojikumiAki {
                    target_class: 18,
                    side_class: if leading { 23 } else { 22 },
                    after: !leading,
                    minimum: 0.0,
                    desired: 1.0,
                    maximum: 1.0,
                    priority: 1,
                    does_not_float: true,
                }],
            });
            let result = compose_story(&d, sid, &ComposeOptions::default());
            let line = all_lines(&result)[0];
            assert!(line.end_x <= 15.0, "{composer:?}, leading={leading}: {}", line.end_x);
            assert!(line.glyphs[0].x.abs() < 0.001, "Discrete leading gap must reach its endpoint");
        }
    }
}

// ---------- span columns ----------

/// A story of `before` body paragraphs, a heading spanning all columns, and `after` body
/// paragraphs, in a three-column frame. Returns the heading's paragraph index.
fn span_doc(before: usize, after: usize, rect: Rect) -> (Document, StoryId, ItemId, usize) {
    let mut paras: Vec<&str> = vec![LOREM; before];
    paras.push("A heading across the columns");
    paras.extend(vec![LOREM; after]);
    let (mut d, sid, fid) = doc_with(&paras.join("\n"), rect, ParaAttrs::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 3;
    d.story_mut(sid).unwrap().paras[before].para.span_columns = Some(SpanColumns::Span(0));
    (d, sid, fid, before)
}

/// The line's leading slot (glyph ascent and descent may reach into the neighbouring lines).
fn line_box(l: &Line) -> (f64, f64) {
    (l.baseline - 0.75 * l.leading, l.baseline + 0.25 * l.leading)
}

/// No two lines of a frame share any area.
fn assert_no_overlap(ft: &FrameText) {
    for (i, a) in ft.lines.iter().enumerate() {
        for b in &ft.lines[i + 1..] {
            let ((at, ab), (bt, bb)) = (line_box(a), line_box(b));
            let x_overlap = a.x0 < b.x1 - 0.5 && b.x0 < a.x1 - 0.5;
            let y_overlap = at < bb - 0.5 && bt < ab - 0.5;
            assert!(
                !(x_overlap && y_overlap),
                "lines overlap: para {} col {} y {:.1}..{:.1} and para {} col {} y {:.1}..{:.1}",
                a.para,
                a.column,
                at,
                ab,
                b.para,
                b.column,
                bt,
                bb
            );
        }
    }
}

#[test]
fn mojikumi_places_custom_gap_after_combining_marks() {
    use designcraft_doc::cjk::{MojikumiAki, MojikumiTable};
    let (mut d, sid, _) = doc_with("A\u{0323}\u{0301}1", Rect::new(0.0, 0.0, 200.0, 100.0), ParaAttrs::default());
    let natural = compose_story(&d, sid, &ComposeOptions::default());
    let old = &all_lines(&natural)[0].glyphs;
    assert!(old.len() >= 3, "Exercise a cluster with a separate combining glyph");
    Arc::make_mut(&mut d.styles).mojikumi_tables.push(MojikumiTable {
        name: "Clusters".into(),
        based_on: "SimpChineseDefault".into(),
        overrides: vec![MojikumiAki {
            target_class: 18,
            side_class: 25,
            after: true,
            minimum: 1.0,
            desired: 1.0,
            maximum: 1.0,
            ..Default::default()
        }],
    });
    d.story_mut(sid).unwrap().paras[0].para.mojikumi = Some("MojikumiTable/Clusters".into());
    let result = compose_story(&d, sid, &ComposeOptions::default());
    let new = &all_lines(&result)[0].glyphs;
    assert_eq!(new.len(), old.len());
    for (before, after) in old.iter().zip(new) {
        let expected = if before.rendered_char == '1' { 12.0 } else { 0.0 };
        assert!((after.x - before.x - expected).abs() < 0.001, "Glyph {:?} moved incorrectly", before.rendered_char);
    }
}

#[test]
fn mojikumi_does_not_restore_fullwidth_blanks_to_narrow_tracked_punctuation() {
    let family = "Mojikumi Narrow Body";
    let font = designcraft_fonts::testing::font_mapping(family, &[('（', 'i'), ('A', 'A')]).unwrap();
    designcraft_fonts::FontDb::global().add_font(font);
    let (mut d, sid, _) = doc_with("（A", Rect::new(0.0, 0.0, 200.0, 100.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0.."（A".len(), |f| {
        f.over.font_family = Some(family.into());
        f.over.tracking = Some(1000.0);
    });
    let natural = compose_story(&d, sid, &ComposeOptions::default());
    d.story_mut(sid).unwrap().paras[0].para.mojikumi = Some("SimpChineseDefault".into());
    let result = compose_story(&d, sid, &ComposeOptions::default());
    for (a, b) in all_lines(&natural)[0].glyphs.iter().zip(&all_lines(&result)[0].glyphs) {
        assert!((a.x - b.x).abs() < 0.001);
        assert!((a.adv - b.adv).abs() < 0.001);
    }
}

/// Taking a closing bracket into a line (push-in) closes up the middle dot's quarter ems first,
/// then the comma's half em, and never the full stop's (JLREQ 3.8.3).
#[test]
fn mojikumi_push_in_reduces_middle_dots_first_and_never_a_full_stop() {
    let family = "Mojikumi Reduction";
    let font = designcraft_fonts::testing::font_mapping(family, &[('漢', '‰'), ('・', '‰'), ('、', '‰'), ('。', '‰'), ('」', '‰')]).unwrap();
    designcraft_fonts::FontDb::global().add_font(font);
    let first = "漢・漢、漢。漢漢」";
    let para = ParaAttrs { mojikumi: Some("LineEndAllOneHalfEmEnum".into()), kinsoku_type: Some("KinsokuPushInFirst".into()), ..Default::default() };
    let compose = |text: &str, width: f64| {
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, width, 300.0), para.clone());
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(family.into()));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let line = all_lines(&cs)[0].clone();
        let em = line.glyphs[0].face.units_per_em() * line.glyphs[0].sx;
        (line, em)
    };
    let (natural, em) = compose(first, 500.0);
    let width = natural.end_x - natural.x0;
    let quarter = em / 4.0;
    // How far each glyph of the first line moved, for a line `less` points short.
    let moved = |less: f64| {
        let (line, _) = compose(&format!("{first}漢漢漢"), width - less);
        assert_eq!(line.range.end, first.len(), "the bracket is taken in");
        line.glyphs.iter().zip(&natural.glyphs).map(|(a, b)| a.x - b.x).collect::<Vec<f64>>()
    };
    let near = |a: f64, b: f64| (a - b).abs() < 0.01;
    // Less than the middle dot's two quarter ems: all of it comes from around the dot.
    let d = moved(quarter);
    assert!(near(d[2], -quarter) && d[2..].iter().all(|&x| near(x, -quarter)), "{d:?}");
    // More: the dot's half em, then the comma's; the full stop's half em stays.
    let d = moved(2.0 * quarter + 3.0);
    assert!(near(d[2], -2.0 * quarter) && near(d[4], -2.0 * quarter - 3.0), "{d:?}");
    assert!(d[4..].iter().all(|&x| near(x, -2.0 * quarter - 3.0)), "{d:?}");
}

#[test]
fn mojikumi_one_em_line_end_set_sets_closing_punctuation_full_width_at_line_end() {
    let family = "Mojikumi Full Stop";
    let font = designcraft_fonts::testing::font_mapping(family, &[('（', '‰'), ('一', '‰'), ('。', '‰')]).unwrap();
    designcraft_fonts::FontDb::global().add_font(font);
    let text = "（一。";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 200.0, 100.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(family.into()));
    // Advances of the opening bracket at line start and the full stop at line end.
    let mut edges = |set: &str| {
        d.story_mut(sid).unwrap().paras[0].para.mojikumi = Some(set.into());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let line = all_lines(&cs)[0];
        let adv = |c| line.glyphs.iter().find(|g| g.rendered_char == c).map(|g| (g.adv, g.face.units_per_em() * g.sx)).unwrap();
        (adv('（').0, adv('。').0, adv('。').1)
    };
    let (open, stop, em) = edges("Nothing");
    let half = edges("LineEndAllOneHalfEmEnum");
    let one = edges("LineEndAllOneEmEnum");
    assert!((open - half.0 - em * 0.5).abs() < 0.01 && (stop - half.1 - em * 0.5).abs() < 0.01, "half-em set: {half:?} of {open}/{stop}");
    assert!((open - one.0 - em * 0.5).abs() < 0.01 && (stop - one.1).abs() < 0.01, "one-em set: {one:?} of {open}/{stop}");
}

/// Consecutive punctuation touches (JLREQ 3.1.4): in 漢」。漢（「漢 the closing bracket and
/// the full stop, and the two opening brackets, close up by half an em each, under both
/// Japanese base sets (the full stop isn't at the line end, so the line-end rule doesn't apply).
#[test]
fn mojikumi_closes_up_consecutive_punctuation() {
    let family = "Mojikumi Consecutive";
    let font = designcraft_fonts::testing::font_mapping(family, &[('漢', '‰'), ('」', '‰'), ('。', '‰'), ('（', '‰'), ('「', '‰')]).unwrap();
    designcraft_fonts::FontDb::global().add_font(font);
    let text = "漢」。漢（「漢";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(family.into()));
    let mut width = |set: &str| {
        d.story_mut(sid).unwrap().paras[0].para.mojikumi = Some(set.into());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let line = all_lines(&cs)[0];
        let g = &line.glyphs[0];
        (line.end_x - line.x0, g.face.units_per_em() * g.sx)
    };
    let (natural, em) = width("Nothing");
    for name in ["LineEndAllOneHalfEmEnum", "LineEndAllOneEmEnum"] {
        let (set, _) = width(name);
        assert!((natural - set - em).abs() < 0.01, "{name}: {natural} - {set} should be one em ({em})");
    }
}

fn ruled(text: &str, rect: Rect, columns: u32, edit: impl FnOnce(&mut Document, StoryId)) -> (Document, ItemId, Vec<Rect>) {
    let (mut d, sid, fid) = doc_with(text, rect, ParaAttrs::default());
    {
        let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
        o.columns = columns;
        o.gutter = 12.0;
        o.inset = [10.0, 6.0, 20.0, 6.0];
        o.column_rule = true;
        o.column_rule_weight = 2.0;
        o.column_rule_color = "[Black]".into();
    }
    edit(&mut d, sid);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let rules = cs.frames[0].decos.iter().filter(|dc| dc.color == "[Black]").map(|dc| dc.rect).collect();
    (d, fid, rules)
}

/// Returns the top of the first frame's top line (its ascent) and the bottom of its bottom line
/// (its descent).
fn text_extent(d: &Document, fid: ItemId) -> (f64, f64) {
    let sid = d.item(fid).unwrap().text_frame().unwrap().story;
    let cs = compose_story(d, sid, &ComposeOptions::default());
    let lines = &cs.frames[0].lines;
    assert!(!lines.is_empty());
    let top = lines.iter().map(|l| l.baseline - l.ascent).fold(f64::INFINITY, f64::min);
    let bottom = lines.iter().map(|l| l.baseline + l.descent).fold(f64::NEG_INFINITY, f64::max);
    (top, bottom)
}

#[test]
fn column_rules_sit_in_the_gutters_inside_the_insets() {
    // Two columns in 0..300 with 6 pt side insets: the gutter is centred on 150.
    let (d, fid, rules) = ruled("Text", Rect::new(0.0, 0.0, 300.0, 200.0), 2, |_, _| {});
    assert_eq!(rules.len(), 1, "{rules:?}");
    let r = rules[0];
    assert!((r.center().x - 150.0).abs() < 1e-9 && (r.width() - 2.0).abs() < 1e-9, "{r:?}");
    let (top, bottom) = text_extent(&d, fid);
    assert!((r.y0 - top).abs() < 1e-9 && (r.y1 - bottom).abs() < 1e-9, "{r:?} for the text {top}..{bottom}");
    // Three columns: one rule per gutter, each centred between its two columns.
    let (_, _, rules) = ruled("Text", Rect::new(0.0, 0.0, 300.0, 200.0), 3, |_, _| {});
    assert_eq!(rules.len(), 2, "{rules:?}");
    let w = (288.0 - 24.0) / 3.0;
    for (i, r) in rules.iter().enumerate() {
        let edge = 6.0 + w * (i + 1) as f64 + 12.0 * i as f64;
        assert!((r.center().x - (edge + 6.0)).abs() < 1e-9, "{i}: {r:?}");
    }
    // Off, or a single column: no rule.
    let (_, _, rules) = ruled("Text", Rect::new(0.0, 0.0, 300.0, 200.0), 1, |_, _| {});
    assert!(rules.is_empty());
    let (_, _, rules) = ruled("Text", Rect::new(0.0, 0.0, 300.0, 200.0), 2, |d, sid| {
        let fid = d.story(sid).unwrap().frames[0];
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.column_rule = false;
    });
    assert!(rules.is_empty());
}

/// Column rules run from the top line's ascent to the bottom line's descent: text that fills the
/// top of a tall frame gets rules down to its bottom line, not to the bottom of the columns.
#[test]
fn column_rules_run_from_the_top_lines_ascent_to_the_bottom_lines_descent() {
    let (d, fid, rules) = ruled(LOREM, Rect::new(0.0, 0.0, 300.0, 600.0), 2, |_, _| {});
    let (top, bottom) = text_extent(&d, fid);
    assert!(bottom < 300.0, "the text fills the top of the 10..580 columns: {top}..{bottom}");
    assert_eq!(rules.len(), 1, "{rules:?}");
    assert!((rules[0].y0 - top).abs() < 1e-9 && (rules[0].y1 - bottom).abs() < 1e-9, "{rules:?} for the text {top}..{bottom}");
    // Without lines there is no rule.
    let cols = [Rect::new(0.0, 0.0, 100.0, 50.0), Rect::new(110.0, 0.0, 200.0, 50.0)];
    assert!(column_rule_rects(&cols, &[], &TextFrameOptions { column_rule_weight: 1.0, ..Default::default() }).is_empty());
}

#[test]
fn column_rules_centre_on_unequal_gutters_and_ignore_bad_weights() {
    let cols = [Rect::new(200.0, 0.0, 300.0, 50.0), Rect::new(0.0, 0.0, 100.0, 50.0), Rect::new(110.0, 0.0, 180.0, 50.0)];
    // One line in the first column, from 0 to 50.
    let (d, sid, _) = doc_with("Text", Rect::new(0.0, 0.0, 100.0, 50.0), ParaAttrs::default());
    let mut line = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].clone();
    (line.x0, line.x1, line.ascent, line.descent, line.baseline) = (0.0, 100.0, 40.0, 10.0, 40.0);
    let lines = [line];
    let weight = |w: f64| TextFrameOptions { column_rule_weight: w, ..Default::default() };
    let rules = column_rule_rects(&cols, &lines, &weight(1.0));
    let centres: Vec<f64> = rules.iter().map(|r| r.center().x).collect();
    assert_eq!(centres, [105.0, 190.0]);
    assert!(rules.iter().all(|r| r.y0 == 0.0 && r.y1 == 50.0), "{rules:?}");
    assert!(column_rule_rects(&cols, &lines, &weight(f64::NAN)).is_empty());
    assert!(column_rule_rects(&cols, &lines, &weight(-1.0)).is_empty());
    assert!((column_rule_rects(&cols, &lines, &weight(1e12))[0].width() - 1000.0).abs() < 1e-9);
}

#[test]
fn column_rules_in_right_to_left_and_vertical_frames() {
    let (_, _, rules) = ruled("نص", Rect::new(0.0, 0.0, 300.0, 200.0), 2, |d, sid| {
        d.story_mut(sid).unwrap().direction = designcraft_doc::TextDirection::RightToLeft;
    });
    assert_eq!(rules.len(), 1);
    assert!((rules[0].center().x - 150.0).abs() < 1e-9, "{rules:?}");
    // Vertical type: the columns stack top to bottom, so the rule runs across the frame.
    let (d, fid, rules) = ruled("縦書き", Rect::new(100.0, 100.0, 400.0, 300.0), 2, |d, sid| d.story_mut(sid).unwrap().vertical = true);
    assert_eq!(rules.len(), 1);
    let (top, bottom) = text_extent(&d, fid);
    assert!((rules[0].y0 - top).abs() < 1e-9 && (rules[0].y1 - bottom).abs() < 1e-9, "{rules:?} for the text {top}..{bottom}");
    let r = d.text_xf(d.item(fid).unwrap()).transform_rect_bbox(rules[0]);
    // Text area: x 106..394, y 110..280; the gutter is centred on y 195, and the one line of
    // text runs from the right edge, so the rule is as long as that line is deep.
    assert!(r.x0 > 106.0 && (r.x1 - 394.0).abs() < 2.0 && (r.width() - (bottom - top)).abs() < 1e-6, "{r:?}");
    assert!((r.center().y - 195.0).abs() < 1e-6 && (r.height() - 2.0).abs() < 1e-6, "{r:?}");
}

#[test]
fn column_rules_break_around_paragraphs_that_span_columns() {
    let text = format!("A heading that spans both columns\n{LOREM} {LOREM}");
    let (d, fid, rules) = ruled(&text, Rect::new(0.0, 0.0, 300.0, 400.0), 2, |d, sid| {
        d.story_mut(sid).unwrap().paras[0].para.span_columns = Some(designcraft_doc::SpanColumns::Span(0));
    });
    let sid = d.item(fid).unwrap().text_frame().unwrap().story;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let span: Vec<&Line> = cs.frames[0].lines.iter().filter(|l| l.para == 0).collect();
    assert!(!span.is_empty() && span.iter().all(|l| l.x0 < 150.0 && l.x1 > 150.0), "the heading spans");
    let (top, bottom) = (span[0].baseline - span[0].ascent, span[span.len() - 1].baseline + span[span.len() - 1].descent);
    assert!(!rules.is_empty());
    for r in &rules {
        assert!(r.y1 <= top + 1e-9 || r.y0 >= bottom - 1e-9, "rule {r:?} cuts the span {top}..{bottom}");
    }
    // The rule resumes below the span and runs to the bottom line's descent.
    let (_, text_bottom) = text_extent(&d, fid);
    assert!(text_bottom < 380.0 - 1.0, "the text ends above the columns' bottom: {text_bottom}");
    assert!(rules.iter().any(|r| (r.y0 - bottom).abs() < 1e-9 && (r.y1 - text_bottom).abs() < 1e-9), "{rules:?}");
}

#[test]
fn column_rules_take_their_offset_insets_and_tint() {
    let (d, fid, rules) = ruled(LOREM, Rect::new(0.0, 0.0, 300.0, 200.0), 2, |d, sid| {
        let fid = d.story(sid).unwrap().frames[0];
        let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
        o.column_rule_offset = 3.0;
        o.column_rule_top_inset = 15.0;
        o.column_rule_bottom_inset = 25.0;
        o.column_rule_tint = 0.4;
    });
    // Gutter centre 150 moved 3 pt; the text's extent shortened by 15 at the top and 25 at the
    // bottom.
    let (top, bottom) = text_extent(&d, fid);
    assert_eq!(rules.len(), 1, "{rules:?}");
    let r = rules[0];
    assert!((r.center().x - 153.0).abs() < 1e-9 && (r.y0 - (top + 15.0)).abs() < 1e-9 && (r.y1 - (bottom - 25.0)).abs() < 1e-9, "{r:?}");
    let sid = d.item(fid).unwrap().text_frame().unwrap().story;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(cs.frames[0].decos.iter().any(|dc| dc.rect == r && (dc.tint - 0.4).abs() < 1e-6));
    // A negative inset extends the rule past the text.
    let (d, fid, rules) = ruled(LOREM, Rect::new(0.0, 0.0, 300.0, 200.0), 2, |d, sid| {
        let fid = d.story(sid).unwrap().frames[0];
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.column_rule_top_inset = -4.0;
    });
    let (top, bottom) = text_extent(&d, fid);
    assert!(rules.len() == 1 && (rules[0].y0 - (top - 4.0)).abs() < 1e-9 && (rules[0].y1 - bottom).abs() < 1e-9, "{rules:?}");
    // Insets that meet leave no rule.
    let (_, _, rules) = ruled("Text", Rect::new(0.0, 0.0, 300.0, 200.0), 2, |d, sid| {
        let fid = d.story(sid).unwrap().frames[0];
        let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
        o.column_rule_top_inset = 100.0;
        o.column_rule_bottom_inset = 100.0;
    });
    assert!(rules.is_empty(), "{rules:?}");
}

/// The heading spans the frame; text before it sits above it and text after it below it.
fn assert_span_layout(ft: &FrameText, h: usize) {
    let heading: Vec<&Line> = ft.lines.iter().filter(|l| l.para == h).collect();
    assert!(!heading.is_empty());
    let (c0, cn) = (ft.columns[0], ft.columns[ft.columns.len() - 1]);
    for l in &heading {
        assert!((l.x0 - c0.x0.min(cn.x0)).abs() < 1e-6 && (l.x1 - c0.x1.max(cn.x1)).abs() < 1e-6, "heading spans {}..{}", l.x0, l.x1);
    }
    let top = heading.iter().map(|l| line_box(l).0).fold(f64::INFINITY, f64::min);
    let bottom = heading.iter().map(|l| line_box(l).1).fold(f64::NEG_INFINITY, f64::max);
    for l in ft.lines.iter().filter(|l| l.para < h) {
        assert!(line_box(l).1 <= top + 0.5, "para {} col {} ends at {} below the heading top {top}", l.para, l.column, line_box(l).1);
    }
    for l in ft.lines.iter().filter(|l| l.para > h) {
        assert!(line_box(l).0 >= bottom - 0.5, "para {} col {} starts at {} above the heading bottom {bottom}", l.para, l.column, line_box(l).0);
    }
    assert_no_overlap(ft);
}

#[test]
fn text_after_a_spanning_paragraph_flows_below_it() {
    let (d, sid, _, h) = span_doc(2, 3, Rect::new(0.0, 0.0, 540.0, 300.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let ft = &cs.frames[0];
    assert_span_layout(ft, h);
    // The text before is balanced across the three columns above the heading.
    let before: Vec<&Line> = ft.lines.iter().filter(|l| l.para < h).collect();
    let per_col = |c: u32| before.iter().filter(|l| l.column == c).count();
    let counts = [per_col(0), per_col(1), per_col(2)];
    assert!(counts.iter().all(|&n| n > 0), "{counts:?}");
    assert!(counts.iter().max().unwrap() - counts.iter().min().unwrap() <= 1, "{counts:?}");
    // The text after starts right below the heading in every column, on the same baseline.
    let bottom = ft.lines.iter().filter(|l| l.para == h).map(|l| l.baseline).fold(f64::NEG_INFINITY, f64::max);
    let firsts: Vec<f64> = (0..3).map(|c| ft.lines.iter().find(|l| l.para > h && l.column == c).map(|l| l.baseline).unwrap()).collect();
    for b in &firsts {
        assert!(*b > bottom && *b < bottom + 40.0, "{firsts:?} after {bottom}");
    }
    assert!((firsts[1] - firsts[2]).abs() < 1e-6, "{firsts:?}");
}

#[test]
fn spanning_heading_kept_with_next_and_spanning_two_of_three_columns() {
    let (mut d, sid, _, h) = span_doc(2, 3, Rect::new(0.0, 0.0, 540.0, 300.0));
    d.story_mut(sid).unwrap().paras[h].para.keep_with_next = Some(2);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    assert_span_layout(&cs.frames[0], h);
    // Spanning two of three columns: the third column beside the heading stays empty.
    d.story_mut(sid).unwrap().paras[h].para.span_columns = Some(SpanColumns::Span(2));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let ft = &cs.frames[0];
    let heading = ft.lines.iter().find(|l| l.para == h).unwrap();
    assert!((heading.x0 - ft.columns[0].x0).abs() < 1e-6 && (heading.x1 - ft.columns[1].x1).abs() < 1e-6);
    assert_no_overlap(ft);
    let bottom = heading.baseline + 0.25 * heading.leading;
    assert!(ft.lines.iter().filter(|l| l.para > h).all(|l| line_box(l).0 >= bottom - 0.5));
    assert!((0..3).all(|c| ft.lines.iter().any(|l| l.para > h && l.column == c)));
}

#[test]
fn below_ruby_on_a_spanning_heading_leaves_room_in_each_resumed_column() {
    let (mut d, sid, _, heading) = span_doc(0, 8, Rect::new(0.0, 0.0, 540.0, 300.0));
    let range = 0.."A heading across the columns".len();
    let ruby = |d: &mut Document, enabled| {
        d.story_mut(sid).unwrap().format_chars(range.clone(), |f| {
            f.over.ruby = Some("reading".into());
            f.over.ruby_y_offset = Some(20.0);
            f.over.ruby_position = Some(designcraft_doc::ruby::RubyPosition::BelowLeft);
            f.over.ruby_adjust_leading = Some(enabled);
        })
    };
    ruby(&mut d, false);
    let base = compose_story(&d, sid, &ComposeOptions::default());
    ruby(&mut d, true);
    let adjusted = compose_story(&d, sid, &ComposeOptions::default());
    let first_body = |cs: &ComposedStory, column| {
        let frame = &cs.frames[0];
        let span = frame.lines.iter().find(|line| line.para == heading).unwrap();
        let body = frame.lines.iter().find(|line| line.para > heading && line.column == column).unwrap();
        body.baseline - span.baseline
    };
    for column in 0..3 {
        let before = first_body(&base, column);
        let after = first_body(&adjusted, column);
        assert!(after > before + 10.0, "column {column}: {before} -> {after}");
    }
}

#[test]
fn spanning_paragraph_at_the_top_and_end_of_a_frame() {
    let (d, sid, _, h) = span_doc(0, 4, Rect::new(0.0, 0.0, 540.0, 300.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let ft = &cs.frames[0];
    assert_span_layout(ft, h);
    assert!(ft.lines[0].para == h && ft.lines[0].baseline < 20.0);
    assert!((1..3).all(|c| ft.lines.iter().any(|l| l.column == c)));

    let (d, sid, _, h) = span_doc(3, 0, Rect::new(0.0, 0.0, 540.0, 300.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    assert_span_layout(&cs.frames[0], h);
}

#[test]
fn text_after_a_spanning_paragraph_threads_into_the_next_frame() {
    let (mut d, sid, f1, h) = span_doc(2, 8, Rect::new(0.0, 0.0, 540.0, 200.0));
    let lid = d.default_layer();
    let (f2, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 300.0, 540.0, 700.0), lid, "", ParaFormat::default()).unwrap();
    d.item_mut(f2).unwrap().text_frame_mut().unwrap().options.columns = 3;
    d.thread(f1, f2).unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset(), "overset at {:?}", cs.overset_at);
    assert_span_layout(&cs.frames[0], h);
    let (a, b) = (&cs.frames[0], &cs.frames[1]);
    assert!((0..3).all(|c| a.lines.iter().any(|l| l.para > h && l.column == c)));
    assert!(!b.lines.is_empty() && b.lines[0].para > h && b.lines[0].baseline < 320.0);
    assert_no_overlap(b);
    // Every line of the story is set once, in order.
    let lines = all_lines(&cs);
    for w in lines.windows(2) {
        assert!(w[1].range.start >= w[0].range.end, "{:?} then {:?}", w[0].range, w[1].range);
    }
    assert_eq!(lines.last().unwrap().range.end, d.story(sid).unwrap().text.len());
}

#[test]
fn spanning_paragraph_in_rtl_and_vertical_frames() {
    let (mut d, sid, _, h) = span_doc(2, 4, Rect::new(0.0, 0.0, 540.0, 500.0));
    d.story_mut(sid).unwrap().direction = designcraft_doc::TextDirection::RightToLeft;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    assert_span_layout(&cs.frames[0], h);

    let (mut d, sid, _, h) = span_doc(2, 4, Rect::new(0.0, 0.0, 540.0, 540.0));
    d.story_mut(sid).unwrap().vertical = true;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.frames[0].lines.is_empty());
    assert_no_overlap(&cs.frames[0]);
    assert!(cs.frames[0].lines.iter().any(|l| l.para == h));
}

/// A heading spanning the columns mid-frame: text above it is balanced over the columns, text
/// after it flows below it, and each gutter's rule stops above the heading and resumes below it.
#[test]
fn column_rules_break_around_a_spanning_paragraph_between_bands() {
    let (mut d, sid, fid, h) = span_doc(2, 4, Rect::new(0.0, 0.0, 450.0, 700.0));
    {
        let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
        o.column_rule = true;
        o.column_rule_weight = 1.0;
        o.column_rule_color = "[Black]".into();
    }
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let ft = &cs.frames[0];
    assert_no_overlap(ft);
    let span: Vec<&Line> = ft.lines.iter().filter(|l| l.para == h).collect();
    assert!(!span.is_empty());
    let top = span.iter().map(|l| l.baseline - l.ascent).fold(f64::INFINITY, f64::min);
    let bottom = span.iter().map(|l| l.baseline + l.descent).fold(f64::NEG_INFINITY, f64::max);
    assert!(ft.lines.iter().any(|l| l.para < h), "text above the heading");
    assert!(ft.lines.iter().any(|l| l.para > h && l.column > 0 && l.baseline > bottom), "text after the heading flows below it");
    let rules: Vec<Rect> = ft.decos.iter().filter(|dc| dc.color == "[Black]").map(|dc| dc.rect).collect();
    let mut gutters: Vec<f64> = rules.iter().map(|r| r.center().x).collect();
    gutters.sort_by(f64::total_cmp);
    gutters.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    assert_eq!(gutters.len(), 2, "{rules:?}");
    for x in gutters {
        let here: Vec<&Rect> = rules.iter().filter(|r| (r.center().x - x).abs() < 1e-6).collect();
        assert!(here.iter().all(|r| r.y1 <= top + 1e-9 || r.y0 >= bottom - 1e-9), "a rule cuts the heading {top}..{bottom}: {here:?}");
        assert!(here.iter().any(|r| r.y1 <= top + 1e-9), "rule above the heading at {x}: {here:?}");
        assert!(here.iter().any(|r| (r.y0 - bottom).abs() < 1e-9), "rule resumes below the heading at {x}: {here:?}");
    }
}

#[test]
fn justified_line_with_a_tab_justifies_the_text_after_its_last_tab() {
    // InDesign justifies only the text after a line's last (left) tab; tab stops stay aligned.
    let stop = |align| designcraft_doc::TabStop { position: 100.0, align, leader: String::new(), align_on: String::new() };
    let text = "Name\t42 and some words\u{2028}more";
    let x_of = |l: &Line, byte: usize| l.glyphs.iter().find(|g| g.byte == byte && g.len > 0).map(|g| g.x).unwrap();
    let left = ParaAttrs { align: Some(Align::LeftJustified), tabs: Some(vec![stop(TabAlign::Left)]), ..Default::default() };
    let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), left.clone());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = all_lines(&cs)[0];
    assert!((l.end_x - l.x1).abs() < 0.6, "line with a left tab ends at {} not {}", l.end_x, l.x1);
    assert!((x_of(l, 5) - 100.0).abs() < 0.5, "text after the tab starts at the stop: {}", x_of(l, 5));
    let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs { align: Some(Align::Left), ..left });
    let ragged = compose_story(&d, sid, &ComposeOptions::default());
    let r = all_lines(&ragged)[0];
    for byte in 0..4 {
        assert!((x_of(l, byte) - x_of(r, byte)).abs() < 1e-6, "text before the tab keeps its natural position");
    }

    // After a right tab the line stays as set.
    let right = ParaAttrs { align: Some(Align::LeftJustified), tabs: Some(vec![stop(TabAlign::Right)]), ..Default::default() };
    let (d, sid, _) = doc_with("Name\t42\u{2028}more", Rect::new(0.0, 0.0, 300.0, 100.0), right);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = all_lines(&cs)[0];
    assert!((l.end_x - 100.0).abs() < 0.5, "right-tab line ends at its stop: {}", l.end_x);

    // A footnote's number and tab separator: its first line is justified like the others.
    let (mut d, sid, fid) = doc_with("Body text.", Rect::new(0.0, 0.0, 200.0, 400.0), ParaAttrs::default());
    let note = ParaFormat { para: ParaAttrs { align: Some(Align::LeftJustified), ..Default::default() }, ..Default::default() };
    d.story_mut(sid).unwrap().insert_note(4, LOREM, note);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let n = &cs.frame(fid).unwrap().notes[0];
    let lines = all_lines(&n.text);
    assert!(lines.len() > 2);
    for l in &lines[..lines.len() - 1] {
        assert!((l.end_x - l.x1).abs() < 0.6, "footnote line ends at {} not {}", l.end_x, l.x1);
    }
    assert!((x_of(lines[0], 0) - 36.0).abs() < 0.5, "note text starts at the default tab stop: {}", x_of(lines[0], 0));
}

#[test]
fn mojikumi_justification_after_a_tab_keeps_the_text_before_it() {
    // Justification (mojikumi included) adjusts only the text after a line's last tab.
    use designcraft_doc::cjk::{MojikumiAki, MojikumiTable};
    let stop = designcraft_doc::TabStop { position: 100.0, align: TabAlign::Left, leader: String::new(), align_on: String::new() };
    let compose = |align| {
        let para =
            ParaAttrs { align: Some(align), mojikumi: Some("MojikumiTable/Elastic".into()), tabs: Some(vec![stop.clone()]), ..Default::default() };
        let (mut d, sid, _) = doc_with("A1A1\tA1A1", Rect::new(0.0, 0.0, 300.0, 100.0), para);
        Arc::make_mut(&mut d.styles).mojikumi_tables.push(MojikumiTable {
            name: "Elastic".into(),
            based_on: "SimpChineseDefault".into(),
            overrides: vec![MojikumiAki {
                target_class: 18,
                side_class: 25,
                after: true,
                minimum: 0.0,
                desired: 0.0,
                maximum: 5.0,
                priority: 1,
                ..Default::default()
            }],
        });
        compose_story(&d, sid, &ComposeOptions::default())
    };
    let justified = compose(Align::FullyJustified);
    let ragged = compose(Align::Left);
    let (l, r) = (all_lines(&justified)[0], all_lines(&ragged)[0]);
    assert!(l.end_x > r.end_x + 1.0, "the text after the tab stretches: {} vs {}", l.end_x, r.end_x);
    let x_of = |l: &Line, byte: usize| l.glyphs.iter().find(|g| g.byte == byte && g.len > 0).map(|g| g.x).unwrap();
    for byte in 0..5 {
        assert!((x_of(l, byte) - x_of(r, byte)).abs() < 1e-6, "byte {byte} before the tab moved: {} vs {}", x_of(l, byte), x_of(r, byte));
    }
}

#[test]
fn list_first_line_wraps_at_the_column_edge_after_its_label() {
    use designcraft_doc::{ListType, TabStop};
    // A hanging indent (left 18, first line −18): the label sits at the column start, a tab
    // after it reaches the left indent (an implicit stop when no explicit stop comes first), and
    // the first line wraps at the same right edge as the others.
    let right_edge = |l: &Line, source: &str| {
        let space = |g: &&PlacedGlyph| g.len > 0 && source.get(g.byte..).and_then(|s| s.chars().next()).is_some_and(char::is_whitespace);
        l.glyphs.iter().filter(|g| g.visible && !space(g)).map(|g| g.x + g.adv).fold(0.0, f64::max)
    };
    let text_start = |l: &Line| l.glyphs.iter().find(|g| g.len > 0 && g.visible).map_or(f64::NAN, |g| g.x);
    let stop = |position: f64| TabStop { position, align: TabAlign::Left, leader: String::new(), align_on: String::new() };
    let text = format!("{LOREM}\n{LOREM}");
    // (list, separator, explicit tab stops, where line 0's text starts past the column start:
    // None = right after the label, wherever that is).
    let cases = [
        (ListType::Bullets, "\t", None, Some(18.0)),
        (ListType::Numbers, "\t", None, Some(18.0)),
        (ListType::Numbers, "\t", Some(vec![stop(12.0)]), Some(12.0)),
        (ListType::Numbers, "\t", Some(vec![stop(30.0)]), Some(18.0)),
        (ListType::Bullets, " ", None, None),
        (ListType::Numbers, "\u{2003}", None, None),
    ];
    // Justified too: only the text after the tab stretches (#284).
    for (align, (list, sep, tabs, first_at)) in [Align::Left, Align::LeftJustified].into_iter().flat_map(|a| cases.clone().map(|c| (a, c))) {
        let para = ParaAttrs {
            align: Some(align),
            list_type: Some(list),
            list_separator: Some(sep.into()),
            left_indent: Some(18.0),
            first_line_indent: Some(-18.0),
            tabs: tabs.clone(),
            ..Default::default()
        };
        let (d, sid, _) = doc_with(&text, Rect::new(36.0, 36.0, 300.0, 400.0), para);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let col = cs.frames[0].columns[0];
        let lines = &cs.frames[0].lines;
        let what = format!("{align:?} {list:?} {sep:?} {tabs:?}");
        assert!(lines.len() >= 6, "{what}: {} lines", lines.len());
        for (i, l) in lines.iter().enumerate() {
            let right = right_edge(l, &text);
            assert!(right <= col.x1 + 0.01, "{what}: line {i} ends at {right}, past the column's {}", col.x1);
            let start = text_start(l) - col.x0;
            if !l.first_in_para {
                assert!((start - 18.0).abs() < 0.01, "{what}: line {i} text starts at {start}, not the left indent");
            } else if let Some(at) = first_at {
                assert!((start - at).abs() < 0.01, "{what}: line {i} text starts at {start}, not {at}");
            } else {
                assert!(start > 0.0, "{what}: line {i} text starts at {start}");
            }
            if l.first_in_para {
                assert!(l.glyphs.first().is_some_and(|g| g.len == 0 && (g.x - col.x0).abs() < 0.01), "{what}: the label leads line {i}");
            }
        }
    }
}

/// Lines of `text` set in a frame `width` wide, with `tracking` on every character.
fn tracked_lines(text: &str, width: f64, para: ParaAttrs, tracking: f64) -> Vec<Line> {
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, width, 4000.0), para);
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.tracking = Some(tracking));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset(), "overset at width {width}");
    all_lines(&cs).into_iter().cloned().collect()
}

#[test]
fn a_word_longer_than_the_line_breaks_at_the_column_edge() {
    use designcraft_doc::Composer;
    let word = "n".repeat(60);
    let long = format!("Then {word} and on");
    for tracking in [0.0, 740.0] {
        // Natural advances, from one unbroken line.
        let natural: HashMap<usize, f64> =
            tracked_lines(&long, 1e5, ParaAttrs::default(), tracking)[0].glyphs.iter().map(|g| (g.byte, g.adv)).collect();
        for composer in [Composer::Paragraph, Composer::SingleLine] {
            for align in [Align::Left, Align::LeftJustified] {
                let para = ParaAttrs { composer: Some(composer), align: Some(align), hyphenate: Some(false), ..Default::default() };
                let lines = tracked_lines(&long, 72.0, para, tracking);
                let what = format!("{composer:?} {align:?} tracking {tracking}");
                assert!(lines.len() >= 4, "{what}: {} lines", lines.len());
                for (n, l) in lines.iter().enumerate() {
                    let ink: Vec<_> = l.glyphs.iter().filter(|g| g.visible && g.adv > 0.0).collect();
                    let right = ink.iter().map(|g| g.x + g.adv.min(natural[&g.byte])).fold(l.x0, f64::max);
                    // As in InDesign, the tracking after the last glyph of a line hangs: it doesn't have to fit.
                    // A justified line that isn't the paragraph's last is shrunk flush instead.
                    let flush = align == Align::LeftJustified && n + 1 < lines.len();
                    let trailing = if flush { 0.0 } else { tracking / 1000.0 * 12.0 };
                    assert!(
                        l.end_x - trailing <= l.x1 + 0.02 && right - trailing <= l.x1 + 0.02,
                        "{what}: line {:?} ends at {} past {}",
                        l.range,
                        l.end_x,
                        l.x1
                    );
                    for w in ink.windows(2) {
                        assert!(w[1].x >= w[0].x + natural[&w[0].byte] - 1e-6, "{what}: glyphs overlap at {}", w[1].byte);
                    }
                }
            }
        }
    }
}

#[test]
fn a_web_address_breaks_after_a_dot_between_letters_but_a_decimal_stays_whole() {
    use designcraft_doc::Composer;
    let width = |t: &str| {
        let l = &tracked_lines(t, 1e5, ParaAttrs::default(), 0.0)[0];
        l.end_x - l.x0
    };
    let host = "visit example.org/x1";
    let measure = width("visit example.") + 1.0;
    for composer in [Composer::Paragraph, Composer::SingleLine] {
        let para = ParaAttrs { composer: Some(composer), ..Default::default() };
        let lines = tracked_lines(host, measure, para.clone(), 0.0);
        assert_eq!(&host[lines[0].range.clone()].trim_end(), &"visit example.", "{composer:?}");
        let dec = "pay 12.50 now";
        let lines = tracked_lines(dec, width("pay 12.") + 1.0, para.clone(), 0.0);
        assert!(lines.iter().all(|l| !dec[l.range.clone()].trim().ends_with('.')), "{composer:?}");
        let para = ParaAttrs { hyphenate: Some(false), ..para };
        for (text, head) in
            [("see the e.g. note", "see the e."), ("made in the U.S.A. today", "made in the U."), ("she holds a Ph.D. now", "she holds a Ph.")]
        {
            let lines = tracked_lines(text, width(head) + 1.0, para.clone(), 0.0);
            let words: Vec<_> = lines.iter().flat_map(|l| text[l.range.clone()].split_whitespace()).collect();
            assert_eq!(words, text.split_whitespace().collect::<Vec<_>>(), "{composer:?}");
        }
    }
}

#[test]
fn accented_abbreviations_stay_whole_in_both_composers() {
    use designcraft_doc::Composer;
    for composer in [Composer::Paragraph, Composer::SingleLine] {
        let para = ParaAttrs { composer: Some(composer), hyphenate: Some(false), ..Default::default() };
        for prefix in ["Pé", "Pe\u{301}"] {
            let head = format!("read {prefix}.");
            let wide = tracked_lines(&head, 1e5, para.clone(), 0.0);
            let width = wide[0].end_x - wide[0].x0 + 1.0;
            let text = format!("{head}Do now");
            let lines = tracked_lines(&text, width, para.clone(), 0.0);
            let words: Vec<_> = lines.iter().flat_map(|l| text[l.range.clone()].split_whitespace()).collect();
            assert_eq!(words, text.split_whitespace().collect::<Vec<_>>(), "{composer:?}: {text}");
        }
    }
}

#[test]
fn dot_break_counts_source_letters_once_per_shaping_cluster() {
    // Model a ligature on either side of the dot, including a multibyte letter.
    let text = "aéb.De";
    let mut glyphs = shape_for_script_test(text);
    glyphs.retain(|g| g.len > 0 && !matches!(g.byte, 1 | 6));
    glyphs[0].len = "aé".len();
    glyphs[3].len = "De".len();
    assert!(breaker::dot_break(text, &glyphs, 2));
    glyphs[0].len = 2; // Ends inside é.
    assert!(!breaker::dot_break(text, &glyphs, 2));

    let text = "Pe\u{301}.Do";
    let mut glyphs = shape_for_script_test(text);
    glyphs.retain(|g| g.len > 0 && g.byte != 2);
    let base = glyphs.iter().position(|g| g.byte == 1 && g.len > 0).unwrap();
    glyphs[base].len = "e\u{301}".len();
    let mut extra = glyphs[base].clone();
    extra.len = 0;
    glyphs.insert(base + 1, extra);
    let dot = glyphs.iter().position(|g| g.ch == '.').unwrap();
    assert!(!breaker::dot_break(text, &glyphs, dot));
}

#[test]
fn a_line_that_exactly_fills_the_measure_fits() {
    use designcraft_doc::Composer;
    let text = "#knowyourplastic";
    let one = &tracked_lines(text, 1e5, ParaAttrs::default(), 0.0)[0];
    // The measure a rounding error short of the natural width.
    let width = one.end_x - one.x0 - 0.005;
    for composer in [Composer::Paragraph, Composer::SingleLine] {
        for align in [Align::Left, Align::LeftJustified] {
            let para = ParaAttrs { composer: Some(composer), align: Some(align), ..Default::default() };
            let lines = tracked_lines(text, width, para, 0.0);
            assert_eq!(lines.len(), 1, "{composer:?} {align:?}: {:?}", lines.iter().map(|l| l.range.clone()).collect::<Vec<_>>());
        }
    }
}

#[test]
fn trailing_word_overrun_is_tolerated() {
    use designcraft_doc::Composer;
    let text = "nu nu nun";
    // Natural advance of the whole line, from one that cannot break.
    let one = &tracked_lines(text, 1e5, ParaAttrs::default(), 0.0)[0];
    let natural = one.end_x - one.x0;
    // Advances of the last word together with the space before it: the basis of the allowance.
    let last_space = one.glyphs.iter().rposition(|g| g.rendered_char == ' ').unwrap();
    let trailing: f64 = one.glyphs[last_space..].iter().map(|g| g.adv).sum();
    let fits_one_line = |w: f64| {
        let para = ParaAttrs { composer: Some(Composer::SingleLine), align: Some(Align::Left), hyphenate: Some(false), ..Default::default() };
        tracked_lines(text, w, para, 0.0).len() == 1
    };
    // Narrowest frame that still keeps the line whole (lo breaks, hi fits).
    let (mut lo, mut hi) = (0.0, natural);
    assert!(fits_one_line(hi), "the natural width must fit on one line");
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if fits_one_line(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let minimal = hi;
    assert!(minimal < natural - 0.1, "single-line composer needs {minimal}; a 1% allowance fits about {}", natural - 0.01 * trailing);
    assert!(minimal >= natural - 0.01 * trailing - 0.01, "tolerance too large: {minimal} vs natural {natural}, trailing {trailing}");
}

/// The narrowest frame width that still sets `text` on one line, to 0.01 pt.
fn one_line_width(text: &str, para: &ParaAttrs) -> f64 {
    let mut hi = 100.0;
    while tracked_lines(text, hi, para.clone(), 0.0).len() != 1 {
        hi *= 2.0;
        assert!(hi < 1e7, "no one-line width found for {text:?}");
    }
    let mut lo = if hi > 100.0 { hi / 2.0 } else { 0.0 };
    while hi - lo > 0.01 {
        let mid = (lo + hi) / 2.0;
        if tracked_lines(text, mid, para.clone(), 0.0).len() == 1 {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// With optical margin alignment, the paragraph's last glyph hangs into the right margin, and a
/// line that fits only because of that hang must be accepted: the ragged fill glue and the
/// paragraph-end break measure the line with the final glyph's hang (#3036).
#[test]
fn last_glyph_hangs_at_paragraph_end() {
    use designcraft_doc::Composer;
    for (text, align) in [("Harbour light,", Align::Right), ("nu nu nu.", Align::Left)] {
        for composer in [Composer::Paragraph, Composer::SingleLine] {
            let on =
                ParaAttrs { align: Some(align), optical_margin: Some(true), hyphenate: Some(false), composer: Some(composer), ..Default::default() };
            let off = ParaAttrs { align: Some(align), hyphenate: Some(false), composer: Some(composer), ..Default::default() };
            let w_on = one_line_width(text, &on);
            let w_off = one_line_width(text, &off);
            assert!(w_on < w_off - 0.01, "{text} {composer:?}: optical margin on still needs the full {w_on}, off needs {w_off}");
        }
    }
}

// ---------- split columns ----------

/// A story of a body paragraph, `split` paragraphs in split columns and `after` body paragraphs.
/// Returns the index of the first split paragraph.
fn split_doc(split: usize, after: usize, rect: Rect, cfg: (u32, f64, f64)) -> (Document, StoryId, ItemId, usize) {
    let mut paras: Vec<&str> = vec![LOREM; 1 + split + after];
    paras[0] = "An introduction set at the full measure of the column, before the split block.";
    let (mut d, sid, fid) = doc_with(&paras.join("\n"), rect, ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    for p in &mut st.paras[1..=split] {
        p.para.span_columns = Some(SpanColumns::Split(cfg.0));
        p.para.split_inside_gutter = Some(cfg.1);
        p.para.split_outside_gutter = Some(cfg.2);
    }
    (d, sid, fid, 1)
}

/// The sub-columns of `col`: (x0, x1) of each.
fn sub_columns(col: Rect, (n, inside, outside): (u32, f64, f64)) -> Vec<(f64, f64)> {
    let w = (col.width() - 2.0 * outside - inside * (n - 1) as f64) / n as f64;
    (0..n).map(|k| col.x0 + outside + k as f64 * (w + inside)).map(|x| (x, x + w)).collect()
}

/// The split paragraphs' lines, by sub-column.
fn split_lines<'a>(ft: &'a FrameText, paras: std::ops::Range<usize>, subs: &[(f64, f64)]) -> Vec<Vec<&'a Line>> {
    let mut by_sub = vec![Vec::new(); subs.len()];
    for l in ft.lines.iter().filter(|l| paras.contains(&l.para)) {
        let k = subs.iter().position(|&(x0, x1)| (l.x0 - x0).abs() < 1e-6 && (l.x1 - x1).abs() < 1e-6);
        let k = k.unwrap_or_else(|| panic!("line of para {} at {}..{} is in no sub-column of {subs:?}", l.para, l.x0, l.x1));
        by_sub[k].push(l);
    }
    by_sub
}

#[test]
fn split_paragraphs_are_set_in_balanced_sub_columns() {
    for cfg in [(2, 12.0, 10.0), (3, 6.0, 0.0)] {
        let (d, sid, _, s) = split_doc(2, 1, Rect::new(0.0, 0.0, 400.0, 700.0), cfg);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(!cs.is_overset());
        let ft = &cs.frames[0];
        assert_no_overlap(ft);
        let by_sub = split_lines(ft, s..s + 2, &sub_columns(ft.columns[0], cfg));
        let counts: Vec<usize> = by_sub.iter().map(Vec::len).collect();
        assert!(counts.iter().all(|&n| n > 0), "{cfg:?}: {counts:?}");
        assert!(counts.iter().max().unwrap() - counts.iter().min().unwrap() <= 1, "{cfg:?}: balanced {counts:?}");
        // Every sub-column starts on the same baseline, below the paragraph before the block.
        let firsts: Vec<f64> = by_sub.iter().map(|v| v[0].baseline).collect();
        assert!(firsts.iter().all(|b| (b - firsts[0]).abs() < 1e-6), "{cfg:?}: {firsts:?}");
        let intro = ft.lines.iter().filter(|l| l.para == 0).map(|l| line_box(l).1).fold(f64::NEG_INFINITY, f64::max);
        assert!(firsts[0] > intro && firsts[0] < intro + 20.0, "{cfg:?}: block at {} after {intro}", firsts[0]);
        // The text after the block continues at the full measure below its deepest sub-column.
        let bottom = by_sub.iter().flatten().map(|l| line_box(l).1).fold(f64::NEG_INFINITY, f64::max);
        let next = ft.lines.iter().find(|l| l.para == s + 2).unwrap();
        assert!(line_box(next).0 >= bottom - 0.5 && line_box(next).0 < bottom + 20.0, "{cfg:?}: {} after {bottom}", line_box(next).0);
        assert!((next.x0 - ft.columns[0].x0).abs() < 1e-6 && (next.x1 - ft.columns[0].x1).abs() < 1e-6);
    }
}

#[test]
fn split_block_in_the_second_column_and_at_the_story_end() {
    let cfg = (2, 12.0, 0.0);
    let (mut d, sid, fid, s) = split_doc(3, 0, Rect::new(0.0, 0.0, 540.0, 400.0), cfg);
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
    d.story_mut(sid).unwrap().paras[s].para.start_paragraph = Some(StartParagraph::NextColumn);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let ft = &cs.frames[0];
    assert_no_overlap(ft);
    assert!(ft.lines.iter().filter(|l| l.para >= s).all(|l| l.column == 1));
    let by_sub = split_lines(ft, s..s + 3, &sub_columns(ft.columns[1], cfg));
    // Nothing follows the block: it fills its first sub-column to the bottom of the frame, then
    // the next.
    let (a, b) = (&by_sub[0], &by_sub[1]);
    assert!(!a.is_empty() && !b.is_empty() && a.len() > b.len() + 1, "{} and {} lines", a.len(), b.len());
    let low = a.last().unwrap();
    assert!(low.baseline + low.descent > 400.0 - low.leading, "the first sub-column ends at {}", low.baseline);
    assert!((a[0].baseline - b[0].baseline).abs() < 1e-6);
}

#[test]
fn split_block_flows_into_the_next_column() {
    let cfg = (2, 12.0, 0.0);
    let (mut d, sid, fid, s) = split_doc(6, 1, Rect::new(0.0, 0.0, 540.0, 200.0), cfg);
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let ft = &cs.frames[0];
    assert_no_overlap(ft);
    for c in 0..2 {
        let in_col: Vec<&Line> = ft.lines.iter().filter(|l| l.column == c as u32).collect();
        let lines: Vec<&Line> = in_col.iter().copied().filter(|l| (s..s + 6).contains(&l.para)).collect();
        let subs = sub_columns(ft.columns[c], cfg);
        assert!(subs.iter().all(|&(x0, x1)| lines.iter().any(|l| (l.x0 - x0).abs() < 1e-6 && (l.x1 - x1).abs() < 1e-6)), "column {c}");
    }
    // The block continues at the top of the second column.
    let top = ft.lines.iter().find(|l| l.column == 1).unwrap();
    assert!((s..s + 6).contains(&top.para) && top.baseline < 20.0);
}

/// Each paragraph's list label as text: its label glyphs (laid before the paragraph's own text)
/// matched back to characters of the label font; tabs and other invisible glyphs are skipped.
fn list_labels(cs: &ComposedStory, alphabet: &str) -> Vec<String> {
    all_lines(cs)
        .iter()
        .filter(|l| l.first_in_para)
        .map(|l| {
            l.glyphs
                .iter()
                .take_while(|g| g.len == 0)
                .filter(|g| g.visible)
                .map(|g| alphabet.chars().find(|c| g.face.glyph_for(*c) == g.gid).unwrap_or('?'))
                .collect()
        })
        .collect()
}

const LABEL_CHARS: &str = "0123456789ABCDIVXabcdivx.\u{2022} Tabel";

fn numbered(style: designcraft_doc::NumberStyle, expression: &str) -> ParaAttrs {
    ParaAttrs {
        list_type: Some(designcraft_doc::ListType::Numbers),
        number_style: Some(style),
        number_expression: Some(expression.into()),
        ..Default::default()
    }
}

#[test]
fn numbered_lists_follow_their_format_and_expression() {
    use designcraft_doc::NumberStyle as N;
    let cases: [(N, &str, [&str; 3]); 4] = [
        (N::UpperLetters, "^#.^t", ["A.", "B.", "C."]),
        (N::LowerRoman, "^#.^t", ["i.", "ii.", "iii."]),
        (N::ArabicThreeDigits, "^#.^t", ["001.", "002.", "003."]),
        (N::Arabic, "Tabel ^#^t", ["Tabel 1", "Tabel 2", "Tabel 3"]),
    ];
    for (style, expression, want) in cases {
        let (d, sid, _) = doc_with("One\nTwo\nThree", Rect::new(0.0, 0.0, 300.0, 300.0), numbered(style, expression));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert_eq!(list_labels(&cs, LABEL_CHARS), want, "{style:?} {expression}");
    }
}

#[test]
fn numbering_from_the_largest_start_number_does_not_overflow() {
    let (mut d, sid, _) = doc_with("One\nTwo", Rect::new(0.0, 0.0, 300.0, 300.0), numbered(designcraft_doc::NumberStyle::Arabic, "^#."));
    d.story_mut(sid).unwrap().paras[0].para.start_at = Some(Some(u32::MAX));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let max = format!("{}.", u32::MAX);
    assert_eq!(list_labels(&cs, LABEL_CHARS), [max.clone(), max]);
}

#[test]
fn empty_paragraphs_get_no_bullet_or_number() {
    let bullets = ParaAttrs { list_type: Some(designcraft_doc::ListType::Bullets), ..Default::default() };
    let (d, sid, _) = doc_with("One\n\nTwo\n", Rect::new(0.0, 0.0, 300.0, 300.0), bullets);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(list_labels(&cs, LABEL_CHARS), ["\u{2022}", "", "\u{2022}", ""]);
    // An empty paragraph doesn't use up a number, in a story's own list or a named one.
    for name in ["", "Steps"] {
        let attrs = ParaAttrs { list_name: Some(name.into()), ..numbered(designcraft_doc::NumberStyle::Arabic, "^#.^t") };
        let (mut d, sid, _) = doc_with("One\n\nTwo\n", Rect::new(0.0, 0.0, 300.0, 300.0), attrs);
        if !name.is_empty() {
            d.settings.lists.push(designcraft_doc::NumberedList { name: name.into(), continue_across_stories: false });
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert_eq!(list_labels(&cs, LABEL_CHARS), ["1.", "", "2.", ""], "list `{name}`");
    }
}

#[test]
fn tight_word_spacing_does_not_isolate_a_word() {
    // A narrow word-spacing range (100–105%) with some letter spacing and glyph scaling, no
    // hyphenation: lines that need more stretch must open their word spaces, not letter-space a
    // single word across the measure.
    let para = ParaAttrs {
        align: Some(Align::LeftJustified),
        hyphenate: Some(false),
        first_line_indent: Some(9.0),
        word_space_min: Some(1.0),
        word_space_desired: Some(1.03),
        word_space_max: Some(1.05),
        letter_space_min: Some(-0.05),
        letter_space_max: Some(0.05),
        glyph_scale_min: Some(0.99),
        glyph_scale_max: Some(1.01),
        ..Default::default()
    };
    // Short words: any two fit on a line together.
    let text = CORPUS[..2].join(" ");
    for w in (200..=320).step_by(5) {
        let (d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, w as f64, 20000.0), para.clone());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        for l in &lines[..lines.len() - 1] {
            let words = text[l.range.clone()].split_whitespace().count();
            assert!(words > 1, "width {w}: a single-word line {:?}", &text[l.range.clone()]);
        }
    }
}

#[test]
fn fixed_width_spaces_do_not_stretch_on_justified_lines() {
    // Long words in a narrow column: lines stretch past the maximum word spacing. Only the word
    // spaces take that stretch; em, en and thin spaces keep their width.
    let words = ["characteristically", "misunderstanding", "unquestionably", "responsibility", "administration", "photographer"];
    let seps = [" ", "\u{2003}", " ", "\u{2002}", " ", "\u{2009}"];
    let text: String = (0..60).map(|i| format!("{}{}", words[i % words.len()], seps[i % seps.len()])).collect();
    let text = text.trim_end().to_string();
    let fixed = |c: char| matches!(c, '\u{2003}' | '\u{2002}' | '\u{2009}');
    // (character, advance) of each fixed space, per line, and whether the line ends the paragraph.
    let spaces = |align: Align, w: f64| -> Vec<(Vec<(char, f64)>, bool)> {
        let para = ParaAttrs { align: Some(align), hyphenate: Some(false), ..Default::default() };
        let (d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, w, 20000.0), para);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs)
            .iter()
            .map(|l| {
                let found = l.glyphs.iter().filter_map(|g| text[g.byte..].chars().next().filter(|&c| fixed(c)).map(|c| (c, g.adv))).collect();
                (found, l.last_in_para)
            })
            .collect()
    };
    let mut checked = 0;
    for w in [190.0, 230.0, 270.0] {
        let natural: Vec<(char, f64)> = spaces(Align::Left, w).into_iter().flat_map(|l| l.0).collect();
        for (found, last) in spaces(Align::LeftJustified, w) {
            if last {
                continue;
            }
            for (c, a) in found {
                let Some(&(_, n)) = natural.iter().find(|x| x.0 == c) else { continue };
                assert!((a - n).abs() < 1e-6, "width {w}: U+{:04X} is {a:.2} wide, not {n:.2}", c as u32);
                checked += 1;
            }
        }
    }
    assert!(checked > 5, "{checked} fixed spaces on justified lines");
}

#[test]
fn overlapping_grep_styles_combine_and_the_later_wins_per_attribute() {
    // #3761: the later GREP style replaced the earlier one where they overlapped, so the ® in
    // "Nori® LED" lost either the red or the underline depending on the rules' order.
    let text = "Nori® LED und Nori® allein";
    let g = |style: &str, pattern: &str| designcraft_doc::GrepStyle { style: style.into(), pattern: pattern.into() };
    let mark = text.find('®').unwrap();
    let led = text.find("LED").unwrap();
    let second_mark = text.rfind('®').unwrap();
    for (rules, want_mark_fill) in [
        (vec![g("rot", "Nori® LED"), g("hoch", "®")], "Red"),
        (vec![g("hoch", "®"), g("rot", "Nori® LED")], "Red"),
        (vec![g("rot", "Nori® LED"), g("hoch", "®"), g("blau", "®")], "Blue"),
    ] {
        let para = ParaAttrs { grep_styles: Some(rules.clone()), ..Default::default() };
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 400.0, 100.0), para);
        for (name, chars) in [
            ("rot", designcraft_doc::CharAttrs { fill: Some("Red".into()), ..Default::default() }),
            ("hoch", designcraft_doc::CharAttrs { underline: Some(true), ..Default::default() }),
            ("blau", designcraft_doc::CharAttrs { fill: Some("Blue".into()), ..Default::default() }),
        ] {
            std::sync::Arc::make_mut(&mut d.styles).character.push(designcraft_doc::CharacterStyle {
                name: name.into(),
                based_on: None,
                chars,
                shortcut: String::new(),
            });
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        let style = |b: usize| {
            let g = lines.iter().flat_map(|l| &l.glyphs).find(|g| g.byte == b).unwrap();
            &cs.styles[g.style as usize]
        };
        let names: Vec<&str> = rules.iter().map(|r| r.style.as_str()).collect();
        assert_eq!((style(mark).fill.as_str(), style(mark).underline), (want_mark_fill, true), "the first ® takes both styles: {names:?}");
        assert!(style(led).fill == "Red" && !style(led).underline, "the product name keeps only its own style: {names:?}");
        assert!(style(second_mark).fill != "Red" && style(second_mark).underline, "a lone ® is only underlined: {names:?}");
    }
}

#[test]
fn grep_style_in_the_documents_dialect_keeps_short_words_with_the_next() {
    // `\l` (lowercase letter) and `\h` (horizontal space) aren't Rust regex syntax; the style used
    // to be skipped silently.
    let text = "Мы и он в доме и в саду, а она у окна и с книгой в руках у стола.";
    let para = ParaAttrs {
        align: Some(Align::Left),
        grep_styles: Some(vec![designcraft_doc::GrepStyle { style: "nobreak".into(), pattern: r"\b\l{1,2}\h".into() }]),
        ..Default::default()
    };
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 70.0, 1000.0), para);
    let chars = designcraft_doc::CharAttrs { no_break: Some(true), ..Default::default() };
    std::sync::Arc::make_mut(&mut d.styles).character.push(designcraft_doc::CharacterStyle {
        name: "nobreak".into(),
        based_on: None,
        chars,
        shortcut: String::new(),
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!(lines.len() > 3);
    let short = |w: &str| w.chars().count() <= 2 && w.chars().all(char::is_lowercase);
    for l in &lines[..lines.len() - 1] {
        let last = text[l.range.clone()].split_whitespace().last().unwrap_or("");
        assert!(!short(last), "line ends with a short word: {:?}", &text[l.range.clone()]);
    }
}

// ---------- paragraph border and shading ----------

fn bordered(text: &str, rect: Rect, para: ParaAttrs) -> ComposedStory {
    let para = ParaAttrs { border_on: Some(true), border_weights: Some([1.0; 4]), ..para };
    let (d, sid, _) = doc_with(text, rect, para);
    compose_story(&d, sid, &ComposeOptions::default())
}

fn has_curves(bp: &designcraft_geom::BezPath) -> bool {
    bp.elements().iter().any(|e| matches!(e, designcraft_geom::PathEl::CurveTo(..) | designcraft_geom::PathEl::QuadTo(..)))
}

#[test]
fn rounded_border_corners_are_curves_and_dotted_borders_paint_their_gap_first() {
    use designcraft_geom::corners::{Corner, CornerShape};
    let rounded = [Corner { shape: CornerShape::Rounded, size: 6.0 }; 4];
    let cs = bordered("Boxed text", Rect::new(0.0, 0.0, 300.0, 200.0), ParaAttrs { border_corners: Some(rounded), ..Default::default() });
    let paths: Vec<_> = cs.frames[0].decos.iter().filter_map(|dc| dc.path.as_ref()).collect();
    assert_eq!(paths.len(), 1, "one stroked outline");
    assert!(has_curves(paths[0]));
    // Square corners: plain edges, no curves.
    let cs = bordered("Boxed text", Rect::new(0.0, 0.0, 300.0, 200.0), ParaAttrs::default());
    assert!(cs.frames[0].decos.iter().all(|dc| dc.path.is_none()));
    // A dotted border with a gap colour: the gap under the dots.
    let dotted = ParaAttrs { border_type: Some(designcraft_doc::StrokeType::Dotted), border_gap_color: Some("[Paper]".into()), ..Default::default() };
    let cs = bordered("Boxed text", Rect::new(0.0, 0.0, 300.0, 200.0), dotted);
    let colors: Vec<&str> = cs.frames[0].decos.iter().filter(|dc| dc.path.is_some()).map(|dc| dc.color.as_str()).collect();
    assert_eq!(colors, ["[Paper]", "[Black]"]);
}

/// The width of the widest border edge (the top and bottom edges span the box).
fn border_width(cs: &ComposedStory) -> f64 {
    cs.frames[0].decos.iter().filter(|dc| dc.color == "[Black]").map(|dc| dc.rect.width()).fold(0.0, f64::max)
}

#[test]
fn a_text_width_border_is_narrower_than_a_column_width_one() {
    let rect = Rect::new(0.0, 0.0, 300.0, 200.0);
    let column = border_width(&bordered("Short", rect, ParaAttrs::default()));
    let text = border_width(&bordered("Short", rect, ParaAttrs { border_width: Some(designcraft_doc::BoxWidth::Text), ..Default::default() }));
    assert!((column - 302.0).abs() < 1e-6, "column and both side strokes: {column}");
    assert!(text > 2.0 && text < 60.0, "text: {text}");
}

/// Edges of a plain border by frame column: (column, count).
fn edges_per_column(cs: &ComposedStory) -> Vec<usize> {
    let cols = &cs.frames[0].columns;
    cols.iter()
        .map(|c| {
            cs.frames[0].decos.iter().filter(|dc| dc.color == "[Black]" && dc.rect.center().x > c.x0 - 2.0 && dc.rect.center().x < c.x1 + 2.0).count()
        })
        .collect()
}

#[test]
fn a_split_paragraph_closes_its_border_in_each_column_only_when_set_to() {
    let text = format!("{LOREM} {LOREM}");
    let compose = |display: bool| {
        let para = ParaAttrs { border_on: Some(true), border_weights: Some([1.0; 4]), border_display_if_splits: Some(display), ..Default::default() };
        let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 400.0, 90.0), para);
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
        compose_story(&d, sid, &ComposeOptions::default())
    };
    let open = compose(false);
    assert!(open.frames[0].lines.iter().any(|l| l.column == 1), "the paragraph reaches the second column");
    // Open at the split: top and sides in the first column, sides and bottom in the second.
    assert_eq!(edges_per_column(&open), [3, 3]);
    assert_eq!(edges_per_column(&compose(true)), [4, 4]);
}

#[test]
fn consecutive_paragraphs_with_the_same_border_share_one_box() {
    let compose = |merge: bool| {
        let para = ParaAttrs { space_after: Some(10.0), border_merge: Some(merge), ..Default::default() };
        bordered("One\nTwo\nThree", Rect::new(0.0, 0.0, 300.0, 300.0), para)
    };
    let merged = compose(true);
    let edges: Vec<Rect> = merged.frames[0].decos.iter().filter(|dc| dc.color == "[Black]").map(|dc| dc.rect).collect();
    assert_eq!(edges.len(), 4, "one box: {edges:?}");
    let lines = &merged.frames[0].lines;
    let (first, last) = (&lines[0], &lines[lines.len() - 1]);
    let left = edges.iter().find(|r| r.height() > r.width()).unwrap();
    assert!((left.y0 - (first.baseline - first.ascent)).abs() < 1e-6 && (left.y1 - (last.baseline + last.descent)).abs() < 1e-6, "{left:?}");
    assert_eq!(compose(false).frames[0].decos.iter().filter(|dc| dc.color == "[Black]").count(), 12, "a box each");
}

#[test]
fn shading_clips_to_the_frame_and_can_stay_off_print() {
    let para = ParaAttrs {
        shading_on: Some(true),
        shading_offsets: Some([50.0; 4]),
        shading_clip: Some(true),
        shading_nonprinting: Some(true),
        ..Default::default()
    };
    let (d, sid, _) = doc_with("Shaded", Rect::new(0.0, 0.0, 300.0, 200.0), para);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let area = cs.frames[0].columns[0];
    let shade = &cs.frames[0].decos[0];
    assert!(shade.nonprinting);
    assert!(shade.rect.x0 >= area.x0 - 1e-6 && shade.rect.y0 >= area.y0 - 1e-6 && shade.rect.x1 <= area.x1 + 1e-6, "{:?} in {area:?}", shade.rect);
}

// ---------- span space, bullets and numbering ----------

#[test]
fn space_before_and_after_a_span_moves_the_span_and_the_text_below() {
    let at = |before: f64, after: f64| {
        let (mut d, sid, _, h) = span_doc(1, 1, Rect::new(0.0, 0.0, 600.0, 800.0));
        let p = &mut d.story_mut(sid).unwrap().paras[h].para;
        p.span_space_before = Some(before);
        p.span_space_after = Some(after);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let first = |pi: usize| cs.frames[0].lines.iter().find(|l| l.para == pi).map(|l| l.baseline).unwrap();
        (first(h), first(h + 1))
    };
    let (span0, below0) = at(0.0, 0.0);
    let (span1, below1) = at(24.0, 0.0);
    assert!((span1 - span0 - 24.0).abs() < 0.01, "{span0} → {span1}");
    assert!((below1 - below0 - 24.0).abs() < 0.01, "the text below moves with it");
    let (span2, below2) = at(0.0, 18.0);
    assert!((span2 - span0).abs() < 0.01 && (below2 - below0 - 18.0).abs() < 0.01, "{below0} → {below2}");
}

#[test]
fn span_space_applies_only_where_the_paragraph_spans_columns() {
    // Every paragraph spans with 12 pt span space after; the frame has `columns` columns.
    let tops = |columns: u32, span: bool| {
        let (mut d, sid, fid) = doc_with("One\nTwo\nThree", Rect::new(0.0, 0.0, 400.0, 400.0), ParaAttrs::default());
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = columns;
        for p in &mut d.story_mut(sid).unwrap().paras {
            if span {
                p.para.span_columns = Some(SpanColumns::Span(0));
            }
            p.para.span_space_after = Some(12.0);
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        first_lines(&cs).iter().map(|l| l.baseline).collect::<Vec<_>>()
    };
    let plain = tops(1, false);
    assert_eq!(plain.len(), 3);
    assert_eq!(tops(1, true), plain, "a span in a one-column frame adds no space");
    let spread = tops(3, true);
    let gap = |v: &[f64], i: usize| v[i + 1] - v[i];
    assert!((gap(&spread, 0) - gap(&plain, 0) - 12.0).abs() < 0.01, "{spread:?} vs {plain:?}");
}

/// The first line of each paragraph.
fn first_lines(cs: &ComposedStory) -> Vec<&Line> {
    all_lines(cs).into_iter().filter(|l| l.first_in_para).collect()
}

#[test]
fn a_right_aligned_number_ends_at_the_line_start() {
    use designcraft_doc::{ListAlign, ListType};
    let compose = |align: ListAlign| {
        let para = ParaAttrs {
            list_type: Some(ListType::Numbers),
            number_align: Some(align),
            left_indent: Some(36.0),
            first_line_indent: Some(-18.0),
            ..Default::default()
        };
        let (d, sid, _) = doc_with("Item", Rect::new(0.0, 0.0, 300.0, 200.0), para);
        compose_story(&d, sid, &ComposeOptions::default())
    };
    // The label "1.\t": its first two glyphs are the number and the full stop.
    let cs = compose(ListAlign::Left);
    let col = cs.frames[0].columns[0];
    let l = first_lines(&cs)[0];
    assert!((l.glyphs[0].x - (col.x0 + 18.0)).abs() < 0.01, "left: starts at the line start");
    let text_x = l.glyphs.iter().find(|g| g.len > 0).unwrap().x;
    let cs = compose(ListAlign::Right);
    let l = first_lines(&cs)[0];
    let end = l.glyphs[1].x + l.glyphs[1].adv;
    assert!((end - (col.x0 + 18.0)).abs() < 0.01, "right: ends at the line start ({end})");
    assert!((l.glyphs.iter().find(|g| g.len > 0).unwrap().x - text_x).abs() < 0.01, "the text stays at the tab stop");
}

#[test]
fn level_two_numbering_restarts_after_level_one() {
    let para = numbered(designcraft_doc::NumberStyle::Arabic, "^1.^#");
    let (mut d, sid, _) = doc_with("A\nB\nC\nD\nE", Rect::new(0.0, 0.0, 300.0, 300.0), para);
    for (p, level) in d.story_mut(sid).unwrap().paras.iter_mut().zip([1, 2, 2, 1, 2]) {
        p.para.list_level = Some(level);
    }
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    // `^1` is level 1's number, `^#` the paragraph's own level.
    assert_eq!(list_labels(&cs, LABEL_CHARS), ["1.1", "1.1", "1.2", "2.2", "2.1"]);
    // Without the restart, level 2 carries on.
    for p in &mut d.story_mut(sid).unwrap().paras {
        p.para.restart_numbers = Some(false);
    }
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(list_labels(&cs, LABEL_CHARS), ["1.1", "1.1", "1.2", "2.2", "2.3"]);
}

/// Numbered questions with an answer paragraph outside the list and a table between them are
/// numbered on through the story: a paragraph or table that isn't in the list doesn't end it.
/// Each one started the numbering again, so every question was "1." (#3732).
#[test]
fn numbering_carries_on_past_paragraphs_and_tables_outside_the_list() {
    let (mut d, sid, _) = doc_with("Q\nA\nQ\nQ", Rect::new(0.0, 0.0, 300.0, 300.0), numbered(designcraft_doc::NumberStyle::Arabic, "^#."));
    let story = d.story_mut(sid).unwrap();
    story.paras[1].para.list_type = Some(designcraft_doc::ListType::None);
    // A table between the second and the third question.
    story.insert_table(6, designcraft_doc::Table::new(1, 1, 1, 0, 0, 100.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let labels: Vec<String> = list_labels(&cs, LABEL_CHARS).into_iter().filter(|l| !l.is_empty()).collect();
    assert_eq!(labels, ["1.", "2.", "3."]);
}

/// A Paragraph Number cross-reference shows the number its paragraph is set with, also past a
/// paragraph outside the list and a table between the numbered ones (#3732): it counted only the
/// unbroken run of numbered paragraphs before its destination, so the second question was "1.".
#[test]
fn a_paragraph_number_cross_reference_shows_the_number_its_paragraph_is_set_with() {
    let (mut d, sid, _) = doc_with("Q\nA\nQ\nQ", Rect::new(0.0, 0.0, 300.0, 300.0), numbered(designcraft_doc::NumberStyle::Arabic, "^#."));
    let story = d.story_mut(sid).unwrap();
    story.paras[1].para.list_type = Some(designcraft_doc::ListType::None);
    story.insert_table(6, designcraft_doc::Table::new(1, 1, 1, 0, 0, 100.0));
    let questions: Vec<usize> = story.para_ranges().into_iter().filter(|r| story.text[r.clone()] == *"Q").map(|r| r.start).collect();
    assert_eq!(questions.len(), 3);
    let mut anchors: Vec<u64> = questions.iter().rev().map(|&at| story.insert_anchor(at, "Q")).collect();
    anchors.reverse();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let labels: Vec<String> = list_labels(&cs, LABEL_CHARS).into_iter().filter(|l| !l.is_empty()).collect();
    assert_eq!(labels, ["1.", "2.", "3."]);
    let shown: Vec<String> = anchors.iter().map(|&a| d.xref_values(a).unwrap().para_num).collect();
    assert_eq!(shown, labels);
}

/// A Paragraph Number cross-reference doesn't count a numbered paragraph that tracked changes
/// delete, as composition doesn't (#3732): "Q", a deleted "Gone", then "Q" numbers 1., 2.
#[test]
fn a_paragraph_number_cross_reference_skips_a_deleted_paragraph() {
    let (mut d, sid, _) = doc_with("Q\nGone\nQ", Rect::new(0.0, 0.0, 300.0, 300.0), numbered(designcraft_doc::NumberStyle::Arabic, "^#."));
    let story = d.story_mut(sid).unwrap();
    story.format_chars(2..7, |f| f.over.change = Some(designcraft_doc::ChangeMark::Deleted));
    assert_eq!(story.deleted_paras(&story.para_ranges()), [false, true, false]);
    let anchor = story.insert_anchor(7, "Q");
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let labels: Vec<String> = list_labels(&cs, LABEL_CHARS).into_iter().filter(|l| !l.is_empty()).collect();
    assert_eq!(labels, ["1.", "2."]);
    assert_eq!(d.xref_values(anchor).unwrap().para_num, "2.");
}

#[test]
fn the_tab_position_places_the_text_after_the_label() {
    use designcraft_doc::ListType;
    let compose = |tab: Option<f64>| {
        let para = ParaAttrs { list_type: Some(ListType::Bullets), list_tab: Some(tab), ..Default::default() };
        let (d, sid, _) = doc_with("Item", Rect::new(0.0, 0.0, 300.0, 200.0), para);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let col = cs.frames[0].columns[0];
        first_lines(&cs)[0].glyphs.iter().find(|g| g.len > 0).unwrap().x - col.x0
    };
    assert!((compose(Some(50.0)) - 50.0).abs() < 0.01);
    assert!((compose(None) - 36.0).abs() < 0.01, "the default tab stop");
}

#[test]
fn paragraph_mark_size_counts_in_its_line_auto_leading() {
    let gaps = |mark_size: f64| {
        let (mut d, sid, _) = doc_with("One\nTwo\nThree", Rect::new(36.0, 36.0, 300.0, 300.0), ParaAttrs::default());
        d.story_mut(sid).unwrap().format_chars(7..8, |f| f.over.size = Some(mark_size));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let b: Vec<f64> = all_lines(&cs).iter().map(|l| l.baseline).collect();
        assert_eq!(b.len(), 3);
        (b[1] - b[0], b[2] - b[1])
    };
    // A 12 pt line ending in a 14 pt return: 14 × 120% above it, the next line unchanged.
    let (above, below) = gaps(14.0);
    assert!((above - 16.8).abs() < 1e-6, "{above}");
    assert!((below - 14.4).abs() < 1e-6, "{below}");
    let (above, below) = gaps(12.0);
    assert!((above - 14.4).abs() < 1e-6, "{above}");
    assert!((below - 14.4).abs() < 1e-6, "{below}");
}

// Kenten settings, shatai, auto tate-chu-yoko, rotate roman, roman word break and grid settings.

/// The centre of a placed glyph's ink, relative to its line's baseline.
fn ink_centre(g: &PlacedGlyph) -> Point {
    let r = designcraft_geom::Shape::bounding_box(&*FontDb::global().outline(&g.face, g.gid));
    Point::new(g.x + (r.x0 + r.x1) / 2.0 * g.sx, g.y + (r.y0 + r.y1) / 2.0 * g.sy)
}

#[test]
fn kenten_sit_above_or_below_at_their_size_and_distance() {
    use designcraft_doc::cjk_settings::{KentenKind, KentenPosition};
    let (mut d, sid, _) = doc_with("AB", Rect::new(36.0, 36.0, 300.0, 100.0), ParaAttrs::default());
    let plain = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.len();
    let set = |d: &mut Document, position: KentenPosition| {
        d.story_mut(sid).unwrap().format_chars(0..2, |f| {
            f.over.kenten = Some(true);
            f.over.kenten_kind = Some(KentenKind::BlackCircle);
            f.over.kenten_size = Some(Some(8.0));
            f.over.kenten_x_scale = Some(1.5);
            f.over.kenten_distance = Some(2.0);
            f.over.kenten_position = Some(position);
        });
    };
    for position in [KentenPosition::AboveRight, KentenPosition::BelowLeft] {
        set(&mut d, position);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let l = &cs.frames[0].lines[0];
        let marks = &l.glyphs[plain..];
        assert_eq!(marks.len(), 2, "one mark per character");
        for (b, m) in l.glyphs[..plain].iter().zip(marks) {
            // 8 pt, 150% wide, in a run style of its own.
            assert!((m.sx - 8.0 / m.face.units_per_em() * 1.5).abs() < 1e-9 && (m.sy - 8.0 / m.face.units_per_em()).abs() < 1e-9);
            assert_ne!(m.style, b.style);
            assert_eq!(cs.styles[m.style as usize].size, 8.0);
            let (top, bottom) = b.face.em_box();
            let want_y = match position {
                KentenPosition::AboveRight => b.y - top * b.sy - 2.0 - 4.0,
                KentenPosition::BelowLeft => b.y - bottom * b.sy + 2.0 + 4.0,
            };
            let c = ink_centre(m);
            assert!((c.y - want_y).abs() < 1e-6, "{position:?}: {} vs {want_y}", c.y);
            assert!((c.x - (b.x + b.adv / 2.0)).abs() < 1e-6, "centred on its character");
        }
    }
}

#[test]
fn kenten_colour_is_its_own_run_style() {
    let (mut d, sid, _) = doc_with("AB", Rect::new(36.0, 36.0, 300.0, 100.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..2, |f| {
        f.over.kenten = Some(true);
        f.over.kenten_fill = Some("[Registration]".into());
        f.over.kenten_fill_tint = Some(Some(0.5));
    });
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let mark = l.glyphs.last().unwrap();
    let st = &cs.styles[mark.style as usize];
    assert_eq!((st.fill.as_str(), st.fill_tint), ("[Registration]", 0.5));
    assert!(st.kenten_mark.is_none() && !st.underline);
    assert_eq!(cs.styles[l.glyphs[0].style as usize].fill, "[Black]", "the text keeps its colour");
}

#[test]
fn shatai_matches_the_measured_matrices() {
    use crate::shatai::Shatai;
    let close = |a: [f64; 4], b: [f64; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3);
    let plain = Shatai { magnification: 0.2, angle: 60.0, adjust_rotation: false, adjust_tsume: false };
    assert!(close(plain.linear(true), [0.850, 0.0866, 0.0866, 0.950]), "{:?}", plain.linear(true));
    let turned = Shatai { magnification: 0.1, angle: 60.0, adjust_rotation: true, adjust_tsume: false };
    assert!(close(turned.linear(true), [0.9222, 0.0843, 0.0, 0.9759]), "{:?}", turned.linear(true));
    // In horizontal text the turn keeps the glyph's horizontal axis horizontal.
    assert!(turned.linear(false)[1].abs() < 1e-12);
}

#[test]
fn shatai_slants_glyphs_about_their_em_centre_and_fits_the_advance() {
    let (mut d, sid, _) = doc_with("AB", Rect::new(36.0, 36.0, 300.0, 100.0), ParaAttrs::default());
    let glyph = |d: &Document| {
        let cs = compose_story(d, sid, &ComposeOptions::default());
        let l = cs.frames[0].lines[0].clone();
        (cs.styles[l.glyphs[0].style as usize].clone(), l.glyphs[0].clone(), l.baseline)
    };
    let (_, before, _) = glyph(&d);
    d.story_mut(sid).unwrap().format_chars(0..2, |f| {
        f.over.shatai_magnification = Some(20.0);
        f.over.shatai_angle = Some(60.0);
        f.over.shatai_adjust_tsume = Some(false);
    });
    let (style, g, baseline) = glyph(&d);
    assert!((g.adv - before.adv).abs() < 1e-9, "without Adjust Tsume the advance stays");
    let xf = style.shatai_xf(&g, baseline).unwrap();
    // y down: the off-diagonal terms change sign.
    let [a, b, c, dd, _, _] = xf.as_coeffs();
    assert!((a - 0.85).abs() < 1e-3 && (b + 0.0866).abs() < 1e-3 && (c + 0.0866).abs() < 1e-3 && (dd - 0.95).abs() < 1e-3);
    let (top, bottom) = g.face.em_box();
    let centre = Point::new(g.x + g.face.advance(g.gid) * g.sx / 2.0, baseline + g.y - (top + bottom) / 2.0 * g.sy);
    assert!((xf * centre - centre).hypot() < 1e-9, "the em box centre stays put");
    // Adjust Tsume: the advance becomes the compressed em box's width.
    d.story_mut(sid).unwrap().format_chars(0..2, |f| f.over.shatai_adjust_tsume = Some(true));
    let (style, fitted, _) = glyph(&d);
    let sh = style.shatai.unwrap();
    let w = g.face.advance(g.gid) * g.sx;
    let want = before.adv + w * (sh.extent(false, w, (top - bottom) * g.sy) - 1.0);
    assert!((fitted.adv - want).abs() < 1e-9, "{} vs {want}", fitted.adv);
    // No shatai without magnification.
    d.story_mut(sid).unwrap().format_chars(0..2, |f| f.over.shatai_magnification = Some(0.0));
    assert!(glyph(&d).0.shatai.is_none());
}

/// Justification adds nothing between the glyphs of a tate-chu-yoko group and does not scale them:
/// they turn about one centre, so room between them set one digit lower than the other.
#[test]
fn justification_keeps_a_tate_chu_yoko_group_together() {
    // The centre each digit of the group turns about, along the line; the digits' positions; and
    // the first two glyphs' positions.
    let line = |text: &str, edit: &dyn Fn(&mut designcraft_doc::ParaAttrs)| {
        let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
        let lid = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 200.0, 200.0), lid, text, ParaFormat::default()).unwrap();
        let at = text.find("20").unwrap();
        let st = d.story_mut(sid).unwrap();
        st.format_chars(at..at + 2, |f| f.over.tate_chu_yoko = Some(true));
        st.vertical = true;
        st.paras[0].para.align = Some(designcraft_doc::Align::LeftJustified);
        edit(&mut st.paras[0].para);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let l = &cs.frames[0].lines[0];
        let turned: Vec<f64> = l.glyphs.iter().filter_map(|g| g.tcy.map(|t| g.x + t[0])).collect();
        let digits: Vec<f64> = l.glyphs.iter().filter(|g| g.tcy.is_some()).map(|g| g.x).collect();
        (turned, digits, l.glyphs[0].x, l.glyphs[1].x)
    };
    // Word spacing that cannot stretch, so the room goes to the letter gaps or the glyphs.
    let fixed_words = |p: &mut designcraft_doc::ParaAttrs| {
        p.word_space_min = Some(1.0);
        p.word_space_max = Some(1.0);
    };
    type Case<'a> = (&'a str, &'a str, Box<dyn Fn(&mut designcraft_doc::ParaAttrs)>);
    let cases: [Case; 3] = [
        // No word space: the single-word spread over every gap.
        ("the spread over every gap", "昭和の日本20年以降の政府は経済", Box::new(|_| {})),
        // A word space on the line: letter spacing within its maximum.
        (
            "letter spacing",
            "昭和 の日本20年以降の政府は経済",
            Box::new(move |p| {
                fixed_words(p);
                p.letter_space_max = Some(0.5);
            }),
        ),
        // Glyph scaling takes the room.
        (
            "glyph scaling",
            "昭和 の日本20年以降の政府は経済",
            Box::new(move |p| {
                fixed_words(p);
                p.glyph_scale_max = Some(1.5);
            }),
        ),
    ];
    for (name, text, edit) in &cases {
        let (turned, digits, first, second) = line(text, edit);
        assert_eq!(turned.len(), 2, "{name}");
        assert!((turned[0] - turned[1]).abs() < 1e-6, "{name}: the digits turn about {turned:?}");
        // The two digits share the group's em: half of 12 pt each.
        assert!((digits[1] - digits[0] - 6.0).abs() < 1e-6, "{name}: {digits:?}");
        // The line is stretched: the other glyphs took the room.
        assert!(second - first > 12.0 + 0.1, "{name}: {first} {second}");
    }
}

/// The breaker counts no shrink the line can't take: a tate-chu-yoko glyph isn't scaled, so a line
/// that would fit only by scaling its groups breaks earlier instead of running past the frame.
#[test]
fn a_line_is_not_broken_on_shrink_a_tate_chu_yoko_group_cannot_give() {
    // 12 pt characters and groups in turn, in a frame 100 pt along the line. Nine of them are
    // 108 pt: glyphs scaled to 90 % give 10.8 pt if the groups shrink too, and 6 pt at most if
    // only the characters do.
    let text = "昭20和21日22本23年24以25降26政27府28経29済30";
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 200.0, 200.0), lid, text, ParaFormat::default()).unwrap();
    let st = d.story_mut(sid).unwrap();
    // Each pair of digits is one group: it starts at a digit that follows a kanji.
    for (at, _) in text.char_indices().filter(|&(at, c)| c.is_ascii_digit() && !text[..at].ends_with(|p: char| p.is_ascii_digit())) {
        st.format_chars(at..at + 2, |f| f.over.tate_chu_yoko = Some(true));
    }
    st.vertical = true;
    let p = &mut st.paras[0].para;
    p.align = Some(designcraft_doc::Align::LeftJustified);
    p.word_space_min = Some(1.0);
    p.word_space_max = Some(1.0);
    p.glyph_scale_min = Some(0.9);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &cs.frames[0].lines;
    assert!(lines.len() > 1, "the text takes several lines");
    for (k, l) in lines.iter().enumerate() {
        let (first, last) = (l.glyphs.first().unwrap(), l.glyphs.last().unwrap());
        let extent = last.x + last.adv - first.x;
        assert!(extent <= 100.0 + 1e-6, "line {k} is {extent} pt in a 100 pt frame");
    }
}

/// Mojikumi spaces a tate-chu-yoko group as one ideograph (InDesign 20.4.1, observed with its
/// default set): no aki between the group and the ideographs around it, and after the group the
/// aki an ideograph takes before roman text.
#[test]
fn mojikumi_spaces_a_tate_chu_yoko_group_as_an_ideograph() {
    // Glyph positions along the line by byte offset; `tcy` marks the two characters after the first.
    let xs = |text: &str, tcy: bool| {
        let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
        let lid = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(100.0, 100.0, 200.0, 400.0), lid, text, ParaFormat::default()).unwrap();
        let st = d.story_mut(sid).unwrap();
        st.vertical = true;
        st.paras[0].para.mojikumi = Some("LineEndAllOneHalfEmEnum".into());
        if tcy {
            st.format_chars(3..5, |f| f.over.tate_chu_yoko = Some(true));
        }
        let gs = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.clone();
        move |byte: usize| gs.iter().find(|g| g.byte == byte).unwrap().x
    };
    let em = 12.0;
    // Without the mark the digits are roman text: a quarter em before and after them.
    let plain = xs("和20年", false);
    assert!(plain(3) - plain(0) > em + 1.0 && plain(5) - plain(3) > em + 1.0, "{} {} {}", plain(0), plain(3), plain(5));
    // The group follows the ideograph an em on, and the next ideograph follows the group an em on.
    let group = xs("和20年", true);
    assert!((group(3) - group(0) - em).abs() < 1e-6 && (group(5) - group(3) - em).abs() < 1e-6, "{} {} {}", group(0), group(3), group(5));
    // Roman text after the group is spaced as after an ideograph.
    let (after_group, after_ideograph) = (xs("和20ab", true), xs("和年ab", false));
    assert!(((after_group(5) - after_group(3)) - (after_ideograph(6) - after_ideograph(3))).abs() < 1e-6);
    assert!(after_group(5) - after_group(3) > em + 1.0, "{} {}", after_group(3), after_group(5));
}

#[test]
fn auto_tate_chu_yoko_takes_short_digit_runs_in_vertical_text() {
    let text = "令和12年と1234年と123";
    let (mut d, sid, _) = doc_with(text, Rect::new(100.0, 100.0, 200.0, 400.0), ParaAttrs { auto_tcy: Some(3), ..Default::default() });
    let glyphs = |d: &Document| compose_story(d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.clone();
    assert!(glyphs(&d).iter().all(|g| g.tcy.is_none()), "horizontal text has none");
    d.story_mut(sid).unwrap().vertical = true;
    let gs = glyphs(&d);
    let at = |s: &str| text.find(s).unwrap();
    let tcy: Vec<&PlacedGlyph> = gs.iter().filter(|g| g.tcy.is_some()).collect();
    let two = at("12年");
    let three = text.rfind("123").unwrap();
    assert_eq!(tcy.iter().map(|g| g.byte).collect::<Vec<_>>(), [two, two + 1, three, three + 1, three + 2], "2 and 3 digits, not 4");
    // Each group takes one em along the line; three digits are narrowed to fit across it.
    let em = tcy[0].tcy.unwrap()[2];
    assert!((tcy[..2].iter().map(|g| g.adv).sum::<f64>() - em).abs() < 1e-6);
    let plain = gs.iter().find(|g| g.byte == at("1234")).unwrap();
    assert!(tcy[2].sx < plain.sx, "{} {}", tcy[2].sx, plain.sx);
    let [_, left, _] = tcy[2].tcy.unwrap();
    assert!(left >= -em / 2.0 - 1e-6, "the narrowed group stays within the em");
    // Roman letters too, with Include Roman.
    let text2 = "縦AB横";
    let (mut d, sid, _) = doc_with(text2, Rect::new(100.0, 100.0, 200.0, 400.0), ParaAttrs { auto_tcy: Some(2), ..Default::default() });
    d.story_mut(sid).unwrap().vertical = true;
    let count = |d: &Document| compose_story(d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.iter().filter(|g| g.tcy.is_some()).count();
    assert_eq!(count(&d), 0);
    d.story_mut(sid).unwrap().paras[0].para.auto_tcy_include_roman = Some(true);
    assert_eq!(count(&d), 2);
}

#[test]
fn rotate_roman_stands_half_width_characters_upright() {
    let (mut d, sid, _) = doc_with("縦書きLatin", Rect::new(100.0, 100.0, 200.0, 400.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().vertical = true;
    let latin_upright = |d: &Document| {
        let cs = compose_story(d, sid, &ComposeOptions::default());
        cs.frames[0].lines[0].glyphs.iter().filter(|g| g.len > 0 && g.byte >= "縦書き".len()).all(|g| g.upright)
    };
    assert!(!latin_upright(&d));
    d.story_mut(sid).unwrap().paras[0].para.rotate_roman = Some(true);
    assert!(latin_upright(&d));
}

#[test]
fn roman_word_break_breaks_inside_words_without_hyphens() {
    let para = ParaAttrs { composer: Some(designcraft_doc::Composer::SingleLine), hyphenate: Some(false), ..Default::default() };
    let first_line = |rwb: bool| {
        let (d, sid, _) = doc_with("ab cdefghijklm", Rect::new(0.0, 0.0, 40.0, 300.0), ParaAttrs { roman_word_break: Some(rwb), ..para.clone() });
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        assert!(lines.iter().all(|l| !l.hyphenated && l.end_x <= l.x1 + 0.5));
        lines[0].range.clone()
    };
    assert_eq!(first_line(false), 0..3, "the word moves down whole");
    assert!(first_line(true).end > 3, "the line fills with part of the word");
}

/// Composed lines of a story in a frame with a 12 pt baseline grid; returns them and the grid.
fn grid_doc(text: &str, para: ParaAttrs, edit: impl FnOnce(&mut Document, StoryId)) -> (Vec<Line>, (f64, f64)) {
    let (mut d, sid, fid) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 400.0), para);
    if let Some(tf) = d.item_mut(fid).and_then(|i| i.text_frame_mut()) {
        tf.options.baseline_grid = Some(designcraft_doc::FrameBaselineGrid::new(0.0, 12.0));
    }
    edit(&mut d, sid);
    // Vertical frames have no baseline grid.
    let grid = frame_specs(&d, sid)[0].grid.unwrap_or((0.0, 12.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    (all_lines(&cs).into_iter().cloned().collect(), grid)
}

/// The em box centre of a line's first glyph (as the composer measures it), y down.
fn em_centre(l: &Line) -> f64 {
    let g = &l.glyphs[0];
    l.baseline + g.y + em_top_of(g) + g.face.units_per_em() * g.sy / 2.0
}

/// A glyph's em box top below its baseline (negative: above), y down: the font's own ideographic
/// em box, else placed by the ascender and descender proportions.
fn em_top_of(g: &PlacedGlyph) -> f64 {
    let (a, b) = g.face.vertical_metrics();
    g.face.ideographic_em_box().map_or(-a / (a + b) * g.face.units_per_em() * g.sy, |(top, _)| -top * g.sy)
}

/// A line aligned by its em box is placed by the font's ideographic em box, not by its line
/// metrics: the test font's `BASE` em box and its ascender and descender have other proportions,
/// so the two would put the em centre at different heights.
#[test]
fn grid_alignment_places_the_em_box_the_font_declares() {
    use designcraft_doc::cjk::CharacterAlignment as R;
    let para = ParaAttrs { grid_align: Some(designcraft_doc::GridAlign::AllLines), grid_reference: Some(R::EmTop), ..Default::default() };
    let (lines, grid) = grid_doc("AB\nCD", para, |_, _| {});
    let g = &lines[0].glyphs[0];
    let (top, _) = g.face.ideographic_em_box().expect("the test font declares its em box");
    let (a, b) = g.face.vertical_metrics();
    let by_line_metrics = a / (a + b) * g.face.units_per_em();
    assert!((top - by_line_metrics).abs() > 1.0, "the two differ in this font: {top} {by_line_metrics}");
    assert!(lines.iter().all(|l| on_grid(l.baseline - top * l.glyphs[0].sy, grid)), "the declared em top is on the grid");
}

fn on_grid(y: f64, (start, inc): (f64, f64)) -> bool {
    let n = (y - start) / inc;
    (n - n.round()).abs() < 1e-6
}

#[test]
fn grid_alignment_puts_the_chosen_point_on_the_grid() {
    use designcraft_doc::cjk::CharacterAlignment as R;
    let para = |r: R| ParaAttrs { grid_align: Some(designcraft_doc::GridAlign::AllLines), grid_reference: Some(r), ..Default::default() };
    let (roman, grid) = grid_doc("AB\nCD", para(R::Baseline), |_, _| {});
    assert!(roman.iter().all(|l| on_grid(l.baseline, grid)));
    let (centred, grid) = grid_doc("AB\nCD", para(R::EmCenter), |_, _| {});
    assert!(centred.iter().all(|l| on_grid(em_centre(l), grid)));
    assert!(!on_grid(centred[0].baseline, grid), "the baseline moves off the grid by the em centre's offset");
    let offset = em_centre(&centred[0]) - centred[0].baseline;
    let shift = centred[0].baseline - roman[0].baseline;
    assert!(on_grid(shift + offset, (0.0, grid.1)), "{shift} {offset}");
}

#[test]
fn gyoudori_two_lines_centres_a_heading_in_two_grid_lines() {
    use designcraft_doc::cjk::CharacterAlignment as R;
    let para = ParaAttrs { grid_align: Some(designcraft_doc::GridAlign::AllLines), grid_reference: Some(R::EmCenter), ..Default::default() };
    let (lines, grid) = grid_doc("Head\nBody text", para, |d, sid| {
        let st = d.story_mut(sid).unwrap();
        st.format_chars(0..4, |f| f.over.size = Some(18.0));
        st.format_paras(0..4, |p| p.para.grid_gyoudori = Some(2));
    });
    let (head, body) = (em_centre(&lines[0]), em_centre(&lines[1]));
    assert!(on_grid(head - grid.1 / 2.0, grid), "midway between two grid lines: {head}");
    assert!(on_grid(body, grid));
    assert!((body - head - 1.5 * grid.1).abs() < 1e-6, "the body takes the grid line after the heading's two: {head} {body}");
}

#[test]
fn every_column_under_a_spanning_gyoudori_heading_starts_on_the_same_grid_line() {
    // On the baseline grid too (InDesign, observed): a heading across both columns takes three
    // grid lines, and the text under it starts on the grid line after them in the second column
    // as in the first. The grid lines are farther apart than the leading, so the leading alone
    // would put the second column's first line inside the heading's grid lines.
    use designcraft_doc::cjk::CharacterAlignment as R;
    let para = ParaAttrs { grid_align: Some(designcraft_doc::GridAlign::AllLines), grid_reference: Some(R::EmCenter), ..Default::default() };
    let text = format!("HEAD\n{}", ["AB"; 30].join("\n"));
    let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, 480.0), para);
    d.story_mut(sid).unwrap().format_paras(0..4, |p| {
        p.para.span_columns = Some(SpanColumns::Span(0));
        p.para.grid_gyoudori = Some(3);
    });
    let tf = d.item_mut(fid).unwrap().text_frame_mut().unwrap();
    tf.options.baseline_grid = Some(designcraft_doc::FrameBaselineGrid::new(0.0, 24.0));
    tf.options.columns = 2;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let second = lines.iter().position(|l| l.x0 > lines[1].x0 + 1.0).expect("the text reaches the second column");
    assert!(lines[1].baseline > lines[0].baseline, "the first column starts under the heading");
    assert!((lines[second].baseline - lines[1].baseline).abs() < 1e-6, "{} {}", lines[1].baseline, lines[second].baseline);
}

#[test]
fn paragraph_gyoudori_centres_the_whole_paragraph() {
    use designcraft_doc::cjk::CharacterAlignment as R;
    let para = ParaAttrs {
        grid_align: Some(designcraft_doc::GridAlign::AllLines),
        grid_reference: Some(R::EmCenter),
        grid_gyoudori: Some(4),
        paragraph_gyoudori: Some(true),
        ..Default::default()
    };
    let (lines, grid) = grid_doc("One\u{2028}Two\nNext", para, |d, sid| {
        d.story_mut(sid).unwrap().format_paras(10..14, |p| {
            p.para.grid_gyoudori = Some(0);
            p.para.paragraph_gyoudori = Some(false);
        });
    });
    let firsts: Vec<f64> = lines.iter().map(em_centre).collect();
    assert_eq!(lines.len(), 3, "{firsts:?}");
    // Two lines a leading apart, centred as a block in four grid lines; the next paragraph on the fifth.
    let middle = (firsts[0] + firsts[1]) / 2.0;
    assert!(on_grid(middle - 1.5 * grid.1, grid), "{firsts:?}");
    assert!((firsts[2] - (middle - 1.5 * grid.1) - 4.0 * grid.1).abs() < 1e-6, "{firsts:?}");
}

#[test]
fn paragraph_gyoudori_reserves_below_ruby_room() {
    // A two-line paragraph-gyoudori block in eight grid lines: ruby below its first line pushes
    // its last line down, so the block spans more and starts higher, the last line on the grid.
    let text = "漢字です。\u{2028}漢字です。\n次";
    let para = ParaAttrs {
        grid_align: Some(designcraft_doc::GridAlign::AllLines),
        grid_gyoudori: Some(8),
        paragraph_gyoudori: Some(true),
        ..Default::default()
    };
    let (mut d, sid, fid) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 400.0), para);
    if let Some(tf) = d.item_mut(fid).and_then(|i| i.text_frame_mut()) {
        tf.options.baseline_grid = Some(designcraft_doc::FrameBaselineGrid::new(0.0, 12.0));
    }
    let second = text.len() - "次".len();
    d.story_mut(sid).unwrap().format_paras(second..text.len(), |p| {
        p.para.grid_gyoudori = Some(0);
        p.para.paragraph_gyoudori = Some(false);
    });
    let base = compose_story(&d, sid, &ComposeOptions::default());
    let base_lines = &base.frames[0].lines;
    assert_eq!(base_lines.len(), 3, "two lines and a following paragraph");
    let (first, base_first) = (base_lines[0].range.clone(), base_lines[0].baseline);
    d.story_mut(sid).unwrap().format_chars(first, |f| {
        f.over.ruby = Some("かんじ".into());
        f.over.ruby_y_offset = Some(20.0);
        f.over.ruby_adjust_leading = Some(true);
        f.over.ruby_position = Some(designcraft_doc::ruby::RubyPosition::BelowLeft);
    });
    let grid = frame_specs(&d, sid)[0].grid.unwrap_or((0.0, 12.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &cs.frames[0].lines;
    assert_eq!(lines.len(), 3);
    // The lookahead counted the below-ruby room: the block is taller and still ends on the grid.
    assert!(on_grid(lines[1].baseline, grid), "last line {} off the grid {grid:?}", lines[1].baseline);
    assert!(lines[0].baseline < base_first - 10.0, "the block did not make room above its last line: {} {base_first}", lines[0].baseline);
}

#[test]
fn hostile_cjk_settings_compose_without_panicking() {
    let para = ParaAttrs {
        auto_tcy: Some(u32::MAX),
        auto_tcy_include_roman: Some(true),
        rotate_roman: Some(true),
        roman_word_break: Some(true),
        grid_align: Some(designcraft_doc::GridAlign::AllLines),
        grid_reference: Some(designcraft_doc::cjk::CharacterAlignment::IcfBottom),
        grid_gyoudori: Some(u32::MAX),
        paragraph_gyoudori: Some(true),
        ..Default::default()
    };
    for vertical in [false, true] {
        let (_, _) = grid_doc("縦12AB書き\nmore text here", para.clone(), |d, sid| {
            let st = d.story_mut(sid).unwrap();
            st.vertical = vertical;
            let len = st.len();
            st.format_chars(0..len, |f| {
                f.over.kenten = Some(true);
                f.over.kenten_kind = Some(designcraft_doc::cjk_settings::KentenKind::Custom);
                f.over.kenten_character = Some("★".repeat(100_000));
                f.over.kenten_font = Some("No Such Font".into());
                f.over.kenten_size = Some(Some(1e308));
                f.over.kenten_x_scale = Some(-1e308);
                f.over.kenten_y_scale = Some(f64::NAN);
                f.over.kenten_distance = Some(f64::INFINITY);
                f.over.kenten_fill_tint = Some(Some(f32::NAN));
                f.over.kenten_stroke_weight = Some(Some(-1e308));
                f.over.shatai_magnification = Some(1e308);
                f.over.shatai_angle = Some(f64::NEG_INFINITY);
            });
        });
    }
}

/// A 100×60 rectangle anchored at `at` in `sid`, custom-positioned with its top-left at
/// (`x`, `y`) from the top-left of the anchor's frame (`y_rel`: from the anchor's baseline).
fn anchor_box(d: &mut Document, sid: StoryId, at: usize, x: f64, y: f64, y_rel: bool, wrap: WrapMode) {
    use designcraft_doc::anchored::AnchorRelative as R;
    let lid = d.default_layer();
    let mut it = designcraft_doc::Item::new(
        ItemId(d.alloc()),
        lid,
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 100.0, 60.0)),
    );
    it.wrap.mode = wrap;
    let position = designcraft_doc::AnchorPosition::Custom {
        x_relative: R::TextFrame,
        y_relative: if y_rel { R::Anchor } else { R::TextFrame },
        x_offset: x,
        y_offset: y,
        object_point: 0,
        ref_point: 0,
        keep_within_column: false,
        spine_relative: false,
    };
    d.story_mut(sid).unwrap().insert_object(at, designcraft_doc::AnchoredObject::new(it, position));
}

/// Lines whose band (top to baseline) meets `y0..y1`.
fn lines_in_band(cs: &ComposedStory, y0: f64, y1: f64) -> Vec<&Line> {
    all_lines(cs).into_iter().filter(|l| l.baseline - l.ascent < y1 && l.baseline > y0).collect()
}

fn line_layout(cs: &ComposedStory) -> Vec<(Range<usize>, u64, u64, u64)> {
    all_lines(cs).iter().map(|l| (l.range.clone(), l.baseline.to_bits(), l.x0.to_bits(), l.x1.to_bits())).collect()
}

#[test]
fn anchored_object_wraps_another_storys_text() {
    let long = [LOREM; 3].join(" ");
    let (mut d, a, fa) = doc_with("Anchor here.", Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
    let lid = d.default_layer();
    let (_, b) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(320.0, 0.0, 620.0, 400.0), lid, &long, ParaFormat::default()).unwrap();
    let plain = compose_story(&d, b, &ComposeOptions::default());
    let left = all_lines(&plain)[0].x0;
    // Over the left part of B's frame, 100–160 pt down.
    let area = d.item(fa).unwrap().text_area();
    anchor_box(&mut d, a, 0, left - area.x0, 100.0 - area.y0, false, WrapMode::BoundingBox);
    let cs = compose_story(&d, b, &ComposeOptions::default());
    let band = lines_in_band(&cs, 100.0, 160.0);
    assert!(!band.is_empty());
    assert!(band.iter().all(|l| l.x0 >= left + 100.0 - 1e-6), "{:?}", band.iter().map(|l| l.x0).collect::<Vec<_>>());
    assert!(lines_in_band(&cs, 0.0, 80.0).iter().all(|l| (l.x0 - left).abs() < 1e-6));
    // The cache composes the same, and follows the object when it moves.
    let cache = Cache::new();
    assert_eq!(line_layout(&cache.get(&d, b, None)), line_layout(&cs));
    anchor_box(&mut d, a, 0, left - area.x0, 200.0 - area.y0, false, WrapMode::BoundingBox);
    let st = d.story_mut(a).unwrap();
    st.delete(OBJECT_LEN..2 * OBJECT_LEN);
    let moved = cache.get(&d, b, None);
    assert_eq!(line_layout(&moved), line_layout(&compose_story(&d, b, &ComposeOptions::default())));
    assert!(lines_in_band(&moved, 100.0, 160.0).iter().any(|l| (l.x0 - left).abs() < 1e-6));
    assert!(lines_in_band(&moved, 200.0, 260.0).iter().all(|l| l.x0 >= left + 100.0 - 1e-6));
}

/// An anchored frame whose wrap is set only on its placed graphic (Direct Selection) wraps
/// another story's text as a wrap set on the frame does.
#[test]
fn anchored_graphic_wrap_wraps_another_storys_text() {
    let long = [LOREM; 3].join(" ");
    let (mut d, a, fa) = doc_with("Anchor here.", Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
    let lid = d.default_layer();
    let (_, b) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(320.0, 0.0, 620.0, 400.0), lid, &long, ParaFormat::default()).unwrap();
    let left = all_lines(&compose_story(&d, b, &ComposeOptions::default()))[0].x0;
    let area = d.item(fa).unwrap().text_area();
    anchor_box(&mut d, a, 0, left - area.x0, 100.0 - area.y0, false, WrapMode::None);
    let wrap = designcraft_doc::TextWrap { mode: WrapMode::BoundingBox, ..Default::default() };
    let obj = std::sync::Arc::make_mut(&mut d.story_mut(a).unwrap().objects[0]);
    obj.item.content = designcraft_doc::Content::Graphic(designcraft_doc::Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset: designcraft_doc::AssetId(1),
        size: (100.0, 60.0),
        xf: designcraft_geom::Affine::IDENTITY,
        clip: None,
        auto_fit: designcraft_doc::Fitting::None,
        fit_align: 0,
        crop: [0.0; 4],
        wrap,
        fill: Default::default(),
        color: None,
    });
    let cs = compose_story(&d, b, &ComposeOptions::default());
    let band = lines_in_band(&cs, 100.0, 160.0);
    assert!(!band.is_empty());
    assert!(band.iter().all(|l| l.x0 >= left + 100.0 - 1e-6), "{:?}", band.iter().map(|l| l.x0).collect::<Vec<_>>());
    assert!(lines_in_band(&cs, 0.0, 80.0).iter().all(|l| (l.x0 - left).abs() < 1e-6));
}

/// An anchored object's wrap is built as a page item's: a contour on both sides of an oval sets
/// text left and right of it, closer in where the oval narrows.
#[test]
fn anchored_object_wraps_with_its_contour_and_side() {
    use designcraft_doc::anchored::AnchorRelative as R;
    let long = [LOREM; 4].join(" ");
    let (mut d, a, fa) = doc_with("Anchor here.", Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
    let lid = d.default_layer();
    let (_, b) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(320.0, 0.0, 620.0, 400.0), lid, &long, ParaFormat::default()).unwrap();
    let left = all_lines(&compose_story(&d, b, &ComposeOptions::default()))[0].x0;
    let area = d.item(fa).unwrap().text_area();
    let mut it = designcraft_doc::Item::new(
        ItemId(d.alloc()),
        lid,
        designcraft_doc::Shape::Oval,
        designcraft_geom::shapes::ellipse(Rect::new(0.0, 0.0, 100.0, 100.0)),
    );
    it.wrap.mode = WrapMode::Contour;
    it.wrap.side = WrapSide::BothSides;
    let position = designcraft_doc::AnchorPosition::Custom {
        x_relative: R::TextFrame,
        y_relative: R::TextFrame,
        x_offset: left + 100.0 - area.x0,
        y_offset: 100.0 - area.y0,
        object_point: 0,
        ref_point: 0,
        keep_within_column: false,
        spine_relative: false,
    };
    d.story_mut(a).unwrap().insert_object(0, designcraft_doc::AnchoredObject::new(it, position));
    let cs = compose_story(&d, b, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let pairs: Vec<(&Line, &Line)> = lines.windows(2).filter(|w| w[0].baseline == w[1].baseline).map(|w| (w[0], w[1])).collect();
    assert!(pairs.len() >= 3, "{} lines share a baseline", pairs.len());
    let centre = left + 150.0;
    assert!(pairs.iter().all(|(l, r)| l.x1 < centre && r.x0 > centre), "text on both sides");
    let top = pairs.first().unwrap().0.x1;
    let mid = pairs.iter().map(|(l, _)| l.x1).fold(f64::INFINITY, f64::min);
    assert!(top > mid + 5.0, "top {top}, middle {mid}");
}

/// Relative to Spine: a marginal note set up for a left-hand page (its right edge 12 pt left of
/// the column) mirrors on the right-hand page (its left edge 12 pt right of the column), so the
/// notes of a story that runs across a spread all sit in the outside margin. Placed as on a
/// left-hand page, the right page's note sat in the inside margin and reached across the spine.
#[test]
fn spine_relative_anchored_notes_stay_in_the_outside_margin_on_both_pages() {
    use designcraft_doc::anchored::AnchorRelative as R;
    let compose_spread = |spine_relative: bool| {
        let mut d = Document::new(&NewDocument { pages: 3, ..Default::default() });
        let lid = d.default_layer();
        let sp = &d.spreads[1];
        let (l, r) = (sp.pages[0].clone(), sp.pages[1].clone());
        assert_eq!((l.side, r.side), (designcraft_doc::PageSide::Left, designcraft_doc::PageSide::Right));
        // Body frames leave a 120 pt outside margin for the notes.
        let left_rect = Rect::new(l.x + 120.0, 36.0, l.x + l.width - 36.0, 120.0);
        let right_rect = Rect::new(r.x + 36.0, 36.0, r.x + r.width - 120.0, 600.0);
        let text = [LOREM; 3].join(" ");
        let (lf, sid) = d.add_text_frame(SpreadRef::Doc(1), left_rect, lid, &text, ParaFormat::default()).unwrap();
        let (rf, _) = d.add_text_frame(SpreadRef::Doc(1), right_rect, lid, "", ParaFormat::default()).unwrap();
        d.thread(lf, rf).unwrap();
        let plain = compose_story(&d, sid, &ComposeOptions::default());
        let second_line = |fid| plain.frame(fid).unwrap().lines[1].range.start;
        let (at_left, at_right) = (second_line(lf), second_line(rf));
        // Top-right corner of the note 12 pt left of the column's top-left, on the anchor's baseline.
        let position = designcraft_doc::AnchorPosition::Custom {
            x_relative: R::ColumnEdge,
            y_relative: R::Anchor,
            x_offset: -12.0,
            y_offset: 0.0,
            object_point: 2,
            ref_point: 0,
            keep_within_column: false,
            spine_relative,
        };
        for at in [at_right, at_left] {
            let note = designcraft_doc::Item::new(
                ItemId(d.alloc()),
                lid,
                designcraft_doc::Shape::Rectangle,
                designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 72.0, 40.0)),
            );
            d.story_mut(sid).unwrap().insert_object(at, designcraft_doc::AnchoredObject::new(note, position.clone()));
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        // Per page: the note's left and right edges, the column, and the page's left and right edges.
        let placed = |fid, page: &designcraft_doc::Page| {
            let ft = cs.frame(fid).unwrap();
            assert_eq!(ft.objects.len(), 1);
            let o = &ft.objects[0];
            ((o.origin.x, o.origin.x + o.size.0), ft.columns[0], (page.x, page.x + page.width))
        };
        (placed(lf, &l), placed(rf, &r))
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;

    let (((lx0, lx1), lcol, (lp0, _)), ((rx0, rx1), rcol, (_, rp1))) = compose_spread(true);
    assert!(near(lx1, lcol.x0 - 12.0) && lx0 >= lp0, "left page: note {lx0}..{lx1}, column {lcol:?}");
    assert!(near(rx0, rcol.x1 + 12.0) && rx1 <= rp1, "right page: note {rx0}..{rx1}, column {rcol:?}");

    // Without Relative to Spine both pages take the settings as written.
    let (_, ((rx0, rx1), rcol, _)) = compose_spread(false);
    assert!(near(rx1, rcol.x0 - 12.0), "right page as written: note {rx0}..{rx1}, column {rcol:?}");
}

const OBJECT_LEN: usize = designcraft_doc::OBJECT_MARK.len_utf8();

/// A story of `paras` paragraphs, each with an inline anchored object at its start, an endnote
/// reference after it and a cross-reference that shows `Ref<k>.` for paragraph `k`.
fn story_with_marks(paras: usize) -> (Document, StoryId) {
    let text = vec!["Some words, a note and an object."; paras].join("\n");
    let (mut d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 400.0, 20_000.0), ParaAttrs::default());
    let starts: Vec<usize> = d.story(sid).unwrap().para_ranges().iter().map(|r| r.start).collect();
    let lid = d.default_layer();
    for (k, &s) in starts.iter().enumerate().rev() {
        let it = designcraft_doc::Item::new(
            ItemId(d.alloc()),
            lid,
            designcraft_doc::Shape::Rectangle,
            designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 6.0, 6.0)),
        );
        let story = d.story_mut(sid).unwrap();
        story.insert_xref(s + 19, designcraft_doc::CrossRef { text: Some(format!("Ref{k}.")), ..Default::default() });
        story.insert_endnote(s + 10, "An endnote.", ParaFormat::default());
        story.insert_object(s, designcraft_doc::AnchoredObject::new(it, designcraft_doc::AnchorPosition::Inline { y_offset: 0.0 }));
    }
    (d, sid)
}

/// The marks before each paragraph match a count from the story start, for every kind of mark.
#[test]
fn mark_counts_before_each_paragraph_match_a_count_from_the_start() {
    let (d, sid) = story_with_marks(5);
    let story = d.story(sid).unwrap();
    let ranges = story.para_ranges();
    let counts = MarkCounts::before_paragraphs(story, &ranges);
    assert_eq!(counts.len(), ranges.len());
    for (k, (r, m)) in ranges.iter().zip(&counts).enumerate() {
        let head = &story.text[..r.start];
        assert_eq!(m.endnotes, head.matches(designcraft_doc::ENDNOTE_REF).count(), "paragraph {k}");
        assert_eq!(m.objects, head.matches(designcraft_doc::OBJECT_MARK).count(), "paragraph {k}");
        assert_eq!(m.xrefs, head.matches(designcraft_doc::XREF_MARK).count(), "paragraph {k}");
        assert_eq!(*m, MarkCounts { endnotes: k, objects: k, xrefs: k }, "paragraph {k}");
    }
    // Each paragraph shows its own cross-reference's text, so the composer numbers the
    // cross-references from the marks before the paragraph.
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let shown: String = cs.frames[0].lines.iter().flat_map(|l| l.glyphs.iter().filter(|g| g.visible).map(|g| g.rendered_char)).collect();
    let refs: Vec<&str> = shown.match_indices("Ref").map(|(i, _)| &shown[i..i + 5]).collect();
    assert_eq!(refs, ["Ref0.", "Ref1.", "Ref2.", "Ref3.", "Ref4."], "{shown:?}");
    // A story without endnotes, anchored objects or cross-references reads nothing.
    let (plain, psid, _) = doc_with("One\nTwo", Rect::new(0.0, 0.0, 300.0, 300.0), ParaAttrs::default());
    let p = plain.story(psid).unwrap();
    assert!(MarkCounts::before_paragraphs(p, &p.para_ranges()).is_empty());
}

/// Composing a story with endnotes, anchored objects and cross-references reads its text for their numbers in one
/// pass, so four times the paragraphs read about four times the bytes, not sixteen times.
#[test]
fn composing_reads_marks_once_per_story() {
    let scanned = |paras: usize| {
        let (d, sid) = story_with_marks(paras);
        MARK_BYTES_SCANNED.with(|n| n.set(0));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(!cs.is_overset());
        assert_eq!(cs.frames[0].objects.len(), paras);
        (MARK_BYTES_SCANNED.with(std::cell::Cell::get), d.story(sid).unwrap().text.len())
    };
    let (small, small_len) = scanned(40);
    let (big, big_len) = scanned(160);
    assert!(small > 0);
    assert!(big * small_len <= 2 * small * big_len, "40 paragraphs read {small} of {small_len} bytes, 160 read {big} of {big_len}");
}

#[test]
fn anchored_object_wraps_its_own_storys_later_lines() {
    let text = [LOREM; 4].join(" ");
    let (mut d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, 600.0), ParaAttrs::default());
    let plain = compose_story(&d, sid, &ComposeOptions::default());
    let left = all_lines(&plain)[0].x0;
    // Anchored in the third line, hanging from its baseline over the lines below.
    let at = all_lines(&plain)[2].range.start + 3;
    anchor_box(&mut d, sid, at, 0.0, 0.0, true, WrapMode::BoundingBox);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let (li, anchor_line) = lines.iter().enumerate().find(|(_, l)| l.range.contains(&at)).unwrap();
    let top = anchor_line.baseline;
    // The anchor line and those above it keep the full measure; the lines under the object move right.
    assert!(lines[..=li].iter().all(|l| (l.x0 - left).abs() < 1e-6));
    let under: Vec<_> = lines[li + 1..].iter().filter(|l| l.baseline - l.ascent < top + 60.0).collect();
    assert!(under.len() >= 2);
    assert!(under.iter().all(|l| l.x0 >= left + 100.0 - 1e-6), "{:?}", under.iter().map(|l| l.x0).collect::<Vec<_>>());
    assert!(lines.iter().filter(|l| l.baseline - l.ascent > top + 61.0).all(|l| (l.x0 - left).abs() < 1e-6));
    // Settled: the object is where the final pass wrapped the text around.
    let o = &cs.frames[0].objects[0];
    assert!((o.origin.y - top).abs() < 1e-6);
}

/// An inline object lowered below its baseline (a negative Y offset) wraps the lines after its
/// anchor, as an object in the other positions does (#3729): with Jump Object they start below
/// it. They were set over it, as an inline object wrapped none of its own story.
#[test]
fn a_lowered_inline_object_wraps_its_own_storys_later_lines() {
    use designcraft_doc::{AnchorPosition, AnchoredObject};
    let text = format!("Intro\n{}", [LOREM; 2].join(" "));
    let compose = |wrap: WrapMode| {
        let (mut d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, 800.0), ParaAttrs::default());
        let lid = d.default_layer();
        let shape = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 200.0, 120.0));
        let mut it = designcraft_doc::Item::new(ItemId(d.alloc()), lid, designcraft_doc::Shape::Rectangle, shape);
        it.wrap.mode = wrap;
        // At the end of "Intro", hanging 100 pt below that line's baseline.
        d.story_mut(sid).unwrap().insert_object(5, AnchoredObject::new(it, AnchorPosition::Inline { y_offset: -100.0 }));
        compose_story(&d, sid, &ComposeOptions::default())
    };
    let (plain, wrapped) = (compose(WrapMode::None), compose(WrapMode::JumpObject));
    assert!(!wrapped.is_overset());
    let bottom = |cs: &ComposedStory| {
        let o = &cs.frames[0].objects[0];
        (o.origin.y, o.origin.y + o.size.1)
    };
    let (top, end) = bottom(&wrapped);
    assert_eq!(bottom(&plain), (top, end), "the object stays where its line puts it");
    let (pl, wl) = (all_lines(&plain), all_lines(&wrapped));
    assert!((pl[0].baseline - wl[0].baseline).abs() < 1e-6, "the anchor's line doesn't move");
    assert!(pl[1].baseline - pl[1].ascent < end, "without a wrap the next line is set over the object");
    for l in &wl[1..] {
        assert!(l.baseline - l.ascent >= end - 1e-6, "a line at {} starts above the object's bottom {end}", l.baseline);
    }
}

/// Vertical Justification › Justify with a Paragraph Spacing Limit: the space goes between the
/// paragraphs (up to the limit each), the lines of a paragraph keep their leading; past the limit
/// the rest spreads over every line. Without a limit it spreads over every line.
#[test]
fn justify_paragraph_spacing_limit() {
    let text = "One line.
Two
Three";
    let baselines = |limit: f64| {
        let (mut d, sid, fid) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
        let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
        o.vertical_justification = designcraft_doc::VerticalJustification::Justify;
        o.vj_paragraph_spacing_limit = limit;
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().map(|l| l.baseline).collect::<Vec<_>>()
    };
    let (none, big, small) = (baselines(0.0), baselines(1000.0), baselines(20.0));
    assert_eq!(none.len(), 3);
    let gaps = |b: &[f64]| (b[1] - b[0], b[2] - b[1]);
    // No limit: equal steps. A big limit: all of it between paragraphs (here every line is one).
    assert!((gaps(&none).0 - gaps(&none).1).abs() < 1e-6, "{none:?}");
    assert!((gaps(&big).0 - gaps(&big).1).abs() < 1e-6, "{big:?}");
    // A small limit: every paragraph gap takes the whole 20 pt, and the rest spreads over lines,
    // so each gap is wider than the top-aligned one by at least 20 pt and narrower than with a big limit.
    let top = {
        let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
        all_lines(&compose_story(&d, sid, &ComposeOptions::default())).iter().map(|l| l.baseline).collect::<Vec<_>>()
    };
    let (natural, small_gaps, big_gaps) = (gaps(&top), gaps(&small), gaps(&big));
    assert!(small_gaps.0 >= natural.0 + 20.0 - 1e-6 && small_gaps.1 >= natural.1 + 20.0 - 1e-6, "{top:?} {small:?}");
    assert!(small_gaps.0 <= big_gaps.0 + 1e-6, "{small:?} {big:?}");
    assert!((none[2] - big[2]).abs() < 1e-6 && (none[2] - small[2]).abs() < 1e-6, "the last line stays at the bottom");
    // A paragraph of two lines keeps its leading when the limit absorbs the space.
    let (mut d, sid, fid) = doc_with(
        &[LOREM, "End."].join(
            "
",
        ),
        Rect::new(0.0, 0.0, 300.0, 600.0),
        ParaAttrs::default(),
    );
    let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
    o.vertical_justification = designcraft_doc::VerticalJustification::Justify;
    o.vj_paragraph_spacing_limit = 10_000.0;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let first: Vec<f64> = lines.iter().filter(|l| l.para == 0).map(|l| l.baseline).collect();
    assert!(first.len() > 2, "LOREM runs over several lines");
    let lead = first[1] - first[0];
    assert!(first.windows(2).all(|w| (w[1] - w[0] - lead).abs() < 1e-6), "the paragraph's lines keep their leading: {first:?}");
    let last = lines.iter().find(|l| l.para == 1).unwrap().baseline;
    assert!(last - first[first.len() - 1] > lead + 50.0, "the space went between the paragraphs");
}

/// Each object's wrap pushes the anchors after it down, so where each object lands depends on the
/// wraps of all those before it; every object still ends up wrapping the lines it hangs over.
#[test]
fn chained_anchored_objects_all_wrap_their_own_storys_lines() {
    const OBJECTS: usize = 8;
    let text = [LOREM; 12].join(" ");
    let (mut d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, 3000.0), ParaAttrs::default());
    let plain = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&plain);
    assert!(lines.len() > 2 + 6 * OBJECTS);
    let left = lines[0].x0;
    // One object every six lines, each hanging from its anchor's baseline over the lines below;
    // inserted last first so the earlier offsets still hold.
    let ats: Vec<usize> = (0..OBJECTS).map(|k| lines[2 + 6 * k].range.start + 3).collect();
    for &at in ats.iter().rev() {
        anchor_box(&mut d, sid, at, 0.0, 0.0, true, WrapMode::BoundingBox);
    }
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let lines = all_lines(&cs);
    let anchors: Vec<usize> = d.story(sid).unwrap().text.match_indices(designcraft_doc::OBJECT_MARK).map(|(i, _)| i).collect();
    let objects = &cs.frames[0].objects;
    assert_eq!(objects.len(), OBJECTS);
    for o in objects {
        let anchor_line = lines.iter().find(|l| l.range.contains(&anchors[o.index])).unwrap();
        assert!((o.origin.y - anchor_line.baseline).abs() < 1e-6, "object {} at {}, anchor line at {}", o.index, o.origin.y, anchor_line.baseline);
        let under = lines_in_band(&cs, o.origin.y, o.origin.y + 60.0);
        assert!(under.len() >= 2);
        assert!(
            under.iter().all(|l| l.x0 >= left + 100.0 - 1e-6),
            "object {} at {}: {:?}",
            o.index,
            o.origin.y,
            under.iter().map(|l| (l.baseline, l.x0)).collect::<Vec<_>>()
        );
    }
}

#[test]
fn anchored_object_without_wrap_leaves_layout_unchanged() {
    let long = [LOREM; 3].join(" ");
    let (mut d, a, _) = doc_with(&long, Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
    let lid = d.default_layer();
    let (_, b) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(320.0, 0.0, 620.0, 400.0), lid, &long, ParaFormat::default()).unwrap();
    anchor_box(&mut d, a, 40, 330.0, 0.0, true, WrapMode::None);
    for sid in [a, b] {
        let direct = compose(&d, d.story(sid).unwrap(), &frame_specs(&d, sid), &ComposeOptions::default());
        assert_eq!(line_layout(&compose_story(&d, sid, &ComposeOptions::default())), line_layout(&direct));
    }
}

#[test]
fn anchored_wrap_that_moves_its_own_anchor_terminates() {
    // Jump Object pushes the lines after the anchor below the object; vertical centring then moves
    // every line, the anchor's too, and the object with it.
    let text = [LOREM; 2].join(" ");
    let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, 500.0), ParaAttrs::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.vertical_justification = designcraft_doc::VerticalJustification::Center;
    let plain = compose_story(&d, sid, &ComposeOptions::default());
    let at = all_lines(&plain)[1].range.start + 2;
    anchor_box(&mut d, sid, at, 0.0, -20.0, true, WrapMode::JumpObject);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(cs.line_count() > 0);
    assert_eq!(cs.frames[0].objects.len(), 1);
}

#[test]
fn same_para_style_spacing_replaces_space_between_same_style_paragraphs() {
    let rect = Rect::new(0.0, 0.0, 300.0, 700.0);
    let base = ParaAttrs { space_before: Some(5.0), space_after: Some(10.0), ..Default::default() };
    // `other_last`: the last paragraph gets a different paragraph style.
    let baselines = |para: ParaAttrs, other_last: bool| {
        let (mut d, sid, _) = doc_with("A\n\nB", rect, para);
        if other_last && let Some(st) = d.stories.get_mut(&sid) {
            std::sync::Arc::make_mut(st).paras[2].style = "Other".into();
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().map(|l| l.baseline).collect::<Vec<_>>()
    };
    let tight_attrs = ParaAttrs { same_para_style_spacing: Some(Some(0.0)), ..base.clone() };
    let normal = baselines(base.clone(), false);
    let tight = baselines(tight_attrs.clone(), false);
    let wide = baselines(ParaAttrs { same_para_style_spacing: Some(Some(20.0)), ..base }, false);
    let mixed = baselines(tight_attrs, true);
    assert_eq!(normal.len(), 3);
    // Ordinary spacing: space after (10) + space before (5) between each pair, empty paragraph included.
    assert!((normal[1] - normal[0] - 14.4 - 15.0).abs() < 1e-6, "{normal:?}");
    assert!((tight[1] - tight[0] - 14.4).abs() < 1e-6 && (tight[2] - tight[1] - 14.4).abs() < 1e-6, "{tight:?}");
    assert!((wide[2] - wide[1] - 14.4 - 20.0).abs() < 1e-6, "{wide:?}");
    // A different style keeps the ordinary spacing at its boundary.
    assert!((mixed[1] - mixed[0] - 14.4).abs() < 1e-6 && (mixed[2] - mixed[1] - 14.4 - 15.0).abs() < 1e-6, "{mixed:?}");
}

/// A file may carry a negative same-style spacing (InDesign 2026, observed in a document whose paragraphs hold
/// -0.96 pt: the gaps between its paragraphs are their space after, as with no value; 0 is a real
/// value and replaces the space after).
#[test]
fn a_negative_same_style_spacing_is_no_spacing() {
    let rect = Rect::new(0.0, 0.0, 300.0, 700.0);
    let base = ParaAttrs { space_after: Some(13.0), ..Default::default() };
    let gap = |same: Option<Option<f64>>| {
        let (d, sid, _) = doc_with("A\nB", rect, ParaAttrs { same_para_style_spacing: same, ..base.clone() });
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let ls = all_lines(&cs);
        ls[1].baseline - ls[0].baseline
    };
    let none = gap(None);
    assert!((gap(Some(Some(-0.96))) - none).abs() < 1e-6, "negative = none: {} vs {none}", gap(Some(Some(-0.96))));
    assert!((gap(Some(Some(-1.0))) - none).abs() < 1e-6);
    assert!(gap(Some(Some(0.0))) < none - 12.0, "0 replaces the space after");
}

// ---------- balance columns ----------

/// A story of `paras` body paragraphs in one frame of `columns` columns, Balance Columns `on`.
fn balance_doc(paras: usize, columns: u32, rect: Rect, on: bool) -> (Document, StoryId, ItemId) {
    let (mut d, sid, fid) = doc_with(&vec![LOREM; paras].join("\n"), rect, ParaAttrs::default());
    let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
    o.columns = columns;
    o.balance_columns = on;
    (d, sid, fid)
}

fn column_line_counts(ft: &FrameText) -> Vec<usize> {
    (0..ft.columns.len() as u32).map(|c| ft.lines.iter().filter(|l| l.column == c).count()).collect()
}

/// The baseline of each column's last line.
fn column_ends(ft: &FrameText) -> Vec<f64> {
    (0..ft.columns.len() as u32).map(|c| ft.lines.iter().filter(|l| l.column == c).map(|l| l.baseline).fold(f64::NEG_INFINITY, f64::max)).collect()
}

#[test]
fn balance_columns_evens_out_the_columns_the_story_ends_in() {
    let rect = Rect::new(0.0, 0.0, 400.0, 300.0);
    let (d, sid, _) = balance_doc(3, 2, rect, false);
    let off = compose_story(&d, sid, &ComposeOptions::default());
    let counts = column_line_counts(&off.frames[0]);
    assert!(counts[1] > 0 && counts[0] > counts[1] + 2, "fills the first column: {counts:?}");

    let (d, sid, _) = balance_doc(3, 2, rect, true);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let ft = &cs.frames[0];
    assert_no_overlap(ft);
    let on = column_line_counts(ft);
    assert_eq!(on.iter().sum::<usize>(), counts.iter().sum::<usize>(), "the same lines");
    assert!(on[0] >= on[1] && on[0] - on[1] <= 1, "{on:?}");
    let ends = column_ends(ft);
    assert!((ends[0] - ends[1]).abs() <= 14.4 + 1e-6, "{ends:?}");
    assert_eq!(all_lines(&cs).last().unwrap().range.end, d.story(sid).unwrap().text.len());

    // A paragraph kept together stays in one column while the columns still balance.
    let (mut d, sid, _) = balance_doc(3, 2, rect, true);
    let p = &mut d.story_mut(sid).unwrap().paras[1].para;
    p.keep_lines_together = Some(true);
    p.keep_all_lines = Some(true);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let kept: Vec<u32> = cs.frames[0].lines.iter().filter(|l| l.para == 1).map(|l| l.column).collect();
    assert!(kept.iter().all(|&c| c == kept[0]), "{kept:?}");
    let c = column_line_counts(&cs.frames[0]);
    assert!(c[1] > 0 && c[0].max(c[1]) < counts[0], "{c:?} vs {counts:?}");

    // Three columns: the first two are equal, the last at most two lines shorter.
    let (d, sid, _) = balance_doc(3, 3, Rect::new(0.0, 0.0, 540.0, 500.0), true);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let c = column_line_counts(&cs.frames[0]);
    let total: usize = c.iter().sum();
    assert_eq!(c[0], total.div_ceil(3), "{c:?}");
    assert!(c[1] <= c[0] && c[2] <= c[1] && c[0] - c[2] <= 2 && c[2] > 0, "{c:?}");
    assert_no_overlap(&cs.frames[0]);

    // Vertical stories balance their columns too (bands across the turned frame).
    let (mut d, sid, _) = balance_doc(2, 2, Rect::new(0.0, 0.0, 400.0, 400.0), true);
    d.story_mut(sid).unwrap().vertical = true;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let c = column_line_counts(&cs.frames[0]);
    assert!(c[1] > 0 && c[0].abs_diff(c[1]) <= 1, "{c:?}");
}

#[test]
fn balance_columns_leaves_a_frame_the_text_runs_on_from() {
    let rect = Rect::new(0.0, 0.0, 400.0, 150.0);
    let layout = |on: bool| {
        let (mut d, sid, f1) = balance_doc(4, 2, rect, on);
        let lid = d.default_layer();
        let (f2, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 300.0, 400.0, 700.0), lid, "", ParaFormat::default()).unwrap();
        let o = &mut d.item_mut(f2).unwrap().text_frame_mut().unwrap().options;
        o.columns = 2;
        o.balance_columns = on;
        d.thread(f1, f2).unwrap();
        compose_story(&d, sid, &ComposeOptions::default())
    };
    let (off, on) = (layout(false), layout(true));
    assert!(!on.is_overset());
    let first = |cs: &ComposedStory| cs.frames[0].lines.iter().map(|l| (l.column, l.baseline, l.range.clone())).collect::<Vec<_>>();
    assert_eq!(first(&on), first(&off), "the first frame fills normally");
    let c = column_line_counts(&on.frames[1]);
    assert!(c[1] > 0 && c[0] - c[1] <= 1, "the frame the story ends in is balanced: {c:?}");
}

#[test]
fn balance_columns_starts_after_a_column_break() {
    // The first paragraph ends with a column break: the first column holds it alone and the
    // other two share the rest.
    let text = format!("{LOREM}{}\n{}", designcraft_doc::story::COLUMN_BREAK, [LOREM; 3].join("\n"));
    let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 540.0, 500.0), ParaAttrs::default());
    let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
    o.columns = 3;
    o.balance_columns = true;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let ft = &cs.frames[0];
    assert_no_overlap(ft);
    assert!(ft.lines.iter().filter(|l| l.column == 0).all(|l| l.para == 0));
    assert!(ft.lines.iter().filter(|l| l.para == 0).all(|l| l.column == 0));
    let c = column_line_counts(ft);
    assert!(c[2] > 0 && c[1] >= c[2] && c[1] - c[2] <= 1, "{c:?}");
}

fn shaped_doc(path: designcraft_geom::PathData, rect: Rect, inset: f64) -> (Document, StoryId, ItemId) {
    let (mut d, sid, fid) = doc_with(&[LOREM; 4].join(" "), rect, ParaAttrs::default());
    let it = d.item_mut(fid).unwrap();
    it.path = path;
    it.text_frame_mut().unwrap().options.inset = [inset; 4];
    (d, sid, fid)
}

/// The corners of a line's band (slot ends from its top to its bottom).
fn line_corners(l: &Line) -> [(f64, f64); 4] {
    let (t, b) = (l.baseline - l.ascent, l.baseline + l.descent);
    [(l.x0, t), (l.x1, t), (l.x0, b), (l.x1, b)]
}

/// Is `p` inside the ellipse in `r` (allowing for the Bézier bulge)?
fn in_ellipse(r: Rect, p: (f64, f64)) -> bool {
    let (c, a, b) = (r.center(), r.width() / 2.0, r.height() / 2.0);
    ((p.0 - c.x) / a).powi(2) + ((p.1 - c.y) / b).powi(2) <= 1.001
}

/// Distance from `p` inside the ellipse in `r` to its outline (sampled).
fn ellipse_clearance(r: Rect, p: (f64, f64)) -> f64 {
    let (c, a, b) = (r.center(), r.width() / 2.0, r.height() / 2.0);
    let inside = ((p.0 - c.x) / a).powi(2) + ((p.1 - c.y) / b).powi(2) <= 1.0 + 1e-9;
    let d = (0..7200)
        .map(|k| {
            let t = k as f64 / 7200.0 * std::f64::consts::TAU;
            (c.x + a * t.cos() - p.0).hypot(c.y + b * t.sin() - p.1)
        })
        .fold(f64::INFINITY, f64::min);
    if inside { d } else { -d }
}

#[test]
fn oval_frame_sets_lines_inside_the_ellipse() {
    let r = Rect::new(0.0, 0.0, 300.0, 200.0);
    let (d, sid, _) = shaped_doc(designcraft_geom::shapes::ellipse(r), r, 0.0);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!(lines.len() >= 8, "{}", lines.len());
    for l in &lines {
        for p in line_corners(l) {
            assert!(in_ellipse(r, p), "line corner {p:?} outside the oval");
        }
        assert!(l.end_x <= l.x1 + 0.5, "line overflows its slot: {} > {}", l.end_x, l.x1);
    }
    let w = |l: &Line| l.x1 - l.x0;
    let widest = lines.iter().map(|l| w(l)).fold(0.0, f64::max);
    assert!(w(lines[0]) < widest - 50.0, "first {} widest {widest}", w(lines[0]));
    // Bands where the oval is narrower than 1.5 em hold no line.
    assert!(lines.iter().all(|l| w(l) >= 18.0 - 1e-6));
}

#[test]
fn oval_frame_keeps_lines_an_inset_inside_the_outline() {
    let r = Rect::new(0.0, 0.0, 300.0, 240.0);
    let (d, sid, _) = shaped_doc(designcraft_geom::shapes::ellipse(r), r, 10.0);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!(lines.len() >= 6, "{}", lines.len());
    for l in &lines {
        for p in line_corners(l) {
            assert!(ellipse_clearance(r, p) >= 10.0 - 0.1, "line corner {p:?} closer than the inset: {}", ellipse_clearance(r, p));
        }
    }
}

/// A short paragraph in a small round frame is set where it fits (#3734): a band narrower than
/// 1.5 em isn't a sliver when it holds the rest of the paragraph. A one-digit number at 24 pt in a
/// 37 pt circle was overset, as no band of the circle from the line's top to its descent is 1.5 em
/// of the paragraph's 12 pt base size wide. A trailing space hangs outside the line, as the breaker
/// sets it, so the number with one is set the same. Longer text still leaves such bands empty
/// (`oval_frame_sets_lines_inside_the_ellipse`).
#[test]
fn a_number_in_a_small_round_frame_is_set() {
    let r = Rect::new(0.0, 0.0, 37.0, 37.0);
    let set = |text: &str| {
        let (mut d, sid, fid) = doc_with(text, r, ParaAttrs { align: Some(Align::Center), ..Default::default() });
        let it = d.item_mut(fid).unwrap();
        it.path = designcraft_geom::shapes::ellipse(r);
        it.text_frame_mut().unwrap().options.inset = [0.0; 4];
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.size = Some(24.0));
        compose_story(&d, sid, &ComposeOptions::default())
    };
    let mut slots = Vec::new();
    for text in ["9", "9 "] {
        let cs = set(text);
        assert!(!cs.is_overset(), "{text:?} is set");
        let lines = all_lines(&cs);
        assert_eq!(lines.len(), 1, "{text:?}");
        let l = lines[0];
        assert!(l.x1 - l.x0 < 18.0, "{text:?} in a band narrower than 1.5 em: {}..{}", l.x0, l.x1);
        for p in line_corners(l) {
            assert!(in_ellipse(r, p), "{text:?}: line corner {p:?} outside the circle");
        }
        let digit = l.glyphs.iter().find(|g| g.visible && g.rendered_char == '9').unwrap();
        assert!(digit.x >= l.x0 - 1e-6 && digit.x + digit.adv <= l.x1 + 1e-6, "{text:?}: the digit stays in its slot");
        slots.push((l.baseline, l.x0, l.x1));
    }
    assert_eq!(slots[0], slots[1], "the trailing space takes no room");
}

/// An empty line in a shaped frame keeps the 1.5 em minimum (#3734): it has no text that a
/// narrower band would hold, so it moves down to a band 1.5 em wide as before, and the text after
/// it with it. Here an empty paragraph, a paragraph of spaces and the empty line a trailing forced
/// line break leaves, near a triangle's apex.
#[test]
fn an_empty_line_in_a_shaped_frame_keeps_the_minimum_band() {
    use designcraft_doc::story::FORCED_LINE_BREAK;
    use designcraft_geom::{Anchor, PathData, Point, SubPath};
    let r = Rect::new(0.0, 0.0, 120.0, 120.0);
    let triangle = |pts: [(f64, f64); 3]| {
        PathData::single(SubPath { anchors: pts.iter().map(|&(x, y)| Anchor::corner(Point::new(x, y))).collect(), closed: true })
    };
    let up = triangle([(60.0, 0.0), (120.0, 120.0), (0.0, 120.0)]);
    let down = triangle([(0.0, 0.0), (120.0, 0.0), (60.0, 120.0)]);
    let cases = [(up.clone(), "\nWord".to_string()), (up, "   \nWord".to_string()), (down, format!("Word{FORCED_LINE_BREAK}").repeat(6))];
    for (path, text) in cases {
        let (mut d, sid, fid) = doc_with(&text, r, ParaAttrs { align: Some(Align::Center), ..Default::default() });
        let it = d.item_mut(fid).unwrap();
        it.path = path;
        it.text_frame_mut().unwrap().options.inset = [0.0; 4];
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        assert!(lines.len() >= 2, "{text:?}: {}", lines.len());
        for l in &lines {
            assert!(l.x1 - l.x0 >= 18.0 - 1e-6, "{text:?}: a line in a band narrower than 1.5 em: {}..{}", l.x0, l.x1);
        }
    }
}

/// A column or frame break at a paragraph's end leaves no line after it in the frame (#3734):
/// a number followed by one is set in a small round frame like the number alone.
#[test]
fn a_number_with_a_trailing_break_in_a_small_round_frame_is_set() {
    use designcraft_doc::story::{COLUMN_BREAK, FRAME_BREAK};
    let r = Rect::new(0.0, 0.0, 37.0, 37.0);
    for brk in [COLUMN_BREAK, FRAME_BREAK] {
        let text = format!("9{brk}");
        let (mut d, sid, fid) = doc_with(&text, r, ParaAttrs { align: Some(Align::Center), ..Default::default() });
        let it = d.item_mut(fid).unwrap();
        it.path = designcraft_geom::shapes::ellipse(r);
        it.text_frame_mut().unwrap().options.inset = [0.0; 4];
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.size = Some(24.0));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let digit = all_lines(&cs).iter().flat_map(|l| l.glyphs.iter()).any(|g| g.visible && g.rendered_char == '9');
        assert!(digit, "{brk:?}: the digit is set");
    }
}

/// A space the line may not break at takes room before a trailing frame break (#3734): the
/// Single-line Composer measures it as a box, so a band that holds only the digit split the
/// digit from the break. Each composer sets "9 " and the break on one line.
#[test]
fn a_no_break_space_before_a_trailing_break_in_a_round_frame_takes_room() {
    use designcraft_doc::story::FRAME_BREAK;
    let r = Rect::new(0.0, 0.0, 37.0, 37.0);
    let text = format!("9 {FRAME_BREAK}");
    for composer in [Composer::Paragraph, Composer::SingleLine] {
        let (mut d, sid, fid) = doc_with(&text, r, ParaAttrs { align: Some(Align::Center), composer: Some(composer), ..Default::default() });
        let it = d.item_mut(fid).unwrap();
        it.path = designcraft_geom::shapes::ellipse(r);
        it.text_frame_mut().unwrap().options.inset = [0.0; 4];
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.size = Some(18.0));
        d.story_mut(sid).unwrap().format_chars(1..2, |f| f.over.no_break = Some(true));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(!cs.is_overset(), "{composer:?}: the break isn't left over");
        let lines = all_lines(&cs);
        assert_eq!(lines.len(), 1, "{composer:?}: the digit and the break on one line");
    }
}

/// A short paragraph in a round frame takes a band narrower than 1.5 em only when that band holds
/// it with its indents, and not when a tab is in it (#3734): a digit with a left indent is set in
/// a small circle with room for the indent, "1 2" with a left indent stays on one line, and a tab,
/// whose width only the line's layout finds, keeps the 1.5 em minimum.
#[test]
fn a_short_paragraph_in_a_round_frame_takes_a_band_that_holds_its_indents_and_tabs() {
    let set = |d: f64, text: &str, para: ParaAttrs, size: f64| {
        let r = Rect::new(0.0, 0.0, d, d);
        let (mut doc, sid, fid) = doc_with(text, r, ParaAttrs { align: Some(Align::Center), ..para });
        let it = doc.item_mut(fid).unwrap();
        it.path = designcraft_geom::shapes::ellipse(r);
        it.text_frame_mut().unwrap().options.inset = [0.0; 4];
        doc.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.size = Some(size));
        compose_story(&doc, sid, &ComposeOptions::default())
    };
    let cs = set(37.0, "9", ParaAttrs { left_indent: Some(2.0), ..Default::default() }, 24.0);
    assert!(!cs.is_overset(), "the indented digit is set");
    let l = all_lines(&cs)[0];
    let digit = l.glyphs.iter().find(|g| g.visible && g.rendered_char == '9').unwrap();
    assert!(digit.x >= l.x0 + 2.0 - 1e-6 && digit.x + digit.adv <= l.x1 + 1e-6, "the digit and its indent stay in the slot");

    let cs = set(62.0, "1 2", ParaAttrs { left_indent: Some(2.0), ..Default::default() }, 12.0);
    let lines = all_lines(&cs);
    assert_eq!(lines.len(), 1, "both digits on one line");
    assert_eq!(lines[0].glyphs.iter().filter(|g| g.rendered_char.is_ascii_digit()).count(), 2);

    let stop = designcraft_doc::TabStop { position: 10.0, align: TabAlign::Left, leader: String::new(), align_on: String::new() };
    let cs = set(44.0, "\t9", ParaAttrs { tabs: Some(vec![stop]), ..Default::default() }, 24.0);
    let l = all_lines(&cs)[0];
    assert!(l.x1 - l.x0 >= 18.0 - 1e-6, "the tab's line is 1.5 em of 12 pt wide: {}..{}", l.x0, l.x1);
}

/// How wide a segment of a shaped frame must be for the rest of a paragraph (#3734): the text
/// with the line's indents and the mojikumi spacing at its edges, at its widest, up to the 1.5 em
/// minimum. Trailing spaces hang and take no room, and a trailing frame break leaves no line to
/// follow. A tab, whose width only the line's layout finds, a forced line break, after which more
/// lines follow, and a line with nothing to set keep the minimum.
#[test]
fn a_shaped_frame_segment_holds_the_rest_of_the_paragraph_with_its_indents() {
    let floor = 18.0;
    let digit = shape_for_script_test("9");
    let w: f64 = digit.iter().map(|g| g.adv).sum();
    assert!(w > 0.0 && w + 4.0 < floor, "{w}");
    assert_eq!(rest_width(&digit, 0.0, floor), w);
    assert_eq!(rest_width(&digit, 4.0, floor), w + 4.0, "the indents are in the segment too");
    assert_eq!(rest_width(&digit, floor, floor), floor);
    let tabbed = shape_for_script_test("\t9");
    assert!(tabbed.iter().any(|g| g.ch == '\t'));
    assert_eq!(rest_width(&tabbed, 0.0, floor), floor, "a tab keeps the minimum");
    let broken = shape_for_script_test("9\u{2028}9");
    assert!(broken.iter().any(|g| g.ch == story::FORCED_LINE_BREAK));
    assert_eq!(rest_width(&broken, 0.0, floor), floor, "a forced break keeps the minimum");
    assert_eq!(rest_width(&[], 0.0, floor), floor, "an empty line keeps the minimum");
    assert_eq!(rest_width(&shape_for_script_test("   "), 0.0, floor), floor, "so does a line of spaces");
    assert_eq!(rest_width(&shape_for_script_test("9  "), 0.0, floor), w, "trailing spaces hang");
    let framed = shape_for_script_test(&format!("9 {}", story::FRAME_BREAK));
    assert!(framed.iter().any(|g| g.ch == story::FRAME_BREAK));
    assert_eq!(rest_width(&framed, 0.0, floor), w, "a frame break ends the rest");
    let gap = shape_for_script_test("9 9");
    let inner: f64 = gap.iter().map(|g| g.adv).sum();
    assert!(inner > 2.0 * w && inner < floor, "{inner}");
    assert_eq!(rest_width(&gap, 0.0, floor), inner, "a space before a glyph takes room");
    // The spacing mojikumi gives the line's first and last glyphs is in the segment.
    let mut spaced = digit.clone();
    spaced[0].moji.start = 3.0;
    spaced.last_mut().unwrap().moji.end = 2.0;
    assert_eq!(rest_width(&spaced, 0.0, floor), w + 5.0, "the line's edges are spaced");
    // A line end that takes space back is measured with it.
    spaced.last_mut().unwrap().moji.end = -3.0;
    let tight_end = rest_width(&spaced, 0.0, floor);
    assert!((tight_end - w).abs() < 1e-9, "{tight_end} vs {w}");
    spaced[0].moji.start = floor;
    assert_eq!(rest_width(&spaced, 0.0, floor), floor);
    // A negative advance (tight tracking on the last digit) doesn't narrow it below the widest the
    // line gets before it.
    let mut tight = shape_for_script_test("999");
    let one = tight[0].adv;
    assert!(2.0 * one < floor, "{one}");
    tight[2].adv = -one / 2.0;
    assert_eq!(rest_width(&tight, 0.0, floor), 2.0 * one, "the widest point, not the end");
}

#[test]
fn triangle_frame_lines_widen_downward() {
    use designcraft_geom::{Anchor, PathData, Point, SubPath};
    let r = Rect::new(0.0, 0.0, 300.0, 300.0);
    let tri = [Point::new(150.0, 0.0), Point::new(300.0, 300.0), Point::new(0.0, 300.0)];
    let path = PathData::single(SubPath { anchors: tri.iter().map(|&p| Anchor::corner(p)).collect(), closed: true });
    let (d, sid, _) = shaped_doc(path, r, 0.0);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!(lines.len() >= 8, "{}", lines.len());
    for w in lines.windows(2) {
        assert!(w[1].x1 - w[1].x0 > w[0].x1 - w[0].x0, "{} then {}", w[0].x1 - w[0].x0, w[1].x1 - w[1].x0);
    }
    // Every slot end lies inside the triangle: |x - 150| ≤ y / 2 over the whole band.
    for l in &lines {
        for (x, y) in line_corners(l) {
            assert!((x - 150.0).abs() <= y / 2.0 + 1e-6, "({x}, {y}) outside the triangle");
        }
    }
}

#[test]
fn rectangular_frame_paths_keep_the_rectangular_layout() {
    use designcraft_geom::{Anchor, PathData, Point, SubPath};
    let r = Rect::new(20.0, 30.0, 260.0, 400.0);
    let (d, sid, _) = doc_with(&[LOREM; 4].join(" "), r, ParaAttrs::default());
    let plain = compose_story(&d, sid, &ComposeOptions::default());
    // The same rectangle drawn with an extra anchor on its top edge.
    let pts = [(20.0, 30.0), (100.0, 30.0), (260.0, 30.0), (260.0, 400.0), (20.0, 400.0)];
    let path = PathData::single(SubPath { anchors: pts.iter().map(|&(x, y)| Anchor::corner(Point::new(x, y))).collect(), closed: true });
    let (d2, sid2, _) = shaped_doc(path, r, 0.0);
    assert!(frame_specs(&d2, sid2)[0].outline.is_none());
    assert!(frame_specs(&d, sid)[0].outline.is_none());
    let redrawn = compose_story(&d2, sid2, &ComposeOptions::default());
    let key = |cs: &ComposedStory| all_lines(cs).iter().map(|l| (l.range.clone(), l.baseline, l.x0, l.x1)).collect::<Vec<_>>();
    assert_eq!(key(&plain), key(&redrawn));
}

#[test]
fn resizing_an_oval_frame_reflows_its_lines() {
    let r = Rect::new(0.0, 0.0, 240.0, 200.0);
    let (mut d, sid, fid) = shaped_doc(designcraft_geom::shapes::ellipse(r), r, 0.0);
    let cache = Cache::new();
    let small = cache.get(&d, sid, None);
    let big_r = Rect::new(0.0, 0.0, 400.0, 300.0);
    d.item_mut(fid).unwrap().path = designcraft_geom::shapes::ellipse(big_r);
    let big = cache.get(&d, sid, None);
    let (ls, lb) = (all_lines(&small), all_lines(&big));
    assert!(lb.len() > ls.len(), "{} vs {}", lb.len(), ls.len());
    for l in &lb {
        for p in line_corners(l) {
            assert!(in_ellipse(big_r, p), "line corner {p:?} outside the resized oval");
        }
    }
    assert!(lb.iter().map(|l| l.x1 - l.x0).fold(0.0, f64::max) > 300.0);
}

#[test]
fn vertical_oval_frame_sets_columns_inside_the_turned_ellipse() {
    let r = Rect::new(0.0, 0.0, 300.0, 200.0);
    let (mut d, sid, _) = shaped_doc(designcraft_geom::shapes::ellipse(r), r, 0.0);
    d.story_mut(sid).unwrap().vertical = true;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!(!lines.is_empty());
    // The turned box is 200 wide and 300 tall; the ellipse turns with it.
    let turned = Rect::new(0.0, 0.0, 200.0, 300.0);
    for l in &lines {
        for p in line_corners(l) {
            assert!(in_ellipse(turned, p), "line corner {p:?} outside the turned oval");
        }
    }
}

#[test]
fn oval_frame_columns_each_follow_the_outline() {
    let r = Rect::new(0.0, 0.0, 400.0, 300.0);
    let (mut d, sid, fid) = shaped_doc(designcraft_geom::shapes::ellipse(r), r, 0.0);
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!(lines.iter().any(|l| l.column == 1));
    for l in &lines {
        for p in line_corners(l) {
            assert!(in_ellipse(r, p), "line corner {p:?} outside the oval");
        }
    }
}

#[test]
fn degenerate_frame_outlines_compose_without_panicking() {
    use designcraft_geom::{Anchor, PathData, Point, SubPath};
    let tri = |pts: [(f64, f64); 3]| {
        PathData::single(SubPath { anchors: pts.iter().map(|&(x, y)| Anchor::corner(Point::new(x, y))).collect(), closed: true })
    };
    let r = Rect::new(0.0, 0.0, 200.0, 200.0);
    for path in [
        tri([(0.0, 0.0), (100.0, 100.0), (200.0, 200.0)]),
        tri([(0.0, 0.0), (f64::NAN, 100.0), (200.0, 200.0)]),
        designcraft_geom::shapes::ellipse(Rect::new(-1e15, -1e15, 1e15, 1e15)),
    ] {
        let (d, sid, _) = shaped_doc(path, r, 1e300);
        let _ = compose_story(&d, sid, &ComposeOptions::default());
    }
}

#[test]
fn cache_recomposes_when_the_baseline_grid_changes() {
    let para = ParaAttrs { grid_align: Some(GridAlign::AllLines), ..Default::default() };
    let (mut d, sid, _) = doc_with(LOREM, Rect::new(0.0, 0.0, 200.0, 600.0), para);
    let cache = Cache::new();
    let a = cache.get(&d, sid, None);
    d.settings.baseline_grid.increment = 30.0;
    let b = cache.get(&d, sid, None);
    assert!(!Arc::ptr_eq(&a, &b));
    let (la, lb) = (&a.frames[0].lines[1], &b.frames[0].lines[1]);
    assert!((la.baseline - lb.baseline).abs() > 1.0, "{} {}", la.baseline, lb.baseline);
}

/// A cache over another uses its compositions of the same state, and composes an older state
/// without replacing the other cache's composition of the current one.
#[test]
fn a_cache_over_another_reads_it_without_writing_to_it() {
    let (old, sid, _) = doc_with(LOREM, Rect::new(0.0, 0.0, 200.0, 600.0), ParaAttrs::default());
    let mut new = old.clone();
    new.story_mut(sid).unwrap().rev += 1;
    let base = Arc::new(Cache::new());
    let current = base.get(&new, sid, None);
    let reader = Cache::over(Arc::clone(&base));
    assert!(reader.base().is_some_and(|b| Arc::ptr_eq(b, &base)));
    assert!(Arc::ptr_eq(&reader.get(&new, sid, None), &current), "the base's composition is used");
    let earlier = reader.get(&old, sid, None);
    assert!(!Arc::ptr_eq(&earlier, &current));
    assert!(Arc::ptr_eq(&reader.get(&old, sid, None), &earlier), "kept in the reader");
    assert!(Arc::ptr_eq(&base.get(&new, sid, None), &current), "the base keeps the current state's composition");
    assert!(base.composed_for(&old, sid).is_none(), "the base holds nothing of the older state");
}

/// The cross-reference and running-header indexes are built from compositions that depend on the
/// baseline grid and the font scope, so a change to either builds them again, in a cache and in a
/// cache over it.
#[test]
fn the_document_indexes_are_rebuilt_when_the_grid_or_font_scope_changes() {
    let para = ParaAttrs { grid_align: Some(GridAlign::AllLines), ..Default::default() };
    let (d, _, _) = doc_with(LOREM, Rect::new(0.0, 0.0, 200.0, 600.0), para);
    let base = Arc::new(Cache::new());
    let (xrefs, running) = (base.xref_index(&d), base.running_index(&d));
    let mut grid = d.clone();
    grid.settings.baseline_grid.increment = 30.0;
    let mut scope = d.clone();
    scope.font_scope += 1;
    for (changed, what) in [(&grid, "grid"), (&scope, "font scope")] {
        let reader = Cache::over(Arc::clone(&base));
        assert!(!Arc::ptr_eq(&reader.xref_index(changed), &xrefs), "{what}: the base's cross-reference index is not used");
        assert!(!Arc::ptr_eq(&reader.running_index(changed), &running), "{what}: the base's running-header index is not used");
        let own = Cache::new();
        let (x, r) = (own.xref_index(&d), own.running_index(&d));
        assert!(!Arc::ptr_eq(&own.xref_index(changed), &x), "{what}: cross-reference index rebuilt");
        assert!(!Arc::ptr_eq(&own.running_index(changed), &r), "{what}: running-header index rebuilt");
    }
    let reader = Cache::over(Arc::clone(&base));
    assert!(Arc::ptr_eq(&reader.xref_index(&d), &xrefs), "the same state uses the base's index");
}

/// Two single pages 618 pt tall, top margins 36 and 48, each with an overset 11/13 story aligned
/// to a baseline grid (start 0, increment 13) and a frame filling its margin box (bottom 582).
fn grid_margin_doc(relative_to: designcraft_doc::GridRelative) -> (Document, [StoryId; 2]) {
    let mut d = Document::new(&NewDocument {
        height: 618.0,
        pages: 2,
        facing_pages: false,
        margins: designcraft_doc::Margins::uniform(36.0),
        ..Default::default()
    });
    Arc::make_mut(&mut d.spreads[1]).pages[0].margins.top = 48.0;
    Arc::make_mut(&mut d.spreads[1]).pages[0].local_margins = true;
    d.settings.baseline_grid.start = 0.0;
    d.settings.baseline_grid.increment = 13.0;
    d.settings.baseline_grid.relative_to = relative_to;
    let lid = d.default_layer();
    let para = ParaFormat { para: ParaAttrs { grid_align: Some(GridAlign::AllLines), ..Default::default() }, ..Default::default() };
    let text = [LOREM; 12].join(" ");
    let mut sids = Vec::new();
    for (si, top) in [(0, 36.0), (1, 48.0)] {
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(si), Rect::new(36.0, top, 336.0, 582.0), lid, &text, para.clone()).unwrap();
        let st = d.story_mut(sid).unwrap();
        st.paras[0].chars =
            designcraft_doc::CharAttrs { size: Some(11.0), leading: Some(designcraft_doc::Leading::Points(13.0)), ..Default::default() };
        sids.push(sid);
    }
    (d, [sids[0], sids[1]])
}

/// Page y of a frame's baselines (the frame's inner space is its page's: it has no transform).
fn page_baselines(d: &Document, sid: StoryId) -> Vec<f64> {
    let cs = compose_story(d, sid, &ComposeOptions::default());
    assert!(cs.is_overset());
    cs.frames[0].lines.iter().map(|l| l.baseline).collect()
}

#[test]
fn baseline_grid_relative_to_the_top_margin_starts_at_each_pages_margin() {
    use designcraft_doc::GridRelative;
    let (d, [p1, p2]) = grid_margin_doc(GridRelative::TopMargin);
    // Grid lines at 36 + 13n on page 1: 42 lines from 49 to 582.
    let lines = page_baselines(&d, p1);
    assert!((lines[0] - 49.0).abs() < 1e-6, "{lines:?}");
    assert!(lines.iter().enumerate().all(|(n, y)| (y - (49.0 + 13.0 * n as f64)).abs() < 1e-6), "{lines:?}");
    assert_eq!(lines.len(), 42);
    // Page 2's own margin: lines at 48 + 13n.
    let lines = page_baselines(&d, p2);
    assert!((lines[0] - 61.0).abs() < 1e-6, "{lines:?}");
    // From the top of the page the lines are at 13n: the first at 52, and one line fewer.
    let (d, [p1, _]) = grid_margin_doc(GridRelative::TopOfPage);
    let lines = page_baselines(&d, p1);
    assert!((lines[0] - 52.0).abs() < 1e-6, "{lines:?}");
    assert_eq!(lines.len(), 41);
}

/// A frame's custom grid (start 10, increment 13) measured from the page top, the top margin
/// (36), the frame top (100) or the top inset (6 below it).
#[test]
fn frame_baseline_grid_relative_to_page_margin_frame_or_inset() {
    use designcraft_doc::{FrameBaselineGrid, FrameGridRelative as R};
    let first_baseline = |relative_to: Option<R>| {
        let mut d = Document::new(&NewDocument { margins: designcraft_doc::Margins::uniform(36.0), ..Default::default() });
        let lid = d.default_layer();
        let para = ParaFormat { para: ParaAttrs { grid_align: Some(GridAlign::AllLines), ..Default::default() }, ..Default::default() };
        let (fid, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 100.0, 336.0, 400.0), lid, "Grid", para).unwrap();
        let st = d.story_mut(sid).unwrap();
        st.paras[0].chars =
            designcraft_doc::CharAttrs { size: Some(11.0), leading: Some(designcraft_doc::Leading::Points(13.0)), ..Default::default() };
        let tf = d.item_mut(fid).unwrap().text_frame_mut().unwrap();
        tf.options.inset = [6.0, 0.0, 0.0, 0.0];
        tf.options.baseline_grid = relative_to.map(|r| FrameBaselineGrid { relative_to: r, ..FrameBaselineGrid::new(10.0, 13.0) });
        // A document grid that matches none of the frame grids.
        d.settings.baseline_grid.start = 0.0;
        d.settings.baseline_grid.increment = 0.0;
        compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].baseline
    };
    // Without a grid the first baseline sits an ascent below the top inset.
    let natural = first_baseline(None);
    assert!(natural > 106.0 && natural < 120.0, "{natural}");
    for (r, origin) in [(R::TopOfPage, 10.0), (R::TopMargin, 46.0), (R::TopOfFrame, 110.0), (R::TopInset, 116.0)] {
        let want = (0..).map(|n| origin + 13.0 * f64::from(n)).find(|y| *y >= natural - 1e-9).unwrap();
        let got = first_baseline(Some(r));
        assert!((got - want).abs() < 1e-6, "{r:?}: first baseline {got}, want {want} (natural {natural})");
    }
}

/// A group's transform moves a frame from the left page of a spread to the right one: the grid
/// starts at the right page's top margin.
#[test]
fn baseline_grid_follows_a_grouped_frame_to_its_page() {
    use designcraft_doc::{Content, GridRelative, Item, ItemId, Shape};
    let mut d = Document::new(&NewDocument { pages: 3, facing_pages: true, margins: designcraft_doc::Margins::uniform(36.0), ..Default::default() });
    Arc::make_mut(&mut d.spreads[1]).pages[1].margins.top = 48.0;
    d.settings.baseline_grid.start = 0.0;
    d.settings.baseline_grid.increment = 13.0;
    d.settings.baseline_grid.relative_to = GridRelative::TopMargin;
    let lid = d.default_layer();
    let para = ParaFormat { para: ParaAttrs { grid_align: Some(GridAlign::AllLines), ..Default::default() }, ..Default::default() };
    let (fid, sid) = d.add_text_frame(SpreadRef::Doc(1), Rect::new(36.0, 36.0, 336.0, 582.0), lid, LOREM, para).unwrap();
    let sp = Arc::make_mut(&mut d.spreads[1]);
    let at = sp.items.iter().position(|it| it.id == fid).unwrap();
    let frame = sp.items.remove(at);
    let right = sp.pages[1].x;
    let mut g = Item::new(ItemId(d.alloc()), lid, Shape::Group, designcraft_geom::PathData::default());
    g.content = Content::Group { items: vec![frame] };
    g.xf = designcraft_geom::Affine::translate((right, 0.0));
    Arc::make_mut(&mut d.spreads[1]).items.push(Arc::new(g));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let first = cs.frames[0].lines[0].baseline;
    assert!((first - 61.0).abs() < 1e-6, "{first}");
}

/// Rotated, flipped, or non-upright text frames cannot align baselines to the horizontal document
/// baseline grid; skipping it keeps identical rotated frames independent of spread y position.
#[test]
fn rotated_frames_skip_the_document_baseline_grid() {
    use designcraft_doc::{Content, GridRelative, Item, ItemId, Leading, Shape};
    let _ = FontDb::global().families();

    let new_doc = || {
        let mut d = Document::new(&NewDocument { width: 595.276, height: 841.89, pages: 1, facing_pages: false, ..Default::default() });
        d.settings.baseline_grid.start = 36.0;
        d.settings.baseline_grid.increment = 12.0;
        d.settings.baseline_grid.relative_to = GridRelative::TopOfPage;
        d
    };
    let add_frame = |d: &mut Document, w: f64, h: f64, text: &str, leading: f64, align: GridAlign, xf: Affine| {
        let lid = d.default_layer();
        let para = ParaFormat { para: ParaAttrs { grid_align: Some(align), ..Default::default() }, ..Default::default() };
        let (fid, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, w, h), lid, text, para).unwrap();
        let it = d.item_mut(fid).unwrap();
        it.xf = xf;
        let opts = &mut it.text_frame_mut().unwrap().options;
        opts.first_baseline = FirstBaseline::Leading;
        opts.inset = [0.0; 4];
        let st = d.story_mut(sid).unwrap();
        for p in &mut st.paras {
            p.chars = designcraft_doc::CharAttrs { size: Some(9.0), leading: Some(Leading::Points(leading)), ..Default::default() };
        }
        st.format_chars(0..text.len(), |f| {
            f.over.size = Some(9.0);
            f.over.leading = Some(Leading::Points(leading));
        });
        (fid, sid)
    };

    let five = "Lorem ipsum dolor\nsit amet, consectetur\nadipiscing elit, sed\ndo eiusmod tempor\nincididunt ut labore";
    let one = "Lorem ipsum dolor sit";
    let ys = [40.0, 235.0, 430.0, 625.0];

    // 90° and 270° rotated frames across 0/3/6/9 pt grid phase shifts (pages 1 and 2 of #3542).
    for (h, text, expected_lines) in [(66.0, five, 5usize), (15.0, one, 1usize)] {
        for (name, linear) in [
            ("90 exact", Affine::new([0.0, 1.0, -1.0, 0.0, 0.0, 0.0])),
            ("270 exact", Affine::new([0.0, -1.0, 1.0, 0.0, 0.0, 0.0])),
            ("90 rad", Affine::rotate(std::f64::consts::FRAC_PI_2)),
            ("270 rad", Affine::rotate(-std::f64::consts::FRAC_PI_2)),
        ] {
            for y in ys {
                let mut d = new_doc();
                let xf = Affine::translate((220.0, y)) * linear;
                let (_, sid_grid) = add_frame(&mut d, 150.0, h, text, 12.0, GridAlign::AllLines, xf);
                let (_, sid_plain) = add_frame(&mut d, 150.0, h, text, 12.0, GridAlign::None, xf);
                assert_eq!(frame_specs(&d, sid_grid)[0].grid, None, "{name} at y={y} must skip document grid");
                let cs_grid = compose_story(&d, sid_grid, &ComposeOptions::default());
                let cs_plain = compose_story(&d, sid_plain, &ComposeOptions::default());
                assert!(!cs_grid.is_overset(), "{name} h={h} at y={y} went overset");
                let b_grid: Vec<f64> = all_lines(&cs_grid).iter().map(|l| l.baseline).collect();
                let b_plain: Vec<f64> = all_lines(&cs_plain).iter().map(|l| l.baseline).collect();
                assert_eq!(b_grid.len(), expected_lines, "{name} h={h} at y={y}");
                assert_eq!(b_grid.len(), b_plain.len());
                for (a, b) in b_grid.iter().zip(&b_plain) {
                    assert!((a - b).abs() < 1e-6, "{name} h={h} at y={y}: {b_grid:?} != {b_plain:?}");
                }
            }
        }
    }

    // 9/15 pt in 150x80 frame: leading > 12 pt grid increment (page 3 of #3542).
    {
        let mut d = new_doc();
        let rot270 = Affine::new([0.0, -1.0, 1.0, 0.0, 40.0, 190.0]);
        let (_, sid_rot_grid) = add_frame(&mut d, 150.0, 80.0, five, 15.0, GridAlign::AllLines, rot270);
        let (_, sid_rot_plain) = add_frame(&mut d, 150.0, 80.0, five, 15.0, GridAlign::None, rot270);
        let (_, sid_upright_grid) = add_frame(&mut d, 150.0, 80.0, five, 15.0, GridAlign::AllLines, Affine::translate((400.0, 48.0)));
        let cs_rot_grid = compose_story(&d, sid_rot_grid, &ComposeOptions::default());
        let cs_rot_plain = compose_story(&d, sid_rot_plain, &ComposeOptions::default());
        let cs_upright_grid = compose_story(&d, sid_upright_grid, &ComposeOptions::default());
        assert!(!cs_rot_grid.is_overset());
        assert_eq!(all_lines(&cs_rot_grid).len(), 5);
        assert_eq!(all_lines(&cs_rot_grid).len(), all_lines(&cs_rot_plain).len());
        // Upright control still snaps 15 pt leading onto 24 pt steps of the 12 pt document grid.
        assert!(cs_upright_grid.is_overset());
        assert_eq!(all_lines(&cs_upright_grid).len(), 3);
    }

    // 180°, arbitrary angles, vertical flip, and degenerate/non-finite transforms skip the grid.
    for (label, xf) in [
        ("180", Affine::rotate(std::f64::consts::PI)),
        ("1.75 deg", Affine::rotate(1.75_f64.to_radians())),
        ("30 deg", Affine::rotate(30.0_f64.to_radians())),
        ("flipped y", Affine::scale_non_uniform(1.0, -1.0)),
        ("zero xx", Affine::scale_non_uniform(0.0, 1.0)),
        ("zero yy", Affine::scale_non_uniform(1.0, 0.0)),
        ("nan", Affine::new([f64::NAN, 0.0, 0.0, 1.0, 0.0, 0.0])),
    ] {
        let mut d = new_doc();
        let (_, sid) = add_frame(&mut d, 150.0, 66.0, five, 12.0, GridAlign::AllLines, Affine::translate((100.0, 100.0)) * xf);
        assert_eq!(frame_specs(&d, sid)[0].grid, None, "{label} must not use document grid");
    }

    // Rotated parent group: upright child inside 90° group skips grid; -90° child inside +90° group aligns.
    for (child_xf, expect_grid) in [(Affine::IDENTITY, false), (Affine::rotate(-std::f64::consts::FRAC_PI_2), true)] {
        let mut d = new_doc();
        let (fid, sid) = add_frame(&mut d, 150.0, 66.0, five, 12.0, GridAlign::AllLines, child_xf);
        let (gid, lid) = (ItemId(d.alloc()), d.default_layer());
        let sp = Arc::make_mut(&mut d.spreads[0]);
        let at = sp.items.iter().position(|it| it.id == fid).unwrap();
        let frame = sp.items.remove(at);
        let mut g = Item::new(gid, lid, Shape::Group, designcraft_geom::PathData::default());
        g.content = Content::Group { items: vec![frame] };
        g.xf = Affine::translate((150.0, 150.0)) * Affine::rotate(std::f64::consts::FRAC_PI_2);
        sp.items.push(Arc::new(g));
        assert_eq!(frame_specs(&d, sid)[0].grid.is_some(), expect_grid);
    }

    // Scaled upright frame maps spread grid y = 36 + 12n into inner space (divide by yy).
    {
        let mut d = new_doc();
        let xf = Affine::translate((50.0, 10.0)) * Affine::scale_non_uniform(1.0, 2.0);
        let (_, sid) = add_frame(&mut d, 150.0, 100.0, five, 12.0, GridAlign::AllLines, xf);
        assert!(frame_specs(&d, sid)[0].grid.is_some());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        assert!(!lines.is_empty());
        for l in lines {
            let spread_y = (xf * designcraft_geom::Point::new(0.0, l.baseline)).y;
            assert!(on_grid(spread_y, (36.0, 12.0)), "scaled frame spread_y={spread_y} off grid");
        }
    }
}

/// In a rotated frame, frame-relative custom baseline grids (TopOfFrame, TopInset) keep aligning
/// independently of spread y, while page-relative custom grids (TopOfPage, TopMargin) are skipped.
#[test]
fn custom_frame_grid_in_rotated_frame_keeps_frame_relative_and_skips_page_relative() {
    use designcraft_doc::{FrameBaselineGrid, FrameGridRelative as R, GridRelative, Leading};
    let _ = FontDb::global().families();

    let make_rotated = |relative_to: R, y: f64| {
        let mut d = Document::new(&NewDocument { margins: designcraft_doc::Margins::uniform(36.0), ..Default::default() });
        d.settings.baseline_grid.start = 0.0;
        d.settings.baseline_grid.increment = 0.0;
        d.settings.baseline_grid.relative_to = GridRelative::TopOfPage;
        let lid = d.default_layer();
        let para = ParaFormat { para: ParaAttrs { grid_align: Some(GridAlign::AllLines), ..Default::default() }, ..Default::default() };
        let text = "One\nTwo\nThree";
        let (fid, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 150.0, 80.0), lid, text, para).unwrap();
        {
            let it = d.item_mut(fid).unwrap();
            it.xf = Affine::translate((220.0, y)) * Affine::rotate(std::f64::consts::FRAC_PI_2);
            let tf = it.text_frame_mut().unwrap();
            tf.options.inset = [6.0, 0.0, 0.0, 0.0];
            tf.options.baseline_grid = Some(FrameBaselineGrid { relative_to, ..FrameBaselineGrid::new(10.0, 13.0) });
        }
        let st = d.story_mut(sid).unwrap();
        for p in &mut st.paras {
            p.chars = designcraft_doc::CharAttrs { size: Some(11.0), leading: Some(Leading::Points(13.0)), ..Default::default() };
        }
        st.format_chars(0..text.len(), |f| {
            f.over.size = Some(11.0);
            f.over.leading = Some(Leading::Points(13.0));
        });
        (d, sid)
    };

    for (rel, origin) in [(R::TopOfFrame, 10.0), (R::TopInset, 16.0)] {
        let (d1, s1) = make_rotated(rel, 40.0);
        let (d2, s2) = make_rotated(rel, 235.0);
        let g1 = frame_specs(&d1, s1)[0].grid;
        let g2 = frame_specs(&d2, s2)[0].grid;
        assert_eq!(g1, Some((origin, 13.0)), "{rel:?} at y=40");
        assert_eq!(g2, Some((origin, 13.0)), "{rel:?} at y=235");
        let l1: Vec<f64> = all_lines(&compose_story(&d1, s1, &ComposeOptions::default())).iter().map(|l| l.baseline).collect();
        let l2: Vec<f64> = all_lines(&compose_story(&d2, s2, &ComposeOptions::default())).iter().map(|l| l.baseline).collect();
        assert_eq!(l1.len(), 3);
        assert_eq!(l1, l2);
        assert!(l1.iter().all(|&b| on_grid(b, (origin, 13.0))), "{rel:?}: {l1:?}");
    }

    for rel in [R::TopOfPage, R::TopMargin] {
        let (d, s) = make_rotated(rel, 40.0);
        assert_eq!(frame_specs(&d, s)[0].grid, None, "{rel:?} in rotated frame must skip grid");
    }
}

#[test]
fn cache_recomposes_when_the_grid_reference_or_a_top_margin_changes() {
    use designcraft_doc::GridRelative;
    let (mut d, [p1, _]) = grid_margin_doc(GridRelative::TopOfPage);
    let cache = Cache::new();
    let a = cache.get(&d, p1, None);
    d.settings.baseline_grid.relative_to = GridRelative::TopMargin;
    let b = cache.get(&d, p1, None);
    assert!(!Arc::ptr_eq(&a, &b));
    assert!((a.frames[0].lines[0].baseline - b.frames[0].lines[0].baseline).abs() > 1.0);
    Arc::make_mut(&mut d.spreads[0]).pages[0].margins.top = 40.0;
    let c = cache.get(&d, p1, None);
    assert!(!Arc::ptr_eq(&b, &c));
    assert!((b.frames[0].lines[0].baseline - c.frames[0].lines[0].baseline).abs() > 1.0);
}

/// Pages trading places under a frame: the frame is on the other page, with its top margin.
#[test]
fn cache_recomposes_when_the_page_under_a_frame_changes() {
    use designcraft_doc::GridRelative;
    let mut d = Document::new(&NewDocument { pages: 3, facing_pages: true, margins: designcraft_doc::Margins::uniform(36.0), ..Default::default() });
    Arc::make_mut(&mut d.spreads[1]).pages[1].margins.top = 48.0;
    d.settings.baseline_grid.start = 0.0;
    d.settings.baseline_grid.increment = 13.0;
    d.settings.baseline_grid.relative_to = GridRelative::TopMargin;
    let lid = d.default_layer();
    let para = ParaFormat { para: ParaAttrs { grid_align: Some(GridAlign::AllLines), ..Default::default() }, ..Default::default() };
    let x = d.spreads[1].pages[0].x;
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(1), Rect::new(x + 36.0, 36.0, x + 336.0, 582.0), lid, LOREM, para).unwrap();
    let cache = Cache::new();
    let a = cache.get(&d, sid, None);
    let sp = Arc::make_mut(&mut d.spreads[1]);
    let (x0, x1) = (sp.pages[0].x, sp.pages[1].x);
    (sp.pages[0].x, sp.pages[1].x) = (x1, x0);
    let b = cache.get(&d, sid, None);
    assert!(!Arc::ptr_eq(&a, &b));
    assert_eq!(b.frames[0].lines[0].baseline, compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].baseline);
    assert!((a.frames[0].lines[0].baseline - b.frames[0].lines[0].baseline).abs() > 1.0);
}

#[test]
fn cache_recomposes_when_a_wrap_layer_is_hidden() {
    let (mut d, sid, _) = doc_with(&[LOREM; 2].join(" "), Rect::new(0.0, 0.0, 300.0, 800.0), ParaAttrs::default());
    let lid = d.default_layer();
    let id = ItemId(d.alloc());
    let mut it =
        designcraft_doc::Item::new(id, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 120.0, 60.0)));
    it.wrap.mode = WrapMode::BoundingBox;
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let cache = Cache::new();
    let a = cache.get(&d, sid, None);
    assert!(a.frames[0].lines[0].x0 >= 120.0 - 1e-6);
    // A hidden layer's objects stop wrapping text only when the layer suppresses it.
    d.layer_mut(lid).unwrap().visible = false;
    let hidden = cache.get(&d, sid, None);
    assert!(hidden.frames[0].lines[0].x0 >= 120.0 - 1e-6, "{}", hidden.frames[0].lines[0].x0);
    d.layer_mut(lid).unwrap().suppress_wrap_when_hidden = true;
    let b = cache.get(&d, sid, None);
    assert!(!Arc::ptr_eq(&a, &b));
    assert!(b.frames[0].lines[0].x0 < 1.0, "{}", b.frames[0].lines[0].x0);
}

/// An anchored object in a frame on a hidden layer keeps wrapping other stories' text unless the
/// layer suppresses its wrap, like a page item; the cache follows the layer.
#[test]
fn anchored_object_on_a_hidden_layer_wraps_unless_the_layer_suppresses_it() {
    let long = [LOREM; 3].join(" ");
    let (mut d, a, fa) = doc_with("Anchor here.", Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
    let lid = d.default_layer();
    let (_, b) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(320.0, 0.0, 620.0, 400.0), lid, &long, ParaFormat::default()).unwrap();
    let left = all_lines(&compose_story(&d, b, &ComposeOptions::default()))[0].x0;
    let area = d.item(fa).unwrap().text_area();
    anchor_box(&mut d, a, 0, left - area.x0, 100.0 - area.y0, false, WrapMode::BoundingBox);
    let hidden = designcraft_doc::LayerId(d.alloc());
    d.layers.push(designcraft_doc::Layer {
        id: hidden,
        name: "Hidden".into(),
        color: [255, 0, 0],
        visible: false,
        locked: false,
        printable: true,
        show_guides: true,
        lock_guides: false,
        suppress_wrap_when_hidden: false,
    });
    d.item_mut(fa).unwrap().layer = hidden;
    let wrapped = |cs: &ComposedStory| {
        let band = lines_in_band(cs, 100.0, 160.0);
        assert!(!band.is_empty());
        band.iter().all(|l| l.x0 >= left + 100.0 - 1e-6)
    };
    let cache = Cache::new();
    assert!(wrapped(&compose_story(&d, b, &ComposeOptions::default())));
    assert!(wrapped(&cache.get(&d, b, None)));
    d.layer_mut(hidden).unwrap().suppress_wrap_when_hidden = true;
    assert!(!wrapped(&compose_story(&d, b, &ComposeOptions::default())));
    assert!(!wrapped(&cache.get(&d, b, None)), "the cache follows the layer");
}

/// A frame in a group is drawn on the group's layer, and its anchored objects follow that layer,
/// not the frame's own: a group takes its backmost object's layer and leaves the others on theirs.
/// They followed the frame's layer, so a group on a hidden layer that suppresses wrap still had
/// its frame's objects push text aside. The cache follows the group's layer.
#[test]
fn a_grouped_frames_anchored_objects_follow_the_groups_layer() {
    use designcraft_doc::{Content, Item, Shape};
    let long = [LOREM; 3].join(" ");
    let (mut d, a, fa) = doc_with("Anchor here.", Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
    let lid = d.default_layer();
    let (_, b) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(320.0, 0.0, 620.0, 400.0), lid, &long, ParaFormat::default()).unwrap();
    let left = all_lines(&compose_story(&d, b, &ComposeOptions::default()))[0].x0;
    let area = d.item(fa).unwrap().text_area();
    anchor_box(&mut d, a, 0, left - area.x0, 100.0 - area.y0, false, WrapMode::BoundingBox);
    let hidden = designcraft_doc::LayerId(d.alloc());
    d.layers.push(designcraft_doc::Layer {
        id: hidden,
        name: "Hidden".into(),
        color: [255, 0, 0],
        visible: false,
        locked: false,
        printable: true,
        show_guides: true,
        lock_guides: false,
        suppress_wrap_when_hidden: true,
    });
    // Group the frame (on the shown layer) with a box, the group on the hidden layer.
    let (gid, other) = (ItemId(d.alloc()), ItemId(d.alloc()));
    let sp = Arc::make_mut(&mut d.spreads[0]);
    let at = sp.items.iter().position(|it| it.id == fa).unwrap();
    let frame = sp.items.remove(at);
    let other = Item::new(other, lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 450.0, 20.0, 470.0)));
    let mut g = Item::new(gid, hidden, Shape::Group, designcraft_geom::PathData::default());
    g.content = Content::Group { items: vec![frame, Arc::new(other)] };
    sp.items.insert(at, Arc::new(g));
    assert_eq!(d.item(fa).unwrap().layer, lid);
    let wrapped = |cs: &ComposedStory| {
        let band = lines_in_band(cs, 100.0, 160.0);
        assert!(!band.is_empty());
        band.iter().all(|l| l.x0 >= left + 100.0 - 1e-6)
    };
    let cache = Cache::new();
    assert!(!wrapped(&compose_story(&d, b, &ComposeOptions::default())), "the group's hidden layer suppresses the wrap");
    assert!(!wrapped(&cache.get(&d, b, None)));
    d.layer_mut(hidden).unwrap().suppress_wrap_when_hidden = false;
    assert!(wrapped(&compose_story(&d, b, &ComposeOptions::default())));
    assert!(wrapped(&cache.get(&d, b, None)), "the cache follows the group's layer");
    // The frame's own layer doesn't count: hidden and suppressing, under a group on a shown layer.
    d.layer_mut(hidden).unwrap().suppress_wrap_when_hidden = true;
    d.item_mut(gid).unwrap().layer = lid;
    d.item_mut(fa).unwrap().layer = hidden;
    assert!(wrapped(&compose_story(&d, b, &ComposeOptions::default())));
    assert!(wrapped(&cache.get(&d, b, None)));
}

/// The document-wide indexes (running headers, cross-reference pages) are rebuilt when a layer
/// starts or stops wrapping text, which can move text to other pages; showing or hiding a layer
/// doesn't replace the spreads. Hiding one that keeps wrapping changes nothing.
#[test]
fn document_indexes_follow_whether_a_layer_wraps_text() {
    let (mut d, _, _) = doc_with(LOREM, Rect::new(0.0, 0.0, 300.0, 400.0), ParaAttrs::default());
    let lid = d.default_layer();
    let cache = Cache::new();
    let (running, xrefs) = (cache.running_index(&d), cache.xref_index(&d));
    d.layer_mut(lid).unwrap().visible = false;
    assert!(Arc::ptr_eq(&running, &cache.running_index(&d)), "hidden, its objects still wrap text");
    d.layer_mut(lid).unwrap().suppress_wrap_when_hidden = true;
    assert!(!Arc::ptr_eq(&running, &cache.running_index(&d)));
    assert!(!Arc::ptr_eq(&xrefs, &cache.xref_index(&d)));
}

#[test]
fn cache_recomposes_page_numbers_when_a_section_is_renumbered() {
    let text = story::PAGE_NUMBER.to_string();
    let (mut d, sid, _) = doc_with(&text, Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
    let cache = Cache::new();
    let a = cache.get(&d, sid, None);
    assert_eq!(a.frames[0].lines[0].glyphs.len(), 1);
    d.sections[0].start_number = Some(1000);
    let b = cache.get(&d, sid, None);
    assert!(!Arc::ptr_eq(&a, &b));
    assert_eq!(b.frames[0].lines[0].glyphs.len(), 4);
}

#[test]
fn spaces_at_the_end_of_a_paragraph_take_no_room() {
    // A frame as wide as "2 VOOR" also holds "2 VOOR " on one line: the trailing space hangs.
    let (d, sid, _) = doc_with("2 VOOR", Rect::new(0.0, 0.0, 500.0, 100.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = all_lines(&cs)[0];
    let width = l.end_x - l.x0;
    for text in ["2 VOOR ", "2 VOOR  ", "2 VOOR \u{2028}more"] {
        let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, width + 0.02, 100.0), ParaAttrs::default());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let first = all_lines(&cs)[0];
        assert_eq!(&text[first.range.clone()].trim_end(), &"2 VOOR", "{text:?}");
    }
}

/// A story that ends with a return isn't overset when only its empty last paragraph doesn't fit,
/// as in InDesign (Montilla Design's file: a caption fitted to its three lines, "No errors"). Text
/// that doesn't fit still is.
#[test]
fn an_empty_last_paragraph_isnt_overset() {
    // 12 pt, 14.4 leading: two lines fit in 35 pt, a third (baseline ~40) doesn't.
    let (d, sid, _) = doc_with("One\nTwo\n", Rect::new(0.0, 0.0, 200.0, 35.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(all_lines(&cs).len(), 2);
    assert!(!cs.is_overset(), "only the empty paragraph after the last return is left");
    let (d, sid, _) = doc_with("One\nTwo\nThree", Rect::new(0.0, 0.0, 200.0, 35.0), ParaAttrs::default());
    assert!(compose_story(&d, sid, &ComposeOptions::default()).is_overset());
    let (d, sid, _) = doc_with("One\nTwo\n\n", Rect::new(0.0, 0.0, 200.0, 35.0), ParaAttrs::default());
    assert!(compose_story(&d, sid, &ComposeOptions::default()).is_overset(), "an empty paragraph before the last one is text");
}

/// A paragraph that isn't World-Ready (InDesign's Paragraph Composer) sets Arabic left to right
/// in text order, each letter in its isolated form, as InDesign does.
#[test]
fn arabic_outside_a_world_ready_paragraph_runs_left_to_right_unjoined() {
    let text = "\u{0628}\u{0644}";
    let set = |world_ready: bool, text: &str| {
        let para = ParaAttrs { world_ready: Some(world_ready), ..Default::default() };
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), para);
        d.settings.glyph_fallback = true;
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        cs.frames[0].lines[0].glyphs.iter().map(|g| (g.byte, g.gid, g.x)).collect::<Vec<_>>()
    };
    let beh = set(true, "\u{0628}")[0].1;
    let lam = set(true, "\u{0644}")[0].1;
    let joined = set(true, text);
    let (b, l) = (joined.iter().find(|g| g.0 == 0).unwrap(), joined.iter().find(|g| g.0 == 2).unwrap());
    assert!(b.2 > l.2 && b.1 != beh, "World-Ready: joined, right to left");
    let plain = set(false, text);
    let (b, l) = (plain.iter().find(|g| g.0 == 0).unwrap(), plain.iter().find(|g| g.0 == 2).unwrap());
    assert!(b.2 < l.2, "left to right: {plain:?}");
    assert_eq!((b.1, l.1), (beh, lam), "isolated forms");
}

/// The Japanese composers are always World-Ready, as in InDesign (IDML has one name for each): World-Ready
/// off under one is ignored, so the paragraph sets as it reads back from IDML.
#[test]
fn a_japanese_composer_is_always_world_ready() {
    let text = "\u{0628}\u{0644}";
    let set = |composer, world_ready: bool| {
        let para = ParaAttrs { composer: Some(composer), world_ready: Some(world_ready), ..Default::default() };
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), para);
        d.settings.glyph_fallback = true;
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        cs.frames[0].lines[0].glyphs.iter().map(|g| (g.byte, g.gid, g.x)).collect::<Vec<_>>()
    };
    for composer in [designcraft_doc::Composer::Japanese, designcraft_doc::Composer::JapaneseSingleLine] {
        assert_eq!(set(composer, false), set(composer, true), "{composer:?}");
    }
    assert_ne!(set(designcraft_doc::Composer::Paragraph, false), set(designcraft_doc::Composer::Paragraph, true), "control");
}

/// A vowelled Arabic word in a paragraph that isn't World-Ready: its letters stand unjoined, left
/// to right, and each vowel mark is still drawn on its own letter (over the letter's advance, not
/// after it), with no advance of its own pushing the next letter away.
#[test]
fn vowel_marks_stay_on_their_letters_outside_a_world_ready_paragraph() {
    // Beh with fatha, lam with kasra.
    let text = "\u{0628}\u{064E}\u{0644}\u{0650}";
    let para = ParaAttrs { world_ready: Some(false), ..Default::default() };
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), para);
    d.settings.glyph_fallback = true;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    // Each letter with its mark: one cluster (the font's glyph order within it), or two.
    let glyphs: Vec<_> = cs.frames[0].lines[0].glyphs.iter().filter(|g| g.visible).collect();
    if glyphs.len() != 4 || glyphs.iter().any(|g| g.gid == 0) {
        eprintln!("skipped: no installed font has these Arabic letters and marks");
        return;
    }
    let pair = |first: usize| {
        let (marks, bases): (Vec<&PlacedGlyph>, Vec<&PlacedGlyph>) =
            glyphs.iter().copied().filter(|g| g.byte == first || (g.byte == first + 2 && g.len > 0)).partition(|g| g.adv.abs() < 0.01);
        assert_eq!((marks.len(), bases.len()), (1, 1), "a letter and its mark at byte {first}");
        (bases[0], marks[0])
    };
    let ((beh, fatha), (lam, kasra)) = (pair(0), pair(4));
    assert!(beh.x < lam.x, "left to right: {} {}", beh.x, lam.x);
    assert!(lam.x >= beh.x + beh.adv - 0.01, "the fatha pushes nothing away: {} {} {}", beh.x, beh.adv, lam.x);
    for (mark, base) in [(fatha, beh), (kasra, lam)] {
        let outline = designcraft_fonts::FontDb::global().outline(mark.face.get(), mark.gid);
        let ink = designcraft_geom::Shape::bounding_box(&*outline);
        let (x0, x1) = (mark.x + ink.x0 * mark.sx, mark.x + ink.x1 * mark.sx);
        let centre = (x0 + x1) / 2.0;
        assert!(centre > base.x && centre < base.x + base.adv, "the mark ({x0}..{x1}) is on its letter ({}..{})", base.x, base.x + base.adv);
    }
}

/// A paragraph that isn't World-Ready sets its lines left to right whatever its direction, as
/// InDesign's Paragraph Composer does: beside an object the left segment fills first, and the
/// first-line indent and the drop cap are at the left edge. A right-to-left paragraph's lines
/// used to start at the right even so.
#[test]
fn a_paragraph_that_isnt_world_ready_places_its_lines_from_the_left() {
    let not_world_ready = |para: &mut ParaAttrs| {
        para.direction = Some(designcraft_doc::TextDirection::RightToLeft);
        para.world_ready = Some(false);
        para.align = Some(Align::Left);
    };
    let left_edge = |l: &Line| l.glyphs.iter().filter(|g| g.visible).map(|g| g.x).fold(f64::MAX, f64::min);
    // Beside an object with text on both sides: the left segment, then the right one.
    let (mut d, sid) = doc_with_ellipse(WrapMode::Contour, WrapSide::BothSides);
    not_world_ready(&mut d.story_mut(sid).unwrap().paras[0].para);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = &cs.frames[0].lines;
    let pairs: Vec<(&Line, &Line)> = lines.windows(2).filter(|w| w[0].baseline == w[1].baseline).map(|w| (&w[0], &w[1])).collect();
    assert!(pairs.len() >= 4, "{} lines share a baseline", pairs.len());
    for (first, second) in &pairs {
        assert!(first.x1 < 150.0 && second.x0 > 150.0, "left segment first: {} {}", first.x1, second.x0);
        assert_eq!(first.range.end, second.range.start);
    }
    // The first-line indent is at the left.
    let mut para = ParaAttrs { first_line_indent: Some(20.0), ..Default::default() };
    not_world_ready(&mut para);
    let (d, sid, _) = doc_with(LOREM, Rect::new(0.0, 0.0, 200.0, 300.0), para);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!((left_edge(lines[0]) - 20.0).abs() < 1.0, "first line indented: {}", left_edge(lines[0]));
    assert!(left_edge(lines[1]).abs() < 1.0, "the next line at the edge: {}", left_edge(lines[1]));
    // So is the drop cap, with its lines' text after it.
    let mut para = drop_cap(2, 1);
    not_world_ready(&mut para);
    let (d, sid, _) = drop_doc(LOREM, para);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let dc = lines[0].glyphs.iter().find(|g| g.byte == 0).unwrap();
    assert!(dc.x < 1.0 && !dc.rtl, "{dc:?}");
    for l in &lines[..2] {
        assert!(l.glyphs.iter().filter(|g| g.byte > 0 && g.visible).all(|g| g.x >= dc.x + dc.adv - 0.5));
    }
}

/// Outside a World-Ready paragraph a parenthesis in the drop cap is drawn unmirrored, like the
/// same parenthesis in the line. The drop cap used to be split off before mirroring was resolved,
/// so it kept the mirrored glyph of the right-to-left run it was shaped in.
#[test]
fn a_drop_cap_parenthesis_outside_a_world_ready_paragraph_isnt_mirrored() {
    let text = "(\u{0627}\u{0628}) \u{0627}\u{0628}";
    let first = |drop: bool| {
        let mut para = if drop { drop_cap(2, 1) } else { ParaAttrs::default() };
        para.world_ready = Some(false);
        // One face for all of it (no fallback), so the parenthesis is shaped in the Arabic's run.
        let (mut d, sid, _) = drop_doc(text, para);
        d.settings.glyph_fallback = false;
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let g = cs.frames[0].lines[0].glyphs.iter().find(|g| g.byte == 0).cloned().unwrap();
        (g.gid, g.face.glyph_for('('), g.face.glyph_for(')'))
    };
    let (gid, open, close) = first(false);
    assert!(open != 0 && open != close && gid == open, "in the line: {gid} ( {open} ) {close}");
    let (gid, open, _) = first(true);
    assert_eq!(gid, open, "in the drop cap");
}

/// A paragraph that isn't World-Ready stretches no Arabic joins with kashidas: its letters
/// stand apart.
#[test]
fn a_paragraph_that_isnt_world_ready_gets_no_kashidas() {
    let text = "بسم الله الرحمن الرحيم الحمد لله رب العالمين";
    let tatweels = |world_ready: bool| {
        let para = ParaAttrs { align: Some(Align::LeftJustified), world_ready: Some(world_ready), ..Default::default() };
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 160.0, 300.0), para);
        d.settings.glyph_fallback = true;
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().flat_map(|l| l.glyphs.iter()).filter(|g| g.len == 0 && g.gid != 0 && g.face.glyph_for('\u{0640}') == g.gid).count()
    };
    assert!(tatweels(true) > 0, "World-Ready: kashidas");
    assert_eq!(tatweels(false), 0, "not World-Ready");
}

/// A paragraph that isn't World-Ready keeps Hebrew in text order even inside a right-to-left
/// isolate (U+2067 … U+2069) typed in the text: the isolate used to give it a right-to-left level
/// inside the left-to-right override, and the line reordered it.
#[test]
fn bidi_controls_dont_reorder_a_paragraph_that_isnt_world_ready() {
    let text = "a \u{2067}\u{05D0}\u{05D1}\u{2069} b";
    let xs = |world_ready: bool| {
        let para = ParaAttrs { world_ready: Some(world_ready), ..Default::default() };
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), para);
        d.settings.glyph_fallback = true;
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let x = |byte: usize| cs.frames[0].lines[0].glyphs.iter().find(|g| g.byte == byte).map(|g| g.x).unwrap();
        (x(5), x(7))
    };
    let (alef, bet) = xs(true);
    assert!(alef > bet, "World-Ready: right to left {alef} {bet}");
    let (alef, bet) = xs(false);
    assert!(alef < bet, "not World-Ready: text order {alef} {bet}");
}

#[test]
fn greek_text_gets_greek_hyphenation() {
    // Greek had no hyphenation at all: `hypher`'s Greek patterns were not among the features
    // the crate asks for, so `Lang::for_language` found nothing and Greek text set unhyphenated
    // however narrow the column (#1008).
    let text = "δημοκρατια ανθρωπος πολιτισμος δημοκρατια ανθρωπος πολιτισμος";
    let (mut d, sid, _) = doc_with(text, Rect::new(36.0, 36.0, 76.0, 700.0), ParaAttrs::default());
    let st = d.story_mut(sid).unwrap();
    let n = st.len();
    st.format_chars(0..n, |f| f.over.language = Some("Greek".into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let breaks: Vec<&str> = all_lines(&cs).into_iter().filter(|l| l.hyphenated).map(|l| text[l.range.clone()].trim_end()).collect();
    assert!(!breaks.is_empty(), "Greek text is hyphenated");
    // Every break the composer took is a break the patterns give for that word.
    for b in breaks {
        let tail = b.rsplit(' ').next().unwrap_or(b);
        let whole = text[text.find(b).unwrap() + b.len() - tail.len()..].split(|c: char| !c.is_alphabetic()).next().unwrap_or("");
        let el = hyphen::Lang::for_language("Greek").unwrap();
        let pts = hyphen::hyphen_points_in(whole, &hyphen::Limits::default(), el);
        assert!(pts.contains(&tail.chars().count()), "break {tail}- in {whole} is a hyph-el point");
    }
    // The language is reached by name and by tag, as the other languages are.
    for name in ["Greek", "Greek: Greece", "el", "el-GR"] {
        assert!(hyphen::Lang::for_language(name).is_some(), "{name} has hyphenation");
    }
    // αν-θρω-πος, the syllables hyph-el gives.
    let el = hyphen::Lang::for_language("Greek").unwrap();
    assert_eq!(hyphen::hyphen_points_in("ανθρωπος", &hyphen::Limits::default(), el), vec![2, 5]);
}

/// An object's wrap pushes the text so that a later object's anchor goes on into the next frame
/// (Learn Skills Daily's long-document exercise: pictures anchored in headings through a 79-page
/// story). Each object is placed when its anchor line is set and wraps only the lines after it,
/// in the frame its anchor lands in: the layout doesn't depend on where an earlier composition put
/// the objects, and composing again gives the same lines.
#[test]
fn an_object_wraps_the_frame_its_anchor_lands_in_after_an_earlier_object_pushed_it_on() {
    let text = [LOREM; 6].join(" ");
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (a, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 300.0), lid, &text, ParaFormat::default()).unwrap();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(320.0, 0.0, 620.0, 300.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(a, b).unwrap();
    let plain = compose_story(&d, sid, &ComposeOptions::default());
    // The second object's anchor sits near the end of the first frame without wrap.
    let late = plain.frames[0].lines.iter().rev().nth(2).unwrap().range.start + 2;
    anchor_box(&mut d, sid, late, 0.0, 0.0, true, WrapMode::BoundingBox);
    // The first, early in the first frame: 60 pt over its whole width pushes the later anchor on.
    let early = plain.frames[0].lines[1].range.start + 2;
    anchor_box(&mut d, sid, early, 0.0, 0.0, true, WrapMode::JumpObject);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let late = late + OBJECT_LEN;
    let anchor_frame = cs.frames.iter().position(|f| f.range.contains(&late) || f.range.end == late).unwrap();
    assert_eq!(anchor_frame, 1, "the later anchor went on into the second frame");
    // The first frame's lines under the first object's band keep the full measure (the second
    // object is in the other frame); in the second frame, the lines under its object move right.
    let left = cs.frames[0].lines[0].x0;
    assert!(cs.frames[0].lines.iter().all(|l| (l.x0 - left).abs() < 1e-6));
    let f1 = &cs.frames[1];
    let (li, line) = f1.lines.iter().enumerate().find(|(_, l)| l.range.contains(&late)).unwrap();
    let under: Vec<_> = f1.lines[li + 1..].iter().filter(|l| l.baseline - l.ascent < line.baseline + 60.0).collect();
    assert!(!under.is_empty() && under.iter().all(|l| l.x0 >= f1.lines[0].x0 + 100.0 - 1e-6));
    assert_eq!(f1.objects.len(), 1);
    // Deterministic: the same lines again.
    assert_eq!(line_layout(&compose_story(&d, sid, &ComposeOptions::default())), line_layout(&cs));
}

/// An introduction, a heading kept with the paragraph after it, that paragraph starting under a
/// picture that wraps the left column, and a paragraph spanning the columns after them, as on
/// page 11 of Learn Skills Daily's long-document exercise (Hansel & Petal). Balancing the columns
/// above the spanning paragraph tries bottoms above the picture's. The body's first line can't
/// start there, as the wrap pushes it below the shortened column: that is the trial's failure, not
/// a reason to move the heading on to the next column. Moving it on left that trial behind, which
/// could then rewind forward past paragraphs not laid out yet (the next keep check read their
/// missing information out of bounds); this test asserts the layout only.
#[test]
fn balancing_above_a_spanning_paragraph_keeps_a_heading_with_text_under_a_wrap() {
    let body = [LOREM; 2].join(" ");
    let intro = "The readiest way to increase these plants is to take the young and dwarf growths from the woody crown of the roots.";
    let text = [intro, "Campanula Speciosa", &body, "A sidebar across the columns", &body].join(
        "
",
    );
    let (mut d, sid, fid) = doc_with(&text, Rect::new(36.0, 36.0, 576.0, 756.0), ParaAttrs::default());
    d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
    {
        let st = d.story_mut(sid).unwrap();
        st.format_chars(0..text.len(), |f| {
            f.over.size = Some(10.0);
            f.over.leading = Some(designcraft_doc::Leading::Points(12.0));
        });
        st.paras[0].para.span_columns = Some(SpanColumns::Span(0));
        st.paras[1].para.keep_with_next = Some(1);
        st.paras[3].para.span_columns = Some(SpanColumns::Span(0));
    }
    // A picture over the left column (x 36 to 300) that reaches 48 pt into the right column
    // (from x 312), under the heading, with a 15 pt wrap.
    add_wrap_objects(&mut d, &[(Rect::new(36.0, 80.0, 348.0, 330.0), [15.0; 4], WrapMode::BoundingBox)]);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let ft = &cs.frames[0];
    let first = |p: usize| ft.lines.iter().find(|l| l.para == p).expect("the paragraph is in the frame");
    assert_eq!((first(1).column, first(2).column), (0, 0), "the heading and its text start in the left column");
    assert!(first(1).baseline < 80.0, "the heading stays under the introduction: {}", first(1).baseline);
    assert!(first(2).baseline > 330.0 + 15.0, "the text starts under the picture's wrap: {}", first(2).baseline);
    assert!(ft.lines.iter().any(|l| l.para == 3), "the spanning paragraph follows in the frame");
    assert!(!cs.is_overset());
}

/// Balance Columns after a column break (the band's tail, the last two of three columns), with a
/// heading kept with the paragraph after it near the balanced bottom. A trial bottom that leaves
/// the heading alone at the foot of a column moves it on to the next column, as without
/// balancing; that layout fits, so balancing keeps it: the columns end within two lines of each
/// other and the heading stays with its text. Failing the trial instead would keep the heading
/// low in the middle column and leave the last one four lines short.
#[test]
fn balanced_columns_after_a_break_move_a_kept_heading_on() {
    let pre: String = LOREM.split(' ').cycle().take(85).collect::<Vec<_>>().join(" ");
    let text = format!(
        "{LOREM}{}
{pre}
Heading
{LOREM}
{LOREM}",
        designcraft_doc::story::COLUMN_BREAK
    );
    let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 540.0, 500.0), ParaAttrs::default());
    let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
    o.columns = 3;
    o.balance_columns = true;
    d.story_mut(sid).unwrap().paras[2].para.keep_with_next = Some(2);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let ft = &cs.frames[0];
    assert_no_overlap(ft);
    let first = |p: usize| ft.lines.iter().find(|l| l.para == p).expect("the paragraph is in the frame");
    assert_eq!((first(2).column, first(3).column), (2, 2), "the heading starts the last column with its text");
    let ends = column_ends(ft);
    assert!((ends[2] - ends[1]).abs() <= 2.0 * 14.4 + 1e-6, "the balanced columns end within two lines: {ends:?}");
}

/// Balance Columns in a two-column frame (no column break), with a heading kept with the
/// paragraph after it landing near the balanced bottom. Balancing tries shortened columns that
/// leave the heading alone at a column's foot; it moves on to the next column, as without
/// balancing, and the columns still end within two lines of each other. Failing those trials
/// instead kept the heading low in the first column and left the second short.
#[test]
fn balanced_columns_move_a_kept_heading_on_without_a_column_break() {
    for n in 90..=100 {
        let pre: String = LOREM.split(' ').cycle().take(n).collect::<Vec<_>>().join(" ");
        let text = format!("{pre}\nHeading\n{LOREM}\n{LOREM}");
        let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 400.0, 500.0), ParaAttrs::default());
        let o = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
        o.columns = 2;
        o.balance_columns = true;
        d.story_mut(sid).unwrap().paras[1].para.keep_with_next = Some(2);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(!cs.is_overset());
        let ft = &cs.frames[0];
        let first = |p: usize| ft.lines.iter().find(|l| l.para == p).expect("the paragraph is in the frame");
        assert_eq!(first(1).column, first(2).column, "the heading is with its text ({n} words)");
        let ends = column_ends(ft);
        assert!((ends[0] - ends[1]).abs() <= 2.0 * 14.4 + 1e-6, "the balanced columns end within two lines ({n} words): {ends:?}");
    }
}

/// A heading kept with the paragraph after it near the balanced bottom of the columns above a
/// spanning paragraph (no Balance Columns): the trials that leave it alone at a column's foot move
/// it on, so the band's columns end within two lines of each other.
#[test]
fn balancing_above_a_spanning_paragraph_moves_a_kept_heading_on() {
    for n in [85, 90, 100] {
        let pre: String = LOREM.split(' ').cycle().take(n).collect::<Vec<_>>().join(" ");
        let text = format!("{pre}\nHeading\n{LOREM}\n{LOREM}\nA sidebar across the columns\nAfter");
        let (mut d, sid, fid) = doc_with(&text, Rect::new(0.0, 0.0, 400.0, 500.0), ParaAttrs::default());
        d.item_mut(fid).unwrap().text_frame_mut().unwrap().options.columns = 2;
        {
            let st = d.story_mut(sid).unwrap();
            st.paras[1].para.keep_with_next = Some(2);
            st.paras[4].para.span_columns = Some(SpanColumns::Span(0));
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(!cs.is_overset());
        let ft = &cs.frames[0];
        let band = |c: u32| ft.lines.iter().filter(|l| l.column == c && l.para < 4).map(|l| l.baseline).fold(f64::NEG_INFINITY, f64::max);
        let ends = [band(0), band(1)];
        assert!((ends[0] - ends[1]).abs() <= 2.0 * 14.4 + 1e-6, "the band's columns end within two lines ({n} words): {ends:?}");
    }
}

/// A rewind to before a balancing trial's paragraph leaves the trial and the bottom it set
/// behind: both go once a paragraph before the trial's is laid again, so a later failure can't
/// rewind forward to the trial's paragraph, past paragraphs not laid out yet. A trial at or
/// before the paragraph stays.
#[test]
fn a_trial_after_the_paragraph_being_laid_is_dropped_with_its_bottom() {
    let key: BandKey = (0, 5);
    let trial = || Some(Trial { key, span: 8, lo: 0.0, hi: 100.0, tries: 1, done: false });
    let limits_with = || Rc::new(vec![(key, 50.0), ((0, 2), 70.0)]);

    let (mut t, mut limits) = (trial(), limits_with());
    drop_trial_after(&mut t, &mut limits, 3);
    assert!(t.is_none(), "the trial is dropped");
    assert_eq!(limit_of(&limits, key), None, "with the bottom it set");
    assert_eq!(limit_of(&limits, (0, 2)), Some(70.0), "other bands keep theirs");

    for pi in [5, 6] {
        let (mut t, mut limits) = (trial(), limits_with());
        drop_trial_after(&mut t, &mut limits, pi);
        assert!(t.is_some() && limit_of(&limits, key) == Some(50.0), "paragraph {pi} keeps the trial");
    }
}

#[test]
fn contour_intervals_preserve_the_gap_between_legs() {
    let mut path = designcraft_geom::BezPath::new();
    path.move_to((0.0, 0.0));
    for p in [(40.0, 0.0), (40.0, 100.0), (30.0, 100.0), (30.0, 20.0), (10.0, 20.0), (10.0, 100.0), (0.0, 100.0)] {
        path.line_to(p);
    }
    path.close_path();
    let c = Contour::of(&path, designcraft_geom::Affine::IDENTITY, [3.0; 2]).unwrap();
    assert_eq!(c.band_spans(50.0, 60.0), vec![(-3.0, 13.0), (27.0, 43.0)]);
    assert_eq!(c.band_spans(5.0, 15.0), vec![(-3.0, 43.0)]);
    let frame = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 35.0, 100.0)).to_bezpath();
    assert_eq!(c.within(&frame, designcraft_geom::Affine::IDENTITY).band_spans(50.0, 60.0), vec![(-3.0, 13.0), (27.0, 38.0)]);
}

#[test]
fn contour_intervals_cover_the_whole_slanted_line_band() {
    let mut path = designcraft_geom::BezPath::new();
    path.move_to((0.0, 0.0));
    for p in [(2.0, 0.0), (12.0, 10.0), (10.0, 10.0)] {
        path.line_to(p);
    }
    path.close_path();
    let c = Contour::of(&path, designcraft_geom::Affine::IDENTITY, [0.0; 2]).unwrap();
    assert_eq!(c.band_spans(0.0, 10.0), vec![(0.0, 12.0)]);
}

/// A vertical open path blocks the offset on both sides of it, and splits the line with no
/// offset; clipped to a frame that holds it, it still does.
#[test]
fn a_vertical_open_path_keeps_its_offset() {
    let mut path = designcraft_geom::BezPath::new();
    path.move_to((10.0, 0.0));
    path.line_to((10.0, 100.0));
    let c = Contour::of(&path, designcraft_geom::Affine::IDENTITY, [3.0; 2]).unwrap();
    assert_eq!(c.band_spans(40.0, 50.0), vec![(7.0, 13.0)]);
    let frame = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 20.0, 100.0)).to_bezpath();
    assert_eq!(c.within(&frame, designcraft_geom::Affine::IDENTITY).band_spans(40.0, 50.0), vec![(7.0, 13.0)]);
    let c = Contour::of(&path, designcraft_geom::Affine::IDENTITY, [0.0; 2]).unwrap();
    assert_eq!(c.band_spans(40.0, 50.0), vec![(10.0, 10.0)]);
}

/// An outline counts only where its frame shows it: a part of it in a notch of the frame blocks
/// nothing, even where the frame covers the same x positions lower in the same line band.
#[test]
fn a_clipped_contour_blocks_only_what_its_frame_shows() {
    let poly = |pts: &[(f64, f64)]| {
        let mut p = designcraft_geom::BezPath::new();
        p.move_to(pts[0]);
        for &q in &pts[1..] {
            p.line_to(q);
        }
        p.close_path();
        p
    };
    let id = designcraft_geom::Affine::IDENTITY;
    // An L-shaped frame with a notch at x 10..40 above y = 6.
    let frame = poly(&[(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (40.0, 6.0), (40.0, 10.0), (0.0, 10.0)]);
    // An outline in the notch only.
    let c = Contour::of(&poly(&[(20.0, 0.0), (40.0, 0.0), (40.0, 4.0), (20.0, 4.0)]), id, [0.0; 2]).unwrap();
    assert_eq!(c.band_spans(0.0, 10.0), vec![(20.0, 40.0)]);
    assert_eq!(c.within(&frame, id).band_spans(0.0, 10.0), Vec::<(f64, f64)>::new(), "the frame shows none of it");
    // Reaching below the notch, where the frame shows it from y = 6 to 8.
    let c = Contour::of(&poly(&[(20.0, 0.0), (40.0, 0.0), (40.0, 8.0), (20.0, 8.0)]), id, [0.0; 2]).unwrap();
    assert_eq!(c.within(&frame, id).band_spans(0.0, 10.0), vec![(20.0, 40.0)]);
    // A band that crosses both shapes whole keeps their common part, widened by the offset.
    let c = Contour::of(&poly(&[(5.0, -10.0), (30.0, -10.0), (30.0, 20.0), (5.0, 20.0)]), id, [2.0; 2]).unwrap();
    assert_eq!(c.within(&frame, id).band_spans(7.0, 9.0), vec![(3.0, 32.0)]);
    // A frame in more than 128 pieces across the band takes the common part of the projections.
    let mut fragmented = frame.clone();
    for i in 0..200 {
        let x = 1000.0 + 2.0 * f64::from(i);
        fragmented.extend(poly(&[(x, 0.0), (x + 1.0, 0.0), (x + 1.0, 10.0), (x, 10.0)]).elements().iter().copied());
    }
    let c = Contour::of(&poly(&[(20.0, 0.0), (40.0, 0.0), (40.0, 4.0), (20.0, 4.0)]), id, [0.0; 2]).unwrap();
    assert_eq!(c.within(&fragmented, id).band_spans(0.0, 10.0), vec![(20.0, 40.0)]);
    // So does a frame and an outline too detailed to compare within a line's budget: here 2,000
    // points on the frame's bottom edge and on the outline's top edge.
    let mut detailed = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (40.0, 6.0), (40.0, 10.0)];
    detailed.extend((1..2000).map(|i| (40.0 - 0.02 * f64::from(i), 10.0)));
    detailed.push((0.0, 10.0));
    let mut notch: Vec<(f64, f64)> = (0..2000).map(|i| (20.0 + 0.01 * f64::from(i), 0.0)).collect();
    notch.extend([(40.0, 0.0), (40.0, 4.0), (20.0, 4.0)]);
    let c = Contour::of(&poly(&notch), id, [0.0; 2]).unwrap();
    assert_eq!(c.within(&poly(&detailed), id).band_spans(0.0, 10.0), vec![(20.0, 40.0)]);
}

/// Edges far above or below a line band cost a clipped contour nothing there: an outline with
/// 7,000 points well below the band still gets the exact spans, not the projections' common part.
#[test]
fn a_clipped_contours_budget_counts_only_edges_in_the_band() {
    let poly = |pts: &[(f64, f64)]| {
        let mut p = designcraft_geom::BezPath::new();
        p.move_to(pts[0]);
        for &q in &pts[1..] {
            p.line_to(q);
        }
        p.close_path();
        p
    };
    let id = designcraft_geom::Affine::IDENTITY;
    // The L-shaped frame of the test above, with its notch at x 10..40 above y = 6.
    let frame = poly(&[(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (40.0, 6.0), (40.0, 10.0), (0.0, 10.0)]);
    // An outline in the notch and to the right of the frame, with 40 teeth along its top in the
    // band and a 7,000-point zigzag along its bottom at y = 200.
    let mut pts = vec![(20.0, 0.0)];
    for i in 0..40 {
        let x = 40.0 + 0.5 * f64::from(i);
        pts.extend([(x, 0.0), (x + 0.25, 0.5)]);
    }
    pts.push((60.0, 0.0));
    pts.extend((0..7000).map(|i| (60.0 - 10.0 * f64::from(i) / 6999.0, if i % 2 == 0 { 200.0 } else { 201.0 })));
    pts.extend([(50.0, 4.0), (20.0, 4.0)]);
    let c = Contour::of(&poly(&pts), id, [0.0; 2]).unwrap();
    assert_eq!(c.within(&frame, id).band_spans(0.0, 10.0), Vec::<(f64, f64)>::new(), "the frame shows none of it");
}

/// Rule Above's offset runs from the first line's baseline up to the rule's bottom edge, as in
/// InDesign: a rule set clear of the cap height sits between the rows, not across the row above
/// (an INDD project list whose rules crossed the previous paragraph's text).
#[test]
fn rule_above_offset_is_measured_from_the_baseline() {
    use designcraft_doc::Rule;
    let rule = Rule { on: true, weight: 1.5, offset: 10.0, ..Default::default() };
    let para = ParaAttrs { rule_above: Some(rule), ..Default::default() };
    let (d, sid, fid) = doc_with("Row one\nRow two", Rect::new(0.0, 0.0, 300.0, 200.0), para);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let (first, second) = (lines[0], lines[1]);
    let mut decos: Vec<Rect> = cs.frame(fid).unwrap().decos.iter().map(|dc| dc.rect).collect();
    decos.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    let rule = decos[1];
    assert!((rule.y1 - (second.baseline - 10.0)).abs() < 1e-6, "{rule:?}, baseline {}", second.baseline);
    assert!((rule.height() - 1.5).abs() < 1e-6);
    assert!(rule.y0 > first.baseline, "the rule stays below the row above: {rule:?}, its baseline {}", first.baseline);
}

#[test]
fn parent_page_frames_know_which_side_of_the_spine_they_are_on() {
    // Folios on a facing-pages parent: towards/away from spine must differ between its left and right page.
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let w = d.parents[0].pages[0].width;
    let para = ParaFormat { para: ParaAttrs { align: Some(Align::TowardsSpine), ..Default::default() }, ..Default::default() };
    let (_, left_story) = d.add_text_frame(SpreadRef::Parent(0), Rect::new(36.0, 700.0, w - 36.0, 730.0), lid, "7", para.clone()).unwrap();
    let (_, right_story) = d.add_text_frame(SpreadRef::Parent(0), Rect::new(w + 36.0, 700.0, 2.0 * w - 36.0, 730.0), lid, "8", para).unwrap();
    assert!(frame_specs(&d, left_story)[0].left_page);
    assert!(!frame_specs(&d, right_story)[0].left_page);
}

#[test]
fn a_grouped_frame_takes_the_side_of_the_page_its_group_moves_it_to() {
    let mut d = Document::new(&NewDocument { pages: 3, ..Default::default() });
    let lid = d.default_layer();
    let (l, r) = (d.spreads[1].pages[0].clone(), d.spreads[1].pages[1].clone());
    let rect = Rect::new(l.x + 36.0, 36.0, l.x + l.width - 36.0, 300.0);
    let (fid, sid) = d.add_text_frame(SpreadRef::Doc(1), rect, lid, "Text", ParaFormat::default()).unwrap();
    // The frame's own coordinates are on the left page; its group's transform puts it on the right one.
    let mut g = designcraft_doc::Item::new(ItemId(d.alloc()), lid, designcraft_doc::Shape::Group, designcraft_geom::PathData::default());
    g.xf = designcraft_geom::Affine::translate((r.x - l.x, 0.0));
    let sp = Arc::make_mut(&mut d.spreads[1]);
    let at = sp.items.iter().position(|it| it.id == fid).unwrap();
    g.content = designcraft_doc::Content::Group { items: vec![sp.items.remove(at)] };
    sp.items.push(Arc::new(g));
    let spec = &frame_specs(&d, sid)[0];
    assert!(spec.right_page && !spec.left_page);
    assert_eq!(spec.page, Some(2));
}

/// A group's text wrap acts on other text, not on the text of a frame inside that group: a note
/// grouped with its artwork, the group set to Jump Object, keeps its lines (InDesign sets it as if
/// the group had no wrap). A frame outside the group still jumps the group.
#[test]
fn a_groups_wrap_does_not_push_the_text_of_a_frame_inside_it() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let rect = Rect::new(36.0, 100.0, 236.0, 160.0);
    let (fid, inside) = d.add_text_frame(SpreadRef::Doc(0), rect, lid, "A note in its group", ParaFormat::default()).unwrap();
    let (_, outside) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 90.0, 236.0, 400.0), lid, "Other text", ParaFormat::default()).unwrap();
    let mut g = designcraft_doc::Item::new(ItemId(d.alloc()), lid, designcraft_doc::Shape::Group, designcraft_geom::PathData::default());
    g.wrap.mode = WrapMode::JumpObject;
    let sp = Arc::make_mut(&mut d.spreads[0]);
    let at = sp.items.iter().position(|it| it.id == fid).unwrap();
    g.content = designcraft_doc::Content::Group { items: vec![sp.items.remove(at)] };
    sp.items.push(Arc::new(g));
    let own = compose_story(&d, inside, &ComposeOptions::default());
    assert!(!own.is_overset() && own.frames[0].lines.len() == 1, "the note's own group pushed it out: {} lines", own.frames[0].lines.len());
    assert!((own.frames[0].lines[0].baseline - 100.0) < 20.0, "the note starts at the top of its frame");
    // The other frame starts above the group and overlaps it: its first line jumps below the group.
    let other = compose_story(&d, outside, &ComposeOptions::default());
    assert!(other.frames[0].lines[0].baseline > 160.0, "text outside the group still jumps it: {}", other.frames[0].lines[0].baseline);
    // A frame in an inactive state of a multi-state group is still its group's: the wrap leaves it alone.
    let (sid_, _) = d.add_text_frame(SpreadRef::Doc(0), rect, lid, "Shown state", ParaFormat::default()).unwrap();
    let sp = Arc::make_mut(&mut d.spreads[0]);
    let shown = sp.items.remove(sp.items.iter().position(|it| it.id == sid_).unwrap());
    let g = Arc::make_mut(sp.items.iter_mut().find(|it| matches!(it.content, designcraft_doc::Content::Group { .. })).unwrap());
    g.children_mut().unwrap().insert(0, shown);
    g.states = vec!["Shown".into(), "Hidden".into()];
    g.active_state = 0;
    let own = compose_story(&d, inside, &ComposeOptions::default());
    assert!(!own.is_overset() && own.frames[0].lines.len() == 1, "a frame in an inactive state was pushed out by its own group");
}

/// A right-to-left paragraph's first-line indent belongs at its start side, the right. Applied on
/// the left it moved the first line the wrong way — out of the frame for the hanging indent a
/// numbered list uses (right indent 10 mm, first line −10 mm), while the wrapped lines sat where
/// the first line should have been (#1448).
#[test]
fn an_rtl_first_line_indent_is_at_the_right_edge() {
    const MM: f64 = 72.0 / 25.4;
    // Latin text in a right-to-left paragraph: the direction is the paragraph's, and it is the
    // placement that is being measured, so no Arabic font has to be present.
    let text = LOREM;
    let rect = Rect::new(0.0, 0.0, 200.0, 300.0);
    let para = |dir, align, first, left, right| ParaAttrs {
        direction: Some(dir),
        align: Some(align),
        first_line_indent: Some(first),
        left_indent: Some(left),
        right_indent: Some(right),
        ..Default::default()
    };
    // The hanging indent of a numbered list, right to left.
    let (d, sid, _) = doc_with(text, rect, para(designcraft_doc::TextDirection::RightToLeft, Align::Right, -10.0 * MM, 0.0, 10.0 * MM));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!(lines.len() >= 2, "the text wraps: {}", lines.len());
    let right_edge = |l: &Line| l.glyphs.iter().filter(|g| g.visible).map(|g| g.x + g.adv).fold(f64::MIN, f64::max);
    let left_edge = |l: &Line| l.glyphs.iter().filter(|g| g.visible).map(|g| g.x).fold(f64::MAX, f64::min);
    // The first line reaches the frame's right edge; the wrapped lines stop 10 mm short of it.
    assert!((right_edge(lines[0]) - rect.x1).abs() < 1.0, "first line at the edge: {}", right_edge(lines[0]));
    assert!((right_edge(lines[1]) - (rect.x1 - 10.0 * MM)).abs() < 1.0, "wrapped line indented: {}", right_edge(lines[1]));
    // And nothing leaves the frame on the left, which is where the first line used to go.
    for (i, l) in lines.iter().enumerate() {
        assert!(left_edge(l) >= rect.x0 - 0.01, "line {i} starts inside the frame: {}", left_edge(l));
    }

    // The same paragraph left to right is unchanged: the first line hangs on the left.
    let (d, sid, _) = doc_with(text, rect, para(designcraft_doc::TextDirection::LeftToRight, Align::Left, -10.0 * MM, 10.0 * MM, 0.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!((left_edge(lines[0]) - rect.x0).abs() < 1.0, "left to right, first line at the edge: {}", left_edge(lines[0]));
    assert!((left_edge(lines[1]) - (rect.x0 + 10.0 * MM)).abs() < 1.0, "left to right, wrapped line indented: {}", left_edge(lines[1]));
}

/// A story threaded through several frames anchored in one host story asks for the host's
/// composition once, not once per frame.
#[test]
fn anchored_frames_in_one_host_compose_it_once() {
    let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
    let lid = d.default_layer();
    let body = "One.\nTwo.\nThree.\nFour.";
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 400.0, 400.0), lid, body, ParaFormat::default()).unwrap();
    let nsid = StoryId(d.alloc());
    let ids: Vec<ItemId> = (0..3).map(|_| ItemId(d.alloc())).collect();
    let mut story = Story::with_text(nsid, "Note", ParaFormat::default());
    story.frames.extend(&ids);
    d.stories.insert(nsid, Arc::new(story));
    for (k, &nid) in ids.iter().enumerate() {
        let mut note = designcraft_doc::Item::new(
            nid,
            lid,
            designcraft_doc::Shape::Rectangle,
            designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 60.0, 40.0)),
        );
        note.content = Content::Text(designcraft_doc::TextFrame { story: nsid, options: Default::default() });
        let at = body.find(["Two", "Three", "Four"][k]).unwrap();
        d.story_mut(sid).unwrap().insert_object(at, designcraft_doc::AnchoredObject::new(note, Default::default()));
    }
    let mut asked = 0;
    let placed = placed::placements(&d, nsid, &mut |h| {
        asked += 1;
        Arc::new(compose_story(&d, h, &ComposeOptions::default()))
    });
    assert_eq!(asked, 1, "the host is composed once");
    assert_eq!(placed.len(), 3, "{placed:?}");
    // The cache and the uncached path agree on where the frames go.
    assert_eq!(Cache::new().get(&d, nsid, None).frames.len(), compose_story(&d, nsid, &ComposeOptions::default()).frames.len());
}

/// A text frame anchored in a text frame that is itself anchored in a frame on page 1 is placed
/// through both hosts: on page 1, at the inner object's spot in the outer anchored frame.
#[test]
fn a_frame_anchored_in_an_anchored_frame_is_placed_through_both_hosts() {
    let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
    let lid = d.default_layer();
    let body = "One.\nTwo.\nThree.";
    let (bf, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 400.0, 400.0), lid, body, ParaFormat::default()).unwrap();
    let frame = |d: &mut Document, text: &str, w: f64, h: f64| {
        let (fid, fsid) = (ItemId(d.alloc()), StoryId(d.alloc()));
        let mut story = Story::with_text(fsid, text, ParaFormat::default());
        story.frames.push(fid);
        d.stories.insert(fsid, Arc::new(story));
        let mut it =
            designcraft_doc::Item::new(fid, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, w, h)));
        it.content = Content::Text(designcraft_doc::TextFrame { story: fsid, options: Default::default() });
        (it, fsid)
    };
    let (outer, osid) = frame(&mut d, "Outer text", 200.0, 100.0);
    let (inner, isid) = frame(&mut d, "Inner", 80.0, 30.0);
    let (outer_id, inner_id) = (outer.id, inner.id);
    d.story_mut(osid).unwrap().insert_object("Outer ".len(), designcraft_doc::AnchoredObject::new(inner, Default::default()));
    d.story_mut(sid).unwrap().insert_object(body.find("Two").unwrap(), designcraft_doc::AnchoredObject::new(outer, Default::default()));

    let placed = placed::placements(&d, isid, &mut |h| Arc::new(compose_story(&d, h, &ComposeOptions::default())));
    assert_eq!(placed.len(), 1, "{placed:?}");
    let (id, p) = placed[0];
    assert_eq!((id, p.spread), (inner_id, SpreadRef::Doc(0)));
    // The body frame's object, then the outer frame's object, each at its composed origin.
    let host = compose_story(&d, sid, &ComposeOptions::default());
    let o1 = &host.frame(bf).unwrap().objects[0];
    let mid = compose_story(&d, osid, &ComposeOptions::default());
    let o2 = &mid.frame(outer_id).unwrap().objects[0];
    let want = d.item(bf).unwrap().xf
        * Affine::translate(o1.origin.to_vec2())
        * d.anchored_item(outer_id).unwrap().xf
        * Affine::translate(o2.origin.to_vec2());
    let (got, want) = (p.xf.as_coeffs(), want.as_coeffs());
    assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{got:?} != {want:?}");
    assert_eq!(frame_specs_placed(&d, isid, &placed)[0].page, Some(0));
    // The cache places it the same way.
    assert_eq!(Cache::new().get(&d, isid, None).frames.len(), 1);
}

/// An unplaced `w` × `h` text frame showing a new story of `text`, ready to anchor.
fn anchored_text_frame(d: &mut Document, text: &str, w: f64, h: f64) -> (designcraft_doc::Item, StoryId) {
    let lid = d.default_layer();
    let (fid, fsid) = (ItemId(d.alloc()), StoryId(d.alloc()));
    let mut story = Story::with_text(fsid, text, ParaFormat::default());
    story.frames.push(fid);
    d.stories.insert(fsid, Arc::new(story));
    let mut it =
        designcraft_doc::Item::new(fid, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, w, h)));
    it.content = Content::Text(designcraft_doc::TextFrame { story: fsid, options: Default::default() });
    (it, fsid)
}

/// A one-page document whose body frame holds `outer` anchored before its second line. Returns
/// the body frame and the body story's composition.
fn body_holding(d: &mut Document, outer: designcraft_doc::Item) -> (ItemId, ComposedStory) {
    let lid = d.default_layer();
    let body = "One.\nTwo.\nThree.";
    let (bf, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 400.0, 400.0), lid, body, ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().insert_object(body.find("Two").unwrap(), designcraft_doc::AnchoredObject::new(outer, Default::default()));
    (bf, compose_story(d, sid, &ComposeOptions::default()))
}

/// `isid`'s one frame, `inner`, is placed on page 1 with parent space `want`, and the cache
/// composes it there.
fn assert_placed_on_page_one(d: &Document, isid: StoryId, inner: ItemId, want: Affine) {
    let placed = placed::placements(d, isid, &mut |h| Arc::new(compose_story(d, h, &ComposeOptions::default())));
    assert_eq!(placed.len(), 1, "{placed:?}");
    let (id, p) = placed[0];
    assert_eq!((id, p.spread), (inner, SpreadRef::Doc(0)));
    let (got, want) = (p.xf.as_coeffs(), want.as_coeffs());
    assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{got:?} != {want:?}");
    assert_eq!(frame_specs_placed(d, isid, &placed)[0].page, Some(0));
    assert_eq!(Cache::new().get(d, isid, None).frames.len(), 1);
}

/// A text frame anchored in an anchored text frame that is a member of an anchored group with a
/// rotation and a scale is placed through the group's transform and the member's own.
#[test]
fn a_frame_anchored_in_a_grouped_anchored_frame_is_placed_through_the_group() {
    let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
    let (mut outer, osid) = anchored_text_frame(&mut d, "Outer text", 200.0, 100.0);
    let (inner, isid) = anchored_text_frame(&mut d, "Inner", 80.0, 30.0);
    let (outer_id, inner_id) = (outer.id, inner.id);
    outer.xf = Affine::translate((12.0, 7.0));
    d.story_mut(osid).unwrap().insert_object("Outer ".len(), designcraft_doc::AnchoredObject::new(inner, Default::default()));
    let mut g =
        designcraft_doc::Item::new(ItemId(d.alloc()), d.default_layer(), designcraft_doc::Shape::Group, designcraft_geom::PathData::default());
    g.content = Content::Group { items: vec![Arc::new(outer)] };
    g.xf = Affine::rotate(0.25) * Affine::scale(1.25);
    let (gid, gxf) = (g.id, g.xf);
    let (bf, host) = body_holding(&mut d, g);

    let o1 = &host.frame(bf).unwrap().objects[0];
    // The composed group keeps its rotation and scale; its offset puts its box at the object's origin.
    let gxf_placed = o1.object.item.xf;
    assert_eq!((o1.object.item.id, gxf_placed.as_coeffs()[..4].to_vec()), (gid, gxf.as_coeffs()[..4].to_vec()));
    let mid = compose_story(&d, osid, &ComposeOptions::default());
    let o2 = &mid.frame(outer_id).unwrap().objects[0];
    let want = d.text_xf(d.item(bf).unwrap())
        * Affine::translate(o1.origin.to_vec2())
        * gxf_placed
        * d.text_xf(d.anchored_item(outer_id).unwrap())
        * Affine::translate(o2.origin.to_vec2());
    assert_placed_on_page_one(&d, isid, inner_id, want);
}

/// A text frame anchored in a footnote of an anchored text frame is placed through the footnote's
/// spot in that frame as well as both hosts.
#[test]
fn a_frame_anchored_in_a_footnote_of_an_anchored_frame_is_placed_through_the_footnote() {
    let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
    let (outer, osid) = anchored_text_frame(&mut d, "Outer text", 200.0, 120.0);
    let (inner, isid) = anchored_text_frame(&mut d, "Inner", 80.0, 30.0);
    let (outer_id, inner_id) = (outer.id, inner.id);
    let st = d.story_mut(osid).unwrap();
    st.insert_note("Outer".len(), "Note text", ParaFormat::default());
    Arc::make_mut(&mut st.notes[0]).text.insert_object("Note ".len(), designcraft_doc::AnchoredObject::new(inner, Default::default()));
    let (bf, host) = body_holding(&mut d, outer);

    let o1 = &host.frame(bf).unwrap().objects[0];
    let mid = compose_story(&d, osid, &ComposeOptions::default());
    let note = &mid.frame(outer_id).unwrap().notes[0];
    let o2 = &note.text.frames[0].objects[0];
    let want = d.text_xf(d.item(bf).unwrap())
        * Affine::translate(o1.origin.to_vec2())
        * d.text_xf(d.anchored_item(outer_id).unwrap())
        * Affine::translate(note.origin.to_vec2())
        * Affine::translate(o2.origin.to_vec2());
    assert_placed_on_page_one(&d, isid, inner_id, want);
}

/// A text frame anchored in a table cell of an anchored text frame is placed through the cell's
/// spot in that frame as well as both hosts.
#[test]
fn a_frame_anchored_in_a_table_cell_of_an_anchored_frame_is_placed_through_the_cell() {
    let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
    let (outer, osid) = anchored_text_frame(&mut d, "Outer text", 200.0, 150.0);
    let (inner, isid) = anchored_text_frame(&mut d, "Inner", 80.0, 30.0);
    let (outer_id, inner_id) = (outer.id, inner.id);
    let mut table = designcraft_doc::Table::new(77, 1, 1, 0, 0, 180.0);
    table.cells[0].text.insert(0, "Cell ");
    table.cells[0].text.insert_object("Cell ".len(), designcraft_doc::AnchoredObject::new(inner, Default::default()));
    let st = d.story_mut(osid).unwrap();
    let end = st.len();
    st.insert_table(end, table);
    let (bf, host) = body_holding(&mut d, outer);

    let o1 = &host.frame(bf).unwrap().objects[0];
    let mid = compose_story(&d, osid, &ComposeOptions::default());
    let cell = &mid.frame(outer_id).unwrap().tables[0].cells[0];
    let o2 = &cell.text.frames[0].objects[0];
    let want = d.text_xf(d.item(bf).unwrap())
        * Affine::translate(o1.origin.to_vec2())
        * d.text_xf(d.anchored_item(outer_id).unwrap())
        * Affine::translate(cell.origin.to_vec2())
        * Affine::translate(o2.origin.to_vec2());
    assert_placed_on_page_one(&d, isid, inner_id, want);
}

/// A marginal note (an anchored text frame, Only Align First Line to Grid, 9/10) hangs 15 pt
/// above its anchor's baseline on a right-hand page. It composes against the document grid where
/// it is placed: its first line moves down onto the grid line, the second follows 10 pt below,
/// and its page is the host's. Composed where it was stored, it snapped to a grid measured from
/// its own top edge and sat on no page.
#[test]
fn anchored_text_frames_compose_against_the_grid_where_they_are_placed() {
    use designcraft_doc::anchored::AnchorRelative as R;
    let mut d = Document::new(&NewDocument { pages: 3, ..Default::default() });
    d.settings.baseline_grid.start = 36.0;
    d.settings.baseline_grid.increment = 10.0;
    let lid = d.default_layer();
    let page = d.spreads[1].pages[1].clone();
    assert_eq!(page.side, designcraft_doc::PageSide::Right);
    // Body lines at 46, 56, 66, … (on the grid) while the frame top is at 36.
    let body = "One.\nTwo.\nThree.\nFour.";
    let rect = Rect::new(page.x + 108.0, 36.0, page.x + page.width - 36.0, 400.0);
    let (bf, sid) = d.add_text_frame(SpreadRef::Doc(1), rect, lid, body, ParaFormat::default()).unwrap();
    d.item_mut(bf).unwrap().text_frame_mut().unwrap().options.first_baseline = FirstBaseline::Leading;
    let nine_ten = |f: &mut designcraft_doc::story::CharFormat| {
        f.over.size = Some(9.0);
        f.over.leading = Some(designcraft_doc::Leading::Points(10.0));
    };
    d.story_mut(sid).unwrap().format_chars(0..body.len(), nine_ten);
    // The note: its own story in a 60 × 40 frame anchored in the third line.
    let (nid, nsid) = (ItemId(d.alloc()), StoryId(d.alloc()));
    let text = "Note one\u{2028}note two";
    let para = ParaFormat { para: ParaAttrs { grid_align: Some(GridAlign::FirstLineOnly), ..Default::default() }, ..Default::default() };
    let mut story = Story::with_text(nsid, text, para);
    story.format_chars(0..text.len(), nine_ten);
    story.frames.push(nid);
    d.stories.insert(nsid, Arc::new(story));
    let mut note =
        designcraft_doc::Item::new(nid, lid, designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 60.0, 40.0)));
    note.content = Content::Text(designcraft_doc::TextFrame { story: nsid, options: Default::default() });
    let position = designcraft_doc::AnchorPosition::Custom {
        x_relative: R::TextFrame,
        y_relative: R::Anchor,
        x_offset: -72.0,
        y_offset: -15.0,
        object_point: 0,
        ref_point: 0,
        keep_within_column: false,
        spine_relative: false,
    };
    let at = body.find("Three").unwrap();
    d.story_mut(sid).unwrap().insert_object(at, designcraft_doc::AnchoredObject::new(note, position));

    let cache = Cache::new();
    let on_grid = |y: f64| on_grid(y, (36.0, 10.0));
    // (anchor line baseline, note baselines), in spread space.
    let baselines = |d: &Document, cs: &ComposedStory| {
        let host = compose_story(d, sid, &ComposeOptions::default());
        let ft = host.frame(bf).unwrap();
        let o = &ft.objects[0];
        let fxf = d.item(bf).unwrap().xf;
        let anchor = (fxf * Point::new(0.0, ft.lines[o.line].baseline)).y;
        let nxf = fxf * Affine::translate(o.origin.to_vec2()) * d.anchored_item(nid).unwrap().xf;
        (anchor, all_lines(cs).iter().map(|l| (nxf * Point::new(0.0, l.baseline)).y).collect::<Vec<_>>())
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;

    let (anchor, lines) = baselines(&d, &cache.get(&d, nsid, None));
    assert!(near(anchor, 66.0), "anchor baseline {anchor}");
    assert_eq!(lines.len(), 2);
    assert!(near(lines[0], anchor) && near(lines[1], anchor + 10.0), "note baselines {lines:?}, anchor {anchor}");
    assert_eq!(baselines(&d, &compose_story(&d, nsid, &ComposeOptions::default())).1, lines);
    // The note is on the host's right-hand page, with that page's rectangle.
    let placed = placed::placements(&d, nsid, &mut |h| Arc::new(compose_story(&d, h, &ComposeOptions::default())));
    let spec = &frame_specs_placed(&d, nsid, &placed)[0];
    assert_eq!((spec.page, spec.right_page, spec.left_page), (Some(2), true, false));
    assert!(spec.page_rect.is_some());

    // Host moved down 5 pt: the anchor is off the grid, and the note's first line moves down from
    // 10 pt above it onto the grid line 5 pt above it. The cache composes the note again.
    let xf = d.item(bf).unwrap().xf;
    d.item_mut(bf).unwrap().xf = Affine::translate((0.0, 5.0)) * xf;
    let (anchor, lines) = baselines(&d, &cache.get(&d, nsid, None));
    assert!(near(anchor, 71.0), "anchor baseline {anchor}");
    assert!(on_grid(lines[0]) && near(lines[0], anchor - 5.0) && near(lines[1], lines[0] + 10.0), "note baselines {lines:?}, anchor {anchor}");
    assert_eq!(baselines(&d, &compose_story(&d, nsid, &ComposeOptions::default())).1, lines);

    // The host's page turns into a left-hand page: the note is composed again for that side.
    let before = cache.get(&d, nsid, None);
    Arc::make_mut(&mut d.spreads[1]).pages[1].side = designcraft_doc::PageSide::Left;
    assert!(!Arc::ptr_eq(&before, &cache.get(&d, nsid, None)));
}

#[test]
fn kept_table_skips_a_column_too_narrow_for_it() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let filler = (0..8).map(|k| format!("Filler {k}")).collect::<Vec<_>>().join("\n");
    let (first, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 400.0, 130.0), lid, &filler, ParaFormat::default()).unwrap();
    let (narrow, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 160.0, 150.0, 460.0), lid, "", ParaFormat::default()).unwrap();
    let (wide, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 480.0, 400.0, 780.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(first, narrow).unwrap();
    d.thread(narrow, wide).unwrap();
    let st = d.story_mut(sid).unwrap();
    let end = st.len();
    let mut table = designcraft_doc::Table::new(77, 4, 2, 0, 0, 300.0);
    for row in &mut table.rows {
        row.height = 24.0;
    }
    st.insert_table(end, table);
    let i = st.paras.iter().position(|p| p.table.is_some()).unwrap();
    st.paras[i].para.keep_all_lines = Some(true);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let frames: Vec<_> = cs.frames.iter().filter(|f| !f.tables.is_empty()).map(|f| f.frame).collect();
    assert_eq!(frames, vec![wide], "a kept table moves only to a column wide enough for it");
}

#[test]
fn kept_heading_and_table_skip_a_column_that_holds_only_the_table() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let text = [(0..6).map(|k| format!("Filler {k}")).collect::<Vec<_>>().join("\n"), "Synthetic heading".into()].join("\n");
    let (first, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 400.0, 130.0), lid, &text, ParaFormat::default()).unwrap();
    let (short, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 160.0, 400.0, 210.0), lid, "", ParaFormat::default()).unwrap();
    // Holds the 96 pt table alone, not with the heading above it.
    let (snug, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 240.0, 400.0, 340.0), lid, "", ParaFormat::default()).unwrap();
    let (tall, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 370.0, 400.0, 670.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(first, short).unwrap();
    d.thread(short, snug).unwrap();
    d.thread(snug, tall).unwrap();
    let st = d.story_mut(sid).unwrap();
    let end = st.len();
    let mut table = designcraft_doc::Table::new(77, 4, 2, 0, 0, 200.0);
    for row in &mut table.rows {
        row.height = 24.0;
    }
    st.insert_table(end, table);
    let i = st.paras.iter().position(|p| p.table.is_some()).unwrap();
    st.paras[i].para.keep_all_lines = Some(true);
    st.paras[i - 1].para.keep_with_next = Some(1);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let table_frames: Vec<_> = cs.frames.iter().filter(|f| !f.tables.is_empty()).map(|f| f.frame).collect();
    let heading_frames: Vec<_> = cs.frames.iter().filter(|f| f.lines.iter().any(|l| l.para == i - 1)).map(|f| f.frame).collect();
    assert_eq!(table_frames, vec![tall]);
    assert_eq!(heading_frames, vec![tall], "heading and table go on together to the first column that holds both");
}

#[test]
fn kept_heading_follows_its_table_past_a_short_frame() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let text = [(0..6).map(|k| format!("Filler {k}")).collect::<Vec<_>>().join("\n"), "Synthetic heading".into()].join("\n");
    let (first, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 400.0, 130.0), lid, &text, ParaFormat::default()).unwrap();
    let (short, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 160.0, 400.0, 210.0), lid, "", ParaFormat::default()).unwrap();
    let (tall, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 240.0, 400.0, 540.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(first, short).unwrap();
    d.thread(short, tall).unwrap();
    let st = d.story_mut(sid).unwrap();
    let end = st.len();
    let mut table = designcraft_doc::Table::new(77, 4, 2, 0, 0, 200.0);
    for row in &mut table.rows {
        row.height = 24.0;
    }
    st.insert_table(end, table);
    let i = st.paras.iter().position(|p| p.table.is_some()).unwrap();
    st.paras[i].para.keep_all_lines = Some(true);
    st.paras[i - 1].para.keep_with_next = Some(1);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let table_frames: Vec<_> = cs.frames.iter().filter(|f| !f.tables.is_empty()).map(|f| f.frame).collect();
    let heading_frames: Vec<_> = cs.frames.iter().filter(|f| f.lines.iter().any(|l| l.para == i - 1)).map(|f| f.frame).collect();
    assert_eq!(table_frames, vec![tall]);
    assert_eq!(heading_frames, vec![tall], "the kept heading goes where its table went");
    let _ = short;
}

#[test]
fn kept_table_skips_a_frame_too_short_for_it() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let filler = (0..8).map(|k| format!("Filler {k}")).collect::<Vec<_>>().join("\n");
    let (first, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 400.0, 130.0), lid, &filler, ParaFormat::default()).unwrap();
    let (short, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 160.0, 400.0, 210.0), lid, "", ParaFormat::default()).unwrap();
    let (tall, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 240.0, 400.0, 540.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(first, short).unwrap();
    d.thread(short, tall).unwrap();
    let st = d.story_mut(sid).unwrap();
    let end = st.len();
    let mut table = designcraft_doc::Table::new(77, 4, 2, 0, 0, 200.0);
    for row in &mut table.rows {
        row.height = 24.0;
    }
    st.insert_table(end, table);
    let i = st.paras.iter().position(|p| p.table.is_some()).unwrap();
    st.paras[i].para.keep_all_lines = Some(true);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let frames: Vec<_> = cs.frames.iter().filter(|f| !f.tables.is_empty()).map(|f| f.frame).collect();
    assert_eq!(frames, vec![tall], "the whole table goes to the first frame that holds it");
    assert!(cs.frames.iter().flat_map(|f| &f.tables).all(|t| t.first && t.last));
}

#[test]
fn kept_table_moves_whole_with_its_heading() {
    let (mut d, sid, _) = keep_doc(6, &["Synthetic heading"], 160.0);
    let st = d.story_mut(sid).unwrap();
    let anchor = st.text.len();
    let mut table = designcraft_doc::Table::new(77, 4, 2, 0, 0, 100.0);
    for row in &mut table.rows {
        row.height = 24.0;
    }
    st.insert_table(anchor, table);
    let i = st.paras.iter().position(|p| p.table.is_some()).unwrap();
    st.paras[i].para.keep_all_lines = Some(true);
    st.paras[i - 1].para.keep_with_next = Some(1);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let fragments: Vec<_> = cs.frames.iter().flat_map(|f| &f.tables).collect();
    assert_eq!(fragments.len(), 1);
    assert!(fragments[0].first && fragments[0].last);
    let cols = column_of_para(&cs, i - 1);
    assert_eq!(cols, vec![fragments[0].column]);
}

/// A story in threaded frames: `fillers` one-line paragraphs, a Keep with Next heading when
/// `heading` is set, and a table of `rows` 24 pt rows, `width` wide, that keeps its lines
/// together. Returns the frames in thread order and the table's paragraph.
fn kept_table_story(frames: &[Rect], fillers: usize, heading: bool, rows: usize, width: f64) -> (Document, StoryId, Vec<ItemId>, usize) {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let mut parts: Vec<String> = (0..fillers).map(|k| format!("Filler {k}")).collect();
    if heading {
        parts.push("Synthetic heading".into());
    }
    let (first, sid) = d.add_text_frame(SpreadRef::Doc(0), frames[0], lid, &parts.join("\n"), ParaFormat::default()).unwrap();
    let mut ids = vec![first];
    for r in &frames[1..] {
        let (next, _) = d.add_text_frame(SpreadRef::Doc(0), *r, lid, "", ParaFormat::default()).unwrap();
        d.thread(*ids.last().unwrap(), next).unwrap();
        ids.push(next);
    }
    let st = d.story_mut(sid).unwrap();
    let end = st.len();
    let mut table = designcraft_doc::Table::new(77, rows, 2, 0, 0, width);
    for row in &mut table.rows {
        row.height = 24.0;
    }
    st.insert_table(end, table);
    let i = st.paras.iter().position(|p| p.table.is_some()).unwrap();
    st.paras[i].para.keep_all_lines = Some(true);
    if heading {
        st.paras[i - 1].para.keep_with_next = Some(1);
    }
    (d, sid, ids, i)
}

fn frames_of_table(cs: &ComposedStory) -> Vec<ItemId> {
    cs.frames.iter().filter(|f| !f.tables.is_empty()).map(|f| f.frame).collect()
}

fn frames_of_para(cs: &ComposedStory, pi: usize) -> Vec<ItemId> {
    cs.frames.iter().filter(|f| f.lines.iter().any(|l| l.para == pi)).map(|f| f.frame).collect()
}

#[test]
fn a_kept_table_taller_than_every_column_splits_from_its_heading() {
    let frames = [Rect::new(0.0, 0.0, 400.0, 130.0), Rect::new(0.0, 160.0, 400.0, 290.0), Rect::new(0.0, 320.0, 400.0, 450.0)];
    let (d, sid, ids, i) = kept_table_story(&frames, 4, true, 8, 200.0);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset(), "every row is set");
    assert_eq!(frames_of_para(&cs, i - 1), vec![ids[0]], "the heading stays where the table starts");
    assert_eq!(frames_of_table(&cs)[0], ids[0], "the table splits from the heading's column");
    assert!(cs.frames.iter().flat_map(|f| &f.tables).any(|t| t.last && !t.first));
}

#[test]
fn a_kept_heading_stays_when_no_column_holds_it_with_the_whole_table() {
    // Each frame holds the 120 pt table alone, none holds it with the heading above it.
    let frames: Vec<Rect> = (0..4).map(|k| Rect::new(0.0, 160.0 * k as f64, 400.0, 160.0 * k as f64 + 130.0)).collect();
    let (d, sid, ids, i) = kept_table_story(&frames, 4, true, 5, 200.0);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset(), "the table is set");
    assert_eq!(frames_of_para(&cs, i - 1), vec![ids[0]], "the heading is not walked on to the last frame");
    assert_eq!(frames_of_table(&cs)[0], ids[0], "the table splits from under the heading");
    let tables: Vec<_> = cs.frames.iter().flat_map(|f| &f.tables).collect();
    assert!(tables.first().is_some_and(|t| t.first && !t.last) && tables.last().is_some_and(|t| t.last && !t.first));
}

#[test]
fn a_heading_at_the_top_of_a_frame_follows_its_kept_table() {
    let frames = [Rect::new(0.0, 0.0, 400.0, 100.0), Rect::new(0.0, 130.0, 400.0, 430.0)];
    let (d, sid, ids, i) = kept_table_story(&frames, 0, true, 5, 200.0);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    assert_eq!(frames_of_table(&cs), vec![ids[1]]);
    assert_eq!(frames_of_para(&cs, i - 1), vec![ids[1]], "the heading goes where its table went");
}

#[test]
fn a_spanning_heading_stays_above_a_kept_table_that_is_still_in_its_frame() {
    // The table fits the second column below the heading, but not the first, where the heading's
    // space after is added: it moves a column, not a frame.
    let setup = |extra_frame: bool, rows: usize| {
        let mut frames = vec![Rect::new(0.0, 0.0, 400.0, 190.0)];
        if extra_frame {
            frames.push(Rect::new(0.0, 220.0, 400.0, 410.0));
        }
        let (mut d, sid, ids, i) = kept_table_story(&frames, 4, true, rows, 200.0);
        for id in &ids {
            d.item_mut(*id).unwrap().text_frame_mut().unwrap().options.columns = 2;
        }
        let st = d.story_mut(sid).unwrap();
        st.paras[i - 1].para.span_columns = Some(SpanColumns::Span(0));
        st.paras[i - 1].para.space_after = Some(30.0);
        (d, sid, ids, i)
    };
    for extra_frame in [false, true] {
        let (d, sid, ids, i) = setup(extra_frame, 5);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(!cs.is_overset(), "the heading and the table are set");
        assert_eq!(frames_of_para(&cs, i - 1), vec![ids[0]], "the heading stays above its table");
        assert_eq!(frames_of_table(&cs), vec![ids[0]]);
    }
}

#[test]
fn a_kept_row_run_taller_than_a_column_below_a_spanning_paragraph_breaks_there() {
    // The columns below the spanning paragraph start under it, so the top of each is an empty
    // column for the run: it breaks there instead of running out of columns.
    let frames = [Rect::new(0.0, 0.0, 600.0, 200.0)];
    let (mut d, sid, ids, i) = kept_table_story(&frames, 0, true, 11, 180.0);
    d.item_mut(ids[0]).unwrap().text_frame_mut().unwrap().options.columns = 3;
    let st = d.story_mut(sid).unwrap();
    st.paras[i - 1].para.span_columns = Some(SpanColumns::Span(0));
    st.paras[i - 1].para.keep_with_next = None;
    st.paras[i].para.keep_all_lines = None;
    st.table_mut(77).unwrap().rows.iter_mut().for_each(|r| r.keep_with_next = true);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset(), "overset at {:?}", cs.overset_at);
    let columns: std::collections::BTreeSet<u32> = cs.frames[0].tables.iter().map(|t| t.column).collect();
    assert!(columns.len() > 1, "the run breaks across the columns below the paragraph: {columns:?}");
}

#[test]
fn a_moved_kept_table_is_aligned_in_the_column_it_lands_in() {
    let table_x = |align: Align, from: f64, to: f64, width: f64| {
        let frames = [Rect::new(0.0, 0.0, from, 130.0), Rect::new(0.0, 160.0, to, 460.0)];
        let (mut d, sid, ids, i) = kept_table_story(&frames, 8, false, 4, width);
        d.story_mut(sid).unwrap().paras[i].para.align = Some(align);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert_eq!(frames_of_table(&cs), vec![ids[1]], "the table moves to the second frame");
        let r = cs.frames.iter().flat_map(|f| &f.tables).next().unwrap().rect;
        (r.x0, r.x1)
    };
    let (x0, x1) = table_x(Align::Right, 400.0, 320.0, 300.0);
    assert!((x1 - 320.0).abs() < 0.5 && (x1 - x0 - 300.0).abs() < 0.5, "right-aligned in the narrower column: {x0}..{x1}");
    let (x0, x1) = table_x(Align::Center, 400.0, 800.0, 100.0);
    assert!(((x0 + x1) / 2.0 - 400.0).abs() < 0.5, "centred in the wider column: {x0}..{x1}");
}

#[test]
fn a_moved_kept_table_sets_its_cells_for_the_page_it_lands_on() {
    let first_glyph_x = |from_left_page: bool| {
        let mut d = Document::new(&NewDocument { pages: 3, ..Default::default() });
        let lid = d.default_layer();
        let (l, r) = (d.spreads[1].pages[0].clone(), d.spreads[1].pages[1].clone());
        let on = |p: &designcraft_doc::Page, y0: f64, y1: f64| Rect::new(p.x + 36.0, y0, p.x + p.width - 36.0, y1);
        let filler = (0..8).map(|k| format!("Filler {k}")).collect::<Vec<_>>().join("\n");
        let (first, sid) = if from_left_page {
            d.add_text_frame(SpreadRef::Doc(1), on(&l, 36.0, 166.0), lid, &filler, ParaFormat::default()).unwrap()
        } else {
            d.add_text_frame(SpreadRef::Doc(1), on(&r, 36.0, 400.0), lid, &filler, ParaFormat::default()).unwrap()
        };
        if from_left_page {
            let (second, _) = d.add_text_frame(SpreadRef::Doc(1), on(&r, 36.0, 400.0), lid, "", ParaFormat::default()).unwrap();
            d.thread(first, second).unwrap();
        }
        let st = d.story_mut(sid).unwrap();
        let end = st.len();
        let mut table = designcraft_doc::Table::new(77, 2, 2, 0, 0, 200.0);
        for r in 0..2 {
            for c in 0..2 {
                let cell = table.cell_mut(r, c).unwrap();
                cell.text.insert(0, "Cell");
                cell.text.paras[0].para.align = Some(Align::TowardsSpine);
            }
        }
        st.insert_table(end, table);
        let i = st.paras.iter().position(|p| p.table.is_some()).unwrap();
        st.paras[i].para.keep_all_lines = Some(true);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let cell = cs.frames.iter().flat_map(|f| &f.tables).next().and_then(|t| t.cell(0, 0)).unwrap();
        assert!(frame_specs(&d, sid).last().unwrap().right_page, "the table is on the right-hand page");
        cell.text.frames[0].lines[0].glyphs[0].x
    };
    let direct = first_glyph_x(false);
    let moved = first_glyph_x(true);
    assert!((direct - moved).abs() < 0.01, "set directly {direct}, moved from the left page {moved}");
}

#[test]
fn a_table_kept_with_next_moves_with_the_kept_table_after_it() {
    let frames = [Rect::new(0.0, 0.0, 400.0, 130.0), Rect::new(0.0, 160.0, 400.0, 460.0)];
    let (mut d, sid, ids, second) = kept_table_story(&frames, 0, false, 4, 200.0);
    let st = d.story_mut(sid).unwrap();
    let mut first = designcraft_doc::Table::new(78, 2, 2, 0, 0, 200.0);
    for row in &mut first.rows {
        row.height = 24.0;
    }
    // Before the kept table, after the first paragraph.
    let at = st.para_ranges()[second].start;
    st.insert_table(at, first);
    let tables: Vec<usize> = st.paras.iter().enumerate().filter(|(_, p)| p.table.is_some()).map(|(k, _)| k).collect();
    assert_eq!(tables.len(), 2);
    st.paras[tables[0]].para.keep_with_next = Some(1);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    assert_eq!(frames_of_para(&cs, tables[0]), frames_of_para(&cs, tables[1]));
    assert_eq!(frames_of_table(&cs), vec![ids[1]], "both tables are in the second frame");
}

#[test]
fn a_kept_paragraph_that_started_in_an_earlier_column_stays_when_its_table_moves_on() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let long = format!("{LOREM} {LOREM} {LOREM}");
    let first_rect = Rect::new(0.0, 0.0, 400.0, 130.0);
    let (first, sid) = d.add_text_frame(SpreadRef::Doc(0), first_rect, lid, &long, ParaFormat::default()).unwrap();
    let (second, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 160.0, 400.0, 290.0), lid, "", ParaFormat::default()).unwrap();
    let (third, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 320.0, 400.0, 620.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(first, second).unwrap();
    d.thread(second, third).unwrap();
    let st = d.story_mut(sid).unwrap();
    let end = st.len();
    let mut table = designcraft_doc::Table::new(77, 4, 2, 0, 0, 200.0);
    for row in &mut table.rows {
        row.height = 24.0;
    }
    st.insert_table(end, table);
    let i = st.paras.iter().position(|p| p.table.is_some()).unwrap();
    st.paras[i].para.keep_all_lines = Some(true);
    st.paras[i - 1].para.keep_with_next = Some(1);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    assert_eq!(frames_of_table(&cs), vec![third], "the table does not fit the bottom of the second frame");
    assert_eq!(
        frames_of_para(&cs, i - 1),
        vec![first, second, third],
        "the paragraph keeps the frames it started in, and its last line goes on with the table"
    );
    let total = cs.frames.iter().flat_map(|f| &f.lines).filter(|l| l.para == i - 1).count();
    let in_third = cs.frames.iter().find(|f| f.frame == third).map_or(0, |f| f.lines.iter().filter(|l| l.para == i - 1).count());
    assert!(in_third >= 1 && in_third < total, "only the last lines move, not the whole paragraph");
}

#[test]
fn kept_table_moves_whole_when_footnotes_shrink_its_column() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    // Tall enough for the intro line and the 96 pt table without footnotes, too short once the footnote area is reserved.
    let (first, sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 400.0, 125.0), lid, "Intro line with a note.", ParaFormat::default()).unwrap();
    let (second, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 170.0, 400.0, 470.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(first, second).unwrap();
    let st = d.story_mut(sid).unwrap();
    st.insert_note(10, "A footnote that reserves space at the foot of the first column.", ParaFormat::default());
    let end = st.len();
    let mut table = designcraft_doc::Table::new(77, 4, 2, 0, 0, 200.0);
    for row in &mut table.rows {
        row.height = 24.0;
    }
    st.insert_table(end, table);
    let i = st.paras.iter().position(|p| p.table.is_some()).unwrap();
    st.paras[i].para.keep_all_lines = Some(true);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    assert_eq!(cs.frame(first).unwrap().notes.len(), 1);
    let fragments: Vec<_> = cs.frames.iter().flat_map(|f| &f.tables).collect();
    assert_eq!(fragments.len(), 1, "the kept table must not split across columns");
    assert!(fragments[0].first && fragments[0].last);
    assert_eq!(frames_of_table(&cs), vec![second], "the table moves whole to the next frame when the footnote reserve leaves no room");
}

#[test]
fn kept_table_skips_target_column_whose_footnote_area_leaves_no_room() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    // 120 pt tall holds the 96 pt table at column top without footnotes, but a spanning footnote in column 0
    // reserves space at the bottom of column 1 too, leaving less than 96 pt in column 1.
    let (first, sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 420.0, 120.0), lid, "Filler 0\nFiller 1\nFiller 2", ParaFormat::default()).unwrap();
    d.item_mut(first).unwrap().text_frame_mut().unwrap().options.columns = 2;
    d.footnote_options.span_columns = true;
    let (second, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 160.0, 220.0, 400.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(first, second).unwrap();
    let st = d.story_mut(sid).unwrap();
    st.insert_note(6, "A spanning footnote that runs across both columns at the foot of the first frame.", ParaFormat::default());
    let end = st.len();
    let mut table = designcraft_doc::Table::new(77, 4, 2, 0, 0, 160.0);
    for row in &mut table.rows {
        row.height = 24.0;
    }
    st.insert_table(end, table);
    let i = st.paras.iter().position(|p| p.table.is_some()).unwrap();
    st.paras[i].para.keep_all_lines = Some(true);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    assert_eq!(cs.frame(first).unwrap().notes.len(), 1);
    let fragments: Vec<_> = cs.frames.iter().flat_map(|f| &f.tables).collect();
    assert_eq!(fragments.len(), 1, "the kept table must not land in a column whose footnote reserve forces a split");
    assert!(fragments[0].first && fragments[0].last);
    assert_eq!(frames_of_table(&cs), vec![second], "the table skips column 1 of the first frame and lands whole in the second frame");
}

/// Custom footnote marks: the reference and the footnote text show the user's mark, each mark in
/// its own character style on top of the reference's (a font that has the glyph), and the
/// numbering rules (restart, start at) apply as to numbers.
#[test]
fn custom_footnote_marks_show_with_their_own_character_style() {
    use designcraft_doc::{CustomMarks, MarksAfter, NoteMark};
    let font = designcraft_fonts::testing::font_with("Custom Mark Glyphs", &['♪', '♫']).unwrap();
    designcraft_fonts::FontDb::global().add_font(font);
    let (mut d, sid, fid) = doc_with(&format!("{LOREM} {LOREM}"), Rect::new(36.0, 36.0, 300.0, 400.0), ParaAttrs::default());
    std::sync::Arc::make_mut(&mut d.styles).character.push(designcraft_doc::CharacterStyle {
        name: "Music".into(),
        based_on: None,
        chars: designcraft_doc::CharAttrs { font_family: Some("Custom Mark Glyphs".into()), ..Default::default() },
        shortcut: String::new(),
    });
    let mark = |text: &str, char_style: &str| NoteMark { text: text.into(), char_style: char_style.into() };
    d.footnote_options.custom_marks =
        Some(CustomMarks { marks: vec![mark("♪", "Music"), mark("+", designcraft_doc::NO_CHAR_STYLE)], after: MarksAfter::Double });
    {
        let st = d.story_mut(sid).unwrap();
        for at in [40, 20, 10] {
            st.insert_note(at, "Note.", ParaFormat::default());
        }
        st.check().unwrap();
    }
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let ft = cs.frame(fid).unwrap();
    let labels: Vec<&str> = ft.notes.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(labels, ["♪", "+", "♪♪"]);
    // In the text: the first reference's mark from the Music style's font, the second's from the text's.
    let refs: Vec<&PlacedGlyph> = ft.lines.iter().flat_map(|l| l.glyphs.iter()).filter(|g| g.len > 0 && "♪+".contains(g.rendered_char)).collect();
    let first = refs.iter().find(|g| g.rendered_char == '♪').unwrap();
    assert_eq!(first.face.family, "Custom Mark Glyphs");
    assert_ne!(first.gid, 0);
    let second = refs.iter().find(|g| g.rendered_char == '+').unwrap();
    assert_ne!(second.face.family, "Custom Mark Glyphs");
    // Superscript still applies under the mark's style: the mark sits above the baseline.
    assert!(first.y < -0.5, "raised from the baseline: {}", first.y);
    // In the footnote text the label takes the mark's style too.
    let note_mark = ft.notes[0].text.frames[0].lines[0].glyphs.iter().find(|g| g.rendered_char == '♪').unwrap();
    assert_eq!(note_mark.face.family, "Custom Mark Glyphs");
    // The prefix, suffix and separator keep the text's style: only the mark takes the Music style.
    d.footnote_options.prefix = "[".into();
    d.footnote_options.suffix = "]".into();
    d.footnote_options.affix_in = designcraft_doc::notes::AffixIn::Both;
    d.footnote_options.separator = "|".into();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let ft = cs.frame(fid).unwrap();
    let first_line = &ft.notes[0].text.frames[0].lines[0].glyphs;
    let shown: String = first_line.iter().take(4).map(|g| g.rendered_char).collect();
    assert_eq!(shown, "[♪]|");
    for g in first_line.iter().take(4) {
        let music = g.rendered_char == '♪';
        assert_eq!(g.face.family == "Custom Mark Glyphs", music, "`{}` in {}", g.rendered_char, g.face.family);
    }
    d.footnote_options.affix_in = designcraft_doc::notes::AffixIn::None;
    d.footnote_options.separator = designcraft_doc::FootnoteOptions::default().separator;
    // Start at and restart apply as to numbers.
    d.footnote_options.start_at = 2;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let labels: Vec<String> = cs.frame(fid).unwrap().notes.iter().map(|n| n.label.clone()).collect();
    assert_eq!(labels, ["+", "♪♪", "++"]);
}

/// A centred line wider than its column (a word set to No Break) is centred on the column and
/// hangs out on both sides, as in InDesign; it used to start at the left edge.
#[test]
fn an_overfull_centred_line_hangs_out_on_both_sides() {
    let text = "nnnnnnnnnnnn";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 30.0, 100.0), ParaAttrs { align: Some(Align::Center), ..Default::default() });
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.no_break = Some(true));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    let first = l.glyphs.first().unwrap();
    let last = l.glyphs.last().unwrap();
    assert!(first.x < l.x0, "starts left of the column: {} vs {}", first.x, l.x0);
    let mid = (first.x + last.x + last.adv) / 2.0;
    assert!((mid - (l.x0 + l.x1) / 2.0).abs() < 0.01, "centre {mid} vs {}", (l.x0 + l.x1) / 2.0);
}

/// A centred last line of a justified paragraph that stays wider than its column after squeezing
/// its no-break spaces is centred on the column too, hanging out on both sides. It started at the
/// left edge.
#[test]
fn an_overfull_squeezed_centred_last_line_hangs_out_on_both_sides() {
    let text = "nnnnnnnnnnnn\u{a0}nnnnnnnnnnnn";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 30.0, 100.0), ParaAttrs { align: Some(Align::CenterJustified), ..Default::default() });
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.no_break = Some(true));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let l = &cs.frames[0].lines[0];
    assert_eq!(l.range, 0..text.len(), "one line");
    let first = l.glyphs.first().unwrap();
    let last = l.glyphs.last().unwrap();
    assert!(l.glyphs.iter().any(|g| text[g.byte..].starts_with('\u{a0}')), "the no-break space is on the line");
    assert!(first.x < l.x0, "starts left of the column: {} vs {}", first.x, l.x0);
    let mid = (first.x + last.x + last.adv) / 2.0;
    assert!((mid - (l.x0 + l.x1) / 2.0).abs() < 0.01, "centre {mid} vs {}", (l.x0 + l.x1) / 2.0);
}

/// A cross-reference's text breaks at its spaces like ordinary text (it is real text in
/// InDesign), not inside words; edited text whose destination is gone shows its saved page.
#[test]
fn cross_reference_text_breaks_at_its_spaces() {
    let (mut d, sid, _) = doc_with("See X.", Rect::new(36.0, 36.0, 110.0, 400.0), ParaAttrs::default());
    let at = d.story(sid).unwrap().text.find('X').unwrap();
    let st = d.story_mut(sid).unwrap();
    st.delete(at..at + 1);
    st.insert_xref(
        at,
        designcraft_doc::CrossRef {
            text: Some("Page <pageNum />: Bove, Vinny. \"Advent Horizon.\" 1996. Volume 6, issue 5.".into()),
            page: Some("7".into()),
            ..Default::default()
        },
    );
    let x = d.story(sid).unwrap().xrefs[0].clone();
    let shown = crate::xref::xref_text(&d, &x, None);
    assert_eq!(shown, "Page 7: Bove, Vinny. \"Advent Horizon.\" 1996. Volume 6, issue 5.");
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines: Vec<String> =
        cs.frames[0].lines.iter().map(|l| l.glyphs.iter().filter(|g| g.visible).map(|g| g.rendered_char).collect::<String>()).collect();
    assert!(lines.len() > 3, "{lines:?}");
    let words: Vec<&str> = format!("See {shown}.").leak().split(' ').collect();
    for l in &lines {
        for w in l.split(' ').filter(|w| !w.is_empty()) {
            assert!(words.contains(&w), "a line breaks inside a word: {w:?} in {lines:?}");
        }
    }
}

#[test]
fn an_inline_graphic_as_tall_as_its_frame_lets_the_text_descend_below_it() {
    // A full-frame cover image inline at the start of a book (#2369): the graphic fills the frame
    // and the line's text descenders hang below it, as they do on any last line. Counting them
    // made the first line fit no frame, so the whole story composed to zero lines.
    let (mut d, sid, _) = doc_with("Hello world", Rect::new(0.0, 0.0, 300.0, 150.0), ParaAttrs::default());
    let it = designcraft_doc::Item::new(
        ItemId(d.alloc()),
        d.default_layer(),
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 200.0, 150.0)),
    );
    d.story_mut(sid).unwrap().insert_object(0, designcraft_doc::AnchoredObject::new(it, designcraft_doc::AnchorPosition::Inline { y_offset: 0.0 }));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(cs.line_count(), 1, "the line holding the graphic is set");
    assert!(!cs.is_overset());
    let line = &cs.frames[0].lines[0];
    assert_eq!(line.baseline, 150.0, "the graphic sits on the frame's bottom edge");
    assert!(line.descent > 0.0, "the text's descenders hang below the frame");
    assert_eq!(cs.frames[0].objects.len(), 1, "the graphic is drawn");
}

#[test]
fn an_above_line_object_does_not_count_the_text_descenders_against_the_frame() {
    // The object lies wholly above the text, so only the baseline must fit; the text's descenders
    // may hang below the frame as on a text-only line.
    let compose_in = |height: f64| {
        let (mut d, sid, _) = doc_with("Hello world", Rect::new(0.0, 0.0, 300.0, height), ParaAttrs::default());
        let it = designcraft_doc::Item::new(
            ItemId(d.alloc()),
            d.default_layer(),
            designcraft_doc::Shape::Rectangle,
            designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 200.0, 100.0)),
        );
        let position =
            designcraft_doc::AnchorPosition::AboveLine { align: designcraft_doc::anchored::AnchorAlign::Left, space_before: 0.0, space_after: 0.0 };
        d.story_mut(sid).unwrap().insert_object(0, designcraft_doc::AnchoredObject::new(it, position));
        compose_story(&d, sid, &ComposeOptions::default())
    };
    let tall = compose_in(400.0);
    let line = &tall.frames[0].lines[0];
    let (baseline, descent) = (line.baseline, line.descent);
    assert!(descent > 1.0, "the text has descenders");
    let between = compose_in(baseline + 0.5);
    assert_eq!(between.line_count(), 1, "a frame ending between the baseline and the descent sets the line");
    assert!(!between.is_overset());
    assert_eq!(between.frames[0].objects.len(), 1, "the object is drawn");
    let short = compose_in(baseline - 0.5);
    assert!(short.is_overset(), "a frame that ends above the baseline still oversets");
}

#[test]
fn a_numbered_paragraph_starting_with_a_frame_tall_graphic_still_fits() {
    // The generated number shares the graphic's byte offset; its descent must not count as the
    // graphic's own (#2369).
    let attrs = numbered(designcraft_doc::NumberStyle::Arabic, "^#.^t");
    let (mut d, sid, _) = doc_with("Hello world", Rect::new(0.0, 0.0, 300.0, 150.0), attrs);
    let it = designcraft_doc::Item::new(
        ItemId(d.alloc()),
        d.default_layer(),
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 200.0, 150.0)),
    );
    d.story_mut(sid).unwrap().insert_object(0, designcraft_doc::AnchoredObject::new(it, designcraft_doc::AnchorPosition::Inline { y_offset: 0.0 }));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(cs.line_count(), 1, "the numbered line holding the graphic is set");
    assert!(!cs.is_overset());
    assert_eq!(cs.frames[0].objects.len(), 1, "the graphic is drawn");
}

/// InDesign sets the first baseline of a frame (Ascent offset) from the font's ascender at the
/// paragraph's size: a raised or lowered run does not move it, and neither does the lift of
/// superscript or subscript, nor the smaller size of a whole subscript line (measured with 10 pt Arial
/// in 12 pt leading and in auto leading, a word or the whole line raised 10 pt, lowered 5 pt,
/// superscript and subscript).
#[test]
fn a_raised_or_lowered_run_does_not_move_the_first_baseline() {
    let first_baseline = |auto: bool, tweak: &dyn Fn(&mut designcraft_doc::Story)| {
        let (mut d, sid, _) = doc_with("Ca Cb Cc\nMARK", Rect::new(0.0, 0.0, 300.0, 200.0), ParaAttrs::default());
        let st = d.story_mut(sid).unwrap();
        st.format_chars(0..13, |f| {
            f.over.size = Some(10.0);
            f.over.leading = Some(if auto { designcraft_doc::Leading::Auto } else { designcraft_doc::Leading::Points(12.0) });
        });
        tweak(st);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let l = &cs.frames[0].lines;
        (l[0].baseline, l[1].baseline)
    };
    for auto in [false, true] {
        let plain = first_baseline(auto, &|_| {});
        let cases: [(&str, Box<dyn Fn(&mut designcraft_doc::Story)>); 6] = [
            ("a raised word", Box::new(|st| st.format_chars(6..8, |f| f.over.baseline_shift = Some(10.0)))),
            ("a raised line", Box::new(|st| st.format_chars(0..8, |f| f.over.baseline_shift = Some(10.0)))),
            ("a lowered word", Box::new(|st| st.format_chars(0..2, |f| f.over.baseline_shift = Some(-5.0)))),
            ("a superscript word", Box::new(|st| st.format_chars(3..5, |f| f.over.position = Some(designcraft_doc::Position::Superscript)))),
            ("a subscript word", Box::new(|st| st.format_chars(3..5, |f| f.over.position = Some(designcraft_doc::Position::Subscript)))),
            ("a subscript line", Box::new(|st| st.format_chars(0..8, |f| f.over.position = Some(designcraft_doc::Position::Subscript)))),
        ];
        for (name, tweak) in &cases {
            let got = first_baseline(auto, tweak.as_ref());
            assert!((got.0 - plain.0).abs() < 1e-6 && (got.1 - plain.1).abs() < 1e-6, "auto={auto}, {name}: {got:?} vs {plain:?}");
        }
    }
}

#[test]
fn justified_cjk_lines_with_nothing_to_stretch_are_balanced_not_left_hopeless() {
    // Justified Japanese with no letter spacing to stretch: the composer rated every such line as
    // hopeless unless it fitted to the point, and broke the paragraph as "「壁」" / the rest. It now
    // takes the fuller lines. (Without the change the first line below holds 3 characters.)
    let text = "「壁」から続く断熱の系譜を、家づくりの現場から考える。住まいの性能とは何か。";
    let justified = ParaAttrs { align: Some(Align::LeftJustified), hyphenate: Some(false), ..Default::default() };
    let ragged = ParaAttrs { align: Some(Align::Left), hyphenate: Some(false), ..Default::default() };
    let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 2000.0, 100.0), ragged);
    let natural: f64 = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].glyphs.iter().map(|g| g.adv).sum();
    assert_eq!(all_lines(&compose_story(&d, sid, &ComposeOptions::default())).len(), 1);
    // A measure of 95% of a third of the text: a full line holds 12 of the 36 characters.
    let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, natural * 0.95 / 3.0, 400.0), justified);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let counts: Vec<usize> = all_lines(&cs).iter().map(|l| l.glyphs.iter().filter(|g| g.visible).count()).collect();
    // What fits on a line follows from the measure and the characters' natural advance (all the
    // characters are full-width), not from numbers copied from one run of the composer. Without the
    // change the lines held [3, 12, 12, 11]: a lone bracket first, and the paragraph spread over
    // lines that are not full.
    let total = text.chars().count();
    let capacity = (natural * 0.95 / 3.0 / (natural / total as f64)).floor() as usize;
    let (last, full) = counts.split_last().unwrap();
    assert!(full.iter().all(|&c| c == capacity), "a line but the last is not full ({capacity} fit): {counts:?}");
    assert!(*last >= 1 && *last <= capacity, "the last line: {counts:?}");
    assert_eq!(counts.iter().sum::<usize>(), total, "{counts:?}");
    assert_eq!(counts.len(), total.div_ceil(capacity), "the paragraph needs more lines than it must: {counts:?}");
}

#[test]
fn tracking_after_the_last_glyph_of_a_line_does_not_have_to_fit() {
    // InDesign sets a line of tracked text in a measure that holds every glyph but the tracking after the last.
    let (mut d, sid, fid) = doc_with("nnnn", Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs { hyphenate: Some(false), ..Default::default() });
    d.story_mut(sid).unwrap().format_chars(0..4, |f| f.over.tracking = Some(500.0));
    let wide = compose_story(&d, sid, &ComposeOptions::default());
    let end_x = wide.frames[0].lines[0].end_x;
    let tracking = 500.0 / 1000.0 * 12.0;
    d.item_mut(fid).unwrap().path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, end_x - tracking + 0.5, 100.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(all_lines(&cs).len(), 1, "the line fits without its trailing tracking");
    assert!(!cs.is_overset());
}

#[test]
fn a_line_that_fits_only_by_hanging_its_last_glyph_keeps_it_before_a_forced_line_break() {
    // The fill glue before a forced line break carries the hang of the break after it: the comma
    // hangs past the measure, and the line is not given up (comma wrapped, or the line overset).
    let k = designcraft_doc::cjk::Kinsoku { name: "Test".into(), no_start: ",".into(), hanging: ",".into(), ..Default::default() };
    for align in [Align::Left, Align::LeftJustified] {
        let para = ParaAttrs {
            align: Some(align),
            hyphenate: Some(false),
            kinsoku: Some(Some(k.clone())),
            kinsoku_hang: Some(designcraft_doc::cjk::KinsokuHang::Regular),
            ..Default::default()
        };
        let (mut d, sid, fid) = doc_with("AB,\u{2028}AB", Rect::new(0.0, 0.0, 300.0, 100.0), para);
        let initial = compose_story(&d, sid, &ComposeOptions::default());
        let text_w = initial.frames[0].lines[0].glyphs.iter().take(2).map(|g| g.adv).sum::<f64>();
        d.item_mut(fid).unwrap().path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, text_w + 1.0, 100.0));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let lines = all_lines(&cs);
        assert_eq!(lines.len(), 2, "{align:?}");
        assert_eq!(lines[0].glyphs.iter().filter(|g| g.visible).count(), 3, "{align:?}: the comma stays on the first line");
        assert!(!cs.is_overset(), "{align:?}");
    }
}

#[test]
fn a_trailing_tab_stop_a_hair_beyond_the_frame_edge_still_fits() {
    // InDesign kept a tab on the line whose stop lies 0.07 pt beyond the frame (a label frame made to
    // end at its tab stop, its width stored with rounding): the tab doesn't wrap the line.
    let (d, sid, _) = doc_with("AB\t", Rect::new(0.0, 0.0, 36.0 - 0.07, 100.0), ParaAttrs::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(all_lines(&cs).len(), 1);
    assert!(!cs.is_overset());
}

#[test]
fn trailing_tracking_does_not_move_aligned_lines_that_already_fit() {
    // The hang applies only to a line that would otherwise overflow: a tracked line that fits is
    // placed as it always was, right-aligned text ending at the edge and centred text in the middle.
    for tracking in [0.0, 200.0] {
        for align in [Align::Right, Align::Center] {
            let para = ParaAttrs { align: Some(align), hyphenate: Some(false), ..Default::default() };
            let (mut d, sid, _) = doc_with("nn", Rect::new(0.0, 0.0, 300.0, 100.0), para);
            d.story_mut(sid).unwrap().format_chars(0..2, |f| f.over.tracking = Some(tracking));
            let line = compose_story(&d, sid, &ComposeOptions::default()).frames[0].lines[0].clone();
            let (start, end) = (line.glyphs[0].x, line.end_x);
            match align {
                Align::Right => assert!((end - line.x1).abs() < 0.02, "right, tracking {tracking}: ends at {end}, edge {}", line.x1),
                _ => assert!(((start + end) / 2.0 - (line.x0 + line.x1) / 2.0).abs() < 0.02, "centre, tracking {tracking}"),
            }
        }
    }
}

/// So a table row does not grow with a raised run either: the row is the same height as without it.
#[test]
fn a_raised_run_does_not_grow_a_table_row() {
    let heights = |raise: Option<f64>| {
        let mut t = filled(2, 1, 0, 100.0);
        t.options.border.weight = 0.0;
        let c = t.cell_mut(0, 0).unwrap();
        c.insets = [0.0; 4];
        if let Some(r) = raise {
            c.text.format_chars(0..2, |f| f.over.baseline_shift = Some(r));
        }
        let (d, sid, _) = table_doc(Rect::new(0.0, 0.0, 300.0, 1000.0), t);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let tf = &cs.frames[0].tables[0];
        (tf.cell(0, 0).unwrap().rect.height(), tf.rect.height())
    };
    let plain = heights(None);
    for r in [10.0, 25.0] {
        let got = heights(Some(r));
        assert!((got.0 - plain.0).abs() < 1e-6 && (got.1 - plain.1).abs() < 1e-6, "{r}: {got:?} vs {plain:?}");
    }
}

/// Lines of `text` in a frame `width` wide with tracking 500 on every character, for `para`.
fn tracked_with(text: &str, width: f64, para: &ParaAttrs) -> Vec<Line> {
    tracked_lines(text, width, para.clone(), 500.0)
}

/// The tracking of 500 on 12 pt text.
const TRACK_500: f64 = 500.0 / 1000.0 * 12.0;

#[test]
fn tracking_hangs_after_every_word_that_ends_a_ragged_line() {
    use designcraft_doc::Composer;
    for composer in [Composer::Paragraph, Composer::SingleLine] {
        let para = ParaAttrs { composer: Some(composer), align: Some(Align::Left), hyphenate: Some(false), ..Default::default() };
        let two = tracked_with("nnnn nnnn", 1e5, &para).remove(0);
        // Holds the two words but not the tracking after the second.
        let width = two.end_x - two.x0 - TRACK_500 + 0.5;
        assert_eq!(tracked_with("nnnn nnnn", width, &para).len(), 1, "{composer:?}: two words");
        let lines = tracked_with("nnnn nnnn nnnn", width, &para);
        assert_eq!(lines.len(), 2, "{composer:?}: three words");
        assert_eq!(&"nnnn nnnn nnnn"[lines[0].range.clone()], "nnnn nnnn ", "{composer:?}: the first line holds two words");
    }
}

#[test]
fn justified_lines_shrink_flush_instead_of_hanging_their_tracking() {
    use designcraft_doc::Composer;
    for composer in [Composer::Paragraph, Composer::SingleLine] {
        for tracking in [50.0, 300.0] {
            let para = ParaAttrs { composer: Some(composer), align: Some(Align::LeftJustified), hyphenate: Some(false), ..Default::default() };
            let lines = tracked_lines(&[LOREM; 3].join(" "), 220.0, para, tracking);
            assert!(lines.len() > 4);
            for l in &lines[..lines.len() - 1] {
                assert!(l.end_x <= l.x1 + 0.02, "{composer:?} tracking {tracking}: line {:?} ends at {} past {}", l.range, l.end_x, l.x1);
            }
        }
    }
}

#[test]
fn tsume_leaves_no_tracking_to_hang() {
    use designcraft_doc::Composer;
    for composer in [Composer::Paragraph, Composer::SingleLine] {
        let para = ParaAttrs { composer: Some(composer), hyphenate: Some(false), ..Default::default() };
        let measure = |width: f64| {
            let (mut d, sid, _) = doc_with("nnnn", Rect::new(0.0, 0.0, width, 4000.0), para.clone());
            d.story_mut(sid).unwrap().format_chars(0..4, |f| {
                f.over.tracking = Some(500.0);
                f.over.tsume = Some(1.0);
            });
            all_lines(&compose_story(&d, sid, &ComposeOptions::default())).into_iter().cloned().collect::<Vec<_>>()
        };
        let one = measure(1e5).remove(0);
        let lines = measure(one.end_x - one.x0 - TRACK_500 + 0.5);
        assert!(lines.len() > 1, "{composer:?}: the word is {} wide and was set on one line", one.end_x - one.x0);
    }
}

#[test]
fn tate_chu_yoko_leaves_no_tracking_to_hang() {
    use designcraft_doc::Composer;
    let compose = |width: f64| {
        let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
        let lid = d.default_layer();
        let para = ParaAttrs { composer: Some(Composer::Paragraph), hyphenate: Some(false), ..Default::default() };
        let (_, sid) =
            d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 400.0, width), lid, "ab12", ParaFormat { para, ..Default::default() }).unwrap();
        d.story_mut(sid).unwrap().vertical = true;
        d.story_mut(sid).unwrap().format_chars(0..4, |f| f.over.tracking = Some(500.0));
        d.story_mut(sid).unwrap().format_chars(2..4, |f| f.over.tate_chu_yoko = Some(true));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).into_iter().cloned().collect::<Vec<_>>()
    };
    let one = compose(1e4);
    assert_eq!(one.len(), 1);
    // The line runs along the frame's height here: the end is how far the glyphs advance.
    let along: f64 = one[0].glyphs.iter().map(|g| g.adv).sum();
    let lines = compose(along - TRACK_500 + 0.5);
    assert!(lines.len() > 1, "set in {} lines", lines.len());
}

#[test]
fn a_hyphenated_part_of_a_word_keeps_its_emergency_breaks() {
    let para = ParaAttrs { composer: Some(designcraft_doc::Composer::Paragraph), align: Some(Align::Left), ..Default::default() };
    let first = tracked_with("nnnnnnnn", 1e5, &para).remove(0);
    let part = first.end_x - first.x0;
    // The first part is too wide by less than its last tracking, but a hyphen after it would lie inside the line.
    let lines = tracked_with("nnnnnnnn\u{ad}nnnn", part - TRACK_500 / 2.0, &para);
    for l in &lines {
        let hung = l.glyphs.last().is_some_and(|g| g.len == 0 && g.rendered_char == '-');
        let hang = if hung { 0.0 } else { TRACK_500 };
        assert!(l.end_x - hang <= l.x1 + 0.02, "line {:?} ends at {} past {}", l.range, l.end_x, l.x1);
    }
}

#[test]
fn right_aligned_lines_that_fit_through_the_optical_hang_stay_in_place() {
    let para = ParaAttrs { align: Some(Align::Right), optical_margin: Some(true), hyphenate: Some(false), ..Default::default() };
    let text = "\u{201C}nnnn";
    let left = ParaAttrs { align: Some(Align::Left), ..para.clone() };
    let wide = tracked_with(text, 1e5, &left).remove(0);
    let hang = wide.x0 - wide.glyphs[0].x;
    assert!(hang > 0.1, "the quote hangs {hang}");
    // Fits only because the quote hangs on the left.
    let lines = tracked_with(text, wide.end_x - wide.x0, &para);
    assert_eq!(lines.len(), 1);
    let l = &lines[0];
    assert!((l.end_x - l.x1).abs() < 0.02, "ends at {}, edge {}", l.end_x, l.x1);
    assert!((l.glyphs[0].x - (l.x0 - hang)).abs() < 0.02, "starts at {}", l.glyphs[0].x);
}

#[test]
fn emergency_breaks_hang_the_tracking_with_both_composers() {
    use designcraft_doc::Composer;
    let text = "n".repeat(16);
    for composer in [Composer::Paragraph, Composer::SingleLine] {
        let para = ParaAttrs { composer: Some(composer), align: Some(Align::Left), hyphenate: Some(false), ..Default::default() };
        let one = tracked_with(&text, 1e5, &para).remove(0);
        let step = (one.end_x - one.x0) / 16.0;
        let lines = tracked_with(&text, 4.0 * step - TRACK_500 + 0.5, &para);
        assert_eq!(lines.len(), 4, "{composer:?}: {:?}", lines.iter().map(|l| l.range.clone()).collect::<Vec<_>>());
    }
}

#[test]
fn a_word_followed_by_zero_width_text_hangs_its_tracking() {
    let para =
        ParaAttrs { composer: Some(designcraft_doc::Composer::Paragraph), align: Some(Align::Left), hyphenate: Some(false), ..Default::default() };
    let word = tracked_with("nnnn", 1e5, &para).remove(0);
    let width = word.end_x - word.x0 - TRACK_500 + 0.5;
    assert_eq!(tracked_with("nnnn", width, &para).len(), 1);
    // Two hidden letters after the word take no room, so the word still ends the line.
    let (mut d, sid, _) = doc_with("nnnnxx", Rect::new(0.0, 0.0, width, 4000.0), para);
    d.conditions.push(designcraft_doc::Condition { name: "Hidden".into(), color: [0, 0, 0], visible: false });
    d.story_mut(sid).unwrap().format_chars(0..4, |f| f.over.tracking = Some(500.0));
    d.story_mut(sid).unwrap().format_chars(4..6, |f| f.over.conditions = Some(vec!["Hidden".into()]));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(all_lines(&cs).len(), 1);
}

#[test]
fn push_out_first_hangs_the_tracking_at_a_space() {
    let text = "nn-nn nnnn nnnn";
    let mut ends = Vec::new();
    for kinsoku in [None, Some("KinsokuPushOutFirst".to_string())] {
        let para = ParaAttrs {
            composer: Some(designcraft_doc::Composer::SingleLine),
            align: Some(Align::Left),
            hyphenate: Some(false),
            kinsoku_type: kinsoku,
            ..Default::default()
        };
        let two = tracked_with("nn-nn nnnn", 1e5, &para).remove(0);
        let lines = tracked_with(text, two.end_x - two.x0 - TRACK_500 + 0.5, &para);
        ends.push(lines[0].range.end);
    }
    assert_eq!(&text[..ends[0]], "nn-nn nnnn ", "the default holds two words");
    assert_eq!(ends[1], ends[0], "push-out-first the same");
}

#[test]
fn a_tab_a_hair_beyond_the_edge_does_not_wrap_after_an_earlier_break_either() {
    // With an earlier natural break on the line ("A B\t"), push-out-first kinsoku compared the tab
    // with the 0.01 pt tolerance and wrapped it; the tab's own allowance applies there too.
    let para = ParaAttrs { kinsoku_type: Some("KinsokuPushOutFirst".into()), ..Default::default() };
    let (d, sid, _) = doc_with("A B\t", Rect::new(0.0, 0.0, 36.0 - 0.07, 100.0), para);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!(all_lines(&cs).len(), 1);
    assert!(!cs.is_overset());
}

#[test]
fn a_tab_a_hair_beyond_the_edge_is_a_natural_break_for_push_out_first() {
    // The break right after a tab that runs 0.07 pt past the edge counts as a natural break like
    // one at exactly the edge: when the next glyph overflows, the line breaks after the tab and not
    // at the earlier space.
    let para = ParaAttrs { kinsoku_type: Some("KinsokuPushOutFirst".into()), ..Default::default() };
    let lines_at = |width: f64| {
        let (d, sid, _) = doc_with("A B\t漢字", Rect::new(0.0, 0.0, width, 100.0), para.clone());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs).iter().map(|l| l.glyphs.iter().filter(|g| g.visible).map(|g| g.rendered_char).collect::<String>()).collect::<Vec<_>>()
    };
    let exact = lines_at(36.0);
    assert_eq!(lines_at(36.0 - 0.07), exact);
    assert_eq!(exact.len(), 2, "{exact:?}");
}

/// The brackets of a footnote's number before its text are mirrored in a right-to-left footnote.
/// The number is generated glyphs, which mirroring skipped, so `(١)` read `)١(` (#2964).
#[test]
fn a_right_to_left_footnote_mirrors_the_brackets_of_its_number() {
    // The glyphs the number's opening and closing brackets are drawn with.
    let brackets = |direction| {
        let (mut d, sid, fid) = doc_with("Body text.", Rect::new(36.0, 36.0, 400.0, 400.0), ParaAttrs::default());
        d.footnote_options.prefix = "(".into();
        d.footnote_options.suffix = ")".into();
        d.footnote_options.affix_in = designcraft_doc::notes::AffixIn::Both;
        let para = ParaFormat { para: ParaAttrs { direction: Some(direction), ..Default::default() }, ..Default::default() };
        d.story_mut(sid).unwrap().insert_note(5, "Note text.", para);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let note = &cs.frame(fid).unwrap().notes[0].text;
        let gid = |s: &str| note.frames[0].lines[0].glyphs.iter().find(|g| g.generated_text.as_deref() == Some(s)).map(|g| g.gid).unwrap();
        (gid("("), gid(")"))
    };
    let (open, close) = brackets(designcraft_doc::TextDirection::LeftToRight);
    assert_ne!(open, close);
    assert_eq!(brackets(designcraft_doc::TextDirection::RightToLeft), (close, open), "mirrored right to left");
}

/// In a right-to-left paragraph, a footnote reference with brackets reads like the same text typed
/// there: `(1)`, opening bracket on the left. It always did; only the number before the footnote's
/// text was reversed (#2964). The reference is laid out as one left-to-right unit, so its
/// brackets keep their own glyphs.
#[test]
fn a_footnote_reference_in_right_to_left_text_reads_like_typed_brackets() {
    let rtl = ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), ..Default::default() };
    let (mut d, sid, fid) = doc_with("نص (1) نص كلمة", Rect::new(36.0, 36.0, 400.0, 400.0), rtl);
    d.footnote_options.prefix = "(".into();
    d.footnote_options.suffix = ")".into();
    d.footnote_options.affix_in = designcraft_doc::notes::AffixIn::Both;
    let at = d.story(sid).unwrap().text.find(" كلمة").unwrap();
    d.story_mut(sid).unwrap().insert_note(at, "Note.", ParaFormat::default());
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let glyphs = &cs.frame(fid).unwrap().lines[0].glyphs;
    // The bracket glyphs of a span, from left to right on the page.
    let left_to_right = |span: std::ops::Range<usize>| {
        let mut b: Vec<_> = glyphs.iter().filter(|g| span.contains(&g.byte) && matches!(g.rendered_char, '(' | ')')).map(|g| (g.x, g.gid)).collect();
        b.sort_by(|a, b| a.0.total_cmp(&b.0));
        b.into_iter().map(|(_, gid)| gid).collect::<Vec<_>>()
    };
    let typed = left_to_right(5..8);
    assert_eq!(typed.len(), 2);
    assert_ne!(typed[0], typed[1]);
    assert_eq!(left_to_right(at..at + 3), typed, "the reference's brackets face like typed ones");
}

/// A font database whose one font is a host Arabic font with a tatweel, made an AAT font by an
/// empty `morx` table (version 2, no chains), and that font's family. `None` without such a font.
fn aat_arabic_font(d: &Document, sid: StoryId) -> Option<(FontDb, String)> {
    let probe = compose_story(d, sid, &ComposeOptions::default());
    let face = probe.frames[0].lines[0].glyphs.iter().map(|g| g.face).find(|f| f.covers('ب') && f.glyph_for('\u{0640}') != 0)?;
    let bytes = face.data();
    if face.index() != 0 || bytes.get(..4) == Some(b"ttcf".as_slice()) || face.hb().is_none() {
        return None;
    }
    let db = FontDb::with_font_dirs(Vec::new());
    db.set_system_fallback(false);
    db.add_font(designcraft_fonts::testing::with_morx(bytes)?);
    Some((db, face.family.clone()))
}

#[test]
fn kashidas_stretch_justified_arabic_in_aat_fonts() {
    // The shaper runs no Arabic shaper for a font with a `morx` table (the macOS system Arabic
    // fonts), so it marks no tatweel positions; justified lines must still take kashidas.
    let text = "بسم الله الرحمن الرحيم الحمد لله رب العالمين الرحمن الرحيم مالك يوم الدين اياك نعبد واياك نستعين";
    let para = ParaAttrs { align: Some(Align::RightJustified), direction: Some(designcraft_doc::TextDirection::RightToLeft), ..Default::default() };
    let (mut d, sid, _) = doc_with(text, Rect::new(100.0, 100.0, 260.0, 400.0), para);
    d.settings.glyph_fallback = true;
    let Some((db, family)) = aat_arabic_font(&d, sid) else { return };
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(family.clone()));
    let cs = compose_with_db(&d, d.story(sid).unwrap(), &frame_specs(&d, sid), &ComposeOptions::default(), &db);
    let line = &cs.frames[0].lines[0];
    assert_eq!(line.glyphs.iter().find(|g| g.len > 0 && !text[g.byte..].starts_with(' ')).map(|g| g.face.family.as_str()), Some(family.as_str()));
    let tatweels = line.glyphs.iter().filter(|g| g.len == 0 && g.gid != 0 && g.gid == g.face.glyph_for('\u{0640}')).count();
    assert!(tatweels > 0, "a justified Arabic line in an AAT font took no kashidas");
}

#[test]
fn aat_fonts_take_tatweels_only_where_letters_join() {
    // In كلام the kaf joins the lam, but the alef joins nothing after it: whatever the shaper
    // makes of lam-alef (one ligature cluster in a real AAT font), no tatweel goes before the meem.
    let text = "كلام";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 200.0, 100.0), ParaAttrs::default());
    d.settings.glyph_fallback = true;
    let Some((db, family)) = aat_arabic_font(&d, sid) else { return };
    let face = db.face(&family, "Regular");
    assert_eq!(face.family, family);
    let shaped = designcraft_fonts::shape(&face, text, &[], |c| c);
    let safe = |ch: char| shaped.iter().filter(|g| g.cluster == text.find(ch).unwrap()).any(|g| g.safe_tatweel_before);
    assert!(safe('ل'), "kaf joins lam: {shaped:?}");
    assert!(!safe('م'), "alef doesn't join meem: {shaped:?}");
    assert!(!safe('ك'), "nothing before the word: {shaped:?}");
}

/// A page number in a table cell of a frame on a document page shows that page's number, as the
/// frame's own text does. The cell took its page only from a story composed for a page (a parent
/// item), so a footer table on a document page (an overridden parent item) showed `#` (#3730).
#[test]
fn a_page_number_in_a_table_cell_shows_the_page_of_its_frame() {
    let (mut d, sid, _) = doc_with("", Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
    d.sections[0].start_number = Some(7);
    let mut table = designcraft_doc::Table::new(1, 1, 1, 0, 0, 100.0);
    table.cells[0] = designcraft_doc::Cell::with_text(&story::PAGE_NUMBER.to_string(), ParaFormat::default());
    d.story_mut(sid).unwrap().insert_table(0, table);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let cell = cs.frames[0].tables.first().and_then(|t| t.cells.first()).expect("the table is placed");
    let shown: String =
        cell.text.frames.iter().flat_map(|f| &f.lines).flat_map(|l| &l.glyphs).filter(|g| g.visible).map(|g| g.rendered_char).collect();
    assert_eq!(shown, d.page_name(0));
}

/// A table set on in a frame on another page shows that page's number in its cells: when the
/// whole table moves on, and in the rows and repeated header of a table that breaks across the
/// pages. The cells were composed only for the frame the table starts in (#3730 review).
#[test]
fn a_page_number_in_a_table_cell_follows_the_page_its_row_is_set_on() {
    let marker = story::PAGE_NUMBER.to_string();
    let compose_in = |first_height: f64| {
        let (mut d, sid, _) = doc_with("", Rect::new(36.0, 36.0, 156.0, 36.0 + first_height), ParaAttrs::default());
        let mut table = designcraft_doc::Table::new(1, 6, 1, 1, 0, 100.0);
        for cell in &mut table.cells {
            *cell = designcraft_doc::Cell::with_text(&marker, ParaFormat::default());
        }
        d.story_mut(sid).unwrap().insert_table(0, table);
        let mut specs = frame_specs(&d, sid);
        specs[0].page_name = Some("9".into());
        let mut next = specs[0].clone();
        next.id = ItemId(1 << 40);
        next.area = Rect::new(36.0, 36.0, 156.0, 756.0);
        next.page_name = Some("10".into());
        specs.push(next);
        compose(&d, d.story(sid).unwrap(), &specs, &ComposeOptions::default())
    };
    // (shown text, repeated header) of each cell set in frame `fi`.
    let cells = |cs: &ComposedStory, fi: usize| -> Vec<(String, bool)> {
        cs.frames[fi]
            .tables
            .iter()
            .flat_map(|t| &t.cells)
            .map(|c| {
                let shown =
                    c.text.frames.iter().flat_map(|f| &f.lines).flat_map(|l| &l.glyphs).filter(|g| g.visible).map(|g| g.rendered_char).collect();
                (shown, c.repeated)
            })
            .collect()
    };
    // A frame too short for the header and a row: the table moves on whole.
    let moved = compose_in(10.0);
    assert!(cells(&moved, 0).is_empty());
    let on = cells(&moved, 1);
    assert_eq!(on.len(), 7, "{on:?}");
    assert!(on.iter().all(|(s, _)| s == "10"), "{on:?}");
    // A frame for the header and a row or two: the table breaks, and its header repeats.
    let split = compose_in(70.0);
    let (first, second) = (cells(&split, 0), cells(&split, 1));
    assert!(first.len() >= 2 && second.len() >= 2, "{first:?} {second:?}");
    assert!(first.iter().all(|(s, _)| s == "9"), "{first:?}");
    assert!(second.iter().all(|(s, _)| s == "10"), "{second:?}");
    assert!(second.iter().any(|(_, repeated)| *repeated), "the header repeats: {second:?}");
}

/// A table that moves on to a frame on the other side of the spread sets its page-showing cells
/// for that side, also where the two frames' pages are otherwise alike: a page number aligned
/// towards the spine sits right on a left page and left on a right page.
#[test]
fn a_page_number_in_a_table_cell_follows_the_side_its_table_moves_to() {
    let (mut d, sid, _) = doc_with("", Rect::new(36.0, 36.0, 156.0, 46.0), ParaAttrs::default());
    let mut table = designcraft_doc::Table::new(1, 1, 1, 0, 0, 100.0);
    let para = ParaFormat { para: ParaAttrs { align: Some(Align::TowardsSpine), ..Default::default() }, ..Default::default() };
    table.cells[0] = designcraft_doc::Cell::with_text(&story::PAGE_NUMBER.to_string(), para);
    table.cells[0].insets = [0.0; 4];
    d.story_mut(sid).unwrap().insert_table(0, table);
    let mut specs = frame_specs(&d, sid);
    (specs[0].left_page, specs[0].right_page) = (true, false);
    let mut next = specs[0].clone();
    next.id = ItemId(1 << 40);
    next.area = Rect::new(36.0, 36.0, 156.0, 756.0);
    (next.left_page, next.right_page) = (false, true);
    assert_eq!(
        (next.page, next.parent, &next.page_name, &next.section_marker),
        (specs[0].page, specs[0].parent, &specs[0].page_name, &specs[0].section_marker)
    );
    specs.push(next);
    let cs = compose(&d, d.story(sid).unwrap(), &specs, &ComposeOptions::default());
    let cell = cs.frames[1].tables.first().and_then(|t| t.cells.first()).expect("the table moves on to the right page");
    let x = all_lines(&cell.text).iter().flat_map(|l| &l.glyphs).find(|g| g.visible).map(|g| g.x);
    assert!(x.is_some_and(|x| x < 1.0), "flush left, towards the spine of a right page: {x:?}");
}

/// A cell paragraph that starts on the next odd or even page stays in its cell on a page of the
/// other parity: the cell has no other frame to move on to. Its page number still shows its page.
#[test]
fn a_cell_paragraph_starting_on_the_next_odd_or_even_page_stays_in_its_cell() {
    use designcraft_doc::StartParagraph;
    for (page, start) in [(0, StartParagraph::NextEvenPage), (1, StartParagraph::NextOddPage)] {
        let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, ..Default::default() });
        let lid = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(page), Rect::new(36.0, 36.0, 300.0, 300.0), lid, "", ParaFormat::default()).unwrap();
        let mut table = designcraft_doc::Table::new(1, 1, 1, 0, 0, 200.0);
        let para = ParaFormat { para: ParaAttrs { start_paragraph: Some(start), ..Default::default() }, ..Default::default() };
        table.cells[0] = designcraft_doc::Cell::with_text(&format!("Visible {}", story::PAGE_NUMBER), para);
        d.story_mut(sid).unwrap().insert_table(0, table);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let cell = cs.frames[0].tables.first().and_then(|t| t.cells.first()).expect("the table is placed");
        let shown: String = all_lines(&cell.text).iter().flat_map(|l| &l.glyphs).filter(|g| g.visible).map(|g| g.rendered_char).collect();
        assert_eq!(shown, format!("Visible {}", page + 1), "{start:?} on page {}", page + 1);
    }
}

/// A page number in the footnote of a table cell follows the table to the page it is set on, as
/// the cell's own text does.
#[test]
fn a_page_number_in_a_cell_footnote_follows_the_table_to_its_page() {
    let (mut d, sid, _) = doc_with("", Rect::new(36.0, 36.0, 156.0, 46.0), ParaAttrs::default());
    let mut table = designcraft_doc::Table::new(1, 1, 1, 0, 0, 100.0);
    table.cells[0] = designcraft_doc::Cell::with_text("x", ParaFormat::default());
    table.cells[0].text.insert_note(1, &story::PAGE_NUMBER.to_string(), ParaFormat::default());
    d.story_mut(sid).unwrap().insert_table(0, table);
    let mut specs = frame_specs(&d, sid);
    specs[0].page_name = Some("9".into());
    let mut next = specs[0].clone();
    next.id = ItemId(1 << 40);
    next.area = Rect::new(36.0, 36.0, 156.0, 756.0);
    next.page_name = Some("10".into());
    specs.push(next);
    let cs = compose(&d, d.story(sid).unwrap(), &specs, &ComposeOptions::default());
    let cell = cs.frames[1].tables.first().and_then(|t| t.cells.first()).expect("the table moves on to page 10");
    let note = cell.text.frames.iter().flat_map(|f| &f.notes).next().expect("the cell's footnote is set");
    let shown: String =
        note.text.frames.iter().flat_map(|f| &f.lines).flat_map(|l| &l.glyphs).filter(|g| g.visible).map(|g| g.rendered_char).collect();
    // The footnote's number, then the page.
    assert_eq!(shown, format!("{}10", note.label), "{shown}");
}

/// A paragraph that runs on from a frame on page 9 into one on page 10: each page number shows
/// the page of the frame its line is set in, and takes the width of that number. Shaping took the
/// frame at the paragraph's start for all of them, so page 10 showed 9s (#2886).
#[test]
fn page_numbers_in_a_paragraph_follow_the_frame_each_line_is_set_in() {
    let marker = story::PAGE_NUMBER.to_string();
    let body = vec![marker.as_str(); 300].join(" ");
    let text = format!("Opening.\n{body}\nClosing.");
    let (d, sid, _) = doc_with(&text, Rect::new(36.0, 36.0, 156.0, 216.0), ParaAttrs::default());
    let mut specs = frame_specs(&d, sid);
    specs[0].page_name = Some("9".into());
    let mut next = specs[0].clone();
    next.id = ItemId(1 << 40);
    next.area = Rect::new(36.0, 36.0, 156.0, 756.0);
    next.page_name = Some("10".into());
    specs.push(next);
    let cs = compose(&d, d.story(sid).unwrap(), &specs, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let para = text.find('\n').unwrap() + 1;
    let para_end = para + body.len();
    let shown = |fi: usize| -> Vec<String> {
        let mut by_marker: std::collections::BTreeMap<usize, String> = Default::default();
        for g in cs.frames[fi].lines.iter().flat_map(|l| &l.glyphs).filter(|g| g.visible && (para..para_end).contains(&g.byte)) {
            if text[g.byte..].starts_with(story::PAGE_NUMBER) {
                by_marker.entry(g.byte).or_default().push(g.rendered_char);
            }
        }
        by_marker.into_values().collect()
    };
    let (first, second) = (shown(0), shown(1));
    assert!(!first.is_empty() && !second.is_empty(), "the paragraph crosses the frames: {} {}", first.len(), second.len());
    assert!(first.iter().all(|s| s == "9"), "{first:?}");
    assert!(second.iter().all(|s| s == "10"), "{second:?}");
    // The lines were broken for the wider numbers: none runs past the column.
    for l in &cs.frames[1].lines {
        assert!(l.end_x <= 156.0 + 0.01, "{} past the column", l.end_x);
    }
    // Every marker is set once.
    assert_eq!(first.len() + second.len(), 300);
}

/// A paragraph that starts with a page number drop cap and whose first line goes on to the frame
/// on page 10: the drop cap shows 10. Its glyphs are kept apart from the first line's, so the
/// check for numbers shaped for another page missed it and it showed 9.
#[test]
fn a_page_number_drop_cap_follows_the_frame_its_line_is_set_in() {
    let text = format!("Opening.\n{}ne two three four five six.", story::PAGE_NUMBER);
    let (mut d, sid, _) = doc_with(&text, Rect::new(36.0, 36.0, 156.0, 56.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().paras[1].para = drop_cap(2, 1);
    let mut specs = frame_specs(&d, sid);
    specs[0].page_name = Some("9".into());
    let mut next = specs[0].clone();
    next.id = ItemId(1 << 40);
    next.area = Rect::new(36.0, 36.0, 156.0, 756.0);
    next.page_name = Some("10".into());
    specs.push(next);
    let cs = compose(&d, d.story(sid).unwrap(), &specs, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let para = text.find('\n').unwrap() + 1;
    assert!(cs.frames[0].lines.iter().all(|l| l.range.end <= para), "the paragraph starts in the second frame");
    let first = cs.frames[1].lines.first().unwrap();
    assert!(first.drop_cap.is_some());
    let shown: String = first.glyphs.iter().filter(|g| g.visible && g.byte == para).map(|g| g.rendered_char).collect();
    assert_eq!(shown, "10");
}

// ---------- ragged overrun allowance (issue #3034) ----------

/// The narrowest frame width that keeps `text` on one line, halved 40 times (lo breaks, hi fits).
fn narrowest_one_line_width(text: &str, para: ParaAttrs) -> f64 {
    let fits_one_line = |w: f64| tracked_lines(text, w, para.clone(), 0.0).len() == 1;
    let natural = tracked_lines(text, 1e5, para.clone(), 0.0)[0].glyphs.iter().map(|g| g.adv).sum::<f64>();
    let (mut lo, mut hi) = (0.0, natural);
    assert!(fits_one_line(hi), "the natural width must fit on one line");
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if fits_one_line(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

fn line_texts(cs: &ComposedStory) -> Vec<String> {
    all_lines(cs).into_iter().map(|l| l.glyphs.iter().filter(|g| g.visible).map(|g| g.rendered_char).collect::<String>()).collect()
}

fn ragged_para(composer: Composer) -> ParaAttrs {
    ParaAttrs { composer: Some(composer), align: Some(Align::Left), hyphenate: Some(false), ..Default::default() }
}

/// The paragraph composer tolerates the overrun on every ragged line, so a one-line paragraph
/// fits at the issue's reference width: 1% of the trailing word together with the space before
/// it, plus 1% of one more word space for each further word space in the line.
#[test]
fn the_paragraph_composer_tolerates_the_overrun_on_a_one_line_paragraph() {
    let text = "nu nu nun";
    let one = &tracked_lines(text, 1e5, ParaAttrs::default(), 0.0)[0];
    let space = one.glyphs.iter().find(|g| g.rendered_char == ' ').unwrap().adv;
    let last_space = one.glyphs.iter().rposition(|g| g.rendered_char == ' ').unwrap();
    let trailing_word: f64 = one.glyphs[last_space + 1..].iter().map(|g| g.adv).sum();
    let spaces_in_line = one.glyphs.iter().filter(|g| g.rendered_char == ' ').count();
    // The trailing word, plus one word space per word space in the line.
    let allowance = 0.01 * (trailing_word + space * spaces_in_line as f64);
    let natural = one.end_x - one.x0;
    let minimal = narrowest_one_line_width(text, ragged_para(Composer::Paragraph));
    assert!(
        (minimal - (natural - allowance)).abs() < 0.02,
        "paragraph composer needs {minimal}; the allowance fits about {} (natural {natural}, trailing {trailing_word}, space {space})",
        natural - allowance
    );
}

/// A non-final line of a multi-line ragged story breaks with the allowance too: `aa bb` overruns
/// the measure by half its allowance and must stay whole instead of breaking after `aa`.
#[test]
fn the_paragraph_composer_tolerates_the_overrun_on_a_non_final_line() {
    let text = "aa bb c";
    let one = &tracked_lines(text, 1e5, ParaAttrs::default(), 0.0)[0];
    let adv = |from: char| one.glyphs.iter().find(|g| g.rendered_char == from).unwrap().adv;
    let (a, b, space) = (adv('a'), adv('b'), adv(' '));
    let first_line = 2.0 * a + space + 2.0 * b;
    // `aa bb` has two word spaces: the allowance grows per word space.
    let allowance = 0.01 * (2.0 * b + 2.0 * space);
    let width = first_line + 0.5 * allowance;
    let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, width, 4000.0), ragged_para(Composer::Paragraph));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let texts = line_texts(&cs);
    assert_eq!(texts, vec!["aa bb".to_string(), "c".to_string()], "at width {width}");
}

/// The greedy push-out (追い出し優先) break yields to the overrun allowance: a line overrunning
/// its measure by less than the allowance keeps its last glyph instead of breaking at the last
/// natural opportunity. CJK text breaks between characters, so the trailing unit is the last
/// character, not the whole run back to the space.
#[test]
fn the_cjk_push_out_break_respects_the_overrun_allowance() {
    let text = "甲乙 甲乙丙";
    let para = ParaAttrs { composer: Some(Composer::SingleLine), kinsoku_type: Some("KinsokuPushOutFirst".into()), ..Default::default() };
    let one = &tracked_lines(text, 1e5, ParaAttrs::default(), 0.0)[0];
    let natural = one.end_x - one.x0;
    let trailing: f64 = one.glyphs.last().unwrap().adv;
    let overrun = 0.5 * 0.01 * trailing;
    let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, natural - overrun, 4000.0), para);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let texts = line_texts(&cs);
    assert_eq!(texts.len(), 1, "overrun {overrun} within the allowance {}: {texts:?}", 0.01 * trailing);
}

/// A right-indent tab (no literal tab) reaches the paragraph composer, and its line keeps the
/// fixed epsilon: the tab's breaking advance differs from where it is finally placed.
#[test]
fn a_right_indent_tab_paragraph_gets_no_overrun_allowance() {
    let text = "aa\u{E006}bb ccdddd";
    let one = &tracked_lines(text, 1e5, ParaAttrs::default(), 0.0)[0];
    // The tab is placed at line layout; its breaking width is zero, so the breaking width of the
    // whole line is the sum of the other advances.
    let natural: f64 = one.glyphs.iter().filter(|g| g.rendered_char != '\u{E006}').map(|g| g.adv).sum();
    let space = one.glyphs.iter().find(|g| g.rendered_char == ' ').unwrap().adv;
    let last_space = one.glyphs.iter().rposition(|g| g.rendered_char == ' ').unwrap();
    let trailing: f64 = one.glyphs[last_space..].iter().map(|g| g.adv).sum();
    // Overrun by half the allowance the paragraph would get without the tab.
    let width = natural - 0.5 * 0.01 * trailing;
    assert!(width > natural - 0.01 * (space + trailing), "the case must be inside the would-be allowance");
    let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, width, 4000.0), ragged_para(Composer::Paragraph));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let texts = line_texts(&cs);
    assert_eq!(texts.len(), 2, "at width {width}: {texts:?}");
}

/// Hanging spaces at the paragraph end take no room on the line, so the allowance ignores them:
/// a paragraph with trailing spaces fits at the same width as without them.
#[test]
fn trailing_spaces_do_not_change_the_overrun_allowance() {
    let bare = "nu nu nun";
    let spaced = "nu nu nun  ";
    let one = &tracked_lines(bare, 1e5, ParaAttrs::default(), 0.0)[0];
    let natural = one.end_x - one.x0;
    assert_eq!(
        tracked_lines(spaced, 1e5, ParaAttrs::default(), 0.0)[0].end_x - tracked_lines(spaced, 1e5, ParaAttrs::default(), 0.0)[0].x0,
        natural,
        "hanging spaces add no width"
    );
    let minimal = narrowest_one_line_width(spaced, ragged_para(Composer::Paragraph));
    let minimal_bare = narrowest_one_line_width(bare, ragged_para(Composer::Paragraph));
    assert!((minimal - minimal_bare).abs() < 0.02, "with trailing spaces the allowance is {minimal}, without {minimal_bare} (natural {natural})");
}

/// The allowance span stays on the current line: the single word after a forced break gets no
/// allowance from an earlier line's space, so it splits at its hyphen instead of overrunning.
#[test]
fn the_overrun_allowance_does_not_cross_a_forced_break() {
    let text = "aa bbbbb\u{2028}cccc-cccccc";
    let lines = tracked_lines(text, 1e5, ParaAttrs::default(), 0.0);
    assert_eq!(lines.len(), 2, "the unbroken story has two lines");
    let first_line: f64 = lines[0].glyphs.iter().map(|g| g.adv).sum();
    let last_word: f64 = lines[1].glyphs.iter().map(|g| g.adv).sum();
    // The last word alone overruns the measure by 0.1pt; the first line fits.
    let width = last_word - 0.1;
    assert!(first_line < width, "the first line must fit at {width}");
    let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, width, 4000.0), ragged_para(Composer::Paragraph));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let texts = line_texts(&cs);
    assert_eq!(texts, vec!["aa bbbbb".to_string(), "cccc-".to_string(), "cccccc".to_string()], "at width {width}");
}

/// A CJK run after a Latin space is not one word: every CJK character is its own breakable unit,
/// so the ragged allowance is 1% of the last character, not 1% of the whole run. A line must not
/// carry that character several points past the frame edge.
fn cjk_after_a_latin_space_keeps_the_allowance_to_the_last_character(composer: Composer) {
    let text = "ab 甲乙丙丁戊己庚辛壬癸子丑寅卯辰巳午未申酉"; // "ab " + 20 CJK characters
    let one = &tracked_lines(text, 1e5, ParaAttrs::default(), 0.0)[0];
    let natural = one.end_x - one.x0;
    let space = one.glyphs.iter().find(|g| g.rendered_char == ' ').unwrap().adv;
    let run: f64 = one.glyphs.iter().skip_while(|g| g.rendered_char != ' ').skip(1).map(|g| g.adv).sum();
    let last = one.glyphs.last().unwrap().adv;
    // A 1 pt overrun is well inside 1% of the run (about 2.4 pt) but far outside 1% of the last
    // character (about 0.12 pt).
    let overrun = (0.01 * run).min(1.0);
    assert!(overrun > 0.01 * (last + space) + 0.1, "overrun {overrun} must exceed the trailing character's allowance");
    let width = natural - overrun;
    let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, width, 4000.0), ragged_para(composer));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    let what = format!("{composer:?}");
    assert!(lines.len() > 1, "{what}: the whole CJK run overran its frame by {overrun} on one line");
    for l in &lines {
        let allowance = 0.01 * (last + space) + 0.02;
        assert!(l.end_x <= l.x1 + allowance, "{what}: a line ends {} past its frame, allowance {allowance}", l.end_x - l.x1);
    }
}

#[test]
fn the_single_line_composer_measures_the_allowance_from_the_last_cjk_character() {
    cjk_after_a_latin_space_keeps_the_allowance_to_the_last_character(Composer::SingleLine);
}

#[test]
fn the_paragraph_composer_measures_the_allowance_from_the_last_cjk_character() {
    cjk_after_a_latin_space_keeps_the_allowance_to_the_last_character(Composer::Paragraph);
}

/// Building the cross-reference index's running-header index on a cold cache terminates when a
/// heading source has a wrap neighbour whose story also threads an anchored frame hosted in a
/// running-header story.
#[test]
fn xref_index_running_header_build_breaks_anchored_wrap_neighbour_cycle() {
    let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..Default::default() });
    let lid = d.default_layer();
    let rh_idx = d.text_variables.iter().position(|v| v.name == "Running Header").unwrap();
    let rh_char = designcraft_doc::vars::var_char(rh_idx).unwrap();
    // Heading source S (style matches the default Running Header variable).
    let (_, s_sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 300.0, 100.0), lid, "Chapter One", ParaFormat::default()).unwrap();
    // Running-header host H holding an anchor (so XrefIndex builds its running-header index).
    let (_, h_sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 140.0, 300.0, 240.0), lid, &format!("{rh_char} Target"), ParaFormat::default()).unwrap();
    let anchor_pos = d.story(h_sid).unwrap().len();
    let anchor_id = d.story_mut(h_sid).unwrap().insert_anchor(anchor_pos, "Target");
    // Wrap neighbour T on S's spread, with a wrapping anchored object and an anchored frame in H.
    let (_, t_sid) = d
        .add_text_frame(
            SpreadRef::Doc(0),
            Rect::new(320.0, 36.0, 500.0, 140.0),
            lid,
            "Wrap neighbour",
            ParaFormat { style: "Body".into(), ..Default::default() },
        )
        .unwrap();
    anchor_box(&mut d, t_sid, 0, 0.0, 0.0, false, WrapMode::BoundingBox);
    let t_anchored_id = ItemId(d.alloc());
    let mut t_anchored = designcraft_doc::Item::new(
        t_anchored_id,
        lid,
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 80.0, 30.0)),
    );
    t_anchored.content = Content::Text(designcraft_doc::TextFrame { story: t_sid, options: Default::default() });
    d.story_mut(t_sid).unwrap().frames.push(t_anchored_id);
    d.story_mut(h_sid).unwrap().insert_object(0, designcraft_doc::AnchoredObject::new(t_anchored, Default::default()));

    assert!(d.check().is_ok());
    assert!(crate::wrap::neighbours(&d, s_sid).contains(&t_sid));
    assert!(d.story(t_sid).unwrap().frames.iter().any(|f| d.find(*f).is_none()));
    assert!(d.story(s_sid).unwrap().frames.iter().all(|f| d.find(*f).is_some()));
    assert!(!crate::vars::has_running(&d, d.story(s_sid).unwrap()));
    assert!(crate::vars::has_running(&d, d.story(h_sid).unwrap()));

    let idx = Cache::new().xref_index(&d);
    assert_eq!(idx.page_index(anchor_id), Some(0));
}

/// Composing a running header on a cold cache terminates when a heading source is wrapped by a
/// story anchored in the story that holds the running header: the index being built must not ask
/// for itself again, and the header still shows the heading.
#[test]
fn running_header_build_breaks_anchored_wrap_neighbour_cycle() {
    let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, ..Default::default() });
    let lid = d.default_layer();
    let rh_idx = d.text_variables.iter().position(|v| v.name == "Running Header").unwrap();
    let rh_char = designcraft_doc::vars::var_char(rh_idx).unwrap();
    // Heading source S (its style is the one the default Running Header variable reads).
    let (_, s_sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 300.0, 100.0), lid, "Chapter One", ParaFormat::default()).unwrap();
    // Running-header story H.
    let (_, h_sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 140.0, 300.0, 240.0), lid, &format!("{rh_char} Target"), ParaFormat::default()).unwrap();
    // S's wrap neighbour T, whose own frame is anchored in H: composing T needs H's composition,
    // which needs the running-header index that is being built.
    let (_, t_sid) = d
        .add_text_frame(
            SpreadRef::Doc(0),
            Rect::new(320.0, 36.0, 500.0, 140.0),
            lid,
            "Wrap neighbour",
            ParaFormat { style: "Body".into(), ..Default::default() },
        )
        .unwrap();
    anchor_box(&mut d, t_sid, 0, 0.0, 0.0, false, WrapMode::BoundingBox);
    let t_anchored_id = ItemId(d.alloc());
    let mut t_anchored = designcraft_doc::Item::new(
        t_anchored_id,
        lid,
        designcraft_doc::Shape::Rectangle,
        designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 80.0, 30.0)),
    );
    t_anchored.content = Content::Text(designcraft_doc::TextFrame { story: t_sid, options: Default::default() });
    d.story_mut(t_sid).unwrap().frames.push(t_anchored_id);
    d.story_mut(h_sid).unwrap().insert_object(0, designcraft_doc::AnchoredObject::new(t_anchored, Default::default()));

    assert!(d.check().is_ok());
    assert!(crate::wrap::neighbours(&d, s_sid).contains(&t_sid));
    assert!(d.story(t_sid).unwrap().frames.iter().any(|f| d.find(*f).is_none()));
    assert!(crate::vars::has_running(&d, d.story(h_sid).unwrap()));

    let cache = Cache::new();
    let composed = cache.get(&d, h_sid, None);
    assert!(!composed.frames.is_empty());
    let running = cache.running_index(&d);
    assert_eq!(running.value(designcraft_doc::story::BASIC_PARAGRAPH, false, designcraft_doc::vars::Use::FirstOnPage, 0), "Chapter One");
    // The composition made with the finished index is the cached one.
    assert!(cache.composed_for(&d, h_sid).is_some());
}

/// A bulleted paragraph whose whole text is a drop cap composes a line holding only the list
/// label (the cap is placed beside it): that line keeps the paragraph's leading instead of
/// landing on the preceding line's baseline.
#[test]
fn a_label_only_line_keeps_the_paragraph_leading() {
    let text = "one\nD";
    let para =
        ParaAttrs { list_type: Some(designcraft_doc::ListType::Bullets), drop_cap_lines: Some(2), drop_cap_chars: Some(1), ..Default::default() };
    let (d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 400.0), para);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert_eq!(lines.len(), 2, "{} lines", lines.len());
    let gap = lines[1].baseline - lines[0].baseline;
    assert!((gap - 14.4).abs() < 1e-6, "the label line sits {gap} below the previous line, not a paragraph leading 14.4");
}

/// A line whose last glyph carries a mojikumi line-end gap (a negative hang) still composes: the
/// fill glues carry the end elasticity their penalties have, so the paragraph composer keeps a
/// node that needs that shrink instead of dropping it one break too early. Justified, no other
/// line can stretch to the measure, so the shrink-fit line is the only fitting one.
#[test]
fn a_line_end_gap_does_not_lose_the_fitting_line() {
    use designcraft_doc::Composer;
    use designcraft_doc::cjk::{MojikumiAki, MojikumiTable};
    // Every ideograph takes a half-em gap at a line end, shrinkable back to zero: a negative
    // hang of 5 pt at 10 pt (SimpChineseDefault pairs ideographs with no internal gap).
    let doc = |text: &str, width: f64| {
        let (mut d, sid, _) = doc_with(
            text,
            Rect::new(0.0, 0.0, width, 4000.0),
            ParaAttrs { composer: Some(Composer::Paragraph), align: Some(Align::LeftJustified), hyphenate: Some(false), ..Default::default() },
        );
        Arc::make_mut(&mut d.styles).mojikumi_tables.push(MojikumiTable {
            name: "EndGap".into(),
            based_on: "SimpChineseDefault".into(),
            overrides: vec![MojikumiAki {
                target_class: 12,
                side_class: 22,
                after: true,
                minimum: 0.0,
                desired: 0.5,
                maximum: 1.0,
                ..Default::default()
            }],
        });
        d.story_mut(sid).unwrap().paras[0].para.mojikumi = Some("MojikumiTable/EndGap".into());
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.size = Some(10.0));
        (d, sid)
    };
    for text in ["甲乙 甲乙", "甲乙甲乙 甲乙甲乙"] {
        // The natural width of the set line, with its line-end gap; the breaker measures the
        // line 2 pt wider than the frame after that gap (which can shrink by 5 pt).
        let (d, sid) = doc(text, 1e5);
        let one = all_lines(&compose_story(&d, sid, &ComposeOptions::default()))[0].clone();
        let natural = one.end_x - one.x0;
        let width = natural - 2.0;
        let (d, sid) = doc(text, width);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let texts: Vec<String> = all_lines(&cs).iter().map(|l| l.glyphs.iter().filter(|g| g.visible).map(|g| g.rendered_char).collect()).collect();
        assert_eq!(texts.len(), 1, "{text} at width {width}: {:?}", texts);
    }
}

/// The paragraph-end fill and forced break hang the last glyph the line shows: spaces hanging at
/// the paragraph end are skipped, so a final period gets the hang, not the space after it.
#[test]
fn paragraph_end_hangs_the_last_visible_glyph() {
    use designcraft_doc::Composer;
    for composer in [Composer::Paragraph, Composer::SingleLine] {
        for text in ["nu nu nu. ", "nu nu nu.  "] {
            let on = ParaAttrs { optical_margin: Some(true), hyphenate: Some(false), composer: Some(composer), ..Default::default() };
            let off = ParaAttrs { hyphenate: Some(false), composer: Some(composer), ..Default::default() };
            let w_on = one_line_width(text, &on);
            let w_off = one_line_width(text, &off);
            assert!(w_on < w_off - 0.01, "{text} {composer:?}: with the trailing space optical margin still needs {w_on}, off needs {w_off}");
        }
    }
}

/// A font with small caps of its own keeps them (Source Sans 3 has `smcp`), and one without gets
/// them drawn: the lowercase letters are set as capitals at 70%, while a capital already in the run
/// keeps its size. That is the case the report hit, where All Caps worked and Small Caps did nothing.
#[test]
fn small_caps_come_from_the_font_or_are_drawn_when_it_has_none() {
    use designcraft_doc::Capitalization;
    let text = "ab A";

    let composed = |family: &str, caps: Capitalization| {
        let (mut d, sid, _) = doc_with(text, Rect::new(72.0, 36.0, 372.0, 136.0), ParaAttrs::default());
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
            f.over.font_family = Some(family.into());
            f.over.size = Some(20.0);
            f.over.capitalization = Some(caps);
        });
        let cs = compose_story(&d, sid, &Default::default());
        cs.frames[0].lines[0].glyphs.iter().map(|g| (g.byte, g.gid, g.adv, g.sx, g.rendered_char)).collect::<Vec<_>>()
    };

    // Inter ships without `smcp`; Source Sans 3 has it.
    let plain = composed("Inter", Capitalization::Normal);
    let small = composed("Inter", Capitalization::SmallCaps);
    let at = |gs: &[(usize, u32, f64, f64, char)], byte: usize| gs.iter().find(|g| g.0 == byte).cloned().unwrap();
    let (_, a_plain, _adv_plain, _, _) = at(&plain, 0);
    let (_, cap_plain, adv_cap, _, _) = at(&plain, 3);
    let (_, small_a, adv_a, sx_a, ch_a) = at(&small, 0);
    let (_, small_cap, adv_upper, sx_cap, _) = at(&small, 3);
    assert_eq!(ch_a, 'a', "the run still reads a");
    assert_eq!(small_a, cap_plain, "the a is drawn with the glyph of an A");
    assert_eq!(small_a, small_cap, "the same glyph the run's own A uses");
    assert!((adv_a / adv_cap - 0.7).abs() < 1e-6, "the small a takes 70%: {} / {}", adv_a, adv_cap);
    assert!((adv_upper - adv_cap).abs() < 1e-9, "the capital keeps its advance: {} vs {}", adv_upper, adv_cap);
    assert!((sx_a / sx_cap - 0.7).abs() < 1e-6, "and its drawing is scaled by the same 0.7");
    assert_ne!(a_plain, cap_plain, "in the plain run the two letters differ");

    // With Source Sans 3 the font sets them: its `smcp` gives a small-capital glyph of its own,
    // not the uppercased A we would draw.
    let named = composed("Source Sans 3", Capitalization::SmallCaps);
    let (_, a_named, _, _, _) = at(&named, 0);
    assert_ne!(a_named, cap_plain, "the a takes the font's small capital, not an uppercased A");
    assert_ne!(a_named, a_plain, "and it is not the plain a either");
}

/// In right-to-left text a cluster can start with a mark that has no advance: the highlight must
/// still cover its base, or the selected letters are drawn inverted on the bare page.
#[test]
fn the_highlight_covers_every_glyph_of_a_right_to_left_cluster() {
    use designcraft_fonts::testing::font_mapping;
    const FAMILY: &str = "DC Test Selected Arabic";
    static ADDED: std::sync::Once = std::sync::Once::new();
    ADDED.call_once(|| {
        let glyphs = [('\u{0628}', 'a'), ('\u{064e}', 'b'), ('\u{0644}', 'c'), (' ', ' '), ('x', 'x'), ('y', 'y')];
        designcraft_fonts::FontDb::global().add_font(font_mapping(FAMILY, &glyphs).unwrap());
    });
    let text = "\u{0628}\u{064e}\u{0644}\u{064e} \u{0628}\u{064e}\u{0644}\u{064e}";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 600.0, 400.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(FAMILY.into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = all_lines(&cs)[0];
    assert!(line.glyphs.iter().any(|g| g.rtl), "exercise right-to-left text");
    assert!(line.glyphs.iter().any(|g| g.len == 0 && g.byte < text.len() && g.adv > 0.0), "a cluster's later glyph has its own width");
    let quads = highlight_quads(line, 0, text.len(), false);
    assert_eq!(quads.len(), 1, "one line of one direction is one band: {quads:?}");
    for g in line.glyphs.iter().filter(|g| g.byte < text.len() && g.adv > 0.0) {
        let covered = quads.iter().any(|q| {
            let (x0, x1) = (q[0].x.min(q[1].x), q[0].x.max(q[1].x));
            x0 <= g.x + 1e-6 && g.x + g.adv <= x1 + 1e-6
        });
        assert!(covered, "glyph at byte {} ({:.2}+{:.2}) outside {quads:?}", g.byte, g.x, g.adv);
    }
    // A selection across a change of direction lands in two places, and not on what lies between.
    let text = "xy \u{0628}\u{0644}\u{0628} yx";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 600.0, 400.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(FAMILY.into()));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let line = all_lines(&cs)[0];
    let first_arabic_end = "xy \u{0628}".len();
    let quads = highlight_quads(line, 1, first_arabic_end, false);
    assert_eq!(quads.len(), 2, "{quads:?}");
    let last = line.glyphs.iter().find(|g| g.byte == "xy \u{0628}\u{0644}".len()).unwrap();
    let middle = last.x + last.adv / 2.0;
    assert!(quads.iter().all(|q| middle < q[0].x.min(q[1].x) || middle > q[0].x.max(q[1].x)), "an unselected letter stays out");
}

/// A story numbering list `list` (continuing across stories; Upper Roman, no tab after the
/// number) in a frame at `r` on `page`.
fn listed_story(d: &mut Document, page: usize, r: Rect, text: &str, list: &str) -> StoryId {
    if !d.settings.lists.iter().any(|l| l.name == list) {
        d.settings.lists.push(designcraft_doc::NumberedList { name: list.into(), continue_across_stories: true });
    }
    let lid = d.default_layer();
    let para = ParaAttrs { list_name: Some(list.into()), ..numbered(designcraft_doc::NumberStyle::UpperRoman, "^#. ") };
    d.add_text_frame(SpreadRef::Doc(page), r, lid, text, ParaFormat { para, ..Default::default() }).unwrap().1
}

#[test]
fn a_list_a_story_does_not_number_leaves_its_composition_cached() {
    let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, ..Default::default() });
    let r = Rect::new(36.0, 36.0, 300.0, 300.0);
    let other = listed_story(&mut d, 0, r, "a", "Other");
    let steps = listed_story(&mut d, 0, Rect::new(36.0, 320.0, 300.0, 500.0), "b", "Steps");
    let later = listed_story(&mut d, 1, r, "x\ny", "Steps");
    let cache = Cache::new();
    let before = cache.get(&d, later, None);
    assert_eq!(list_labels(&before, LABEL_CHARS), ["II. ", "III. "]);
    // An earlier story numbers more of a list `later` doesn't use: nothing to compose again.
    let st = d.story_mut(other).unwrap();
    let end = st.len();
    st.insert(end, "\nmore");
    assert!(Arc::ptr_eq(&before, &cache.get(&d, later, None)), "another list's numbering recomposed the story");
    // More of its own list: composed again, with the new numbers.
    let st = d.story_mut(steps).unwrap();
    let end = st.len();
    st.insert(end, "\nmore");
    let after = cache.get(&d, later, None);
    assert!(!Arc::ptr_eq(&before, &after));
    assert_eq!(list_labels(&after, LABEL_CHARS), ["III. ", "IV. "]);
}

#[test]
fn a_neighbours_numbering_moves_the_text_its_objects_wrap() {
    // Regression: a story wrapped by a neighbour's anchored object kept its cached lines when
    // only the neighbour's numbering changed (a list continuing from an earlier page), though
    // the longer number pushed the object's anchor onto the next line.
    let long = [LOREM; 3].join(" ");
    let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, ..Default::default() });
    let first = listed_story(&mut d, 0, Rect::new(36.0, 36.0, 300.0, 300.0), "a", "Steps");
    // A frame just wide enough for "II. Anchor", not for "XXXVIII. Anchor".
    let a = listed_story(&mut d, 1, Rect::new(0.0, 0.0, 80.0, 400.0), "Anchor", "Steps");
    let fa = d.story(a).unwrap().frames[0];
    let lid = d.default_layer();
    let (_, b) = d.add_text_frame(SpreadRef::Doc(1), Rect::new(320.0, 0.0, 620.0, 400.0), lid, &long, ParaFormat::default()).unwrap();
    let left = all_lines(&compose_story(&d, b, &ComposeOptions::default()))[0].x0;
    let area = d.item(fa).unwrap().text_area();
    let end = d.story(a).unwrap().len();
    anchor_box(&mut d, a, end, left - area.x0, 20.0, true, WrapMode::BoundingBox);
    let cache = Cache::new();
    let before = line_layout(&cache.get(&d, b, None));
    assert_eq!(before, line_layout(&compose_story(&d, b, &ComposeOptions::default())));
    // 36 more numbers on the first page: the neighbour's paragraph becomes XXXVIII.
    let st = d.story_mut(first).unwrap();
    let end = st.len();
    st.insert(end, &"\nmore".repeat(36));
    let fresh = line_layout(&compose_story(&d, b, &ComposeOptions::default()));
    assert_ne!(fresh, before, "the longer number moves the object");
    assert_eq!(line_layout(&cache.get(&d, b, None)), fresh);
}

#[test]
fn a_neighbours_file_name_variable_moves_the_text_its_objects_wrap() {
    // Regression: a variable-free story wrapped by a neighbour's anchored object kept its cached
    // lines when the document title changed, though a longer File Name pushed the object's anchor
    // onto the next line.
    let long = [LOREM; 3].join(" ");
    let mut d = Document::new(&NewDocument { pages: 1, facing_pages: false, title: "A".into(), ..Default::default() });
    let lid = d.default_layer();
    let var = designcraft_doc::vars::var_char(d.variable("File Name").unwrap()).unwrap();
    let (fa, a) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 80.0, 400.0), lid, &format!("{var} Anchor"), ParaFormat::default()).unwrap();
    let (_, b) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(320.0, 0.0, 620.0, 400.0), lid, &long, ParaFormat::default()).unwrap();
    let left = all_lines(&compose_story(&d, b, &ComposeOptions::default()))[0].x0;
    let area = d.item(fa).unwrap().text_area();
    let end = d.story(a).unwrap().len();
    anchor_box(&mut d, a, end, left - area.x0, 20.0, true, WrapMode::BoundingBox);
    let cache = Cache::new();
    let before = line_layout(&cache.get(&d, b, None));
    assert_eq!(before, line_layout(&compose_story(&d, b, &ComposeOptions::default())));
    d.title = "A Much Longer Document File Name".into();
    let fresh = line_layout(&compose_story(&d, b, &ComposeOptions::default()));
    assert_ne!(fresh, before, "the longer file name moves the wrapping object");
    assert_eq!(line_layout(&cache.get(&d, b, None)), fresh);
}

#[test]
fn cached_cell_and_footnote_file_name_variables_update_on_rename() {
    // Regression: a story whose only File Name variable sits in a table cell or footnote kept its
    // cached composition after a title change because `has_vars` inspected only outer `story.text`.
    let glyphs = |cs: &ComposedStory| -> usize {
        cs.frames.iter().flat_map(|f| f.lines.iter()).map(|l| l.glyphs.iter().filter(|g| g.visible && g.adv > 0.0).count()).sum()
    };

    // Table cell only.
    let (mut d, sid, _) = table_doc(Rect::new(0.0, 0.0, 400.0, 400.0), designcraft_doc::Table::new(77, 1, 1, 0, 0, 300.0));
    d.title = "Short".into();
    let var = designcraft_doc::vars::var_char(d.variable("File Name").unwrap()).unwrap().to_string();
    Arc::make_mut(d.story_mut(sid).unwrap().tables.values_mut().next().unwrap()).cell_mut(0, 0).unwrap().text.insert(0, &var);
    let cache = Cache::new();
    let before = glyphs(&cache.get(&d, sid, None).frames[0].tables[0].cells[0].text);
    d.title = "CatalogEdition".into();
    let fresh = glyphs(&compose_story(&d, sid, &ComposeOptions::default()).frames[0].tables[0].cells[0].text);
    let after = glyphs(&cache.get(&d, sid, None).frames[0].tables[0].cells[0].text);
    assert!(fresh > before, "rename lengthens the cell text: {before} -> {fresh}");
    assert_eq!(after, fresh);

    // Footnote only.
    let (mut d, sid, _) = doc_with("Body text.", Rect::new(36.0, 36.0, 400.0, 400.0), ParaAttrs::default());
    d.title = "Short".into();
    let var = designcraft_doc::vars::var_char(d.variable("File Name").unwrap()).unwrap().to_string();
    d.story_mut(sid).unwrap().insert_note(4, &var, ParaFormat::default());
    let cache = Cache::new();
    let before = glyphs(&cache.get(&d, sid, None).frames[0].notes[0].text);
    d.title = "CatalogEdition".into();
    let fresh = glyphs(&compose_story(&d, sid, &ComposeOptions::default()).frames[0].notes[0].text);
    let after = glyphs(&cache.get(&d, sid, None).frames[0].notes[0].text);
    assert!(fresh > before, "rename lengthens the footnote text: {before} -> {fresh}");
    assert_eq!(after, fresh);
}

#[test]
fn a_variable_added_to_a_cached_cell_follows_renames() {
    // The cache remembers which variables a story shows. A variable typed into a cell of a story
    // it already composed without one must still make a rename recompose the story.
    let glyphs = |cs: &ComposedStory| -> usize {
        cs.frames.iter().flat_map(|f| f.lines.iter()).map(|l| l.glyphs.iter().filter(|g| g.visible && g.adv > 0.0).count()).sum()
    };
    let (mut d, sid, _) = table_doc(Rect::new(0.0, 0.0, 400.0, 400.0), designcraft_doc::Table::new(77, 1, 1, 0, 0, 300.0));
    d.title = "Short".into();
    let cache = Cache::new();
    cache.get(&d, sid, None);
    let var = designcraft_doc::vars::var_char(d.variable("File Name").unwrap()).unwrap().to_string();
    Arc::make_mut(d.story_mut(sid).unwrap().tables.values_mut().next().unwrap()).cell_mut(0, 0).unwrap().text.insert(0, &var);
    let before = glyphs(&cache.get(&d, sid, None).frames[0].tables[0].cells[0].text);
    d.title = "CatalogEdition".into();
    let fresh = glyphs(&compose_story(&d, sid, &ComposeOptions::default()).frames[0].tables[0].cells[0].text);
    assert!(fresh > before, "rename lengthens the cell text: {before} -> {fresh}");
    assert_eq!(glyphs(&cache.get(&d, sid, None).frames[0].tables[0].cells[0].text), fresh);
}

#[test]
fn many_stories_in_continuing_lists_compose_quickly() {
    // Regression: each story's cache lookup searched the whole item tree per story and per list
    // to order the stories by page, so a 677-story book took 69 s to compose and a second per
    // repaint.
    let pages = 20;
    let mut d = Document::new(&NewDocument { pages, facing_pages: false, ..Default::default() });
    let lid = d.default_layer();
    let names: Vec<String> = (0..8).map(|i| format!("List {i}")).collect();
    for name in &names {
        d.settings.lists.push(designcraft_doc::NumberedList { name: name.clone(), continue_across_stories: true });
    }
    let mut sids = Vec::new();
    for i in 0..400 {
        let para = ParaAttrs { list_name: Some(names[i % names.len()].clone()), ..numbered(designcraft_doc::NumberStyle::Arabic, "^#.^t") };
        let (x, y) = ((i / pages % 4) as f64 * 120.0, (i / pages / 4) as f64 * 120.0);
        let r = Rect::new(36.0 + x, 36.0 + y, 140.0 + x, 140.0 + y);
        sids.push(d.add_text_frame(SpreadRef::Doc(i % pages), r, lid, "a\nb", ParaFormat { para, ..Default::default() }).unwrap().1);
    }
    let cache = Cache::new();
    let t = std::time::Instant::now();
    // Compose everything, then look everything up again (what every repaint does).
    for _ in 0..2 {
        for &sid in &sids {
            cache.get(&d, sid, None);
        }
    }
    assert!(t.elapsed() < std::time::Duration::from_secs(5), "took {:?}", t.elapsed());
    // Story 392 (list 0) sits on page 12. List 0 is every 8th story, on pages 0, 8, 16, 4, 12 in
    // turn: 30 of them on earlier pages and 9 earlier on page 12 come first, two numbers each.
    let later = cache.get(&d, sids[392], None);
    assert_eq!(list_labels(&later, LABEL_CHARS), ["79.", "80."]);
    assert_eq!(list_labels(&cache.get(&d, sids[0], None), LABEL_CHARS), ["1.", "2."]);
}

#[test]
fn moving_a_frame_within_its_spread_renumbers_continuing_lists() {
    // Regression: the numbering starts were cached by spread address, which an in-place edit of an
    // unshared spread keeps, so moving a frame to the other page of its spread kept stale numbers.
    let mut d = Document::new(&NewDocument { pages: 3, facing_pages: true, ..Default::default() });
    let lid = d.default_layer();
    d.settings.lists.push(designcraft_doc::NumberedList { name: "Steps".into(), continue_across_stories: true });
    let para = ParaAttrs { list_name: Some("Steps".into()), ..numbered(designcraft_doc::NumberStyle::Arabic, "^#.") };
    let fmt = ParaFormat { para, ..Default::default() };
    let (left, right) = {
        let sp = &d.spreads[1];
        (sp.pages[0].x, sp.pages[1].x)
    };
    // `b` is made first (lower id) on the right page, `a` on the left page: a numbers first.
    let r = |x: f64| Rect::new(x + 36.0, 36.0, x + 200.0, 200.0);
    let (_, b) = d.add_text_frame(SpreadRef::Doc(1), r(right), lid, "b1\nb2", fmt.clone()).unwrap();
    let (fa, a) = d.add_text_frame(SpreadRef::Doc(1), r(left), lid, "a1\na2", fmt).unwrap();
    let cache = Cache::new();
    assert_eq!(list_labels(&cache.get(&d, a, None), LABEL_CHARS), ["1.", "2."]);
    assert_eq!(list_labels(&cache.get(&d, b, None), LABEL_CHARS), ["3.", "4."]);
    // Move `a` onto the right page in place: same page as `b`, so `b` (lower id) now numbers first.
    let loc = d.find(fa).unwrap();
    let it = d.item_mut_at(&loc).unwrap();
    it.xf = designcraft_geom::Affine::translate((right - left, 0.0)) * it.xf;
    assert_eq!(d.stories_in_page_order().iter().map(|s| s.id).collect::<Vec<_>>()[..2], [b, a]);
    assert_eq!(list_labels(&cache.get(&d, b, None), LABEL_CHARS), ["1.", "2."]);
    assert_eq!(list_labels(&cache.get(&d, a, None), LABEL_CHARS), ["3.", "4."]);
}

#[test]
fn editing_a_paragraph_style_rebuilds_the_numbering_starts() {
    // Regression: nothing but the cached starts held the styles, so an edit kept their address
    // (`Arc::make_mut` writes in place) and the starts from before it were returned.
    let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
    let lid = d.default_layer();
    d.settings.lists.push(designcraft_doc::NumberedList { name: "Steps".into(), continue_across_stories: true });
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 200.0, 200.0), lid, "a\nb", ParaFormat::default()).unwrap();
    let cache = Cache::new();
    assert_eq!(cache.number_starts(&d).lists_in(sid).count(), 0);
    let basic = d.styles_mut().para_mut(designcraft_doc::story::BASIC_PARAGRAPH).unwrap();
    basic.para = ParaAttrs { list_name: Some("Steps".into()), ..numbered(designcraft_doc::NumberStyle::Arabic, "^#.") };
    assert_eq!(cache.number_starts(&d).lists_in(sid).count(), 1);
}

/// Colouring combining marks (a GREP style on each haraka, say) only paints: every glyph keeps the
/// place it has in one style, with tracking, kashida justification and a mojikumi gap, while each
/// mark takes its own colour.
#[test]
fn coloured_marks_only_paint() {
    use designcraft_doc::cjk::{MojikumiAki, MojikumiTable};
    let layout = |d: &Document, sid: StoryId| {
        let cs = compose_story(d, sid, &ComposeOptions::default());
        let gs: Vec<_> = all_lines(&cs).iter().flat_map(|l| l.glyphs.iter()).map(|g| (g.gid, g.byte, g.len, g.x, g.y, g.adv)).collect();
        (cs, gs)
    };
    let close = |a: &[(u32, usize, usize, f64, f64, f64)], b: &[(u32, usize, usize, f64, f64, f64)], what: &str| {
        assert_eq!(a.len(), b.len(), "{what}: glyph count");
        for (x, y) in a.iter().zip(b) {
            assert_eq!((x.0, x.1, x.2), (y.0, y.1, y.2), "{what}");
            assert!((x.3 - y.3).abs() < 1e-6 && (x.4 - y.4).abs() < 1e-6 && (x.5 - y.5).abs() < 1e-6, "{what}: {x:?} moved to {y:?}");
        }
    };
    let colour_marks = |d: &mut Document, sid: StoryId, text: &str| {
        for (i, c) in text.char_indices().filter(|&(_, c)| matches!(c as u32, 0x0300..=0x036F | 0x064B..=0x0652)) {
            d.story_mut(sid).unwrap().format_chars(i..i + c.len_utf8(), |f| f.over.fill = Some("Cyan".into()));
        }
    };
    let rtl_justified =
        ParaAttrs { direction: Some(designcraft_doc::TextDirection::RightToLeft), align: Some(Align::FullyJustified), ..Default::default() };

    // Tracking: added once after each base-plus-marks unit, as in one style. The Latin text is set
    // in the bundled Source Sans 3 and always checked; the Arabic text needs a system font and is
    // skipped where there is none.
    for (text, bundled) in [("x\u{0301}z x\u{0301}z", true), ("بُسْمِ بِسْمِ", false)] {
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
        d.settings.glyph_fallback = true;
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
            f.over.tracking = Some(100.0);
            if bundled {
                f.over.font_family = Some("Source Sans 3".into());
            }
        });
        let (_, plain) = layout(&d, sid);
        if plain.iter().any(|g| g.0 == 0) {
            assert!(!bundled, "{text}: the bundled font draws every glyph: {plain:?}");
            continue;
        }
        colour_marks(&mut d, sid, text);
        let (cs, coloured) = layout(&d, sid);
        close(&plain, &coloured, "tracking");
        let marks = all_lines(&cs)
            .iter()
            .flat_map(|l| l.glyphs.iter())
            .filter(|g| g.face.glyph_is_mark(g.gid))
            .map(|g| cs.styles[g.style as usize].fill.clone())
            .collect::<Vec<_>>();
        assert!(!marks.is_empty() && marks.iter().all(|f| f == "Cyan"), "{text}: every mark takes its own colour: {marks:?}");
    }

    // Kashida: the line keeps its join sites between marked letters.
    let text = "بُسْمِ بُسْمِ";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 180.0, 100.0), rtl_justified);
    d.settings.glyph_fallback = true;
    let (_, plain) = layout(&d, sid);
    if !plain.iter().any(|g| g.0 == 0) {
        colour_marks(&mut d, sid, text);
        let (cs, coloured) = layout(&d, sid);
        close(&plain, &coloured, "kashida");
        let l = &cs.frames[0].lines[0];
        assert!(l.glyphs.iter().any(|g| g.len == 0 && g.gid == g.face.glyph_for('\u{0640}')), "kashidas still inserted");
    }

    // Mojikumi: the gap after a base with marks stays.
    let text = "A\u{0323}\u{0301}1";
    let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 200.0, 100.0), ParaAttrs::default());
    Arc::make_mut(&mut d.styles).mojikumi_tables.push(MojikumiTable {
        name: "Clusters".into(),
        based_on: "SimpChineseDefault".into(),
        overrides: vec![MojikumiAki {
            target_class: 18,
            side_class: 25,
            after: true,
            minimum: 1.0,
            desired: 1.0,
            maximum: 1.0,
            ..Default::default()
        }],
    });
    d.story_mut(sid).unwrap().paras[0].para.mojikumi = Some("MojikumiTable/Clusters".into());
    let (_, plain) = layout(&d, sid);
    colour_marks(&mut d, sid, text);
    let (_, coloured) = layout(&d, sid);
    close(&plain, &coloured, "mojikumi");

    // A style change elsewhere in the segment keeps each unit whole: a ligature with a mark after
    // it (manual kerning once per unit) and a Devanagari syllable with a spacing vowel sign
    // (tracking once per syllable).
    let colour =
        |d: &mut Document, sid: StoryId, r: std::ops::Range<usize>| d.story_mut(sid).unwrap().format_chars(r, |f| f.over.fill = Some("Cyan".into()));
    // The ligature text is set in the bundled Source Sans 3 and always checked; the Devanagari
    // text needs a system font and is skipped where there is none.
    for (text, tracking, kerning, bundled) in
        [("ff\u{0301} z", None, Some(designcraft_doc::Kerning::Manual(100.0)), true), ("\u{0915}\u{093E} \u{0915}\u{093E}", Some(100.0), None, false)]
    {
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
        d.settings.glyph_fallback = true;
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
            f.over.tracking = tracking;
            f.over.kerning = kerning;
            if bundled {
                f.over.font_family = Some("Source Sans 3".into());
            }
        });
        let (_, plain) = layout(&d, sid);
        if plain.iter().any(|g| g.0 == 0) {
            assert!(!bundled, "{text}: the bundled font draws every glyph: {plain:?}");
            continue;
        }
        let last_word = text.rfind(' ').unwrap_or(0) + 1;
        colour(&mut d, sid, last_word..text.len());
        let (_, coloured) = layout(&d, sid);
        close(&plain, &coloured, text);
    }

    // Marks typed against their canonical order (an acute above before a dot below): the shaper
    // reorders them and may merge their clusters; each mark still takes its own colour. Source
    // Sans 3 is bundled and draws both marks as glyphs of their own, so this always runs.
    let text = "x\u{0301}\u{0323}z";
    let (acute, dot) = (1..3, 3..5);
    let mark_fills = |at: std::ops::Range<usize>| {
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some("Source Sans 3".into()));
        colour(&mut d, sid, at);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let glyphs: Vec<_> = all_lines(&cs).iter().flat_map(|l| l.glyphs.iter()).collect();
        assert!(glyphs.iter().all(|g| g.gid != 0), "the fixture is set in Source Sans 3");
        let fill_of = |c: char| {
            let found: Vec<_> = glyphs.iter().filter(|g| g.gid == g.face.glyph_for(c)).collect();
            assert_eq!(found.len(), 1, "Source Sans 3 draws {c:?} as a glyph of its own");
            cs.styles[found[0].style as usize].fill.clone()
        };
        (fill_of('\u{0301}'), fill_of('\u{0323}'))
    };
    assert_eq!(mark_fills(acute), ("Cyan".to_string(), "[Black]".to_string()), "the acute alone takes the colour");
    assert_eq!(mark_fills(dot), ("[Black]".to_string(), "Cyan".to_string()), "the dot below alone takes the colour");

    // Two marks the shaper reorders over a capital, drawn with the face's substituted forms (an
    // accent above a capital): each one still takes its own colour.
    // Source Sans 3 substitutes these marks over a capital even without `case`; All Caps adds it.
    let text = "X\u{0315}\u{0301}z";
    for caps in [None, Some(designcraft_doc::Capitalization::AllCaps)] {
        let marked = |at: std::ops::Range<usize>| {
            let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
            d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| {
                f.over.font_family = Some("Source Sans 3".into());
                f.over.capitalization = caps;
            });
            colour(&mut d, sid, at);
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            let glyphs: Vec<_> = all_lines(&cs).iter().flat_map(|l| l.glyphs.iter()).filter(|g| g.face.glyph_is_mark(g.gid)).collect();
            glyphs.iter().filter(|g| cs.styles[g.style as usize].fill == "Cyan").map(|g| g.gid).collect::<Vec<_>>()
        };
        let (comma, acute) = (marked(1..3), marked(3..5));
        assert!(comma.len() == 1 && acute.len() == 1 && comma != acute, "{caps:?}: each mark alone takes the colour: {comma:?} {acute:?}");
    }

    // Upright Latin in vertical text: the mark takes its own colour too.
    let text = "\u{7E26}\u{66F8}x\u{0301}z";
    let (mut d, sid, _) = doc_with(text, Rect::new(100.0, 100.0, 200.0, 400.0), ParaAttrs::default());
    d.story_mut(sid).unwrap().vertical = true;
    d.story_mut(sid).unwrap().paras[0].para.rotate_roman = Some(true);
    let (_, plain) = layout(&d, sid);
    colour_marks(&mut d, sid, text);
    let (cs, coloured) = layout(&d, sid);
    close(&plain, &coloured, "vertical");
    let marks: Vec<_> = all_lines(&cs)
        .iter()
        .flat_map(|l| l.glyphs.iter())
        .filter(|g| g.face.glyph_is_mark(g.gid))
        .map(|g| cs.styles[g.style as usize].fill.clone())
        .collect();
    assert!(!marks.is_empty() && marks.iter().all(|f| f == "Cyan"), "vertical: {marks:?}");
}

/// A colour on a combining mark stays the mark's own, with the bundled Source Sans 3: a mark the
/// font draws as a glyph of its own is painted in place, shaped with its base as in one style,
/// and a mark the shaper composes with its base into one glyph (e and an acute into é) is not
/// painted in its base's colour.
#[test]
fn a_coloured_mark_keeps_its_colour_with_or_without_a_glyph_of_its_own() {
    let compose = |text: &str, coloured: Option<std::ops::Range<usize>>| {
        let (mut d, sid, _) = doc_with(text, Rect::new(0.0, 0.0, 300.0, 100.0), ParaAttrs::default());
        d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some("Source Sans 3".into()));
        if let Some(r) = coloured {
            d.story_mut(sid).unwrap().format_chars(r, |f| f.over.fill = Some("Cyan".into()));
        }
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        all_lines(&cs)
            .iter()
            .flat_map(|l| l.glyphs.iter())
            .map(|g| (g.face.family.clone(), g.gid, g.byte, g.len, g.x, g.y, g.face.glyph_is_mark(g.gid), cs.styles[g.style as usize].fill.clone()))
            .collect::<Vec<PaintedGlyph>>()
    };
    let acute = |text: &str| text.find('\u{0301}').map(|at| at..at + 2).unwrap();
    let marks = |glyphs: &[PaintedGlyph]| glyphs.iter().filter(|g| g.6).count();

    // A mark with a glyph of its own: the coloured text keeps every glyph of the one-style text
    // in place, and only the mark takes the colour.
    let text = "x\u{0301}z";
    let plain = compose(text, None);
    assert!(plain.iter().all(|g| g.0 == "Source Sans 3"), "the fixture is set in Source Sans 3: {plain:?}");
    assert_eq!(marks(&plain), 1, "Source Sans 3 draws the acute over x as a glyph of its own: {plain:?}");
    let coloured = compose(text, Some(acute(text)));
    assert_eq!(coloured.len(), plain.len(), "{coloured:?}");
    for (a, b) in plain.iter().zip(&coloured) {
        assert_eq!((a.1, a.2, a.3), (b.1, b.2, b.3), "the mark stays shaped with its base");
        assert!((a.4 - b.4).abs() < 1e-6 && (a.5 - b.5).abs() < 1e-6, "{a:?} moved to {b:?}");
        assert_eq!(b.7, if b.6 { "Cyan" } else { "[Black]" }, "only the mark takes the colour: {coloured:?}");
    }

    // A mark the shaper composes with its base into one glyph: the acute still takes its colour
    // and the base keeps its own.
    let text = "e\u{0301}z";
    let plain = compose(text, None);
    assert!(plain.iter().all(|g| g.0 == "Source Sans 3"), "the fixture is set in Source Sans 3: {plain:?}");
    assert!(marks(&plain) == 0 && plain.len() == 2, "Source Sans 3 composes e and the acute into one glyph: {plain:?}");
    let coloured = compose(text, Some(acute(text)));
    let cyan: Vec<_> = coloured.iter().filter(|g| g.7 == "Cyan").collect();
    assert!(cyan.len() == 1 && cyan[0].6, "the acute alone takes the colour: {coloured:?}");
    assert!(coloured.iter().any(|g| g.2 == 0 && g.3 > 0 && g.7 == "[Black]"), "the e keeps its colour: {coloured:?}");
}

/// Font family, glyph id, byte, length, x, y, whether the glyph is a mark, and fill.
type PaintedGlyph = (String, u32, usize, usize, f64, f64, bool, String);

#[test]
fn wrap_outline_matches_exclusions_and_preserves_contours_and_clips() {
    use designcraft_doc::{AlphaOutline, AssetId, Content, ContourType, Graphic, Item, Shape};
    use designcraft_geom::{PathData, SubPath};
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let ring_bounds =
        |rings: &[Vec<Point>]| rings.iter().flatten().fold(None::<Rect>, |acc, &p| Some(acc.map_or(Rect::from_points(p, p), |r| r.union_pt(p))));

    // 1) WrapMode::None returns empty.
    let mut it = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(50.0, 50.0, 150.0, 150.0)));
    assert!(wrap_outline(&d, &it, Affine::IDENTITY).is_empty());

    // 2) BoundingBox with asymmetric offsets matches exclusion(...).rect; collapsed negative offsets return empty.
    it.wrap.mode = WrapMode::BoundingBox;
    it.wrap.offsets = [10.0, 5.0, 20.0, 15.0];
    let rings = wrap_outline(&d, &it, Affine::IDENTITY);
    assert_eq!(rings.len(), 1);
    let b = ring_bounds(&rings).unwrap();
    let ex = exclusion(&d, &it, it.xf, Affine::IDENTITY, false);
    assert_eq!(b, ex.rect);
    it.wrap.offsets = [-60.0, 0.0, -60.0, 0.0];
    assert!(wrap_outline(&d, &it, Affine::IDENTITY).is_empty());
    assert_eq!(exclusion(&d, &it, it.xf, Affine::IDENTITY, false).mode, WrapMode::None);

    // 3) Contour on a scaled L-shaped polygon expands in page/spread units and preserves concavity.
    let pts = [(0.0, 0.0), (50.0, 0.0), (50.0, 20.0), (20.0, 20.0), (20.0, 50.0), (0.0, 50.0)].map(|(x, y)| Point::new(x, y));
    let mut poly = Item::new(ItemId(d.alloc()), lid, Shape::Polygon, PathData::single(SubPath::polyline(&pts, true)));
    poly.xf = Affine::translate((100.0, 100.0)) * Affine::scale(2.0);
    poly.wrap.mode = WrapMode::Contour;
    poly.wrap.offsets = [12.0; 4];
    let c_rings = wrap_outline(&d, &poly, Affine::IDENTITY);
    assert_eq!(c_rings.len(), 1);
    let cb = ring_bounds(&c_rings).unwrap();
    let cex = exclusion(&d, &poly, poly.xf, Affine::IDENTITY, false);
    assert!((cb.x0 - cex.rect.x0).abs() < 0.25 && (cb.y0 - cex.rect.y0).abs() < 0.25);
    assert!((cb.x1 - cex.rect.x1).abs() < 0.25 && (cb.y1 - cex.rect.y1).abs() < 0.25);
    // Concave notch around (190, 190) in spread space stays outside the offset polygon.
    let mut w = 0i32;
    for seg in c_rings[0].windows(2) {
        let [a, b] = seg else { continue };
        if (a.y <= 190.0 && 190.0 < b.y) || (b.y <= 190.0 && 190.0 < a.y) {
            let x = a.x + (190.0 - a.y) / (b.y - a.y) * (b.x - a.x);
            if x > 190.0 {
                w += if b.y > a.y { 1 } else { -1 };
            }
        }
    }
    assert_eq!(w, 0, "concave notch must not be filled by wrap outline: {cb:?}");

    // 4) Custom wrap.path follows wrap.path directly.
    let custom = PathData::single(SubPath::polyline(&[Point::new(10.0, 10.0), Point::new(40.0, 10.0), Point::new(25.0, 40.0)], true));
    poly.wrap.path = Some(Box::new(custom));
    let p_rings = wrap_outline(&d, &poly, Affine::IDENTITY);
    assert_eq!(p_rings.len(), 1);
    assert_eq!(ring_bounds(&p_rings).unwrap(), Rect::new(120.0, 120.0, 180.0, 180.0));

    // 5) Graphic wrap outline follows g.wrap clipped to shown_bounds, and empty alpha mask yields empty.
    let asset = AssetId(d.alloc());
    let mut frame = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(20.0, 20.0, 120.0, 120.0)));
    frame.content = Content::Graphic(Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset,
        size: (200.0, 200.0),
        xf: Affine::translate((20.0, 20.0)),
        clip: None,
        auto_fit: Default::default(),
        fit_align: 0,
        crop: [0.0; 4],
        wrap: designcraft_doc::TextWrap { mode: WrapMode::BoundingBox, offsets: [4.0, 6.0, 8.0, 10.0], ..Default::default() },
        fill: Default::default(),
        color: None,
    });
    let g_rings = graphic_wrap_outline(&d, &frame, Affine::IDENTITY);
    assert_eq!(ring_bounds(&g_rings).unwrap(), Rect::new(14.0, 16.0, 130.0, 128.0));

    d.alpha_outlines.push(std::sync::Arc::new(AlphaOutline {
        asset,
        kind: designcraft_doc::OutlineKind::Alpha,
        colour: 0,
        paths: Vec::new(),
        clipping: None,
        fallback: None,
        threshold: designcraft_doc::DEFAULT_ALPHA_THRESHOLD,
        width: 100,
        height: 100,
        outer: PathData::default(),
        holes: PathData::default(),
        source: designcraft_doc::SourceKey(0),
        serial: AlphaOutline::next_serial(),
    }));
    if let Content::Graphic(g) = &mut frame.content {
        g.wrap.mode = WrapMode::Contour;
        g.wrap.contour = ContourType::AlphaChannel;
    }
    assert!(graphic_wrap_outline(&d, &frame, Affine::IDENTITY).is_empty());
}

#[test]
fn contour_wrap_outline_and_exclusion_agree_on_diagonal_edge() {
    use designcraft_doc::{Item, Shape};
    use designcraft_geom::{PathData, SubPath};

    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let pts = [Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(0.0, 100.0)];
    let mut tri = Item::new(ItemId(d.alloc()), lid, Shape::Polygon, PathData::single(SubPath::polyline(&pts, true)));
    tri.wrap.mode = WrapMode::Contour;
    tri.wrap.side = WrapSide::RightSide;
    tri.wrap.offsets = [10.0; 4];

    let expected = 50.0 + 10.0 * std::f64::consts::SQRT_2;
    let rings = wrap_outline(&d, &tri, Affine::IDENTITY);
    assert_eq!(rings.len(), 1);
    let mut max_x = f64::NEG_INFINITY;
    for w in rings[0].windows(2) {
        let [a, b] = w else { continue };
        if (a.y <= 50.0 && 50.0 <= b.y) || (b.y <= 50.0 && 50.0 <= a.y) {
            let dy = b.y - a.y;
            let x = if dy.abs() < 1e-12 { a.x.max(b.x) } else { a.x + (50.0 - a.y) / dy * (b.x - a.x) };
            max_x = max_x.max(x);
        }
    }
    assert!((max_x - expected).abs() < 0.5, "outline at y=50: {max_x} vs {expected}");

    let ex = exclusion(&d, &tri, tri.xf, Affine::IDENTITY, false);
    let spans = ex.contour.as_ref().unwrap().band_spans(49.9, 50.1);
    let excl_right = spans.iter().map(|s| s.1).fold(f64::NEG_INFINITY, f64::max);
    assert!((excl_right - expected).abs() < 0.5 && excl_right < 66.0, "exclusion at y=50: {excl_right} vs {expected}");

    d.insert_item(SpreadRef::Doc(0), tri, None).unwrap();
    let body = "alpha beta gamma delta epsilon zeta eta theta ".repeat(16);
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 240.0, 120.0), lid, &body, ParaFormat::default()).unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let mid_line = cs.frames[0].lines.iter().find(|l| l.baseline - l.ascent <= 50.0 && l.baseline >= 50.0).expect("line spanning y=50");
    let line_expected = (100.0 - (mid_line.baseline - mid_line.ascent)) + 10.0 * std::f64::consts::SQRT_2;
    assert!((mid_line.x0 - line_expected).abs() < 0.5, "composed line x0: {} vs {line_expected}", mid_line.x0);
}

#[test]
fn contour_wrap_fallback_and_open_zero_offset_match_between_outline_and_exclusion() {
    use designcraft_doc::{Fill, Item, Shape};
    use designcraft_geom::{PathData, SubPath};

    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let pts = [Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(0.0, 100.0)];

    // 1) Complexity fallback uses the same bounding box for both outline and exclusion.
    let mut heavy = Item::new(ItemId(d.alloc()), lid, Shape::Polygon, PathData::new(vec![SubPath::polyline(&pts, true); 1002]));
    heavy.wrap.mode = WrapMode::Contour;
    heavy.wrap.offsets = [0.0; 4];
    let rings = wrap_outline(&d, &heavy, Affine::IDENTITY);
    assert_eq!(rings.len(), 1);
    let b = rings.iter().flatten().fold(Rect::from_points(rings[0][0], rings[0][0]), |r, &p| r.union_pt(p));
    assert_eq!(b, Rect::new(0.0, 0.0, 100.0, 100.0));
    let heavy_ex = exclusion(&d, &heavy, heavy.xf, Affine::IDENTITY, false);
    assert!(heavy_ex.contour.is_none());
    assert_eq!(heavy_ex.rect, Rect::new(0.0, 0.0, 100.0, 100.0));

    // Asymmetric offsets on the complexity fallback must apply all four sides in both paths.
    heavy.wrap.offsets = [0.0, 40.0, 0.0, 0.0];
    let asym_rings = wrap_outline(&d, &heavy, Affine::IDENTITY);
    assert_eq!(asym_rings.len(), 1);
    let asym_b = asym_rings.iter().flatten().fold(Rect::from_points(asym_rings[0][0], asym_rings[0][0]), |r, &p| r.union_pt(p));
    assert_eq!(asym_b, Rect::new(-40.0, 0.0, 100.0, 100.0));
    let asym_ex = exclusion(&d, &heavy, heavy.xf, Affine::IDENTITY, false);
    assert!(asym_ex.contour.is_none());
    assert_eq!(asym_ex.rect, Rect::new(-40.0, 0.0, 100.0, 100.0));

    // Rotated inverse transform on FallbackBox preserves the rotated rectangle instead of inflating to AABB.
    heavy.wrap.offsets = [0.0; 4];
    let rot_inv = Affine::rotate(std::f64::consts::FRAC_PI_4).inverse();
    let rot_ex = exclusion(&d, &heavy, heavy.xf, rot_inv, false);
    assert!(rot_ex.rect.width() > 130.0);
    let rot_spans = rot_ex.contour.as_ref().expect("rotated fallback must keep contour").band_spans(69.7, 71.7);
    assert!(!rot_spans.is_empty());
    let span_width: f64 = rot_spans.iter().map(|&(lo, hi)| hi - lo).sum();
    assert!(span_width < 40.0, "rotated fallback near diamond tip must be narrow: {rot_spans:?}");

    // 2) Unfilled open contour path at zero offset stays open in both indicator and exclusion.
    let mut open = Item::new(ItemId(d.alloc()), lid, Shape::Polygon, PathData::single(SubPath::polyline(&pts, false)));
    open.wrap.mode = WrapMode::Contour;
    open.wrap.offsets = [0.0; 4];
    let open_rings = wrap_outline(&d, &open, Affine::IDENTITY);
    assert_eq!(open_rings.len(), 1);
    assert_eq!(open_rings[0].len(), 3);
    assert_ne!(open_rings[0].first(), open_rings[0].last());
    let open_ex = exclusion(&d, &open, open.xf, Affine::IDENTITY, false);
    let spans = open_ex.contour.as_ref().unwrap().band_spans(49.9, 50.1);
    assert!(!spans.is_empty());
    for (lo, hi) in spans {
        assert!(lo >= 49.8 && hi <= 50.2, "open path at y=50 must exclude only hypotenuse, not x=0 or interior: ({lo}, {hi})");
    }

    // 3) Filled open 3+-vertex path closes implicitly in both indicator and exclusion to match rendered fill.
    open.fill = Fill::swatch("Black");
    let filled_rings = wrap_outline(&d, &open, Affine::IDENTITY);
    assert_eq!(filled_rings.len(), 1);
    assert_eq!(filled_rings[0].first(), filled_rings[0].last());
    let filled_ex = exclusion(&d, &open, open.xf, Affine::IDENTITY, false);
    let filled_spans = filled_ex.contour.as_ref().unwrap().band_spans(49.9, 50.1);
    assert!(!filled_spans.is_empty());
    let min_lo = filled_spans.iter().map(|&(lo, _)| lo).fold(f64::INFINITY, f64::min);
    let max_hi = filled_spans.iter().map(|&(_, hi)| hi).fold(f64::NEG_INFINITY, f64::max);
    assert!(min_lo <= 0.1 && max_hi >= 49.8, "filled open path at y=50 must exclude painted interior: {filled_spans:?}");
}

#[test]
fn empty_paths_skip_wrap_and_open_loop_stays_unfilled() {
    use designcraft_doc::{Content, Fill, Item, Shape};
    use designcraft_geom::{PathData, SubPath};

    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();

    // Empty non-group items produce no outline or exclusion in BoundingBox or Contour mode.
    let mut empty = Item::new(ItemId(d.alloc()), lid, Shape::Polygon, PathData::default());
    empty.wrap.offsets = [10.0; 4];
    for mode in [WrapMode::BoundingBox, WrapMode::Contour] {
        empty.wrap.mode = mode;
        assert!(wrap_outline(&d, &empty, Affine::IDENTITY).is_empty());
        assert_eq!(exclusion(&d, &empty, empty.xf, Affine::IDENTITY, false).mode, WrapMode::None);
    }

    // Empty groups (no children or only empty-path children) also skip wrapping.
    let mut empty_group = Item::new(ItemId(d.alloc()), lid, Shape::Group, PathData::default());
    empty_group.content = Content::Group { items: vec![std::sync::Arc::new(empty.clone())] };
    empty_group.wrap.mode = WrapMode::BoundingBox;
    empty_group.wrap.offsets = [10.0; 4];
    assert!(wrap_outline(&d, &empty_group, Affine::IDENTITY).is_empty());
    assert_eq!(exclusion(&d, &empty_group, empty_group.xf, Affine::IDENTITY, false).mode, WrapMode::None);

    // An empty item with an explicit custom wrap.path still wraps around that custom path.
    empty.wrap.mode = WrapMode::BoundingBox;
    empty.wrap.path = Some(Box::new(PathData::single(SubPath::polyline(
        &[Point::new(20.0, 20.0), Point::new(60.0, 20.0), Point::new(60.0, 60.0), Point::new(20.0, 60.0)],
        true,
    ))));
    let custom_rings = wrap_outline(&d, &empty, Affine::IDENTITY);
    assert_eq!(custom_rings.len(), 1);
    let custom_ex = exclusion(&d, &empty, empty.xf, Affine::IDENTITY, false);
    assert_eq!(custom_ex.mode, WrapMode::BoundingBox);
    assert_eq!(custom_ex.rect, Rect::new(20.0, 20.0, 60.0, 60.0));

    // An unfilled open polyline whose last point coincides with its first stays open (does not fill interior).
    let loop_pts = [Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(0.0, 100.0), Point::new(0.0, 0.0)];
    let mut loop_open = Item::new(ItemId(d.alloc()), lid, Shape::Polygon, PathData::single(SubPath::polyline(&loop_pts, false)));
    loop_open.wrap.mode = WrapMode::Contour;
    loop_open.wrap.offsets = [0.0; 4];
    let open_ex = exclusion(&d, &loop_open, loop_open.xf, Affine::IDENTITY, false);
    let open_spans = open_ex.contour.as_ref().expect("open loop contour").band_spans(49.9, 50.1);
    assert!(open_spans.iter().any(|&(lo, hi)| lo <= 0.1 && (-0.1..5.0).contains(&hi)), "missing x=0 edge in {open_spans:?}");
    assert!(open_spans.iter().any(|&(lo, hi)| lo <= 50.2 && hi >= 49.8 && lo > 45.0), "missing hypotenuse edge in {open_spans:?}");
    assert!(!open_spans.iter().any(|&(lo, hi)| lo < 25.0 && hi > 25.0), "unfilled open loop must not exclude interior: {open_spans:?}");

    // Giving the open loop a non-None fill closes it implicitly, excluding the interior.
    loop_open.fill = Fill::swatch("Black");
    let filled_ex = exclusion(&d, &loop_open, loop_open.xf, Affine::IDENTITY, false);
    let filled_spans = filled_ex.contour.as_ref().expect("filled loop contour").band_spans(49.9, 50.1);
    assert!(filled_spans.iter().any(|&(lo, hi)| lo <= 25.0 && hi >= 25.0), "filled loop must exclude interior: {filled_spans:?}");
}

#[test]
fn acute_corner_negative_bbox_and_open_custom_path_match_composition() {
    use designcraft_doc::{Item, Shape};
    use designcraft_geom::{PathData, SubPath};

    // 1) Acute triangle apex keeps full 12 pt outward clearance in both outline and composed lines.
    let (mut d, sid, _) = doc_with(&"word ".repeat(200), Rect::new(0.0, 0.0, 300.0, 260.0), ParaAttrs::default());
    let lid = d.default_layer();
    let apex = Point::new(150.0, 100.0);
    let mut tri = Item::new(
        ItemId(d.alloc()),
        lid,
        Shape::Polygon,
        PathData::single(SubPath::polyline(&[apex, Point::new(165.0, 220.0), Point::new(135.0, 220.0)], true)),
    );
    tri.wrap.mode = WrapMode::Contour;
    tri.wrap.side = WrapSide::BothSides;
    tri.wrap.offsets = [12.0; 4];

    let rings = wrap_outline(&d, &tri, Affine::IDENTITY);
    assert_eq!(rings.len(), 1);
    let outline_y0 = rings.iter().flatten().map(|p| p.y).fold(f64::INFINITY, f64::min);
    let ex = exclusion(&d, &tri, tri.xf, Affine::IDENTITY, false);
    assert!(outline_y0 <= 88.5, "round offset outline must reach y <= 88.5, got {outline_y0}");
    assert!((outline_y0 - ex.rect.y0).abs() < 0.25, "outline y0 {outline_y0} vs exclusion {}", ex.rect.y0);

    d.insert_item(SpreadRef::Doc(0), tri, None).unwrap();
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let lines = all_lines(&cs);
    assert!(
        lines.iter().any(|l| {
            let top = l.baseline - l.ascent;
            top < 98.0 && l.baseline > 88.5 && (l.x1 <= apex.x || l.x0 >= apex.x)
        }),
        "expected lines in the apex clearance band y=88.5..98 splitting around x=150"
    );
    for l in &lines {
        let top = l.baseline - l.ascent;
        let dx = if apex.x < l.x0 {
            l.x0 - apex.x
        } else if apex.x > l.x1 {
            apex.x - l.x1
        } else {
            0.0
        };
        let dy = if apex.y < top {
            top - apex.y
        } else if apex.y > l.baseline {
            apex.y - l.baseline
        } else {
            0.0
        };
        assert!(dx.hypot(dy) >= 11.2, "composed segment {:?}..{:?} intruded into 12pt apex circle: {dx} {dy}", l.x0, l.x1);
    }

    // 2) Negative BoundingBox offsets that invert the rectangle drop both outline and exclusion.
    let (mut d2, sid2, _) = doc_with(&"word ".repeat(200), Rect::new(0.0, 0.0, 250.0, 200.0), ParaAttrs::default());
    let lid2 = d2.default_layer();
    let mut inv_box = Item::new(ItemId(d2.alloc()), lid2, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(50.0, 50.0, 150.0, 150.0)));
    inv_box.wrap.mode = WrapMode::BoundingBox;
    inv_box.wrap.offsets = [-60.0, 0.0, -60.0, 0.0];
    assert!(wrap_outline(&d2, &inv_box, Affine::IDENTITY).is_empty());
    assert_eq!(exclusion(&d2, &inv_box, inv_box.xf, Affine::IDENTITY, false).mode, WrapMode::None);
    d2.insert_item(SpreadRef::Doc(0), inv_box, None).unwrap();
    let cs2 = compose_story(&d2, sid2, &ComposeOptions::default());
    let lines2 = all_lines(&cs2);
    let mid_band: Vec<_> = lines2.iter().filter(|l| l.baseline > 60.0 && l.baseline < 140.0).collect();
    assert!(!mid_band.is_empty());
    for l in mid_band {
        assert!(l.x0 < 1.0 && l.x1 > 200.0, "inverted wrap box must leave full line unblocked: {}..{}", l.x0, l.x1);
    }

    // 3) Custom wrap.path uses shared resolution across open loops, fallback boxes, and empty paths.
    let mut item = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(10.0, 10.0, 100.0, 100.0)));
    item.wrap.mode = WrapMode::Contour;
    item.wrap.offsets = [40.0; 4];

    let tri_loop = [Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(0.0, 100.0), Point::new(0.0, 0.0)];
    item.wrap.path = Some(Box::new(PathData::single(SubPath::polyline(&tri_loop, false))));
    let open_rings = wrap_outline(&d, &item, Affine::IDENTITY);
    assert_eq!(open_rings.len(), 1);
    assert_eq!(open_rings[0].len(), 4);
    let open_ex = exclusion(&d, &item, item.xf, Affine::IDENTITY, false);
    let open_spans = open_ex.contour.as_ref().expect("open custom contour").band_spans(49.9, 50.1);
    assert!(!open_spans.iter().any(|&(lo, hi)| lo < 25.0 && hi > 25.0), "open custom wrap.path must stay unfilled: {open_spans:?}");

    item.wrap.path = Some(Box::new(PathData::new(vec![SubPath::polyline(&tri_loop[..3], true); 1002])));
    let heavy_rings = wrap_outline(&d, &item, Affine::IDENTITY);
    assert_eq!(heavy_rings.len(), 1);
    let heavy_b = heavy_rings.iter().flatten().fold(Rect::from_points(heavy_rings[0][0], heavy_rings[0][0]), |r, &p| r.union_pt(p));
    assert_eq!(heavy_b, Rect::new(0.0, 0.0, 100.0, 100.0));
    let heavy_ex = exclusion(&d, &item, item.xf, Affine::IDENTITY, false);
    assert!(heavy_ex.contour.is_none());
    assert_eq!(heavy_ex.rect, Rect::new(0.0, 0.0, 100.0, 100.0));

    item.wrap.path = Some(Box::new(PathData::default()));
    assert!(wrap_outline(&d, &item, Affine::IDENTITY).is_empty());
    assert_eq!(exclusion(&d, &item, item.xf, Affine::IDENTITY, false).mode, WrapMode::None);
}

#[test]
fn rotated_frame_custom_jump_wrap_uses_frame_local_bounds() {
    use designcraft_doc::{Item, Shape};
    use designcraft_geom::{PathData, SubPath};

    let rot = Affine::rotate(std::f64::consts::FRAC_PI_4);
    let (mut d, sid, fid) = doc_with(&"word ".repeat(200), Rect::new(0.0, 0.0, 220.0, 200.0), ParaAttrs::default());
    d.item_mut(fid).unwrap().xf = rot;
    {
        let opts = &mut d.item_mut(fid).unwrap().text_frame_mut().unwrap().options;
        opts.columns = 2;
        opts.gutter = 20.0;
    }

    let lid = d.default_layer();
    let wid = ItemId(d.alloc());
    let mut wrap_item = Item::new(wid, lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 100.0, 10.0)));
    wrap_item.xf = rot;
    wrap_item.wrap.mode = WrapMode::JumpObject;
    wrap_item.wrap.offsets = [40.0; 4];
    wrap_item.wrap.path = Some(Box::new(PathData::single(SubPath::polyline(
        &[Point::new(0.0, 50.0), Point::new(100.0, 50.0), Point::new(100.0, 60.0), Point::new(0.0, 60.0)],
        true,
    ))));

    let ex = exclusion(&d, &wrap_item, wrap_item.xf, rot.inverse(), false);
    assert!(ex.contour.is_none());
    assert!((ex.rect.x0 - 0.0).abs() < 1e-6 && (ex.rect.x1 - 100.0).abs() < 1e-6, "unexpected x bounds: {:?}", ex.rect);
    assert!((ex.rect.y0 - 50.0).abs() < 1e-6 && (ex.rect.y1 - 60.0).abs() < 1e-6, "unexpected y bounds: {:?}", ex.rect);

    d.insert_item(SpreadRef::Doc(0), wrap_item, None).unwrap();

    // 1) JumpObject skips only the y=50..60 band in column 0 and resumes promptly below y=60.
    let cs_jump = compose_story(&d, sid, &ComposeOptions::default());
    let jump_lines = all_lines(&cs_jump);
    let col0: Vec<_> = jump_lines.iter().filter(|l| l.column == 0).collect();
    let col0_above: Vec<_> = col0.iter().copied().filter(|l| l.baseline <= 50.0).collect();
    assert!(col0_above.len() >= 2, "expected multiple lines above y=50 in col 0: {col0_above:?}");
    for &l in &col0 {
        let top = l.baseline - l.ascent;
        assert!(!(top < 60.0 && l.baseline > 50.0), "line crossed JumpObject band 50..60: top={top}, base={}", l.baseline);
    }
    let first_below = col0.iter().copied().find(|l| l.baseline - l.ascent >= 60.0).expect("lines must resume below y=60 in col 0");
    assert!(
        first_below.baseline - first_below.ascent < 85.0,
        "JumpObject resumed too low (inflated rotated box?): top={}",
        first_below.baseline - first_below.ascent
    );

    // 2) JumpToNextColumn keeps lines above y=50 in column 0 before jumping remaining text to column 1.
    d.item_mut(wid).unwrap().wrap.mode = WrapMode::JumpToNextColumn;
    let cs_col = compose_story(&d, sid, &ComposeOptions::default());
    let col_lines = all_lines(&cs_col);
    let col0_only: Vec<_> = col_lines.iter().filter(|l| l.column == 0).collect();
    let col1: Vec<_> = col_lines.iter().filter(|l| l.column == 1).collect();
    assert!(col0_only.len() >= 2, "JumpToNextColumn must keep lines above y=50 in col 0: {col0_only:?}");
    assert!(col0_only.iter().all(|l| l.baseline <= 50.0), "JumpToNextColumn must leave nothing below y=50 in col 0: {col0_only:?}");
    assert!(!col1.is_empty(), "text must jump to col 1");
    assert!(col1[0].baseline < 25.0, "jumped text must start near top of col 1: {:?}", col1[0]);
}

#[test]
fn wrap_edit_path_keeps_a_narrow_ring_and_a_backtracking_open_path() {
    use designcraft_doc::{Item, Shape};
    use designcraft_geom::{PathData, SubPath};
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let mut it = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 100.0, 100.0)));
    it.wrap.mode = WrapMode::BoundingBox;
    it.wrap.offsets = [0.0, -49.875, 0.0, -49.875];
    let path = wrap_edit_path(&d, &it, Affine::IDENTITY, false).expect("a thin ring is still an outline");
    let b = path.bounds().unwrap();
    assert!(b.height() > 99.0 && b.width() > 0.2, "the thin outline keeps its extent: {b:?}");

    let mut open = Item::new(
        ItemId(d.alloc()),
        lid,
        Shape::Polygon,
        PathData::new(vec![SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(50.0, 0.0)], false)]),
    );
    open.wrap.mode = WrapMode::Contour;
    let path = wrap_edit_path(&d, &open, Affine::IDENTITY, false).expect("an open path has an outline");
    assert!(path.bounds().unwrap().x1 >= 99.0, "the far end of a doubling-back path survives");
}

#[test]
fn stroke_order_decides_which_segment_draws_last_at_a_crossing() {
    use designcraft_doc::StrokeOrder;
    // A 2 × 2 table whose middle row line is heavy and whose middle column line stays thin.
    let mut t = filled(2, 2, 0, 200.0);
    for c in 0..2 {
        for (r, side) in [(0, 2), (1, 0)] {
            let cell = t.cell_mut(r, c).unwrap();
            cell.strokes[side].weight = 4.0;
            cell.stroke_defined[side] = true;
        }
    }
    // Whether the heavy row segment draws after (on top of) the thin column segment at the crossing.
    let row_on_top = |t: &designcraft_doc::Table| {
        let (d, sid, _) = table_doc(Rect::new(0.0, 0.0, 400.0, 1000.0), t.clone());
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let strokes = &cs.frames[0].tables[0].strokes;
        let vertical = |s: &StrokeSeg| s.a.x == s.b.x;
        let xs: Vec<f64> = strokes.iter().filter(|&s| vertical(s)).map(|s| s.a.x).collect();
        let (lo, hi) = xs.iter().fold((f64::MAX, f64::MIN), |(lo, hi), &x| (lo.min(x), hi.max(x)));
        let row = strokes.iter().position(|s| !vertical(s) && s.stroke.weight > 3.0).expect("the heavy row segment");
        let column = strokes.iter().position(|s| vertical(s) && s.a.x > lo && s.a.x < hi).expect("the middle column segment");
        row > column
    };
    let with = |order: StrokeOrder| {
        let mut t = t.clone();
        t.options.stroke_order = order;
        row_on_top(&t)
    };
    assert!(with(StrokeOrder::BestJoins), "best joins: the heavier stroke on top");
    assert!(with(StrokeOrder::RowsInFront));
    assert!(!with(StrokeOrder::ColumnsInFront));
    // A table saved before the option existed draws columns in front, as it always did.
    let mut saved = serde_json::to_value(&t.options).unwrap();
    saved.as_object_mut().unwrap().remove("strokeOrder");
    let mut old = t.clone();
    old.options = serde_json::from_value(saved).unwrap();
    assert!(!row_on_top(&old), "an old table keeps columns in front");
}

/// A repeated header row is locked: only the repeated hit finds it, while its source cell in the
/// first frame stays an ordinary hit.
#[test]
fn a_repeated_cell_is_hit_only_by_the_repeated_hit() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (f1, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 150.0), lid, "", ParaFormat::default()).unwrap();
    let (f2, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 200.0, 300.0, 350.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(f1, f2).unwrap();
    d.story_mut(sid).unwrap().insert_table(0, filled(9, 2, 1, 300.0));
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let repeat = cs.frames[1].tables[0].cell(0, 0).unwrap();
    assert!(repeat.repeated, "the header repeats in the second frame");
    let at = repeat.rect.center();
    assert!(hit_cell(&cs, 1, at).is_none(), "the repeated cell takes no caret");
    assert_eq!(table::hit_repeated_cell(&cs, 1, at), Some((77, 0, 0)));
    let source = cs.frames[0].tables[0].cell(0, 0).unwrap();
    assert!(!source.repeated);
    assert_eq!(hit_cell(&cs, 0, source.rect.center()).map(|(t, r, c, _)| (t, r, c)), Some((77, 0, 0)));
    assert!(table::hit_repeated_cell(&cs, 0, source.rect.center()).is_none());
}

#[test]
fn headers_repeat_where_the_break_mode_and_skip_flags_say() {
    use designcraft_doc::{Break, RowHeightMode, TableOptions};
    // Frame 1 has two columns and frame 2 one: the table runs over three fragments, two of them
    // in frame 1. Rows: one header, 24 body, one footer.
    fn layout(edit: impl Fn(&mut TableOptions)) -> Vec<TableFrag> {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let (f1, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 190.0), lid, "", ParaFormat::default()).unwrap();
        let (f2, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(310.0, 0.0, 600.0, 760.0), lid, "", ParaFormat::default()).unwrap();
        d.item_mut(f1).unwrap().text_frame_mut().unwrap().options.columns = 2;
        d.thread(f1, f2).unwrap();
        let mut t = designcraft_doc::Table::new(77, 24, 1, 1, 1, 100.0);
        for row in &mut t.rows {
            row.height = 30.0;
            row.mode = RowHeightMode::Exactly;
        }
        edit(&mut t.options);
        d.story_mut(sid).unwrap().insert_table(0, t);
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        assert!(!cs.is_overset(), "overset at {:?}", cs.overset_at);
        let frags: Vec<(usize, TableFrag)> = cs.frames.iter().enumerate().flat_map(|(fi, f)| f.tables.iter().map(move |t| (fi, t.clone()))).collect();
        assert_eq!(frags.iter().map(|f| f.0).collect::<Vec<_>>(), [0, 0, 1]);
        frags.into_iter().map(|f| f.1).collect()
    }
    let footer = 25;
    let shows = |frags: &[TableFrag], row: usize| frags.iter().map(|f| f.cell(row, 0).is_some()).collect::<Vec<_>>();
    let editable = |frags: &[TableFrag], row: usize| frags.iter().map(|f| f.cell(row, 0).is_some_and(|c| !c.repeated)).collect::<Vec<_>>();
    let count = |v: Vec<bool>| v.into_iter().filter(|&b| b).count();

    let every = layout(|_| {});
    let per_frame = layout(|o| {
        o.header_break = Break::OncePerFrame;
        o.footer_break = Break::OncePerFrame;
    });
    // Once per frame shows the header in fewer fragments, and the fragment that starts frame 2 has it.
    assert!(count(shows(&per_frame, 0)) < count(shows(&every, 0)));
    assert!(shows(&per_frame, 0)[2]);
    // The footer likewise; the fragment that ends frame 1 has it, which only the look at the next
    // column can tell.
    assert!(count(shows(&per_frame, footer)) < count(shows(&every, footer)));
    assert!(shows(&per_frame, footer)[1]);

    let skipped = layout(|o| {
        o.skip_first_header = true;
        o.skip_last_footer = true;
    });
    assert_eq!(shows(&skipped, 0), [false, true, true]);
    assert_eq!(editable(&skipped, 0), [false, true, false], "the first shown header is the one to edit");
    assert_eq!(shows(&skipped, footer), [true, true, false]);
    assert_eq!(editable(&skipped, footer), [false, true, false], "the last shown footer is the one to edit");
}

/// Footer rows go by where the table really continues: a Start Row option that moves the next
/// row to another frame shows the footer at the end of the column it leaves, and a kept run that
/// ends the body is measured with the last footer Skip Last leaves out, and without a header Skip
/// First leaves out.
#[test]
fn footer_rows_follow_where_the_table_continues() {
    use designcraft_doc::{Break, RowHeightMode, StartParagraph};
    fn table(body: usize, edit: impl Fn(&mut designcraft_doc::Table)) -> designcraft_doc::Table {
        let mut t = designcraft_doc::Table::new(77, body, 1, 0, 1, 100.0);
        for row in &mut t.rows {
            row.height = 30.0;
            row.mode = RowHeightMode::Exactly;
        }
        edit(&mut t);
        t
    }
    // Frame 1 has two columns; the third body row starts in the next frame.
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (f1, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 300.0), lid, "", ParaFormat::default()).unwrap();
    let (f2, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(310.0, 0.0, 600.0, 300.0), lid, "", ParaFormat::default()).unwrap();
    d.item_mut(f1).unwrap().text_frame_mut().unwrap().options.columns = 2;
    d.thread(f1, f2).unwrap();
    d.story_mut(sid).unwrap().insert_table(
        0,
        table(4, |t| {
            t.options.footer_break = Break::OncePerFrame;
            t.rows[2].start = StartParagraph::NextFrame;
        }),
    );
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let frags: Vec<(usize, &TableFrag)> = cs.frames.iter().enumerate().flat_map(|(fi, f)| f.tables.iter().map(move |t| (fi, t))).collect();
    assert_eq!(frags.iter().map(|f| f.0).collect::<Vec<_>>(), [0, 1], "the row starts in the next frame");
    assert!(frags[0].1.cell(4, 0).is_some(), "the column it leaves ends with the footer");

    // A row too tall for frame 1's second column goes on to frame 2, so frame 1's one fragment
    // ends with the footer.
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (f1, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 80.0), lid, "", ParaFormat::default()).unwrap();
    let (f2, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(310.0, 0.0, 600.0, 200.0), lid, "", ParaFormat::default()).unwrap();
    d.item_mut(f1).unwrap().text_frame_mut().unwrap().options.columns = 2;
    d.thread(f1, f2).unwrap();
    d.story_mut(sid).unwrap().insert_table(
        0,
        table(2, |t| {
            for (row, h) in t.rows.iter_mut().zip([30.0, 100.0, 10.0]) {
                row.height = h;
            }
            t.options.footer_break = Break::OncePerFrame;
        }),
    );
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let frags: Vec<(usize, &TableFrag)> = cs.frames.iter().enumerate().flat_map(|(fi, f)| f.tables.iter().map(move |t| (fi, t))).collect();
    assert_eq!(frags.iter().map(|f| f.0).collect::<Vec<_>>(), [0, 1], "the tall row skips the second column");
    assert!(frags[0].1.cell(2, 0).is_some(), "frame 1 ends with the footer");

    // Two 50 pt body rows kept together and an 80 pt footer in a 125 pt frame: with Skip Last
    // the run fits whole, with no footer under it.
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 125.0), lid, "", ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().insert_table(
        0,
        table(2, |t| {
            for (row, h) in t.rows.iter_mut().zip([50.0, 50.0, 80.0]) {
                row.height = h;
            }
            t.rows[0].keep_with_next = true;
            t.options.skip_last_footer = true;
        }),
    );
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset(), "overset at {:?}", cs.overset_at);
    let frag = &cs.frames[0].tables[0];
    assert!(frag.cell(1, 0).is_some() && frag.cell(2, 0).is_none(), "both body rows and no footer");

    // The same with a 40 pt header row Skip First leaves out: the run is judged without it and still fits.
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 125.0), lid, "", ParaFormat::default()).unwrap();
    let mut t = designcraft_doc::Table::new(77, 2, 1, 1, 1, 100.0);
    for (row, h) in t.rows.iter_mut().zip([40.0, 50.0, 50.0, 80.0]) {
        row.height = h;
        row.mode = RowHeightMode::Exactly;
    }
    t.rows[1].keep_with_next = true;
    t.options.skip_first_header = true;
    t.options.skip_last_footer = true;
    d.story_mut(sid).unwrap().insert_table(0, t);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset(), "overset at {:?}", cs.overset_at);
    let frag = &cs.frames[0].tables[0];
    assert!(frag.cell(0, 0).is_none() && frag.cell(2, 0).is_some(), "no header, both body rows");

    // Headers and footers once per frame, two 100 pt columns: the 80 pt row goes on in the
    // second column, which shows no header and holds the row and the last footer, so the first
    // column ends with no footer.
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (f1, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 100.0), lid, "", ParaFormat::default()).unwrap();
    d.item_mut(f1).unwrap().text_frame_mut().unwrap().options.columns = 2;
    let mut t = designcraft_doc::Table::new(77, 2, 1, 1, 1, 100.0);
    for (row, h) in t.rows.iter_mut().zip([30.0, 30.0, 80.0, 20.0]) {
        row.height = h;
        row.mode = RowHeightMode::Exactly;
    }
    t.options.header_break = Break::OncePerFrame;
    t.options.footer_break = Break::OncePerFrame;
    d.story_mut(sid).unwrap().insert_table(0, t);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset(), "overset at {:?}", cs.overset_at);
    let frags = &cs.frames[0].tables;
    assert_eq!(frags.len(), 2, "one fragment per column");
    assert!(frags[0].cell(3, 0).is_none(), "the first column ends with no footer");
    assert!(frags[1].cell(0, 0).is_none() && frags[1].cell(3, 0).is_some(), "the second column: no header, the footer");

    // The same with a 30 pt footer and a second frame: the second column can't hold the 80 pt
    // row with the last footer under it, so the table goes on in frame 2 and frame 1's one
    // fragment ends with the footer.
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (f1, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 300.0, 100.0), lid, "", ParaFormat::default()).unwrap();
    let (f2, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(310.0, 0.0, 600.0, 200.0), lid, "", ParaFormat::default()).unwrap();
    d.item_mut(f1).unwrap().text_frame_mut().unwrap().options.columns = 2;
    d.thread(f1, f2).unwrap();
    let mut t = designcraft_doc::Table::new(77, 2, 1, 1, 1, 100.0);
    for (row, h) in t.rows.iter_mut().zip([30.0, 30.0, 80.0, 30.0]) {
        row.height = h;
        row.mode = RowHeightMode::Exactly;
    }
    t.options.header_break = Break::OncePerFrame;
    t.options.footer_break = Break::OncePerFrame;
    d.story_mut(sid).unwrap().insert_table(0, t);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset(), "overset at {:?}", cs.overset_at);
    let frags: Vec<(usize, &TableFrag)> = cs.frames.iter().enumerate().flat_map(|(fi, f)| f.tables.iter().map(move |t| (fi, t))).collect();
    assert_eq!(frags.iter().map(|f| f.0).collect::<Vec<_>>(), [0, 1], "the 80 pt row goes on in frame 2");
    assert!(frags[0].1.cell(3, 0).is_some(), "frame 1 ends with the footer");
}

#[test]
fn table_numbers_count_up_through_the_story_and_repeat_with_the_header() {
    use designcraft_doc::{NumberedList, RowHeightMode};
    // A named list numbers a caption paragraph and each table's header cell.
    let attrs = ParaAttrs { list_name: Some("Tables".into()), ..numbered(designcraft_doc::NumberStyle::Arabic, "^#.") };
    let (mut d, sid, f1) = doc_with("Caption", Rect::new(0.0, 0.0, 300.0, 300.0), attrs.clone());
    d.settings.lists.push(NumberedList { name: "Tables".into(), continue_across_stories: false });
    let lid = d.default_layer();
    let (f2, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(320.0, 0.0, 600.0, 500.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(f1, f2).unwrap();
    for (id, rows) in [(77, 2), (78, 2), (79, 10)] {
        let mut t = filled(rows, 1, 1, 100.0);
        t.id = id;
        for row in &mut t.rows {
            row.height = 30.0;
            row.mode = RowHeightMode::Exactly;
        }
        t.cell_mut(0, 0).unwrap().text.paras[0].para = attrs.clone();
        let st = d.story_mut(sid).unwrap();
        let end = st.len();
        st.insert_table(end, t);
    }
    // The anchor paragraphs are plain: a numbered one takes a number of its own.
    for p in d.story_mut(sid).unwrap().paras.iter_mut().filter(|p| p.table.is_some()) {
        p.para = ParaAttrs::default();
    }
    // Story order: the caption, then the three tables, so the numbers rise in that order.
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset(), "overset at {:?}", cs.overset_at);
    let caption: Vec<String> = list_labels(&cs, LABEL_CHARS).into_iter().filter(|l| !l.is_empty()).collect();
    assert_eq!(caption, ["1."], "the caption comes before every table");
    let headers: Vec<(u64, bool, Vec<String>)> = cs
        .frames
        .iter()
        .flat_map(|f| &f.tables)
        .map(|frag| {
            let cell = frag.cell(0, 0).expect("each fragment shows the header");
            (frag.table, cell.repeated, list_labels(&cell.text, LABEL_CHARS))
        })
        .collect();
    let want = |t, repeated, n: &str| (t, repeated, vec![n.to_string()]);
    assert_eq!(headers, [want(77, false, "2."), want(78, false, "3."), want(79, false, "4."), want(79, true, "4.")]);
}

#[test]
fn a_table_skips_a_path_frame_in_its_thread() {
    let (mut d, sid, on_path) = doc_with("After", Rect::new(0.0, 0.0, 200.0, 100.0), ParaAttrs::default());
    let it = d.item_mut(on_path).unwrap();
    it.shape = designcraft_doc::Shape::Path;
    it.path = designcraft_geom::shapes::line(designcraft_geom::Point::ZERO, designcraft_geom::Point::new(200.0, 0.0));
    it.text_frame_mut().unwrap().options.path =
        Some(designcraft_doc::PathType { start: 0.0, end: None, flip: false, align: designcraft_doc::PathAlign::Baseline });
    let lid = d.default_layer();
    let (boxed, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 200.0, 300.0, 500.0), lid, "", ParaFormat::default()).unwrap();
    d.thread(on_path, boxed).unwrap();
    // One short row: it would fit the line along the path.
    let mut table = designcraft_doc::Table::new(77, 1, 2, 0, 0, 100.0);
    table.rows[0].mode = designcraft_doc::RowHeightMode::Exactly;
    table.rows[0].height = 10.0;
    d.story_mut(sid).unwrap().insert_table(0, table);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    let path_index = cs.frames.iter().position(|f| f.frame == on_path).unwrap();
    let with_table: Vec<usize> = cs.frames.iter().enumerate().filter(|(_, f)| !f.tables.is_empty()).map(|(k, _)| k).collect();
    assert!(!with_table.is_empty(), "the table is set");
    assert!(with_table.iter().all(|&k| k > path_index), "no table fragment on the path: {with_table:?}");
}

/// A row that asks for the next even page, where the thread's frame is on a path, starts on the
/// next even page with a frame that can hold it, not on the odd page after the path frame.
#[test]
fn a_row_starting_on_an_even_page_skips_a_path_frame_there_and_keeps_parity() {
    let mut d = Document::new(&NewDocument { pages: 4, facing_pages: false, ..Default::default() });
    let lid = d.default_layer();
    let frames: Vec<_> = (0..4)
        .map(|page| d.add_text_frame(SpreadRef::Doc(page), Rect::new(36.0, 36.0, 300.0, 136.0), lid, "", ParaFormat::default()).unwrap())
        .collect();
    for w in frames.windows(2) {
        d.thread(w[0].0, w[1].0).unwrap();
    }
    // Page 2's frame is a line with type on it.
    let it = d.item_mut(frames[1].0).unwrap();
    it.shape = designcraft_doc::Shape::Path;
    it.path = designcraft_geom::shapes::line(designcraft_geom::Point::new(36.0, 36.0), designcraft_geom::Point::new(300.0, 36.0));
    it.text_frame_mut().unwrap().options.path =
        Some(designcraft_doc::PathType { start: 0.0, end: None, flip: false, align: designcraft_doc::PathAlign::Baseline });
    let mut t = filled(2, 1, 0, 100.0);
    for row in &mut t.rows {
        row.height = 20.0;
        row.mode = designcraft_doc::RowHeightMode::Exactly;
    }
    t.rows[1].start = designcraft_doc::StartParagraph::NextEvenPage;
    d.story_mut(frames[0].1).unwrap().insert_table(0, t);
    let cs = compose_story(&d, frames[0].1, &ComposeOptions::default());
    // Frame i is on page i + 1.
    let page_of = |row: usize| cs.frames.iter().position(|f| f.tables.iter().any(|t| t.rows.iter().any(|r| r.0 == row))).map(|fi| fi + 1);
    assert_eq!(page_of(0), Some(1));
    assert!(page_of(1).is_some_and(|p| p % 2 == 0 && p > 2), "row 1 on page {:?}", page_of(1));
}

/// A story in 8 pt type on 11 pt leading (first baseline 10 pt below each frame's top) threaded
/// through frames of `heights`, ending in a table whose rows are exactly `rows` high, with no
/// space around it. Returns the frames in thread order and the table's paragraph.
fn text_then_table(text: &str, heights: &[f64], rows: &[f64]) -> (Document, StoryId, Vec<ItemId>, usize) {
    let (mut d, sid, first) = baseline_fit_doc(text, heights[0]);
    let options = d.item(first).unwrap().text_frame().unwrap().options.clone();
    let lid = d.default_layer();
    let mut ids = vec![first];
    for (k, h) in heights.iter().enumerate().skip(1) {
        let y = 130.0 * k as f64;
        let (next, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, y, 200.0, y + h), lid, "", ParaFormat::default()).unwrap();
        d.item_mut(next).unwrap().text_frame_mut().unwrap().options = options.clone();
        d.thread(*ids.last().unwrap(), next).unwrap();
        ids.push(next);
    }
    let mut table = designcraft_doc::Table::new(77, rows.len(), 2, 0, 0, 150.0);
    table.options.space_before = 0.0;
    table.options.space_after = 0.0;
    for (row, h) in table.rows.iter_mut().zip(rows) {
        row.mode = designcraft_doc::RowHeightMode::Exactly;
        row.height = *h;
    }
    let st = d.story_mut(sid).unwrap();
    let end = st.len();
    st.insert_table(end, table);
    let i = st.paras.iter().position(|p| p.table.is_some()).unwrap();
    (d, sid, ids, i)
}

/// Index in the composed frames of the frame holding the table's first fragment.
fn first_fragment_frame(cs: &ComposedStory) -> usize {
    cs.frames.iter().position(|f| f.tables.iter().any(|t| t.first)).unwrap()
}

/// Index in the composed frames of the frame holding paragraph `pi`'s last line.
fn last_line_frame(cs: &ComposedStory, pi: usize) -> usize {
    cs.frames.iter().rposition(|f| f.lines.iter().any(|l| l.para == pi)).unwrap()
}

#[test]
fn a_kept_heading_moves_with_the_first_row_of_a_split_table() {
    // Frame 1 has no room for a 25 pt row below the last line; frame 2 holds the heading and the
    // first rows, frame 3 the rest.
    let (frames, rows) = ([48.0, 69.0, 120.0], [25.0; 4]);
    let (mut d, sid, _, i) = text_then_table("One\u{2028}Two\nHeading", &frames, &rows);
    d.story_mut(sid).unwrap().paras[i - 1].para.keep_with_next = Some(1);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let fi = first_fragment_frame(&cs);
    assert!(cs.frames.iter().flat_map(|f| &f.tables).any(|t| !t.first), "the table splits");
    assert_eq!(last_line_frame(&cs, i - 1), fi, "the heading goes on with the first row");
    let heading = cs.frames[fi].lines.iter().rfind(|l| l.para == i - 1).unwrap();
    let first = cs.frames[fi].tables.iter().find(|t| t.first).unwrap();
    assert!(heading.baseline <= first.rect.y0 + 1e-6, "the heading is above the table");

    // A heading and a short bridge paragraph, both kept with the next, go on together.
    let (mut d, sid, _, i) = text_then_table("One\nHeading\nBridge", &frames, &rows);
    let st = d.story_mut(sid).unwrap();
    st.paras[i - 2].para.keep_with_next = Some(1);
    st.paras[i - 1].para.keep_with_next = Some(1);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let fi = first_fragment_frame(&cs);
    assert_eq!(last_line_frame(&cs, i - 2), fi, "the heading goes on");
    assert_eq!(last_line_frame(&cs, i - 1), fi, "the bridge goes on");

    // The second frame holds the first row alone, not below the heading; the third holds both.
    // Sending the heading on to the third would leave the second empty: it stays.
    let (mut d, sid, _, i) = text_then_table("One\u{2028}Two\nHeading", &[48.0, 26.0, 45.0, 100.0], &rows);
    d.story_mut(sid).unwrap().paras[i - 1].para.keep_with_next = Some(1);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let heading = last_line_frame(&cs, i - 1);
    assert_eq!(first_fragment_frame(&cs), heading + 1, "the first row starts in the next frame, which is not left empty");
    assert!(cs.frames[heading].lines.iter().filter(|l| l.para == i - 1).all(|l| l.keep_violation), "the broken keep is flagged");
}

#[test]
fn a_kept_heading_moves_with_a_first_row_that_starts_in_the_next_column() {
    // The first frame has room for a row below the heading, but the row starts in the next column.
    let (mut d, sid, _, i) = text_then_table("One\u{2028}Two\nHeading", &[80.0, 69.0, 120.0], &[25.0; 4]);
    let st = d.story_mut(sid).unwrap();
    st.paras[i - 1].para.keep_with_next = Some(1);
    st.table_mut(77).unwrap().rows[0].start = StartParagraph::NextColumn;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    let fi = first_fragment_frame(&cs);
    assert!(fi > 0, "the first row starts past the first frame");
    assert_eq!(last_line_frame(&cs, i - 1), fi, "the heading goes on with the first row");
    let heading = cs.frames[fi].lines.iter().rfind(|l| l.para == i - 1).unwrap();
    let first = cs.frames[fi].tables.iter().find(|t| t.first).unwrap();
    assert!(heading.baseline <= first.rect.y0 + 1e-6, "the heading is above the table");
}

/// The heading stands with the first row whether or not the table's paragraph keeps its lines
/// together, where a frame holds the heading and the whole table.
#[test]
fn a_kept_heading_stands_where_the_first_row_of_a_kept_table_does() {
    let started = StartParagraph::NextFrame;
    // (text, frame heights, header rows, first body row's start, whether heading and first row meet)
    for (text, heights, header, start, together) in [
        ("One\nHeading", &[90.0, 69.0, 120.0][..], 0, started, true),
        ("One\nHeading", &[90.0, 69.0, 120.0], 1, started, true),
        // The heading starts in the first frame, and only its last lines go on.
        ("One\nA\u{2028}B\u{2028}C\u{2028}Heading", &[23.0, 90.0, 69.0, 120.0], 0, started, true),
        // The first frame would be left empty.
        ("Heading", &[90.0, 69.0, 120.0], 0, started, false),
        // No frame holds the heading and a row.
        ("One\nHeading", &[90.0, 30.0, 30.0, 30.0], 0, started, false),
    ] {
        let layout = |kept: bool| {
            let (mut d, sid, _, i) = text_then_table(text, heights, &[25.0; 2]);
            let st = d.story_mut(sid).unwrap();
            st.paras[i - 1].para.keep_with_next = Some(1);
            st.paras[i].para.keep_all_lines = Some(kept);
            let t = st.table_mut(77).unwrap();
            t.set_header_footer(header, 0);
            t.rows[header].start = start;
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            assert!(!cs.is_overset(), "{text:?} {heights:?}");
            (last_line_frame(&cs, i - 1), first_fragment_frame(&cs))
        };
        let (heading, first) = layout(true);
        assert_eq!(heading == first, together, "{text:?} {heights:?} header {header}: heading in {heading}, first row in {first}");
        assert_eq!((heading, first), layout(false), "{text:?} {heights:?} header {header}: as without Keep All Lines");
    }
}

/// The same where the first row starts on a page: the next one, or the next odd or even one.
#[test]
fn a_kept_heading_stands_on_the_page_where_the_first_row_of_a_kept_table_starts() {
    for (start, page) in [(StartParagraph::NextPage, 1), (StartParagraph::NextEvenPage, 1), (StartParagraph::NextOddPage, 2)] {
        for kept in [true, false] {
            let mut d = Document::new(&NewDocument { pages: 4, facing_pages: false, ..Default::default() });
            let lid = d.default_layer();
            let frame = |d: &mut Document, page, text| {
                d.add_text_frame(SpreadRef::Doc(page), Rect::new(0.0, 0.0, 200.0, 100.0), lid, text, ParaFormat::default()).unwrap()
            };
            let (mut last, sid) = frame(&mut d, 0, "One\nHeading");
            for page in 1..4 {
                let (next, _) = frame(&mut d, page, "");
                d.thread(last, next).unwrap();
                last = next;
            }
            let st = d.story_mut(sid).unwrap();
            let end = st.len();
            st.insert_table(end, designcraft_doc::Table::new(77, 2, 2, 0, 0, 150.0));
            st.table_mut(77).unwrap().rows[0].start = start;
            let i = st.paras.iter().position(|p| p.table.is_some()).unwrap();
            st.paras[i - 1].para.keep_with_next = Some(1);
            st.paras[i].para.keep_all_lines = Some(kept);
            let cs = compose_story(&d, sid, &ComposeOptions::default());
            assert_eq!((last_line_frame(&cs, i - 1), first_fragment_frame(&cs)), (page, page), "{start:?}, kept whole: {kept}");
        }
    }
}

/// A table after the kept one matters to the heading only while every paragraph up to it is kept
/// with the next.
#[test]
fn a_table_that_is_not_in_the_kept_chain_leaves_the_heading_with_its_table() {
    // (the kept table's own Keep with Next, that of the two paragraphs after it, Keep with Previous
    // on the first of them, whether heading and table meet)
    for (table, after, previous, together) in [
        (true, [false, false], false, true),
        (true, [true, false], false, true),
        (false, [false, false], true, true),
        (true, [true, true], false, false),
        (false, [true, true], true, false),
    ] {
        let (mut d, sid, _, i) = text_then_table("One\nHeading", &[90.0, 69.0, 120.0, 120.0], &[25.0; 2]);
        let st = d.story_mut(sid).unwrap();
        st.insert(st.len(), "Body\nBody\n");
        let end = st.len();
        st.insert_table(end, designcraft_doc::Table::new(78, 1, 2, 0, 0, 150.0));
        assert_eq!(st.paras.iter().rposition(|p| p.table.is_some()), Some(i + 3));
        for (p, kept) in [(i - 1, true), (i, table), (i + 1, after[0]), (i + 2, after[1])] {
            st.paras[p].para.keep_with_next = Some(u32::from(kept));
        }
        st.paras[i + 1].para.keep_with_previous = Some(previous);
        st.paras[i].para.keep_all_lines = Some(true);
        st.table_mut(77).unwrap().rows[0].start = StartParagraph::NextFrame;
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let heading = last_line_frame(&cs, i - 1);
        assert_eq!((heading == 1, first_fragment_frame(&cs)), (together, 1), "table {table}, after {after:?}, previous {previous}: {heading}");
    }
}

/// A table that tracked changes delete takes no room, so it doesn't part the heading from the
/// table after it.
#[test]
fn a_deleted_table_leaves_a_kept_heading_with_the_table_after_it() {
    let (mut d, sid, _, i) = text_then_table("One\nHeading", &[90.0, 69.0, 120.0], &[25.0; 2]);
    let st = d.story_mut(sid).unwrap();
    let at = st.para_ranges()[i].start;
    st.insert_table(at, designcraft_doc::Table::new(78, 1, 2, 0, 0, 150.0));
    let ranges = st.para_ranges();
    assert!(st.para_table(i).is_some_and(|t| t.id == 78) && st.para_table(i + 1).is_some_and(|t| t.id == 77));
    st.format_chars(ranges[i].start..ranges[i + 1].start, |f| f.over.change = Some(designcraft_doc::ChangeMark::Deleted));
    assert!(st.deleted_paras(&ranges)[i]);
    st.paras[i - 1].para.keep_with_next = Some(1);
    st.paras[i + 1].para.keep_all_lines = Some(true);
    st.table_mut(77).unwrap().rows[0].start = StartParagraph::NextFrame;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!((last_line_frame(&cs, i - 1), first_fragment_frame(&cs)), (1, 1));
}

/// A heading and its kept table go on together past a frame that holds only the table, whether the
/// first row's start option or a lack of room moves the table. A second table can then no longer fit.
#[test]
fn a_kept_table_that_takes_its_heading_along_can_leave_a_later_table_no_room() {
    let layout = |first_frame: f64, start: StartParagraph| {
        let (mut d, sid, _, i) = text_then_table("Text\nOne\nTwo\nHeading", &[first_frame, 50.0, 70.0], &[20.0]);
        let st = d.story_mut(sid).unwrap();
        let mut second = designcraft_doc::Table::new(78, 2, 2, 0, 0, 90.0);
        for row in &mut second.rows {
            row.mode = designcraft_doc::RowHeightMode::Exactly;
            row.height = 20.0;
        }
        let end = st.len();
        st.insert_table(end, second);
        let j = st.paras.iter().rposition(|p| p.table.is_some()).unwrap();
        for para in &mut st.paras[1..i] {
            para.para.keep_with_next = Some(1);
        }
        st.paras[i].para.keep_all_lines = Some(true);
        st.paras[j].para.keep_all_lines = Some(true);
        st.table_mut(77).unwrap().rows[0].start = start;
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let second_placed = cs.frames.iter().any(|f| f.tables.iter().any(|t| t.table == 78));
        (last_line_frame(&cs, 0), last_line_frame(&cs, i - 1), first_fragment_frame(&cs), second_placed, cs.is_overset())
    };
    let moved = layout(130.0, StartParagraph::NextColumn);
    assert_eq!(moved, (0, 2, 2, false, true));
    assert_eq!(moved, layout(60.0, StartParagraph::Anywhere), "as when the first frame has no room for the table");
}

/// A heading that spans the columns goes on from the top of its frame with a table kept whole,
/// which stands below it in a later column of the same frame.
#[test]
fn a_spanning_heading_at_the_top_of_a_frame_moves_with_a_kept_table() {
    let (mut d, sid, ids, i) = text_then_table("Heading", &[50.0, 130.0, 200.0], &[16.0; 8]);
    for id in ids {
        d.item_mut(id).unwrap().text_frame_mut().unwrap().options.columns = 3;
    }
    let st = d.story_mut(sid).unwrap();
    st.paras[i - 1].para.keep_with_next = Some(1);
    st.paras[i - 1].para.span_columns = Some(SpanColumns::Span(0));
    st.paras[i].para.keep_all_lines = Some(true);
    let t = st.table_mut(77).unwrap();
    for column in &mut t.columns {
        column.width = 25.0;
    }
    t.set_header_footer(1, 0);
    t.rows[1].start = StartParagraph::NextColumn;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!((last_line_frame(&cs, i - 1), first_fragment_frame(&cs)), (2, 2));
    assert_eq!(cs.frames[2].tables[0].rows.len(), 8, "the table is whole");
}

/// Balancing the columns doesn't split a kept table that its first row's start option moved to the
/// column after the heading.
#[test]
fn a_kept_table_that_starts_in_the_next_balanced_column_stays_whole() {
    let (mut d, sid, ids, i) = text_then_table("Heading", &[130.0, 50.0, 200.0], &[16.0; 4]);
    for id in ids {
        let options = &mut d.item_mut(id).unwrap().text_frame_mut().unwrap().options;
        options.columns = 3;
        options.balance_columns = true;
    }
    let st = d.story_mut(sid).unwrap();
    st.paras[i - 1].para.keep_with_next = Some(1);
    st.paras[i].para.keep_all_lines = Some(true);
    let t = st.table_mut(77).unwrap();
    for column in &mut t.columns {
        column.width = 25.0;
    }
    t.rows[0].start = StartParagraph::NextColumn;
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert_eq!((last_line_frame(&cs, i - 1), first_fragment_frame(&cs)), (0, 0));
    let first = &cs.frames[0].tables[0];
    assert_eq!((first.column, first.rows.len()), (1, 4), "whole, in the column after the heading");
}

/// Two tables kept with a heading, each kept whole and with a start option: the first stands in the
/// heading's frame, and the second one's start doesn't take it from there.
#[test]
fn a_heading_before_two_kept_tables_stays_with_the_first() {
    let (mut d, sid, ids, i) = text_then_table("Heading", &[50.0, 50.0, 50.0, 200.0], &[16.0; 2]);
    for id in ids {
        d.item_mut(id).unwrap().text_frame_mut().unwrap().options.columns = 2;
    }
    let st = d.story_mut(sid).unwrap();
    let end = st.len();
    st.insert_table(end, designcraft_doc::Table::new(78, 2, 2, 0, 0, 90.0));
    let j = st.paras.iter().rposition(|p| p.table.is_some()).unwrap();
    for (p, table) in [(i, 77), (j, 78)] {
        st.paras[p - 1].para.keep_with_next = Some(1);
        st.paras[p].para.keep_all_lines = Some(true);
        st.table_mut(table).unwrap().rows[0].start = StartParagraph::NextColumn;
    }
    st.paras[i].para.keep_with_next = Some(1);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    assert_eq!((last_line_frame(&cs, i - 1), first_fragment_frame(&cs)), (0, 0));
}

/// Frames of 48, 48 and 48 pt and a last one that only takes the empty paragraph after the table:
/// a 45 pt row fits a frame alone, never below a heading moved to its top.
const NO_ROOM_FOR_HEADING_AND_ROW: [f64; 4] = [48.0, 48.0, 48.0, 20.0];

#[test]
fn moving_a_heading_never_oversets_a_table_that_fitted() {
    let (mut d, sid, ids, i) = text_then_table("One\u{2028}Two\nHeading", &NO_ROOM_FOR_HEADING_AND_ROW, &[45.0, 45.0]);
    d.story_mut(sid).unwrap().paras[i - 1].para.keep_with_next = Some(1);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset(), "the table is set, as without the keep");
    assert_eq!(frames_of_para(&cs, i - 1), vec![ids[0]], "the heading stays in the first frame");
    assert_eq!(first_fragment_frame(&cs), 1, "the first row starts in the next frame, which is not left empty");
    assert!(cs.frames[0].lines.iter().filter(|l| l.para == i - 1).all(|l| l.keep_violation), "the broken keep is flagged");
}

#[test]
fn a_chain_at_a_frame_top_is_not_moved() {
    // The second frame would hold the heading and the first row.
    let (mut d, sid, ids, i) = text_then_table("Heading", &[48.0, 69.0, 48.0, 20.0], &[45.0, 45.0]);
    d.story_mut(sid).unwrap().paras[i - 1].para.keep_with_next = Some(1);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
    assert_eq!(frames_of_para(&cs, i - 1), vec![ids[0]], "the first frame is not left empty");
    assert!(first_fragment_frame(&cs) > 0);
}

#[test]
fn a_tracked_deleted_paragraph_does_not_pull_the_heading_forward() {
    let (mut d, sid, _, i) = text_then_table("One\nL1\u{2028}L2\nGone", &NO_ROOM_FOR_HEADING_AND_ROW, &[45.0, 45.0]);
    let st = d.story_mut(sid).unwrap();
    let gone = st.para_ranges()[i - 1].clone();
    st.format_chars(gone.start..gone.end + 1, |f| f.over.change = Some(designcraft_doc::ChangeMark::Deleted));
    st.paras[i - 2].para.keep_with_next = Some(1);
    let cs = compose_story(&d, sid, &ComposeOptions::default());
    assert!(!cs.is_overset());
}
