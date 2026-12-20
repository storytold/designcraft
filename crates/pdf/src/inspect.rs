//! What a PDF's pages paint, for checking an export: each painted path with its bounds, whether it
//! fills and strokes and whether that paint overprints (`/OP` and `/op` in the graphics state),
//! each text-showing operator's origin, and each clip path set by `W`/`W*`.
//!
//! Positions are in points on the page as DesignCraft lays it out: from the top-left corner of the
//! TrimBox (the CropBox when there is none), y down, rects as `[x, y, w, h]`. Bounds are those of
//! the path's points and control points, without the stroke width. Form XObjects are read
//! through, with their matrix and resources; their BBox clips what they draw.

use craft_pdf::syntax::Pdf;
use craft_pdf::syntax::content::TypedIter;
use craft_pdf::syntax::content::ops::TypedInstruction as Op;
use craft_pdf::syntax::object::dict::keys::{BBOX, FORM, MATRIX, OP, OP_NS, RESOURCES, SUBTYPE, TRIM_BOX};
use craft_pdf::syntax::object::{Dict, Name, Rect as PdfRect, Stream};
use craft_pdf::syntax::page::Resources;

/// Most entries (paths, texts and clips together) returned for one page.
const MAX_ENTRIES: usize = 50_000;
/// Deepest nesting of Form XObjects read.
const MAX_FORM_DEPTH: usize = 12;
/// Most decoded bytes of one Form XObject's content.
const MAX_FORM_BYTES: usize = 64 << 20;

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
    /// More than [`MAX_ENTRIES`] entries: the rest of the page was not read.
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
    /// The text's fill overprints.
    pub overprint: bool,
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
        let mut walker =
            Walker { origin: [trim.x0, trim.y1], content: PageContent::default(), stack: vec![State::default()], path: None, clip_next: false };
        walker.content.size = [trim.x1 - trim.x0, trim.y1 - trim.y0];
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
        }
    }
}

struct Walker {
    /// The page's top-left corner in user space.
    origin: [f64; 2],
    content: PageContent,
    stack: Vec<State>,
    /// Bounds of the path being built, in user space of the page.
    path: Option<Bounds>,
    /// `W`/`W*` was given: the path clips once it is painted or ended.
    clip_next: bool,
}

impl Walker {
    fn state(&mut self) -> &mut State {
        // The stack never empties: `Q` keeps the bottom state.
        let last = self.stack.len() - 1;
        &mut self.stack[last]
    }

    fn page_rect(&self, b: Bounds) -> PageRect {
        [b[0] - self.origin[0], self.origin[1] - b[3], b[2] - b[0], b[3] - b[1]]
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
        if self.full() {
            return;
        }
        let s = self.stack.last().cloned().unwrap_or_default();
        let [x, y] = s.tm.then(&s.ctm).apply(0.0, 0.0);
        let clip = s.clip.map(|c| self.page_rect(c));
        self.content.texts.push(TextPaint { at: [x - self.origin[0], self.origin[1] - y], overprint: s.overprint_fill, clip });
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
        if depth >= MAX_FORM_DEPTH || dict.get::<Name<'_>>(SUBTYPE).as_deref() != Some(FORM) {
            return;
        }
        let Ok(data) = stream.decoded_within(MAX_FORM_BYTES) else {
            return;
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
    }

    fn run<'a>(&mut self, ops: &mut TypedIter<'_>, resources: &Resources<'a>, pdf: &Pdf, depth: usize) {
        let base = self.stack.len();
        while let Some(op) = ops.next() {
            if self.content.truncated {
                break;
            }
            match op {
                Op::SaveState(_) => {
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
