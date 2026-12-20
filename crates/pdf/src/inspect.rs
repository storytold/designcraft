//! What a PDF's pages paint, for checking an export: each painted path with its bounds, whether it
//! fills and strokes and whether that paint overprints (`/OP` and `/op` in the graphics state),
//! each text-showing operator's position and paint, and each clip path set by `W`/`W*`.
//!
//! Positions are in points on the page as DesignCraft lays it out: from the top-left corner of the
//! TrimBox (the CropBox when there is none), y down, with the page's `/Rotate` and `/UserUnit`
//! applied; rects are `[x, y, w, h]`. Bounds are those of the path's points and control points,
//! without the stroke width. Form XObjects are read through, with their matrix and resources;
//! their BBox clips what they draw. Text render modes that clip (4 to 7) add no clip.

use craft_pdf::syntax::Pdf;
use craft_pdf::syntax::content::TypedIter;
use craft_pdf::syntax::content::ops::TypedInstruction as Op;
use craft_pdf::syntax::object::dict::keys::{BBOX, FORM, MATRIX, OP, OP_NS, RESOURCES, SUBTYPE, TRIM_BOX};
use craft_pdf::syntax::object::{Dict, Name, Rect as PdfRect, Stream};
use craft_pdf::syntax::page::{Resources, Rotation};

/// Most entries (paths, texts and clips together) returned for one page.
const MAX_ENTRIES: usize = 50_000;
/// Deepest nesting of Form XObjects read.
const MAX_FORM_DEPTH: usize = 12;
/// Most decoded bytes of one Form XObject's content.
const MAX_FORM_BYTES: usize = 64 << 20;
/// Most operators read on one page, counting each time a form is drawn.
const MAX_OPS: usize = 10_000_000;
/// Most graphics states saved (`q`) at once.
const MAX_SAVES: usize = 1024;

/// `[x, y, w, h]` in points on the page.
pub type PageRect = [f64; 4];

/// What one page paints, in content order within each list.
#[derive(Debug, Clone, Default)]
pub struct PageContent {
    /// The page's width and height in points.
    pub size: [f64; 2],
    pub paths: Vec<PathPaint>,
    pub texts: Vec<TextPaint>,
    /// Each clip path set by `W` or `W*`, by its bounds.
    pub clips: Vec<PageRect>,
    /// Part of the page was not read: it has more entries, operators, nested forms or saved
    /// graphics states than the reader follows, or a form that could not be decoded whole.
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub struct PathPaint {
    pub rect: PageRect,
    pub fill: bool,
    pub stroke: bool,
    /// The fill overprints (false when the path isn't filled).
    pub overprint_fill: bool,
    /// The stroke overprints (false when the path isn't stroked).
    pub overprint_stroke: bool,
    /// The bounds of the area the active clips leave, when any clip is active.
    pub clip: Option<PageRect>,
}

#[derive(Debug, Clone)]
pub struct TextPaint {
    /// The text position at the operator. Glyph advances are not applied, so operators that
    /// follow one another without moving the text position share it.
    pub at: [f64; 2],
    /// The text render mode fills and strokes the glyphs. Invisible text is not listed.
    pub fill: bool,
    pub stroke: bool,
    pub overprint_fill: bool,
    pub overprint_stroke: bool,
    pub clip: Option<PageRect>,
}

/// The pages of `bytes`, or only page `page` (from 0).
pub fn inspect(bytes: &[u8], page: Option<usize>) -> Result<Vec<PageContent>, String> {
    let pdf = craft_pdf::open_slice(bytes, None).map_err(|e| e.to_string())?;
    let pages = pdf.pages();
    if let Some(n) = page
        && n >= pages.len()
    {
        return Err(format!("the PDF has {} page(s); page {n} (from 0) is not one of them", pages.len()));
    }
    let mut out = Vec::new();
    for (i, p) in pages.iter().enumerate() {
        if page.is_some_and(|n| n != i) {
            continue;
        }
        let trim = p.raw().get::<PdfRect>(TRIM_BOX).unwrap_or_else(|| p.crop_box());
        let quarter_turns = match p.rotation() {
            Rotation::None => 0,
            Rotation::Horizontal => 1,
            Rotation::Flipped => 2,
            Rotation::FlippedHorizontal => 3,
        };
        let space = PageSpace { trim, quarter_turns, unit: f64::from(p.user_unit()) };
        let mut walker = Walker { space, content: PageContent::default(), stack: vec![State::default()], path: None, clip_next: false, ops: 0 };
        walker.content.size = space.size();
        walker.run(&mut p.typed_operations(), p.resources(), &pdf, 0);
        out.push(walker.content);
    }
    Ok(out)
}

/// A PDF matrix `[a b c d e f]`, applied to row vectors as in ISO 32000.
#[derive(Clone, Copy)]
struct Matrix([f64; 6]);

impl Matrix {
    const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    fn apply(&self, x: f64, y: f64) -> [f64; 2] {
        let [a, b, c, d, e, f] = self.0;
        [a * x + c * y + e, b * x + d * y + f]
    }
    /// `self`, then `next`.
    fn then(&self, next: &Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [na, nb, nc, nd, ne, nf] = next.0;
        Self([a * na + b * nc, a * nb + b * nd, c * na + d * nc, c * nb + d * nd, e * na + f * nc + ne, e * nb + f * nd + nf])
    }
}

/// Maps the page's user space to page points: from the TrimBox's top-left corner, y down, turned
/// as the page displays.
#[derive(Clone, Copy)]
struct PageSpace {
    trim: PdfRect,
    /// `/Rotate` in quarter turns clockwise.
    quarter_turns: u8,
    unit: f64,
}

impl PageSpace {
    fn unturned(&self) -> [f64; 2] {
        [(self.trim.x1 - self.trim.x0) * self.unit, (self.trim.y1 - self.trim.y0) * self.unit]
    }

    fn size(&self) -> [f64; 2] {
        let [w, h] = self.unturned();
        if self.quarter_turns % 2 == 1 { [h, w] } else { [w, h] }
    }

    fn point(&self, x: f64, y: f64) -> [f64; 2] {
        let [w, h] = self.unturned();
        let (u, v) = ((x - self.trim.x0) * self.unit, (self.trim.y1 - y) * self.unit);
        match self.quarter_turns {
            1 => [h - v, u],
            2 => [w - u, h - v],
            3 => [v, w - u],
            _ => [u, v],
        }
    }

    fn rect(&self, b: Bounds) -> PageRect {
        let ([x0, y0], [x1, y1]) = (self.point(b[0], b[1]), self.point(b[2], b[3]));
        [x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs()]
    }
}

/// Bounds in PDF user space of the page: `[x0, y0, x1, y1]`.
type Bounds = [f64; 4];

fn grow(b: &mut Option<Bounds>, [x, y]: [f64; 2]) {
    let r = b.get_or_insert([x, y, x, y]);
    *r = [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)];
}

fn intersect(a: Option<Bounds>, b: Bounds) -> Bounds {
    match a {
        None => b,
        Some(a) => {
            let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
            // Disjoint clips leave nothing: an empty rect at the left/bottom corner of the overlap.
            [r[0], r[1], r[2].max(r[0]), r[3].max(r[1])]
        }
    }
}

#[derive(Clone)]
struct State {
    ctm: Matrix,
    overprint_fill: bool,
    overprint_stroke: bool,
    clip: Option<Bounds>,
    /// Text matrix and text line matrix (inside BT … ET), and the leading.
    tm: Matrix,
    tlm: Matrix,
    leading: f64,
    render_mode: i64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            ctm: Matrix::IDENTITY,
            overprint_fill: false,
            overprint_stroke: false,
            clip: None,
            tm: Matrix::IDENTITY,
            tlm: Matrix::IDENTITY,
            leading: 0.0,
            render_mode: 0,
        }
    }
}

struct Walker {
    space: PageSpace,
    content: PageContent,
    stack: Vec<State>,
    /// Bounds of the path being built, in user space of the page.
    path: Option<Bounds>,
    /// `W`/`W*` was given: the path clips once it is painted or ended.
    clip_next: bool,
    /// Operators read so far on the page.
    ops: usize,
}

impl Walker {
    fn state(&mut self) -> &mut State {
        // The stack never empties: `Q` keeps the bottom state.
        let last = self.stack.len() - 1;
        &mut self.stack[last]
    }

    fn page_rect(&self, b: Bounds) -> PageRect {
        self.space.rect(b)
    }

    fn full(&mut self) -> bool {
        let c = &self.content;
        if c.paths.len() + c.texts.len() + c.clips.len() >= MAX_ENTRIES {
            self.content.truncated = true;
        }
        self.content.truncated
    }

    fn point(&mut self, x: f64, y: f64) {
        let p = self.state().ctm.apply(x, y);
        grow(&mut self.path, p);
    }

    /// The path ends: painted with `fill`/`stroke`, or only ended (`n`).
    fn paint(&mut self, fill: bool, stroke: bool) {
        let path = self.path.take();
        if (fill || stroke)
            && let Some(b) = path
            && !self.full()
        {
            let s = self.stack.last().cloned().unwrap_or_default();
            let clip = s.clip.map(|c| self.page_rect(c));
            self.content.paths.push(PathPaint {
                rect: self.page_rect(b),
                fill,
                stroke,
                overprint_fill: fill && s.overprint_fill,
                overprint_stroke: stroke && s.overprint_stroke,
                clip,
            });
        }
        if std::mem::take(&mut self.clip_next)
            && let Some(b) = path
        {
            let s = self.state();
            s.clip = Some(intersect(s.clip, b));
            if !self.full() {
                let r = self.page_rect(b);
                self.content.clips.push(r);
            }
        }
    }

    fn text(&mut self) {
        let s = self.stack.last().cloned().unwrap_or_default();
        // ISO 32000-2 §9.3.6: 0 fill, 1 stroke, 2 both, 3 neither; 4 to 7 the same and clip.
        let (fill, stroke) = match s.render_mode.rem_euclid(4) {
            0 => (true, false),
            1 => (false, true),
            2 => (true, true),
            _ => (false, false),
        };
        if !(fill || stroke) || self.full() {
            return;
        }
        let [x, y] = s.tm.then(&s.ctm).apply(0.0, 0.0);
        let clip = s.clip.map(|c| self.page_rect(c));
        self.content.texts.push(TextPaint {
            at: self.space.point(x, y),
            fill,
            stroke,
            overprint_fill: fill && s.overprint_fill,
            overprint_stroke: stroke && s.overprint_stroke,
            clip,
        });
    }

    fn next_line(&mut self, tx: f64, ty: f64) {
        let s = self.state();
        s.tlm = Matrix([1.0, 0.0, 0.0, 1.0, tx, ty]).then(&s.tlm);
        s.tm = s.tlm;
    }

    fn graphics_state(&mut self, gs: &Dict<'_>) {
        let stroke = gs.get::<bool>(OP);
        let fill = gs.get::<bool>(OP_NS).or(stroke);
        let s = self.state();
        if let Some(v) = stroke {
            s.overprint_stroke = v;
        }
        if let Some(v) = fill {
            s.overprint_fill = v;
        }
    }

    fn form<'a>(&mut self, stream: &Stream<'a>, resources: &Resources<'a>, pdf: &Pdf, depth: usize) {
        let dict = stream.dict();
        if dict.get::<Name<'_>>(SUBTYPE).as_deref() != Some(FORM) {
            return;
        }
        let data = match stream.decoded_within(MAX_FORM_BYTES) {
            Ok(data) if depth < MAX_FORM_DEPTH => data,
            _ => {
                self.content.truncated = true;
                return;
            }
        };
        let matrix = Matrix(dict.get::<[f64; 6]>(MATRIX).unwrap_or(Matrix::IDENTITY.0));
        let own = dict.contains_key(RESOURCES).then(|| dict.get::<Dict<'_>>(RESOURCES).unwrap_or_default());
        let inner = Resources::for_form(own, resources.clone());
        let mut saved = self.stack.last().cloned().unwrap_or_default();
        saved.ctm = matrix.then(&saved.ctm);
        if let Some([x0, y0, x1, y1]) = dict.get::<[f64; 4]>(BBOX) {
            let mut b = None;
            for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
                grow(&mut b, saved.ctm.apply(x, y));
            }
            if let Some(b) = b {
                saved.clip = Some(intersect(saved.clip, b));
            }
        }
        self.stack.push(saved);
        let (path, clip_next) = (self.path.take(), std::mem::take(&mut self.clip_next));
        self.run(&mut TypedIter::new(&data), &inner, pdf, depth + 1);
        self.stack.truncate(self.stack.len() - 1);
        (self.path, self.clip_next) = (path, clip_next);
        if data.len() >= MAX_FORM_BYTES {
            self.content.truncated = true;
        }
    }

    fn run<'a>(&mut self, ops: &mut TypedIter<'_>, resources: &Resources<'a>, pdf: &Pdf, depth: usize) {
        let base = self.stack.len();
        while let Some(op) = ops.next() {
            self.ops += 1;
            if self.ops > MAX_OPS {
                self.content.truncated = true;
            }
            if self.content.truncated {
                break;
            }
            match op {
                Op::SaveState(_) => {
                    if self.stack.len() > MAX_SAVES {
                        self.content.truncated = true;
                        break;
                    }
                    let top = self.stack.last().cloned().unwrap_or_default();
                    self.stack.push(top);
                }
                Op::RestoreState(_) => {
                    if self.stack.len() > base {
                        self.stack.pop();
                    }
                }
                Op::Transform(t) => {
                    let m = Matrix([t.0.as_f64(), t.1.as_f64(), t.2.as_f64(), t.3.as_f64(), t.4.as_f64(), t.5.as_f64()]);
                    let s = self.state();
                    s.ctm = m.then(&s.ctm);
                }
                Op::SetGraphicsState(g) => {
                    if let Some(gs) = resources.get_ext_g_state(g.0) {
                        self.graphics_state(&gs);
                    }
                }
                Op::MoveTo(p) => self.point(p.0.as_f64(), p.1.as_f64()),
                Op::LineTo(p) => self.point(p.0.as_f64(), p.1.as_f64()),
                Op::CubicTo(c) => {
                    self.point(c.0.as_f64(), c.1.as_f64());
                    self.point(c.2.as_f64(), c.3.as_f64());
                    self.point(c.4.as_f64(), c.5.as_f64());
                }
                Op::CubicStartTo(c) => {
                    self.point(c.0.as_f64(), c.1.as_f64());
                    self.point(c.2.as_f64(), c.3.as_f64());
                }
                Op::CubicEndTo(c) => {
                    self.point(c.0.as_f64(), c.1.as_f64());
                    self.point(c.2.as_f64(), c.3.as_f64());
                }
                Op::RectPath(r) => {
                    let (x, y, w, h) = (r.0.as_f64(), r.1.as_f64(), r.2.as_f64(), r.3.as_f64());
                    for (px, py) in [(x, y), (x + w, y), (x, y + h), (x + w, y + h)] {
                        self.point(px, py);
                    }
                }
                Op::StrokePath(_) | Op::CloseAndStrokePath(_) => self.paint(false, true),
                Op::FillPathNonZero(_) | Op::FillPathNonZeroCompatibility(_) | Op::FillPathEvenOdd(_) => self.paint(true, false),
                Op::FillAndStrokeNonZero(_) | Op::FillAndStrokeEvenOdd(_) | Op::CloseFillAndStrokeNonZero(_) | Op::CloseFillAndStrokeEvenOdd(_) => {
                    self.paint(true, true)
                }
                Op::EndPath(_) => self.paint(false, false),
                Op::ClipNonZero(_) | Op::ClipEvenOdd(_) => self.clip_next = true,
                Op::XObject(x) => {
                    if let Some(stream) = resources.get_x_object(x.0) {
                        self.form(&stream, resources, pdf, depth);
                    }
                }
                Op::BeginText(_) => {
                    let s = self.state();
                    (s.tm, s.tlm) = (Matrix::IDENTITY, Matrix::IDENTITY);
                }
                Op::SetTextMatrix(m) => {
                    let s = self.state();
                    s.tlm = Matrix([m.0.as_f64(), m.1.as_f64(), m.2.as_f64(), m.3.as_f64(), m.4.as_f64(), m.5.as_f64()]);
                    s.tm = s.tlm;
                }
                Op::TextLeading(l) => self.state().leading = l.0.as_f64(),
                Op::TextRenderingMode(m) => self.state().render_mode = m.0.as_f64() as i64,
                Op::NextLine(t) => self.next_line(t.0.as_f64(), t.1.as_f64()),
                Op::NextLineAndSetLeading(t) => {
                    self.state().leading = -t.1.as_f64();
                    self.next_line(t.0.as_f64(), t.1.as_f64());
                }
                Op::NextLineUsingLeading(_) => {
                    let l = self.state().leading;
                    self.next_line(0.0, -l);
                }
                Op::ShowText(_) | Op::ShowTexts(_) => self.text(),
                Op::NextLineAndShowText(_) | Op::ShowTextWithParameters(_) => {
                    let l = self.state().leading;
                    self.next_line(0.0, -l);
                    self.text();
                }
                _ => {}
            }
        }
        self.stack.truncate(base.max(1));
    }
}
