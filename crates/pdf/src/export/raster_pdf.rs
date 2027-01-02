//! A print PDF of page rasters written row by row, for plates and proofs too large to hold whole.
//!
//! [`gray_pdf`](super::gray_pdf) takes a page's pixels at once. A
//! [`RasterRows`] compresses the rows it is given and keeps only the result, so a page needs the
//! memory of the rows at hand, and one of screened dots a bit per pixel.

use std::cell::Cell;
use std::io::{self, Write};
use std::rc::Rc;

use designcraft_geom::{BezPath, PathEl};
use flate2::Compression;
use flate2::write::ZlibEncoder;

use super::{PdfError, Result};

/// What a raster's samples are, in device colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RasterSpace {
    /// One bit a pixel, 0 black and 1 white, the leftmost pixel in the highest bit; each row starts
    /// a byte.
    Bilevel,
    /// One byte a pixel, 0 black.
    Gray,
    /// Three bytes a pixel.
    Rgb,
    /// Four bytes a pixel, 0 no ink.
    Cmyk,
}

impl RasterSpace {
    fn row_bytes(self, width: u32) -> Option<usize> {
        let width = usize::try_from(width).ok()?;
        match self {
            Self::Bilevel => Some(width.div_ceil(8)),
            Self::Gray => Some(width),
            Self::Rgb => width.checked_mul(3),
            Self::Cmyk => width.checked_mul(4),
        }
    }

    /// The PDF colour space and bits per component.
    fn pdf(self) -> (&'static str, u8) {
        match self {
            Self::Bilevel => ("DeviceGray", 1),
            Self::Gray => ("DeviceGray", 8),
            Self::Rgb => ("DeviceRGB", 8),
            Self::Cmyk => ("DeviceCMYK", 8),
        }
    }
}

/// How much compressed raster data may be held, counted over every page made with a clone of it.
#[derive(Clone, Debug)]
pub struct RasterBudget(Rc<Spent>);

#[derive(Debug)]
struct Spent {
    limit: usize,
    held: Cell<usize>,
    passed: Cell<bool>,
}

impl RasterBudget {
    /// A budget of `limit` bytes.
    pub fn new(limit: usize) -> Self {
        Self(Rc::new(Spent { limit, held: Cell::new(0), passed: Cell::new(false) }))
    }

    /// Whether a page was refused because the limit would have been passed.
    pub fn passed(&self) -> bool {
        self.0.passed.get()
    }

    fn charge(&self, bytes: usize) -> bool {
        let held = self.0.held.get().checked_add(bytes).filter(|held| *held <= self.0.limit);
        match held {
            Some(held) => self.0.held.set(held),
            None => self.0.passed.set(true),
        }
        held.is_some()
    }
}

/// Compressed data, counted before it is stored and until it is dropped.
struct Held {
    data: Vec<u8>,
    budget: RasterBudget,
}

impl Held {
    /// The data, which stays counted.
    fn keep(mut self) -> Vec<u8> {
        std::mem::take(&mut self.data)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let held = &self.budget.0.held;
        held.set(held.get().saturating_sub(self.data.len()));
    }
}

impl Write for Held {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !self.budget.charge(bytes.len()) {
            return Err(io::Error::other("the limit for pictures is reached"));
        }
        self.data.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// One page's raster while its rows arrive, from the top.
pub struct RasterRows {
    width: u32,
    row_bytes: usize,
    rows: usize,
    space: RasterSpace,
    data: ZlibEncoder<Held>,
    budget: RasterBudget,
}

impl RasterRows {
    /// A raster whose compressed rows count towards `budget`, also once it is a page.
    pub fn new(width: u32, space: RasterSpace, budget: &RasterBudget) -> Result<Self> {
        let row_bytes = space.row_bytes(width).filter(|bytes| *bytes > 0).ok_or_else(|| PdfError::Write("a page raster has no width".into()))?;
        let data = Held { data: Vec::new(), budget: budget.clone() };
        Ok(Self { width, row_bytes, rows: 0, space, data: ZlibEncoder::new(data, Compression::fast()), budget: budget.clone() })
    }

    /// Adds whole rows.
    pub fn push(&mut self, rows: &[u8]) -> Result<()> {
        if !rows.len().is_multiple_of(self.row_bytes) {
            return Err(PdfError::Write("a page raster's rows are not whole".into()));
        }
        self.data.write_all(rows).map_err(|e| failed(&self.budget, &e))?;
        self.rows += rows.len() / self.row_bytes;
        Ok(())
    }
}

/// The error for data that couldn't be compressed or stored.
fn failed(budget: &RasterBudget, error: &io::Error) -> PdfError {
    if budget.passed() {
        PdfError::Unsupported(format!("the pages printed as pictures would pass {} of compressed data", size(budget.0.limit)))
    } else {
        PdfError::Write(error.to_string())
    }
}

/// `bytes` in the largest unit that divides it.
fn size(bytes: usize) -> String {
    let units = [(1 << 30, "GiB"), (1 << 20, "MiB"), (1 << 10, "KiB")];
    let unit = units.into_iter().find(|(unit, _)| bytes >= *unit && bytes.is_multiple_of(*unit));
    unit.map_or_else(|| format!("{bytes} bytes"), |(unit, name)| format!("{} {name}", bytes / unit))
}

/// How a page's raster is turned over on its page, which keeps its size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mirror {
    /// Left and right change places.
    pub horizontal: bool,
    /// Top and bottom change places.
    pub vertical: bool,
}

/// A shape in solid ink over a page's raster, such as the outlines of a plate's name.
#[derive(Clone, Copy, Debug)]
pub struct Stamp<'a> {
    /// In points from the page's top left corner, before the page is turned over.
    pub path: &'a BezPath,
    /// Whether the page is a negative, where ink is what stays white.
    pub negative: bool,
}

impl Stamp<'_> {
    /// Fills the shape on a page of `width` by `height`, turned over as `mirror` turns the raster.
    fn content(&self, (width, height): (f64, f64), mirror: Mirror) -> String {
        let (a, e) = if mirror.horizontal { (-1, number(width)) } else { (1, number(0.0)) };
        let (d, f) = if mirror.vertical { (1, number(0.0)) } else { (-1, number(height)) };
        let mut out = format!(" q {a} 0 0 {d} {e} {f} cm {} g", u8::from(self.negative));
        let mut last = designcraft_geom::Point::ZERO;
        let mut op = |points: &[designcraft_geom::Point], name: &str| {
            for point in points {
                out.push_str(&format!(" {} {}", number(point.x), number(point.y)));
            }
            out.push(' ');
            out.push_str(name);
        };
        for el in self.path.elements() {
            match *el {
                PathEl::MoveTo(p) => op(&[p], "m"),
                PathEl::LineTo(p) => op(&[p], "l"),
                // PDF has cubic curves only.
                PathEl::QuadTo(c, p) => op(&[last.lerp(c, 2.0 / 3.0), p.lerp(c, 2.0 / 3.0), p], "c"),
                PathEl::CurveTo(c1, c2, p) => op(&[c1, c2, p], "c"),
                PathEl::ClosePath => op(&[], "h"),
            }
            last = el.end_point().unwrap_or(last);
        }
        out.push_str(" f Q");
        out
    }
}

/// The objects before the pages' own: the catalog, the page tree and the document information.
const FIXED_OBJECTS: usize = 3;
/// Each page's objects: the page, its content and its image.
const PAGE_OBJECTS: usize = 3;

/// A PDF whose pages are rasters.
pub struct RasterPdf {
    bytes: Vec<u8>,
    /// The offset of each object, from object 1.
    offsets: Vec<usize>,
    pages: usize,
}

impl Default for RasterPdf {
    fn default() -> Self {
        // The comment's bytes over 127 mark the file as binary (ISO 32000-2 §7.5.2).
        Self { bytes: b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec(), offsets: vec![0; FIXED_OBJECTS], pages: 0 }
    }
}

impl RasterPdf {
    /// How many pages it has.
    pub fn pages(&self) -> usize {
        self.pages
    }

    /// Adds a page of `points` filled by `raster`, with `stamp` over it.
    pub fn page(&mut self, (width, height): (f64, f64), raster: RasterRows, mirror: Mirror, stamp: Option<Stamp<'_>>) -> Result<()> {
        let RasterRows { width: columns, rows, space, data, budget, .. } = raster;
        if rows == 0 {
            return Err(PdfError::Write("a page raster has no rows".into()));
        }
        if ![width, height].iter().all(|side| side.is_finite() && *side > 0.0) {
            return Err(PdfError::Write("a raster page has no size".into()));
        }
        let data = data.finish().map_err(|e| failed(&budget, &e))?.keep();
        let page = self.offsets.len() + 1;
        self.object(
            page,
            &format!(
                "<</Type/Page/Parent 2 0 R/MediaBox[0 0 {} {}]/Contents {} 0 R/Resources<</XObject<</I {} 0 R>>>>>>",
                number(width),
                number(height),
                page + 1,
                page + 2
            ),
        );
        // An image fills the unit square; a negative side turns it over in place.
        let side = |length: f64, over: bool| if over { (number(-length), number(length)) } else { (number(length), number(0.0)) };
        let ((a, e), (d, f)) = (side(width, mirror.horizontal), side(height, mirror.vertical));
        let stamp = stamp.map(|stamp| stamp.content((width, height), mirror)).unwrap_or_default();
        self.stream(page + 1, "", format!("q {a} 0 0 {d} {e} {f} cm /I Do Q{stamp}").as_bytes());
        let (color, bits) = space.pdf();
        let image =
            format!("/Type/XObject/Subtype/Image/Width {columns}/Height {rows}/ColorSpace/{color}/BitsPerComponent {bits}/Filter/FlateDecode");
        self.stream(page + 2, &image, &data);
        self.pages += 1;
        Ok(())
    }

    /// The finished file, titled `title`.
    pub fn finish(mut self, title: &str) -> Result<Vec<u8>> {
        if self.pages == 0 {
            return Err(PdfError::NoPages);
        }
        self.object(1, "<</Type/Catalog/Pages 2 0 R>>");
        let kids: Vec<String> = (0..self.pages).map(|page| format!("{} 0 R", FIXED_OBJECTS + page * PAGE_OBJECTS + 1)).collect();
        self.object(2, &format!("<</Type/Pages/Count {}/Kids[{}]>>", self.pages, kids.join(" ")));
        let title: String = title.encode_utf16().map(|unit| format!("{unit:04X}")).collect();
        self.object(3, &format!("<</Title<FEFF{title}>/Creator(DesignCraft)/Producer(DesignCraft)>>"));
        let start = self.bytes.len();
        let mut end = format!("xref\n0 {}\n0000000000 65535 f \n", self.offsets.len() + 1);
        for offset in &self.offsets {
            end.push_str(&format!("{offset:010} 00000 n \n"));
        }
        end.push_str(&format!("trailer\n<</Size {}/Root 1 0 R/Info 3 0 R>>\nstartxref\n{start}\n%%EOF\n", self.offsets.len() + 1));
        self.bytes.extend_from_slice(end.as_bytes());
        Ok(self.bytes)
    }

    /// Notes that object `id` starts here. A page's objects are written in order, after the fixed ones.
    fn begin(&mut self, id: usize) {
        let at = self.bytes.len();
        match self.offsets.get_mut(id.saturating_sub(1)) {
            Some(offset) => *offset = at,
            None => self.offsets.push(at),
        }
    }

    fn object(&mut self, id: usize, body: &str) {
        self.begin(id);
        self.bytes.extend_from_slice(format!("{id} 0 obj\n{body}\nendobj\n").as_bytes());
    }

    fn stream(&mut self, id: usize, entries: &str, data: &[u8]) {
        self.begin(id);
        self.bytes.extend_from_slice(format!("{id} 0 obj\n<<{entries}/Length {}>>\nstream\n", data.len()).as_bytes());
        self.bytes.extend_from_slice(data);
        self.bytes.extend_from_slice(b"\nendstream\nendobj\n");
    }
}

/// `value` as a PDF number, which has no exponent.
fn number(value: f64) -> String {
    let text = format!("{value:.4}");
    let short = text.trim_end_matches('0').trim_end_matches('.');
    if short == "-0" { "0".into() } else { short.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plenty() -> RasterBudget {
        RasterBudget::new(1 << 20)
    }

    /// Page `index` of `pdf` drawn four pixels a point, and a point's grey on it.
    fn drawn(pdf: &[u8], index: usize) -> impl Fn(f32, f32) -> u8 {
        let doc = craft_pdf::open_slice(pdf, None).unwrap();
        let page = doc.pages().get(index).unwrap();
        let options = craft_pdf::raster::Options { scale: [4.0, 4.0], background: [255; 4], ..Default::default() };
        let picture = craft_pdf::raster::render(page, &craft_pdf::raster::RenderCache::new(), &Default::default(), &options).unwrap();
        let (bytes, width) = (picture.bytes().to_vec(), (page.render_dimensions().0 * 4.0) as usize);
        move |x, y| bytes[((y * 4.0) as usize * width + (x * 4.0) as usize) * 4]
    }

    /// A page 40 × 20 pt whose raster is black in its top left quarter, in every way it can be turned
    /// and in both kinds of grey, its rows given in uneven parts.
    #[test]
    fn a_raster_fills_its_page_and_turns_over_in_place() {
        let mut pdf = RasterPdf::default();
        let mut expected = Vec::new();
        for (horizontal, vertical) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut gray = RasterRows::new(8, RasterSpace::Gray, &plenty()).unwrap();
            gray.push(&[0, 0, 0, 0, 255, 255, 255, 255]).unwrap();
            gray.push(&[[0, 0, 0, 0, 255, 255, 255, 255], [255; 8], [255; 8]].concat()).unwrap();
            let mut bits = RasterRows::new(8, RasterSpace::Bilevel, &plenty()).unwrap();
            bits.push(&[0x0F, 0x0F, 0xFF]).unwrap();
            bits.push(&[0xFF]).unwrap();
            for raster in [gray, bits] {
                pdf.page((40.0, 20.0), raster, Mirror { horizontal, vertical }, None).unwrap();
                expected.push((if horizontal { 30.0 } else { 10.0 }, if vertical { 15.0 } else { 5.0 }));
            }
        }
        assert_eq!(pdf.pages(), 8);
        let pdf = pdf.finish("Pläte (1)").unwrap();
        for (index, black) in expected.into_iter().enumerate() {
            let grey = drawn(&pdf, index);
            for at in [(10.0, 5.0), (30.0, 5.0), (10.0, 15.0), (30.0, 15.0)] {
                assert_eq!(grey(at.0, at.1) < 128, at == black, "page {index} at {at:?}");
            }
        }
    }

    /// A stamp is turned over with its raster, dark on a positive and white on a negative.
    #[test]
    fn a_stamp_turns_over_with_its_page() {
        let shape = kurbo::Shape::to_path(&designcraft_geom::Rect::new(4.0, 2.0, 12.0, 6.0), 0.1);
        let mut pdf = RasterPdf::default();
        let mut expected = Vec::new();
        for (horizontal, vertical) in [(false, false), (true, false), (false, true), (true, true)] {
            for negative in [false, true] {
                let mut raster = RasterRows::new(1, RasterSpace::Gray, &plenty()).unwrap();
                raster.push(&[if negative { 0 } else { 255 }]).unwrap();
                pdf.page((40.0, 20.0), raster, Mirror { horizontal, vertical }, Some(Stamp { path: &shape, negative })).unwrap();
                expected.push(((if horizontal { 32.0 } else { 8.0 }, if vertical { 16.0 } else { 4.0 }), negative));
            }
        }
        let bytes = pdf.finish("Stamped").unwrap();
        for (index, ((x, y), negative)) in expected.into_iter().enumerate() {
            let at = drawn(&bytes, index);
            assert_eq!((at(x, y) > 128, at(40.0 - x, y) > 128, at(x, 20.0 - y) > 128), (negative, !negative, !negative), "page {index}");
        }
    }

    /// Rows that don't compress stop at the limit while they arrive; a dropped raster gives its room back, a page keeps it.
    #[test]
    fn a_budget_stops_the_rows_that_would_pass_it() {
        // The high bytes of a linear congruential generator: nothing for the compressor to find.
        let mut state = 1_u32;
        let noise: Vec<u8> = std::iter::repeat_with(|| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .take(64 << 10)
        .collect();
        let budget = RasterBudget::new(100 << 10);
        let raster = || {
            let mut rows = RasterRows::new(64, RasterSpace::Gray, &budget).unwrap();
            noise.chunks(4 << 10).try_for_each(|part| rows.push(part)).map(|()| rows)
        };
        drop(raster().unwrap());
        let mut pdf = RasterPdf::default();
        pdf.page((10.0, 10.0), raster().unwrap(), Mirror::default(), None).unwrap();
        assert!(!budget.passed());
        let refused = raster().err().unwrap().to_string();
        assert!(budget.passed() && refused.contains("100 KiB"), "{refused}");
        assert!(budget.0.held.get() <= 100 << 10);
    }

    #[test]
    fn rows_that_are_not_whole_and_pages_without_any_are_refused() {
        assert!(RasterRows::new(0, RasterSpace::Gray, &plenty()).is_err());
        assert!(RasterRows::new(4, RasterSpace::Cmyk, &plenty()).unwrap().push(&[0; 15]).is_err());
        let mut pdf = RasterPdf::default();
        assert!(pdf.page((10.0, 10.0), RasterRows::new(4, RasterSpace::Rgb, &plenty()).unwrap(), Mirror::default(), None).is_err());
        assert_eq!(pdf.finish("Empty"), Err(PdfError::NoPages));
    }
}
