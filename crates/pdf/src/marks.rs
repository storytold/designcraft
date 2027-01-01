//! Printer's marks drawn around the page: crop and bleed marks, registration marks, color bars and a
//! page-information line. The lines and the text are in `[Registration]` (every plate), the color bars in
//! their own inks. The layout is craft-prepress's; this module paints it in the export's colours.

use craft_pdf::write::backend as krilla;
use craft_prepress::marks::{InfoLine, MarkOptions, Patch, Rect as PlainRect};
use designcraft_fonts::FontDb;
use designcraft_geom::{Affine, BezPath, Point, Rect, Shape, kurbo::Circle};
use krilla::num::NormalizedF32;
use krilla::paint::{LineCap, LineJoin, Stroke};
use krilla::surface::Surface;

use crate::export::{Exporter, MARK_LEN, Sheet, civil, mark_start, registration, solid_fill, to_path};
use crate::{MarkStyle, Marks, PdfOptions};

/// How far the second stroke of a Japanese crop mark sits outside the trim line (3 mm).
const DOUBLE_CROP_SHIFT: f64 = 3.0 * 72.0 / 25.4;

/// How far a registration mark's cross reaches from its middle.
const TARGET_ARM: f64 = MARK_LEN / 3.0 * 1.4;

/// The size of the page information where the line has no room at craft-prepress's.
const SMALL_INFO: f64 = 6.0;
/// The size of an ink's name on its plate: the page information's.
const INK_NAME_SIZE: f64 = 7.0;
/// Between the parts of the page information.
const INFO_GAP: &str = "    ";
/// The most of the page information's line that the name of a plate's ink takes.
const INK_NAME_SHARE: f64 = 0.4;

/// The gray tints of the color bars: 10 % to 90 % black.
const GRAY_STEPS: usize = 9;
/// The color bars: the process inks, their overprints and the gray tints.
const BARS: usize = 7 + GRAY_STEPS;

const CENTRES_LEFT_OUT: &str = "Registration and center marks are left out on page sides too short for them.";
/// The job's warnings about color bars.
const BARS_SHORTENED: &str = "Color bars are shortened to fit the page width.";
const BARS_LEFT_OUT: &str = "Color bars are left out of RGB output.";

/// Distances from a trim edge to the sheet edge that the bleed, the slug and the marks need (top, bottom,
/// left, right; points). `bleed` and `slug` are in the same order. Marks need the same on every side:
/// past the widest bleed.
pub fn print_margins(marks: &Marks, bleed: [f64; 4], slug: Option<[f64; 4]>) -> [f64; 4] {
    let bleed = bleed.map(|v| v.max(0.0));
    let reach = if marks.any() { mark_start(marks, bleed) + MARK_LEN } else { 0.0 };
    let slug = slug.unwrap_or_default();
    std::array::from_fn(|side| reach.max(bleed[side]).max(slug[side]))
}

/// What to know about the marks of an export with `opts` whose pages are `sheets`: the export warns of the same.
pub fn mark_warnings(opts: &PdfOptions, sheets: &[Sheet]) -> Vec<&'static str> {
    // How much has room depends on the page alone.
    let layouts: Vec<Layout> = sheets.iter().filter_map(|sh| lay_out(&opts.marks, sh.trim, sh.bleed, 0.0).ok()).collect();
    let mut out = Vec::new();
    if layouts.iter().any(|layout| layout.centres_left_out) {
        out.push(CENTRES_LEFT_OUT);
    }
    if opts.marks.color_bars && crate::rgb_output(opts) {
        out.push(BARS_LEFT_OUT);
    } else if layouts.iter().any(|layout| layout.shortened) {
        out.push(BARS_SHORTENED);
    }
    out
}

/// Where the marks of a sheet are, for a picture of them. Everything is in the sheet's own coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarkShapes {
    /// The strokes of crop, bleed, center and registration marks.
    pub lines: Vec<[Point; 2]>,
    /// The circles of registration marks: center and radius.
    pub circles: Vec<(Point, f64)>,
    /// The color bars with their ink: cyan, magenta, yellow, black.
    pub bars: Vec<(Rect, [f32; 4])>,
    /// The box around the page information.
    pub info: Option<Rect>,
    /// How wide the strokes are.
    pub weight: f64,
}

/// The marks an export with `opts` of a document titled `title` draws around `sheet`; none where it leaves them out.
pub fn mark_shapes(opts: &PdfOptions, sheet: &Sheet, title: &str) -> MarkShapes {
    let m = &opts.marks;
    let layout = if m.any() { lay_out(m, sheet.trim, sheet.bleed, sheet.mark_start(m)).ok() } else { None };
    let Some(layout) = layout else { return MarkShapes::default() };
    let info = m.page_info.then(|| {
        let InfoLine { origin: (x, y), size, max_width } = layout.info;
        // Every date is as wide as any other, but for a hair.
        let (text, size) = info_text(title, &page_part(sheet), Some(&date_part(0)), size, max_width - ink_name_width(opts, max_width));
        Rect::new(x, y - size * 0.75, x + text_width(&text, size), y + size * 0.25)
    });
    let bars = if crate::rgb_output(opts) { &[][..] } else { &layout.patches };
    MarkShapes {
        bars: bars.iter().map(|patch| (rect(patch.rect), patch.cmyk)).collect(),
        circles: layout.circles.iter().map(|circle| (circle.center, circle.radius)).collect(),
        lines: layout.lines,
        info: info.filter(|info| info.width() > 0.0),
        weight: weight(m),
    }
}

/// The room at the end of the page information's line for the longest of the ink names `names`: a job of plates sets
/// it as [`PdfOptions::ink_name_room`] and prints each plate's own name there.
pub fn ink_name_room<'a>(names: impl IntoIterator<Item = &'a str>) -> f64 {
    let widest = names.into_iter().map(|name| text_width(name, INK_NAME_SIZE)).fold(0.0, f64::max);
    if widest > 0.0 { widest + text_width(INFO_GAP, INK_NAME_SIZE) } else { 0.0 }
}

/// The outlines of the ink name `name` in the room that `opts` keep for it on `sheet`, from the top left corner of its
/// media box; none without page information or room.
pub fn ink_name(opts: &PdfOptions, sheet: &Sheet, name: &str) -> Option<BezPath> {
    let m = &opts.marks;
    if !m.page_info {
        return None;
    }
    let InfoLine { origin, max_width, .. } = lay_out(m, sheet.trim, sheet.bleed, sheet.mark_start(m)).ok()?.info;
    let width = ink_name_width(opts, max_width);
    let gap = text_width(INFO_GAP, INK_NAME_SIZE);
    let room = width - gap;
    let size = [INK_NAME_SIZE, SMALL_INFO].into_iter().find(|size| text_width(name, *size) <= room).unwrap_or(SMALL_INFO);
    let text = fitted(name, size, room);
    let at = Point::new(origin.0 + max_width - room - sheet.media.x0, origin.1 - sheet.media.y0);
    let path = outlines(&text, size, at);
    (!path.elements().is_empty()).then_some(path)
}

/// How much of the page information's line, `line` wide, the name of a plate's ink takes.
fn ink_name_width(opts: &PdfOptions, line: f64) -> f64 {
    opts.ink_name_room.clamp(0.0, line * INK_NAME_SHARE)
}

/// The marks of one sheet, in the coordinates of its trim.
struct Layout {
    lines: Vec<[Point; 2]>,
    circles: Vec<Circle>,
    patches: Vec<Patch>,
    /// Whether some of the color bars have no room.
    shortened: bool,
    /// Whether a side is too short for the mark in its middle.
    centres_left_out: bool,
    info: InfoLine,
}

/// `marks` around `trim`, starting `gap` from it.
///
/// Drawn on the layout of the pinned craft-prepress, which has neither the Japanese style nor offsets over 144 pt.
/// With storytold/craft-libs#10668 this becomes one `craft_prepress::marks::Marks::new` with `style` and `offset`.
fn lay_out(marks: &Marks, trim: Rect, bleed: Rect, gap: f64) -> Result<Layout, craft_prepress::MarksError> {
    // Around a trim at the origin, as the sheet's limit counts from there. The gap goes in as the reach of
    // the bleed, which has no limit of its own.
    let (w, h) = (trim.width(), trim.height());
    let page = PlainRect::new(0.0, 0.0, w, h);
    let reach = PlainRect::new(-gap, -gap, w + gap, h + gap);
    // The layout refuses to have no marks at all; the crop marks asked for in their stead are not taken.
    let stand_in = !(marks.crop || marks.registration || marks.color_bars);
    let options = MarkOptions {
        crop: marks.crop || stand_in,
        bleed: false,
        registration: marks.registration,
        color_bars: marks.color_bars,
        offset: 0.0,
        length: MARK_LEN,
        line_width: weight(marks),
    };
    let shared = craft_prepress::Marks::new(page, reach, &options)?;
    let at = |(x, y): (f64, f64)| Point::new(trim.x0 + x, trim.y0 + y);
    // The registration mark or centre stroke of a side shorter than a registration mark would stand in the corner marks:
    // top, bottom, left, right.
    let fits = [w, w, h, h].map(|side| side >= 2.0 * TARGET_ARM + weight(marks));
    let middles = {
        let d = gap + MARK_LEN / 2.0;
        [(w / 2.0, -d), (w / 2.0, h + d), (-d, h / 2.0), (w + d, h / 2.0)].map(|(x, y)| Point::new(x, y))
    };
    let kept = |at: Point| !middles.iter().zip(fits).any(|(middle, fits)| !fits && (*middle - at).hypot() < 1e-3);
    let mut lines: Vec<[Point; 2]> = Vec::new();
    if !stand_in {
        let drawn = shared.lines.iter().filter(|[a, b]| kept(Point::from(*a).midpoint(Point::from(*b))));
        lines.extend(drawn.map(|&[a, b]| [at(a), at(b)]));
    }
    if marks.bleed && bleed != trim {
        lines.extend(corner_strokes(trim, bleed, gap, MARK_LEN / 2.0));
    }
    let mut info = shared.info;
    let double = marks.crop && marks.style == MarkStyle::Japanese;
    if double {
        lines.extend(corner_strokes(trim, trim.inflate(DOUBLE_CROP_SHIFT, DOUBLE_CROP_SHIFT), gap, MARK_LEN));
        lines.extend(centre_strokes(trim, gap).into_iter().zip(fits).filter_map(|(stroke, fits)| fits.then_some(stroke)));
    }
    let centred = marks.registration || double;
    if !centred || !fits[1] {
        // Nothing stands in the middle: the line runs to as far from the right crop mark as it starts from the left one.
        info.max_width = (w - 2.0 * MARK_LEN).max(0.0);
    } else if !marks.registration {
        // The line stops short of the centre stroke, as it does of the registration mark.
        info.max_width = (info.max_width - weight(marks) / 2.0).max(0.0);
    }
    let centres_left_out = centred && fits.contains(&false);
    let clear = if marks.registration {
        TARGET_ARM
    } else if double {
        weight(marks) / 2.0
    } else {
        0.0
    };
    let mut patches = if marks.color_bars { bars(shared.patches, w, clear) } else { Vec::new() };
    let shortened = marks.color_bars && patches.len() < BARS;
    for patch in &mut patches {
        let r = &mut patch.rect;
        *r = PlainRect::new(r.x0 + trim.x0, r.y0 + trim.y0, r.x1 + trim.x0, r.y1 + trim.y0);
    }
    info.origin = (info.origin.0 + trim.x0, info.origin.1 + trim.y0);
    let circles = shared.circles.iter().filter(|(centre, _)| kept(Point::from(*centre)));
    let circles = circles.map(|&(centre, radius)| Circle::new(at(centre), radius)).collect();
    Ok(Layout { lines, circles, patches, shortened, centres_left_out, info })
}

/// The color bars of a page `width` wide: the colors of `shared` left of the middle, from its place for them, and the gray
/// tints right of it, up to as far from the corner marks. Both keep `clear` of the middle and end where the room does.
fn bars(shared: Vec<Patch>, width: f64, clear: f64) -> Vec<Patch> {
    let Some(first) = shared.first().map(|patch| patch.rect) else { return Vec::new() };
    let is_tint = |[c, m, y, k]: [f32; 4]| c + m + y == 0.0 && k < 1.0;
    let mut out: Vec<Patch> = shared.into_iter().filter(|patch| !is_tint(patch.cmyk) && patch.rect.x1 <= width / 2.0 - clear).collect();
    let (size, end) = (first.width(), width - first.x0);
    let steps = (((end - width / 2.0 - clear) / size).floor().max(0.0) as usize).min(GRAY_STEPS);
    let start = end - size * steps as f64;
    out.extend((0..steps).map(|step| {
        let x = start + size * step as f64;
        Patch { rect: PlainRect::new(x, first.y0, x + size, first.y1), cmyk: [0.0, 0.0, 0.0, (step + 1) as f32 / 10.0] }
    }));
    out
}

fn rect(r: PlainRect) -> Rect {
    Rect::new(r.x0, r.y0, r.x1, r.y1)
}

/// The width the marks' lines are drawn at.
fn weight(marks: &Marks) -> f64 {
    marks.weight.clamp(Marks::MIN_WEIGHT, Marks::MAX_WEIGHT)
}

/// Two strokes at each corner of `at`, on the lines of its sides, running outward for `len` from `gap` past `trim`.
fn corner_strokes(trim: Rect, at: Rect, gap: f64, len: f64) -> Vec<[Point; 2]> {
    let mut out = Vec::with_capacity(8);
    for (edge, sign) in [(trim.x0, -1.0), (trim.x1, 1.0)] {
        for y in [at.y0, at.y1] {
            out.push([gap, gap + len].map(|d| Point::new(edge + sign * d, y)));
        }
    }
    for (edge, sign) in [(trim.y0, -1.0), (trim.y1, 1.0)] {
        for x in [at.x0, at.x1] {
            out.push([gap, gap + len].map(|d| Point::new(x, edge + sign * d)));
        }
    }
    out
}

/// A stroke across the middle of each side of `trim`, in the band of the marks.
fn centre_strokes(trim: Rect, gap: f64) -> [[Point; 2]; 4] {
    let c = trim.center();
    let ends = [gap, gap + MARK_LEN];
    [
        ends.map(|d| Point::new(c.x, trim.y0 - d)),
        ends.map(|d| Point::new(c.x, trim.y1 + d)),
        ends.map(|d| Point::new(trim.x0 - d, c.y)),
        ends.map(|d| Point::new(trim.x1 + d, c.y)),
    ]
}

/// The advances of `text` at `size` in the marks' font, each with the place of its cluster, in reading order.
fn advances(text: &str, size: f64) -> Vec<(usize, f64)> {
    let face = FontDb::global().face(designcraft_fonts::FALLBACK_FAMILY, "Regular");
    let em = size / face.upem;
    let mut glyphs: Vec<_> = designcraft_fonts::shape(&face, text, &[], |c| c).iter().map(|g| (g.cluster, f64::from(g.x_advance) * em)).collect();
    glyphs.sort_by_key(|(at, _)| *at);
    glyphs
}

fn text_width(text: &str, size: f64) -> f64 {
    advances(text, size).iter().map(|(_, advance)| advance).sum()
}

/// The outlines of `text` at `size` in the marks' font, its baseline starting at `at`; y runs down.
fn outlines(text: &str, size: f64, at: Point) -> BezPath {
    let fonts = FontDb::global();
    let face = fonts.face(designcraft_fonts::FALLBACK_FAMILY, "Regular");
    let em = size / face.upem;
    let (mut path, mut x) = (BezPath::new(), 0.0);
    for glyph in designcraft_fonts::shape(&face, text, &[], |c| c) {
        let place = Affine::translate((at.x + (x + f64::from(glyph.x_offset)) * em, at.y - f64::from(glyph.y_offset) * em));
        path.extend((place * Affine::scale_non_uniform(em, -em) * &*fonts.outline(&face, glyph.gid)).iter());
        x += f64::from(glyph.x_advance);
    }
    path
}

/// As much of `text` as is at most `max` wide at `size`, with an ellipsis when some is left out. Empty when not even a
/// letter and the ellipsis fit.
fn fitted(text: &str, size: f64, max: f64) -> String {
    if text_width(text, size) <= max {
        return text.to_owned();
    }
    let room = max - text_width("\u{2026}", size);
    let mut used = 0.0;
    let cut = advances(text, size).into_iter().find(|(_, advance)| {
        used += advance;
        used > room
    });
    let kept = cut.and_then(|(at, _)| text.get(..at)).unwrap_or_default().trim_end();
    if kept.is_empty() { String::new() } else { format!("{kept}\u{2026}") }
}

/// The page information at most `max` wide, and its size: `size`, or [`SMALL_INFO`] when that is what it takes. The page and
/// the date are what tells sheets apart, so the title gives way first.
fn info_text(title: &str, page: &str, date: Option<&str>, size: f64, max: f64) -> (String, f64) {
    let join = |parts: &[&str]| parts.iter().filter(|part| !part.is_empty()).copied().collect::<Vec<_>>().join(INFO_GAP);
    let end = join(&[page, date.unwrap_or_default()]);
    let title = title.trim();
    let whole = join(&[title, &end]);
    if let Some(size) = [size, SMALL_INFO].into_iter().find(|size| text_width(&whole, *size) <= max) {
        return (whole, size);
    }
    let title = fitted(title, SMALL_INFO, max - text_width(&format!("{INFO_GAP}{end}"), SMALL_INFO));
    (fitted(&join(&[&title, &end]), SMALL_INFO, max), SMALL_INFO)
}

/// The page information's name for `sheet`'s page or pages.
fn page_part(sheet: &Sheet) -> String {
    format!("Page {}", sheet.label)
}

/// The page information's date for `created`, in Unix seconds.
fn date_part(created: i64) -> String {
    let (year, month, day, hour, minute, _) = civil(created);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02} UTC")
}

impl Exporter<'_> {
    /// The marks around `sh`, starting outside its bleed.
    pub(crate) fn marks(&mut self, s: &mut Surface, sh: &Sheet, title: &str, created: Option<i64>) {
        let m = self.opts.marks;
        if !m.any() {
            return;
        }
        let layout = match lay_out(&m, sh.trim, sh.bleed, sh.mark_start(&m)) {
            Ok(layout) => layout,
            Err(why) => return self.warn(format!("Printer's marks were left out: {why}")),
        };
        if layout.centres_left_out {
            self.warn(CENTRES_LEFT_OUT);
        }
        self.mark_lines(s, &layout, weight(&m));
        self.color_bars(s, &layout);
        if m.page_info {
            let InfoLine { origin, size, max_width } = layout.info;
            let room = max_width - ink_name_width(self.opts, max_width);
            let (text, size) = info_text(title, &page_part(sh), created.map(date_part).as_deref(), size, room);
            if !text.is_empty() {
                self.plain_text(s, &text, origin, size, registration(1.0, self.color_out()));
            }
        }
    }

    /// The strokes and circles of the marks, on every plate.
    fn mark_lines(&self, s: &mut Surface, layout: &Layout, width: f64) {
        let mut path = BezPath::new();
        for &[a, b] in &layout.lines {
            path.move_to(a);
            path.line_to(b);
        }
        for circle in &layout.circles {
            path.extend(circle.to_path(0.01));
        }
        let Some(path) = to_path(&path) else { return };
        s.set_fill(None);
        s.set_stroke(Some(Stroke {
            paint: registration(1.0, self.color_out()).into(),
            width: width as f32,
            miter_limit: 4.0,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            opacity: NormalizedF32::ONE,
            dash: None,
        }));
        s.draw_path(&path);
        s.set_stroke(None);
    }

    /// The color bars, in the process inks they show whatever the Output conversion.
    fn color_bars(&mut self, s: &mut Surface, layout: &Layout) {
        if !self.opts.marks.color_bars {
            return;
        }
        if self.rgb_only {
            return self.warn(BARS_LEFT_OUT);
        }
        if layout.shortened {
            self.warn(BARS_SHORTENED);
        }
        for &Patch { rect: patch, cmyk: [c, m, y, k] } in &layout.patches {
            let Some(path) = to_path(&rect(patch).to_path(0.1)) else { continue };
            let ink = krilla::color::cmyk::Color::new_f32(c, m, y, k);
            s.set_fill(Some(solid_fill(ink.into(), 1.0)));
            s.draw_path(&path);
        }
        s.set_fill(None);
    }
}
