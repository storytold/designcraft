//! Pages with objects near their edges, and where a written PDF paints on them. Shared by the tests of
//! `BlankCheck` here and, for the prints whose effects are images, in designcraft-engine.

use designcraft_color::{Color, Swatch};
use designcraft_doc::{BlendSpace, Document, Fill, Item, ItemId, Shape, build::NewDocument};
use designcraft_geom::{PathData, Point, Rect, SubPath, shapes};
use hayro_interpret::hayro_syntax::Pdf;
use kurbo::Shape as _;

pub const WIDTH: f64 = 200.0;
pub const HEIGHT: f64 = 200.0;
pub const BLEED: f64 = 18.0;
pub const INK: &str = "Ink";

/// The boxes of everything each page of `pdf` paints, inside the boxes of the clips around it, from
/// the top left corner of the page `height` tall.
pub fn painted(pdf: &[u8], height: f64) -> Vec<Vec<Rect>> {
    use hayro_interpret::font::Glyph;
    use hayro_interpret::{
        BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
        StrokeProps, interpret_page,
    };
    #[derive(Default)]
    struct Marks {
        clips: Vec<Rect>,
        marks: Vec<Rect>,
    }
    impl Marks {
        fn add(&mut self, r: Rect) {
            let clipped = self.clips.iter().fold(r, |r, clip| r.intersect(*clip));
            if clipped.width() > 0.0 && clipped.height() > 0.0 {
                self.marks.push(clipped);
            }
        }
        fn stroke(&mut self, path: &kurbo::BezPath, at: kurbo::Affine, p: &StrokeProps) {
            let style =
                kurbo::Stroke::new(f64::from(p.line_width)).with_join(p.line_join).with_caps(p.line_cap).with_miter_limit(f64::from(p.miter_limit));
            let outline = kurbo::stroke(path.iter(), &style, &kurbo::StrokeOpts::default(), 0.05);
            if !outline.elements().is_empty() {
                self.add((at * outline).bounding_box());
            }
        }
    }
    impl Device<'_> for Marks {
        fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
        fn set_blend_mode(&mut self, _: BlendMode) {}
        fn draw_path(&mut self, path: &kurbo::BezPath, at: kurbo::Affine, _: &Paint<'_>, mode: &PathDrawMode) {
            match mode {
                PathDrawMode::Fill(_) => self.add((at * path.clone()).bounding_box()),
                PathDrawMode::Stroke(props) => self.stroke(path, at, props),
            }
        }
        fn push_clip_path(&mut self, clip: &ClipPath) {
            self.clips.push(clip.path.bounding_box());
        }
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
        fn draw_glyph(&mut self, glyph: &Glyph<'_>, at: kurbo::Affine, own: kurbo::Affine, _: &Paint<'_>, mode: &GlyphDrawMode) {
            // A glyph without an outline leaves a mark too, unless it is a space.
            let em = kurbo::Rect::new(0.0, 0.0, 1000.0, 1000.0).to_path(0.1);
            let outline = own
                * match glyph {
                    Glyph::Outline(glyph) if !glyph.outline().elements().is_empty() => glyph.outline(),
                    _ if glyph.as_unicode().is_none_or(|c| matches!(c, hayro_cmap::BfString::Char(c) if c.is_whitespace())) => return,
                    _ => em,
                };
            match mode {
                GlyphDrawMode::Fill => self.add((at * outline).bounding_box()),
                GlyphDrawMode::Stroke(props) => self.stroke(&outline, at, props),
                GlyphDrawMode::Invisible | GlyphDrawMode::Clip => {}
            }
        }
        // The whole placed box, see-through pixels included.
        fn draw_image(&mut self, image: Image<'_, '_>, at: kurbo::Affine) {
            self.add(at.transform_rect_bbox(kurbo::Rect::new(0.0, 0.0, f64::from(image.width()), f64::from(image.height()))));
        }
        fn pop_clip_path(&mut self) {
            self.clips.pop();
        }
        fn pop_transparency_group(&mut self) {}
    }
    let pdf = Pdf::new(pdf.to_vec()).expect("a PDF");
    let cache = InterpreterCache::new();
    let page = |page| {
        let down = kurbo::Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, height]);
        let mut ctx = Context::new(down, kurbo::Rect::new(-1e4, -1e4, 1e4, 1e4), &cache, pdf.xref(), InterpreterSettings::default());
        let mut marks = Marks::default();
        interpret_page(page, &mut ctx, &mut marks);
        marks.marks
    };
    pdf.pages().iter().map(page).collect()
}

/// Whether one of `marks` shows in `area`, by more than rounding.
pub fn shows_in(marks: &[Rect], area: Rect) -> bool {
    marks.iter().map(|m| m.intersect(area)).any(|m| m.width() > 0.05 && m.height() > 0.05)
}

pub fn shape(doc: &mut Document, path: PathData) -> Item {
    Item::new(ItemId(doc.alloc()), doc.default_layer(), Shape::Path, path)
}

pub fn filled(doc: &mut Document, rect: Rect) -> Item {
    let mut item = shape(doc, shapes::rectangle(rect));
    item.fill = Fill::swatch(INK);
    item
}

/// A document with a spread of two facing pages for each of `cases` cases, after its first page.
pub fn document(cases: usize) -> Document {
    let new = NewDocument { width: WIDTH, height: HEIGHT, pages: 2 * cases + 1, facing_pages: true, bleed: [BLEED; 4], ..Default::default() };
    let mut doc = Document::new(&new);
    doc.settings.blend_space = BlendSpace::Rgb;
    doc.swatches.push(Swatch::color(INK, Color::rgb(0.8, 0.1, 0.1)));
    doc
}

/// Outlines as wide as the box `r`: a rectangle, a diamond and a needle whose points make miters 3.5
/// and 8 times as long as the stroke is wide (within and past the default miter limit of 4), and a line.
pub fn outlines(r: Rect) -> [(&'static str, PathData); 4] {
    let middle = r.center();
    let diamond = |half: f64| {
        let (top, bottom) = (Point::new(middle.x, middle.y - half), Point::new(middle.x, middle.y + half));
        let points = [Point::new(r.x0, middle.y), top, Point::new(r.x1, middle.y), bottom];
        PathData::single(SubPath::polyline(&points, true))
    };
    let half = |ratio: f64| (1.0 / ratio).asin().tan() * r.width() / 2.0;
    [
        ("box", shapes::rectangle(r)),
        ("diamond", diamond(half(3.5))),
        ("needle", diamond(half(8.0))),
        ("line", shapes::line(Point::new(r.x0, middle.y), Point::new(r.x1, middle.y))),
    ]
}

/// Where an object lies on a spread of two pages, the spine at 200.
pub const PLACES: [(&str, Rect); 9] = [
    ("on the page", Rect::new(240.0, 60.0, 300.0, 100.0)),
    ("on the facing page", Rect::new(60.0, 60.0, 120.0, 100.0)),
    ("across the spine", Rect::new(160.0, 60.0, 240.0, 100.0)),
    ("up to the spine", Rect::new(140.0, 60.0, 200.0, 100.0)),
    ("just before the spine", Rect::new(182.0, 60.0, 196.0, 100.0)),
    ("in the bleed", Rect::new(404.0, 60.0, 417.0, 100.0)),
    ("above the page", Rect::new(240.0, -17.0, 300.0, -4.0)),
    // Near enough for the writer not to skip an object with a thin stroke, and farther from the page
    // than 10 times that stroke's own weight.
    ("beyond the bleed, on the right", Rect::new(420.5, 40.0, 520.5, 98.0)),
    ("beyond the bleed, on the left", Rect::new(-120.5, 40.0, -20.5, 98.0)),
];

/// The spread, the page on it and the case of every page but the first.
pub fn pages(names: &[(String, usize)]) -> impl Iterator<Item = (usize, usize, usize, &(String, usize))> {
    names.iter().enumerate().flat_map(|(i, name)| [0, 1].map(|pi| (2 * i + 1 + pi, i + 1, pi, name)))
}
