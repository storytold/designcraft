//! Printer's marks, bleed and slug: the boxes and every stroke in the PDF against a model of the sheet worked out from the
//! options alone.

use craft_pdf::syntax::{Pdf, object::Rect as PdfRect, page::Page};
use designcraft_compose::Cache;
use designcraft_doc::{Document, build::NewDocument};
use designcraft_pdf::{
    BookletOptions, ColorConversion, MarkStyle, Marks, OutputSettings, PdfOptions, Slug, Standard, check_pdfx1a, check_pdfx4, export_booklet,
    export_pdf_with_report, print_margins,
};
use hayro_interpret::font::Glyph;
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, interpret_page,
};
use kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape as _};

/// Top, bottom, left, right, or top, bottom, inside, outside.
type Edges = [f64; 4];

const CROP: f64 = 18.0;
const SECOND_STROKE: f64 = 3.0 / 25.4 * 72.0;

/// What a page draws, y down from the top left corner of its media box.
#[derive(Default)]
struct Drawn {
    lines: Vec<(Point, Point)>,
    circles: Vec<Rect>,
    patches: Vec<Rect>,
    glyphs: Vec<Point>,
    text: String,
}

impl Device<'_> for Drawn {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, path: &BezPath, to_page: Affine, _: &Paint<'_>, mode: &PathDrawMode) {
        let path = to_page * path.clone();
        if matches!(mode, PathDrawMode::Fill(_)) {
            return self.patches.push(path.bounding_box());
        }
        let mut parts: Vec<BezPath> = Vec::new();
        for el in path.elements() {
            if matches!(el, PathEl::MoveTo(_)) {
                parts.push(BezPath::new());
            }
            parts.last_mut().unwrap().push(*el);
        }
        for part in parts {
            match part.elements() {
                [PathEl::MoveTo(a), PathEl::LineTo(b)] => self.lines.push((*a, *b)),
                [PathEl::MoveTo(_)] => {}
                _ => self.circles.push(part.bounding_box()),
            }
        }
    }
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
    fn draw_glyph(&mut self, glyph: &Glyph<'_>, to_page: Affine, in_text: Affine, _: &Paint<'_>, _: &GlyphDrawMode) {
        self.glyphs.push(to_page * in_text * Point::ZERO);
        match glyph.as_unicode() {
            Some(hayro_cmap::BfString::Char(c)) => self.text.push(c),
            Some(hayro_cmap::BfString::String(s)) => self.text.push_str(&s),
            None => self.text.push('\u{FFFD}'),
        }
    }
    fn draw_image(&mut self, _: Image<'_, '_>, _: Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// The media, bleed and trim boxes of `page`, y down from the top left corner of the media box; a box it lacks is `None`.
fn boxes(page: &Page<'_>) -> [Option<Rect>; 3] {
    let media = page.raw().get::<PdfRect>(b"MediaBox".as_slice()).unwrap();
    [b"MediaBox".as_slice(), b"BleedBox", b"TrimBox"].map(|key| {
        let r = page.raw().get::<PdfRect>(key)?;
        Some(Rect::new(r.x0 - media.x0, media.y1 - r.y1, r.x1 - media.x0, media.y1 - r.y0))
    })
}

fn drawn(pdf: &Pdf) -> Vec<(Drawn, [Option<Rect>; 3])> {
    let cache = InterpreterCache::new();
    let pages = pdf.pages();
    let read = pages.iter().map(|page| {
        let boxes = boxes(page);
        let media = boxes[0].unwrap();
        let y_down = Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, media.height()]);
        let mut ctx = Context::new(y_down, media, &cache, pdf.xref(), InterpreterSettings::default());
        let mut out = Drawn::default();
        interpret_page(page, &mut ctx, &mut out);
        (out, boxes)
    });
    read.collect()
}

fn near(a: Rect, b: Rect) -> bool {
    [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1].iter().all(|d| d.abs() < 0.01)
}

fn within(inner: Rect, outer: Rect) -> bool {
    near(inner.union(outer), outer)
}

/// Whether `a` and `b` share more than an edge.
fn overlap(a: Rect, b: Rect) -> bool {
    a.x0 < b.x1 - 0.01 && b.x0 < a.x1 - 0.01 && a.y0 < b.y1 - 0.01 && b.y0 < a.y1 - 0.01
}

fn grown(r: Rect, [top, bottom, left, right]: Edges) -> Rect {
    Rect::new(r.x0 - left, r.y0 - top, r.x1 + right, r.y1 + bottom)
}

/// `amounts` (top, bottom, inside, outside) by the left and right edge of the sheet showing the page numbers `first` to
/// `last`: a page's inside is at the spine, which is on the left of an odd page in a book bound on the left.
fn by_side(amounts: Edges, first: usize, last: usize, facing: bool, right_to_left: bool) -> Edges {
    let [top, bottom, inside, outside] = amounts;
    let spine_on_left = |page: usize| !facing || (page % 2 == 1) != right_to_left;
    // The page on the left of a spread is the later one in a book bound on the right.
    let (left_page, right_page) = if right_to_left { (last, first) } else { (first, last) };
    let left = if spine_on_left(left_page) { inside } else { outside };
    let right = if spine_on_left(right_page) { outside } else { inside };
    [top, bottom, left, right]
}

/// The strokes at the corners of `at`, `len` long from `gap` past `trim`, as sets of end points.
fn corners(trim: Rect, at: Rect, gap: f64, len: f64) -> Vec<Rect> {
    let mut out = Vec::new();
    for y in [at.y0, at.y1] {
        out.push(Rect::new(trim.x0 - gap - len, y, trim.x0 - gap, y));
        out.push(Rect::new(trim.x1 + gap, y, trim.x1 + gap + len, y));
    }
    for x in [at.x0, at.x1] {
        out.push(Rect::new(x, trim.y0 - gap - len, x, trim.y0 - gap));
        out.push(Rect::new(x, trim.y1 + gap, x, trim.y1 + gap + len));
    }
    out
}

/// The middles of the band of marks on each side of `trim`.
fn middles(trim: Rect, gap: f64) -> [Point; 4] {
    let (c, d) = (trim.center(), gap + CROP / 2.0);
    [Point::new(c.x, trim.y0 - d), Point::new(c.x, trim.y1 + d), Point::new(trim.x0 - d, c.y), Point::new(trim.x1 + d, c.y)]
}

/// Which sides (as [`middles`]) are long enough for a mark in their middle that clears the ones at their ends.
fn long_enough(marks: &Marks, trim: Rect) -> [bool; 4] {
    let mark = 16.8 + marks.weight.max(0.05);
    [trim.width(), trim.width(), trim.height(), trim.height()].map(|side| side >= mark)
}

/// The strokes `marks` has beside the crosses of its registration marks.
fn strokes(marks: &Marks, trim: Rect, bleed: Rect, gap: f64) -> Vec<Rect> {
    let mut out = Vec::new();
    if marks.crop {
        out.extend(corners(trim, trim, gap, CROP));
    }
    if marks.bleed && bleed != trim {
        out.extend(corners(trim, bleed, gap, CROP / 2.0));
    }
    if marks.crop && marks.style == MarkStyle::Japanese {
        out.extend(corners(trim, trim.inflate(SECOND_STROKE, SECOND_STROKE), gap, CROP));
        let half = CROP / 2.0;
        let along = [(0.0, half), (0.0, half), (half, 0.0), (half, 0.0)];
        for ((m, (dx, dy)), fits) in middles(trim, gap).iter().zip(along).zip(long_enough(marks, trim)) {
            if fits {
                out.push(Rect::new(m.x - dx, m.y - dy, m.x + dx, m.y + dy));
            }
        }
    }
    out
}

/// The next of a fixed run of numbers from 0 to `n` - 1.
fn pick(state: &mut u64, n: u64) -> u64 {
    *state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    (*state >> 33) % n
}

/// The strokes drawn are those of the model, each registration mark's cross and circle in the middle of its side.
fn check_strokes(drawn: &Drawn, marks: &Marks, trim: Rect, bleed: Rect, gap: f64, context: &str) {
    let mut expected = strokes(marks, trim, bleed, gap);
    let lines: Vec<Rect> = drawn.lines.iter().map(|(a, b)| Rect::from_points(*a, *b)).collect();
    let targets: Vec<Point> = middles(trim, gap)
        .into_iter()
        .zip(long_enough(marks, trim))
        .filter_map(|(middle, fits)| (marks.registration && fits).then_some(middle))
        .collect();
    assert_eq!(lines.len(), expected.len() + 2 * targets.len(), "{context}");
    for line in &lines {
        let at = expected.iter().position(|e| near(*e, *line));
        match at {
            Some(at) => {
                expected.swap_remove(at);
            }
            // One of a cross's two, centred on its side.
            None => assert!(targets.iter().any(|m| (*m - line.center()).hypot() < 0.01), "{line:?} of {context}"),
        }
    }
    assert!(expected.is_empty(), "{expected:?} missing in {context}");
    assert_eq!(drawn.circles.len(), targets.len(), "{context}");
    for middle in &targets {
        assert!(drawn.circles.iter().any(|circle| (circle.center() - *middle).hypot() < 0.02), "no target at {middle:?} of {context}");
    }
}

/// Nothing of any mark is in the bleed or off the sheet; the color bars and the page information stay off the registration
/// marks, and the page information between the crop marks and off the middle where a mark stands there.
fn check_room(drawn: &Drawn, marks: &Marks, [media, bleed, trim]: [Rect; 3], context: &str) {
    let bars = &drawn.patches;
    let targets = if marks.registration { drawn.circles.clone() } else { Vec::new() };
    let text = drawn.glyphs.iter().map(|at| Rect::from_origin_size(*at, (0.1, 0.1)));
    for mark in drawn
        .lines
        .iter()
        .map(|(a, b)| Rect::from_points(*a, *b))
        .chain(drawn.circles.iter().copied())
        .chain(bars.iter().copied())
        .chain(text.clone())
    {
        let mark = mark.inflate(0.005, 0.005);
        assert!(!overlap(mark, bleed) && within(mark, media.inflate(0.01, 0.01)), "{mark:?} of {context}");
    }
    assert!(bars.iter().copied().chain(text).all(|mark| !targets.iter().any(|target| overlap(mark, *target))), "{context}");
    assert!(marks.page_info || drawn.glyphs.is_empty(), "{context}");
    assert!(!marks.page_info || trim.width() < 119.0 || drawn.glyphs.len() > 3, "{context}");
    let centred = marks.registration || (marks.crop && marks.style == MarkStyle::Japanese);
    let end = if centred && long_enough(marks, trim)[1] { trim.center().x } else { trim.x1 - CROP };
    assert!(drawn.glyphs.iter().all(|at| at.x > trim.x0 + CROP - 0.01 && at.x < end), "{context}");
}

/// Random marks, offsets, bleeds, slugs, page sizes and bindings.
#[test]
fn every_sheet_holds_its_marks_outside_the_bleed() {
    let mut state = 7u64;
    let mut patches_seen = [false; 2];
    for case in 0..400 {
        let r = &mut state;
        let mut edges = |from: &[f64]| -> Edges { std::array::from_fn(|_| from[pick(r, from.len() as u64) as usize]) };
        let (doc_bleed, doc_slug) = (edges(&[0.0, 5.0, 9.0, 12.0, 31.0]), edges(&[0.0, 4.0, 28.0, 60.0]));
        let (own_bleed, own_slug) = (edges(&[0.0, 3.0, 8.504, 14.173, 40.0]), edges(&[0.0, 10.0, 40.0, 300.0]));
        let (facing, right_to_left, spreads) = (pick(r, 2) == 1, pick(r, 2) == 1, pick(r, 2) == 1);
        let right_to_left = facing && right_to_left;
        let width = [12.0, 60.0, 120.0, 300.0, 595.0][pick(r, 5) as usize];
        let new = NewDocument { width, height: 200.0, pages: 3, facing_pages: facing, right_to_left_binding: right_to_left, ..Default::default() };
        let mut doc = Document::new(&new);
        (doc.settings.bleed, doc.settings.slug) = (doc_bleed, doc_slug);
        doc.title = "A title far longer than the room there is under a page that is not very wide".into();
        let marks = Marks {
            crop: pick(r, 2) == 1,
            bleed: pick(r, 2) == 1,
            registration: pick(r, 2) == 1,
            color_bars: pick(r, 2) == 1,
            page_info: pick(r, 2) == 1,
            style: if pick(r, 2) == 1 { MarkStyle::Japanese } else { MarkStyle::Default },
            weight: [0.01, 0.25, 1.0, 6.0][pick(r, 4) as usize],
            offset: [0.0, 6.0, 12.0, 145.0, 720.0][pick(r, 5) as usize],
        };
        let marks = if pick(r, 5) == 0 { Marks { offset: marks.offset, ..Marks::NONE } } else { marks };
        let (bleed, bleed_override, bleed_used) = match pick(r, 3) {
            0 => (false, None, [0.0; 4]),
            1 => (true, None, doc_bleed),
            _ => (true, Some(own_bleed), own_bleed),
        };
        let (slug, slug_used) = match pick(r, 3) {
            0 => (Slug::Off, None),
            1 => (Slug::Document, Some(doc_slug)),
            _ => (Slug::Own(own_slug), Some(own_slug)),
        };
        let srgb = pick(r, 4) == 0;
        let output = if srgb {
            OutputSettings { conversion: ColorConversion::Destination, destination: designcraft_color::cms::SRGB.into(), ..Default::default() }
        } else {
            OutputSettings::default()
        };
        let opts = PdfOptions { marks, bleed, bleed_override, slug, spreads, output, ..Default::default() };
        let context =
            format!("case {case}: {width} pt, facing {facing}, right to left {right_to_left}, bleed {doc_bleed:?}, slug {doc_slug:?}, {opts:?}");
        let report = export_pdf_with_report(&doc, &Cache::new(), &opts).unwrap();
        let sheets: Vec<(usize, usize)> = if spreads && facing { vec![(1, 1), (2, 3)] } else { vec![(1, 1), (2, 2), (3, 3)] };
        let pages = drawn(&Pdf::new(report.bytes).unwrap());
        assert_eq!(pages.len(), sheets.len(), "{context}");
        let (mut shortened, mut too_short) = (false, false);
        for ((drawn, boxes), (first, last)) in pages.into_iter().zip(sheets) {
            let [Some(media), Some(bleed), Some(trim)] = boxes else { panic!("a box is missing: {context}") };
            // The boxes.
            let sides = by_side(bleed_used, first, last, facing, right_to_left);
            let slug_sides = slug_used.map(|slug| by_side(slug, first, last, facing, right_to_left));
            let gap = sides.into_iter().fold(marks.offset, f64::max);
            let band = if marks.any() { trim.inflate(gap + CROP, gap + CROP) } else { trim };
            let slug_box = slug_sides.map_or(bleed, |slug| grown(trim, slug).union(bleed));
            assert!((trim.width() - width * (last - first + 1) as f64).abs() < 0.01, "{context}");
            assert!(near(bleed, grown(trim, sides)), "bleed {bleed:?} around {trim:?} of {context}");
            assert!(near(media, slug_box.union(band)), "media {media:?} around {trim:?} of {context}");
            assert!(near(media, grown(trim, print_margins(&marks, sides, slug_sides))), "margins of {context}");
            check_strokes(&drawn, &marks, trim, bleed, gap, &context);
            // The bars: square, the colors short of the middle and the grays past it.
            let bars = &drawn.patches;
            assert!((marks.color_bars && !srgb) || bars.is_empty(), "{} bars in {context}", bars.len());
            assert!(bars.iter().all(|bar| bar.x0 >= trim.x0 && bar.x1 <= trim.x1), "{context}");
            let colors: Vec<_> = bars.iter().filter(|bar| bar.x1 <= trim.center().x).collect();
            let grays: Vec<_> = bars.iter().filter(|bar| bar.x1 > trim.center().x).collect();
            assert!(grays.iter().all(|bar| bar.x0 >= trim.center().x), "a bar on the middle of {context}");
            let whole = colors.len() == 7 && grays.len() == 9;
            assert!(colors.len() <= 7 && grays.len() <= 9, "{} and {} bars in {context}", colors.len(), grays.len());
            assert!(bars.iter().all(|bar| (bar.width() - bar.height()).abs() < 0.01), "{context}");
            shortened |= !whole;
            too_short |= long_enough(&marks, trim).contains(&false);
            if marks.color_bars && !srgb {
                assert!(whole || trim.width() < 299.0, "{} bars in {context}", bars.len());
                patches_seen[usize::from(whole)] = true;
            }
            check_room(&drawn, &marks, [media, bleed, trim], &context);
        }
        let warned = |part: &str| report.warnings.iter().any(|w| w.contains(part));
        assert_eq!(warned("left out of RGB"), marks.color_bars && srgb, "{:?} {context}", report.warnings);
        let centred = marks.registration || (marks.crop && marks.style == MarkStyle::Japanese);
        assert_eq!(warned("center marks"), centred && too_short, "{:?} {context}", report.warnings);
        assert_eq!(warned("shortened"), marks.color_bars && !srgb && shortened, "{:?} {context}", report.warnings);
    }
    assert_eq!(patches_seen, [true; 2], "both a full and a shortened bar were seen");
}

/// A long title gives way to the page and the date, which stay whole on a sheet and on a business card; a short one is kept.
#[test]
fn page_information_keeps_the_page_and_the_date() {
    let line = |(width, height): (f64, f64), title: &str, marks: Marks| {
        let mut doc = Document::new(&NewDocument { width, height, pages: 2, facing_pages: false, ..Default::default() });
        doc.title = title.into();
        let opts = PdfOptions { marks, pages: Some(vec![1]), created: Some(0), ..Default::default() };
        let report = export_pdf_with_report(&doc, &Cache::new(), &opts).unwrap();
        let text = drawn(&Pdf::new(report.bytes).unwrap()).remove(0).0.text;
        text.split_whitespace().collect::<String>()
    };
    let end = "Page21970-01-0100:00UTC";
    let long = "Annual report of the regional association, final version for the printer ".repeat(4);
    for size in [(595.0, 842.0), (420.0, 595.0), (252.0, 144.0)] {
        for marks in [Marks::ALL, Marks { registration: true, ..Marks::ALL }, Marks { style: MarkStyle::Japanese, ..Marks::ALL }] {
            let text = line(size, &long, marks);
            assert!(text.ends_with(end), "{size:?} {marks:?}: {text}");
        }
        assert!(line(size, &long, Marks::ALL).starts_with("Annual"), "{size:?}");
        assert_eq!(line(size, "Card", Marks::ALL), format!("Card{end}"));
    }
}

/// Color bars and registration marks go into PDF/X as they are: all the bars, nothing the standard refuses and no warning
/// that the same file without marks doesn't have.
#[test]
fn color_bars_are_allowed_in_pdfx() {
    let doc = Document::new(&NewDocument { width: 595.0, height: 200.0, pages: 1, ..Default::default() });
    let marks = Marks { registration: true, color_bars: true, ..Marks::ALL };
    for standard in [Standard::PdfX4, Standard::PdfX1a] {
        let export = |marks: Marks| export_pdf_with_report(&doc, &Cache::new(), &PdfOptions { standard, marks, ..Default::default() }).unwrap();
        let (bare, marked) = (export(Marks::NONE), export(marks));
        assert_eq!(marked.warnings, bare.warnings, "{standard:?}");
        let found = if standard == Standard::PdfX4 { check_pdfx4(&marked.bytes) } else { check_pdfx1a(&marked.bytes) };
        assert!(found.is_empty(), "{standard:?}: {found:?}");
        let page = drawn(&Pdf::new(marked.bytes).unwrap()).remove(0).0;
        assert!(page.patches.len() >= 16, "{standard:?}: {} bars", page.patches.len());
    }
}

/// A booklet's sheet says where its printer spread is cut, on the paper it is scaled onto; without marks and bleed it has no
/// boxes to add.
#[test]
fn booklet_sheets_carry_the_trim_and_bleed_of_the_spread() {
    let mut doc = Document::new(&NewDocument { width: 100.0, height: 150.0, pages: 4, ..Default::default() });
    doc.settings.bleed = [9.0; 4];
    let export = |marks: Marks, bleed: bool| {
        let pdf = PdfOptions { marks, bleed, ..Default::default() };
        let opts = BookletOptions { pdf, paper: Some((160.0, 200.0)), landscape: Some(true), scale_to_fit: true, ..Default::default() };
        let bytes = export_booklet(&doc, &Cache::new(), &opts).unwrap().bytes;
        let pdf = Pdf::new(bytes).unwrap();
        drawn(&pdf).into_iter().map(|(_, boxes)| boxes).collect::<Vec<_>>()
    };
    for [media, bleed, trim] in export(Marks { crop: true, ..Marks::NONE }, true) {
        let (media, bleed, trim) = (media.unwrap(), bleed.unwrap(), trim.unwrap());
        assert!(near(media, Rect::new(0.0, 0.0, 200.0, 160.0)));
        let scale = trim.width() / 200.0;
        assert!(scale < 1.0 && (trim.height() / 150.0 - scale).abs() < 1e-4, "{trim:?}");
        assert!(near(bleed, trim.inflate(9.0 * scale, 9.0 * scale)) && within(bleed, media), "{bleed:?} {trim:?}");
        assert!((trim.center() - media.center()).hypot() < 0.01);
    }
    assert!(export(Marks::NONE, false).iter().all(|[_, bleed, trim]| bleed.is_none() && trim.is_none()));
}
