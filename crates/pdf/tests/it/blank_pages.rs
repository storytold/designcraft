//! `BlankCheck` against the writer: a page it calls blank has nothing drawn on it. The pages are
//! written by the real exports and read back with a device that records where they paint.

use std::sync::Arc;

use designcraft_color::{Color, Swatch};
use designcraft_compose::Cache;
use designcraft_doc::anchored::AnchorRelative;
use designcraft_doc::{
    AnchorPosition, AnchoredObject, Arrowhead, Cap, Content, Document, Fill, Item, ItemId, PageId, ParaFormat, PathType, Shape, SpreadId, SpreadRef,
    Story, StoryId, Stroke, StrokeAlign, StrokeType, Table, build::NewDocument,
};
use designcraft_geom::{Affine, PathData, Point, Rect, SubPath, shapes};
use designcraft_pdf::{BlankCheck, BookletKind, BookletOptions, PdfOptions, export_pdf, plan_booklet, write_booklet};

use crate::blank_pages_support::{BLEED, HEIGHT, INK, PLACES, WIDTH, document, filled, outlines, pages, painted, shape, shows_in};

fn add_text(doc: &mut Document, at: SpreadRef, rect: Rect, text: &str) -> (ItemId, StoryId) {
    doc.add_text_frame(at, rect, doc.default_layer(), text, ParaFormat::default()).unwrap()
}

fn restyle(doc: &mut Document, story: StoryId, change: fn(&mut designcraft_doc::CharAttrs)) {
    doc.story_mut(story).unwrap().chars.iter_mut().for_each(|run| change(&mut run.format.over));
}

fn hold(doc: &mut Document, at: SpreadRef, holder: Option<Shape>, rect: Rect, child: Item) {
    let mut item = shape(doc, shapes::rectangle(rect));
    item.shape = holder.unwrap_or(Shape::Rectangle);
    item.content = Content::Group { items: vec![Arc::new(child)] };
    doc.insert_item(at, item, None).unwrap();
}

fn anchor(doc: &mut Document, at: SpreadRef, rect: Rect, x_offset: f64) {
    let child = filled(doc, Rect::new(0.0, 0.0, 30.0, 20.0));
    let (_, story) = add_text(doc, at, rect, "x");
    let position = AnchorPosition::Custom {
        x_relative: AnchorRelative::TextFrame,
        y_relative: AnchorRelative::TextFrame,
        x_offset,
        y_offset: 0.0,
        object_point: 0,
        ref_point: 0,
        keep_within_column: false,
        spine_relative: false,
    };
    doc.story_mut(story).unwrap().insert_object(0, AnchoredObject::new(child, position));
}

fn about(centre: Point, scale: f64) -> Affine {
    Affine::translate(centre.to_vec2()) * Affine::scale(scale) * Affine::translate(-centre.to_vec2())
}

/// A stroked needle as large as `rect` once its own transform has made it `scale` times larger, and
/// its stroke with it: the points reach farther than 10 times the weight the stroke is set to.
fn stroked_small(doc: &mut Document, rect: Rect, scale: f64) -> Item {
    let small = about(rect.center(), 1.0 / scale).transform_rect_bbox(rect);
    let [_, _, (_, needle), _] = outlines(small);
    let mut item = shape(doc, needle);
    item.stroke = Stroke { swatch: INK.into(), weight: 2.0, miter_limit: 9.0, ..Stroke::default() };
    item.xf = about(rect.center(), scale);
    item
}

type Put = fn(&mut Document, SpreadRef, Rect);

/// Kinds of object, each put on a spread with the given box.
const OBJECTS: [(&str, Put); 17] = [
    ("fill", |doc, at, rect| {
        let item = filled(doc, rect);
        doc.insert_item(at, item, None).unwrap();
    }),
    ("ellipse", |doc, at, rect| {
        let mut item = shape(doc, shapes::ellipse(rect));
        item.fill = Fill::swatch(INK);
        doc.insert_item(at, item, None).unwrap();
    }),
    ("group", |doc, at, rect| {
        let child = filled(doc, rect);
        hold(doc, at, Some(Shape::Group), rect, child);
    }),
    ("pasted into a frame", |doc, at, rect| {
        let child = filled(doc, rect.inflate(80.0, 80.0));
        hold(doc, at, None, rect, child);
    }),
    ("shadow", |doc, at, rect| {
        let mut item = filled(doc, rect);
        item.effects.drop_shadow.on = true;
        item.effects.drop_shadow.distance = 15.0;
        doc.insert_item(at, item, None).unwrap();
    }),
    ("text", |doc, at, rect| {
        add_text(doc, at, rect, "fgx");
    }),
    ("underlined tab", |doc, at, rect| {
        let (_, story) = add_text(doc, at, rect, "\t");
        restyle(doc, story, |a| a.underline = Some(true));
    }),
    ("outlined text", |doc, at, rect| {
        let (_, story) = add_text(doc, at, rect, "x");
        restyle(doc, story, |a| (a.stroke, a.stroke_weight) = (Some(INK.into()), Some(12.0)));
    }),
    ("slanted text", |doc, at, rect| {
        let (_, story) = add_text(doc, at, rect, "fx");
        restyle(doc, story, |a| (a.skew, a.baseline_shift) = (Some(60.0), Some(12.0)));
    }),
    ("vertical text", |doc, at, rect| {
        let (_, story) = add_text(doc, at, rect, "x縦");
        doc.story_mut(story).unwrap().vertical = true;
    }),
    ("turned text frame", |doc, at, rect| {
        let (frame, _) = add_text(doc, at, rect, "xx");
        doc.item_mut(frame).unwrap().xf = Affine::rotate_about(0.6, rect.center());
    }),
    ("type on a path", |doc, at, rect| {
        let (frame, _) = add_text(doc, at, rect, "fgx");
        let item = doc.item_mut(frame).unwrap();
        item.path = shapes::line(Point::new(rect.x0, rect.y1), Point::new(rect.x1, rect.y1));
        item.text_frame_mut().unwrap().options.path = Some(PathType::default());
    }),
    ("table", |doc, at, rect| {
        let (_, story) = add_text(doc, at, rect, "");
        let table = Table::new(1, 1, 2, 0, 0, rect.width() + 20.0);
        doc.story_mut(story).unwrap().insert_table(0, table);
    }),
    ("scaled object", |doc, at, rect| {
        let item = stroked_small(doc, rect, 3.0);
        doc.insert_item(at, item, None).unwrap();
    }),
    ("scaled group", |doc, at, rect| {
        let mut group = shape(doc, shapes::rectangle(rect));
        group.shape = Shape::Group;
        group.xf = about(rect.center(), 2.0);
        // Half the size in the group, and half of that in itself.
        let half = about(rect.center(), 0.5).transform_rect_bbox(rect);
        group.content = Content::Group { items: vec![Arc::new(stroked_small(doc, half, 2.0))] };
        doc.insert_item(at, group, None).unwrap();
    }),
    ("object anchored to the left", |doc, at, rect| anchor(doc, at, rect, -45.0)),
    ("object anchored to the right", |doc, at, rect| anchor(doc, at, rect, 45.0)),
];

/// The strokes, each drawn along the four `outlines`.
fn strokes() -> Vec<(&'static str, Stroke)> {
    let stroke = |weight: f64, align: StrokeAlign, kind: StrokeType| Stroke { swatch: INK.into(), weight, align, kind, ..Stroke::default() };
    use StrokeAlign::{Center, Inside, Outside};
    let dashes = || StrokeType::Dashed { pattern: vec![6.0, 3.0] };
    vec![
        ("centred", stroke(4.0, Center, StrokeType::Solid)),
        ("inside", stroke(4.0, Inside, StrokeType::Solid)),
        ("outside", stroke(4.0, Outside, StrokeType::Solid)),
        ("heavy", stroke(20.0, Center, StrokeType::Solid)),
        ("heavy, long miters", Stroke { miter_limit: 12.0, ..stroke(20.0, Outside, StrokeType::Solid) }),
        ("dashed, projecting caps", Stroke { cap: Cap::Projecting, ..stroke(8.0, Center, dashes()) }),
        ("dotted", stroke(8.0, Center, StrokeType::Dotted)),
        ("striped", stroke(12.0, Inside, StrokeType::ThickThin)),
        ("wavy", stroke(12.0, Center, StrokeType::Wavy)),
        ("hashed, gap colour", Stroke { gap_swatch: INK.into(), ..stroke(8.0, Outside, StrokeType::Hashed) }),
        ("dashed, gap colour", Stroke { gap_swatch: INK.into(), ..stroke(8.0, Center, dashes()) }),
        ("striped without bands", stroke(10.0, Outside, StrokeType::Stripes { bands: Vec::new() })),
        ("arrowheads", Stroke { start: Arrowhead::Triangle, end: Arrowhead::Barbed, ..stroke(5.0, Center, StrokeType::Solid) }),
    ]
}

/// A document with a spread of two pages for every case, after its first page: each kind of object
/// at each place, on the spread itself and (`OBJECTS` only) on a parent page. Gives what lies on
/// each spread, and the spread's place on `PLACES`.
fn corpus() -> (Document, Vec<(String, usize)>) {
    let strokes = strokes();
    let cases = PLACES.len() * (2 * OBJECTS.len() + 4 * strokes.len());
    let mut doc = document(cases);
    let mut names = Vec::new();
    for (at, (place, rect)) in PLACES.iter().enumerate() {
        for (kind, put) in OBJECTS {
            let own = SpreadRef::Doc(names.len() + 1);
            put(&mut doc, own, *rect);
            names.push((format!("{kind} {place}"), at));
            // A parent of its own for the next spread.
            let mut parent = (*doc.parents[0]).clone();
            parent.id = SpreadId(doc.alloc());
            parent.pages.iter_mut().for_each(|page| page.id = PageId(doc.alloc()));
            let id = parent.id;
            doc.parents.push(Arc::new(parent));
            let last = SpreadRef::Parent(doc.parents.len() - 1);
            put(&mut doc, last, *rect);
            let spread = Arc::make_mut(&mut doc.spreads[names.len() + 1]);
            spread.pages.iter_mut().for_each(|page| page.parent = Some(id));
            names.push((format!("{kind} {place}, on the parent"), at));
        }
        for (kind, stroke) in &strokes {
            for (outline, path) in outlines(*rect) {
                let mut item = shape(&mut doc, path);
                item.stroke = stroke.clone();
                doc.insert_item(SpreadRef::Doc(names.len() + 1), item, None).unwrap();
                names.push((format!("{outline}, {kind} stroke, {place}"), at));
            }
        }
    }
    assert_eq!(names.len(), cases);
    (doc, names)
}

#[test]
fn a_blank_page_has_nothing_drawn_on_it() {
    let (doc, names) = corpus();
    let cache = Cache::new();
    let mut check = BlankCheck::new(&doc, &cache);
    let (mut blank, mut drawn) = (0, 0);
    let mut reaching = std::collections::HashSet::new();
    for (bleed, amount) in [(false, 0.0), (true, BLEED)] {
        let pdf = export_pdf(&doc, &cache, &PdfOptions { bleed, ..Default::default() }).unwrap();
        let marks = painted(&pdf, HEIGHT + 2.0 * amount);
        for (abs, si, pi, (name, place)) in pages(&names) {
            let trim = doc.spreads[si].pages[pi].bounds();
            let clip = trim.inflate(amount, amount);
            // The page, and a strip in the bleed at its right, as a slug counts beside the page.
            let strip = Rect::new(trim.x1 + 2.0, trim.y0, trim.x1 + amount, trim.y1);
            let mut both = false;
            for (what, area) in [("page", trim), ("strip", strip)] {
                if area.width() <= 0.0 {
                    continue;
                }
                let on_sheet = area - clip.origin().to_vec2();
                let painted = shows_in(&marks[abs], on_sheet);
                let is_blank = check.is_blank(si, clip, &[area]);
                assert!(!(painted && is_blank), "bleed {amount}, {what} {pi} of the spread: {name}");
                both |= painted;
                if painted && what == "page" {
                    reaching.insert(name.as_str());
                }
                (blank, drawn) = (blank + usize::from(is_blank), drawn + usize::from(painted));
            }
            assert!(!(check.is_blank(si, clip, &[trim, strip]) && both), "{name}");
            // The generator puts something on the page it says.
            // A striped stroke without bands paints nothing.
            assert!(PLACES[*place].0 != "on the page" || pi == 0 || both || name.contains("without bands"), "{name} draws nothing");
        }
    }
    // The cases that a bound by the stroke's own weight and limit gets wrong do reach the page.
    for kind in ["scaled object", "scaled group", "needle, dashed, gap colour stroke,"] {
        for side in ["right", "left"] {
            let name = format!("{kind} beyond the bleed, on the {side}");
            assert!(reaching.contains(name.as_str()), "{name} doesn't reach the page");
        }
    }
    let all = 4 * names.len();
    assert!(blank > all / 4 && drawn > all / 4, "{blank} blank and {drawn} drawn of {all}");
}

/// The same for the cells of a booklet, whose pages reach into the gap between them.
#[test]
fn a_page_left_out_of_a_booklet_has_nothing_drawn_on_it() {
    let (doc, names) = corpus();
    let cache = Cache::new();
    let opts = |print_blank_pages: bool| BookletOptions {
        kind: BookletKind::PerfectBound,
        signature_size: Some(4),
        space_between: 40.0,
        bleed_between: 20.0,
        print_blank_pages,
        pdf: PdfOptions { bleed: true, ..Default::default() },
        ..Default::default()
    };
    let kept: std::collections::HashSet<usize> = plan_booklet(&doc, &cache, &opts(false)).unwrap().parts[0].pages.iter().copied().collect();
    let plan = plan_booklet(&doc, &cache, &opts(true)).unwrap();
    let marks = painted(&write_booklet(&doc, &cache, &opts(true), &plan).unwrap().bytes, plan.parts[0].sheet_size.1);
    let mut checked = 0;
    for (sheet, spread) in plan.spreads.iter().enumerate() {
        for (abs, area) in spread.cells.iter().zip(&spread.visible).filter_map(|(cell, area)| Some(((*cell)?, (*area)?))) {
            let name = abs.checked_sub(1).map_or("the first page", |i| names[i / 2].0.as_str());
            assert!(kept.contains(&abs) || !shows_in(&marks[sheet], area), "page {abs}: {name}");
            checked += 1;
        }
    }
    assert_eq!(checked, doc.page_count());
    assert!(kept.len() < doc.page_count() * 3 / 4, "{} pages kept", kept.len());
}

/// What prints nothing: frames without text, spaces, hidden and non-printing objects, guides, and
/// the page of a parent with nothing on it.
#[test]
fn pages_without_marks_are_blank() {
    let empty: [(&str, Put); 6] = [
        ("empty text frame", |doc, at, rect| {
            add_text(doc, at, rect, "");
        }),
        ("spaces", |doc, at, rect| {
            add_text(doc, at, rect, "  \t \u{2003}\n ");
        }),
        ("shape without colour", |doc, at, rect| {
            let item = shape(doc, shapes::rectangle(rect));
            doc.insert_item(at, item, None).unwrap();
        }),
        ("text without colour", |doc, at, rect| {
            let (_, story) = add_text(doc, at, rect, "x");
            restyle(doc, story, |a| a.fill = Some("[None]".into()));
        }),
        ("hidden", |doc, at, rect| {
            let mut item = filled(doc, rect);
            item.hidden = true;
            doc.insert_item(at, item, None).unwrap();
        }),
        ("non-printing", |doc, at, rect| {
            let mut item = filled(doc, rect);
            item.nonprinting = true;
            doc.insert_item(at, item, None).unwrap();
        }),
    ];
    let new = NewDocument { width: WIDTH, height: HEIGHT, pages: 3, ..Default::default() };
    let blank = |doc: &Document| {
        let trim = doc.spreads[1].pages[1].bounds();
        BlankCheck::new(doc, &Cache::new()).is_blank(1, trim.inflate(18.0, 18.0), &[trim])
    };
    let mut doc = Document::new(&new);
    doc.swatches.push(Swatch::color(INK, Color::rgb(0.8, 0.1, 0.1)));
    assert!(blank(&doc));
    for at in [SpreadRef::Doc(1), SpreadRef::Parent(0)] {
        for (kind, put) in empty {
            put(&mut doc, at, Rect::new(240.0, 60.0, 300.0, 100.0));
            assert!(blank(&doc), "{kind} at {at:?}");
        }
    }
    let item = filled(&mut doc, Rect::new(240.0, 60.0, 300.0, 100.0));
    doc.insert_item(SpreadRef::Doc(1), item, None).unwrap();
    assert!(!blank(&doc));
}

fn left_out(doc: &Document, opts: BookletOptions) -> Vec<Vec<usize>> {
    let opts = BookletOptions { print_blank_pages: false, ..opts };
    let plan = plan_booklet(doc, &Cache::new(), &opts).unwrap();
    plan.parts.into_iter().map(|part| part.pages).collect()
}

/// The point of a heavy stroke reaches onto the page from an object that ends outside the bleed.
#[test]
fn a_stroke_from_the_bleed_keeps_its_page() {
    let new = NewDocument { width: WIDTH, height: 300.0, pages: 3, facing_pages: true, ..Default::default() };
    let mut doc = Document::new(&new);
    doc.settings.bleed = [18.0; 4];
    let points = [Point::new(-125.0, 121.0), Point::new(-25.0, 150.0), Point::new(-125.0, 179.0)];
    let mut item = shape(&mut doc, PathData::single(SubPath::polyline(&points, true)));
    item.stroke = Stroke { swatch: "[Black]".into(), weight: 20.0, ..Stroke::default() };
    doc.insert_item(SpreadRef::Doc(1), item, None).unwrap();
    let opts = BookletOptions { parts: Some(vec![vec![1]]), pdf: PdfOptions { bleed: true, ..Default::default() }, ..Default::default() };
    assert_eq!(left_out(&doc, opts), [[1]]);
}

/// Every page of a document with a primary text frame holds a frame of one story; only those the
/// text reaches print something.
#[test]
fn pages_after_the_end_of_a_threaded_story_are_blank() {
    let mut doc = Document::new(&NewDocument { pages: 4, primary_text_frame: true, ..Default::default() });
    let story = doc.settings.primary_story.unwrap();
    assert!(left_out(&doc, BookletOptions::default()).is_empty());
    let frames = doc.story(story).unwrap().frames.clone();
    let text = doc.story_mut(story).unwrap();
    *text = Story::with_text(story, "x", ParaFormat::default());
    text.frames = frames;
    assert_eq!(left_out(&doc, BookletOptions::default()), [[0]]);
}
