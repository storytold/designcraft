//! `craft_prepress::halftone` replaces this copy once the craft-libs pin has it (craft-libs#10668).
//!
//! Halftone screens: an 8-bit plate turned into dots that are either inked or not, for a device
//! that prints the plate as it is.
//!
//! A [`Screen`] lays square cells of one [`DotShape`] over the page, turned by the screen angle.
//! Every pixel has a threshold from its place in its cell, 0 at the cell's centre and 1 at the
//! last point to fill, and is inked when the threshold is below its tint's cut-off. The place is
//! counted from the page's top left, so a page screened in bands has no seams.
//!
//! The cut-off is the threshold below which exactly the tint's share of an ideal cell lies. It
//! isn't the tint itself, because the thresholds of the round and elliptical dots are not evenly
//! spread over the cell: cutting them at 0.4 would ink 34% of it. The cut-offs rise with the tint,
//! so a darker tint keeps every pixel a lighter one inks.
//!
//! A cell has few pixels. Where cells line up with the pixel grid they would all ink the same
//! ones, and a tint would round to the levels one cell can show. That happens at multiples of 90°
//! when a cell is a whole number of pixels, and at 45° when it is a multiple of 1/√2 pixels. So
//! each cell is moved along and across the screen angle by up to half the width a pixel has in
//! that direction (half a pixel at 90°, 0.71 pixels at 45°), by amounts that depend only on its
//! place in the screen, and tints average out over many cells. Rows of lines move as a whole, to
//! keep the lines straight, and by up to half a pixel at any angle.
//!
//! Measured for tints from 10 to 90%, in points of ink:
//!
//! - 75 lpi at 600 dpi and 90° (8 pixels a cell), over 480 × 480 pixels: round and square dots are
//!   within 0.1, against 10.7 and 16.6 if the cells stayed put. Lines are within 1.7, and within
//!   0.2 over 2400 × 2400 pixels.
//! - 45° with cells of 12/√2 pixels, over 480 × 480 pixels: round and square dots are within 0.1,
//!   against 15.1 and 14.5. Lines are within 0.7, and within 1.1 over 2400 × 2400 pixels.
//! - Upright lines at 8 pixels a cell: strips 8 lines wide differ by up to 7.8 from each other, as
//!   each line is a whole number of pixels thick.

use std::f64::consts::TAU;
use std::sync::LazyLock;

use craft_prepress::{Band, InkId};

/// The most cells per pixel: two pixels per cell, with room for a resolution rounded to `f32`.
const MAX_CELLS_PER_PIXEL: f64 = 0.5 * (1.0 + 1e-6);

/// The shape of a halftone dot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DotShape {
    /// A round dot, turning into a round hole past 50%.
    #[default]
    Round,
    /// An oval dot, longer along the screen angle.
    Ellipse,
    /// Lines along the screen angle, thicker for darker tints.
    Line,
    /// A square with its sides along the screen's axes.
    Square,
    /// A square standing on its corner.
    Diamond,
}

/// The steps from cell to cell of the amounts cells are moved by: the squares of a cell's number
/// times `SQUARE_STEP`, and its number in the other direction times `ALONG_STEP` or
/// `ACROSS_STEP`. All irrational, so the amounts spread evenly and don't repeat.
const SQUARE_STEP: f64 = 0.618_033_988_749_894_9;
const ALONG_STEP: f64 = 0.754_877_666_246_692_7;
const ACROSS_STEP: f64 = 0.569_840_290_998_053_2;

/// How much of an elliptical dot's threshold comes from the direction along the screen angle.
const ELLIPSE_ALONG: f64 = 0.35;

static ROUND_CUTS: LazyLock<[f64; 256]> = LazyLock::new(|| cosine_cuts(0.5));
static ELLIPSE_CUTS: LazyLock<[f64; 256]> = LazyLock::new(|| cosine_cuts(ELLIPSE_ALONG));
/// The cut-offs of the shapes whose thresholds are evenly spread over the cell.
static EVEN_CUTS: LazyLock<[f64; 256]> = LazyLock::new(|| std::array::from_fn(|tint| tint as f64 / 255.0));

impl DotShape {
    /// The threshold at (`u`, `v`), in cells along and across the screen angle; cells meet at
    /// whole numbers.
    fn threshold(self, u: f64, v: f64) -> f64 {
        // From 0 at the cell's centre to 1 at its edges.
        let (x, y) = (1.0 - 2.0 * to_whole(u), 1.0 - 2.0 * to_whole(v));
        match self {
            Self::Round => cosine_threshold(0.5, u, v),
            Self::Ellipse => cosine_threshold(ELLIPSE_ALONG, u, v),
            Self::Line => y,
            Self::Square => x.max(y) * x.max(y),
            Self::Diamond if x + y <= 1.0 => (x + y) * (x + y) / 2.0,
            Self::Diamond => 1.0 - (2.0 - x - y) * (2.0 - x - y) / 2.0,
        }
    }

    /// (`u`, `v`), in cells, with its cell moved. `pixel` is the side of a pixel in cells, and
    /// `width` how wide a pixel is along the screen's axes, which is its diagonal at 45°.
    fn moved(self, u: f64, v: f64, pixel: f64, width: f64) -> (f64, f64) {
        let (i, j) = (u.floor(), v.floor());
        // A row or a column of cells that moved together would print as a streak. Lines move
        // whole, though, so that they stay straight.
        //
        // Dots move over a pixel's width along the axes, because that is a whole number of the
        // steps pixels make there at 0°, 45° and 90°, where cells can line up with them. The side
        // of a pixel is 1.41 steps at 45°, and moving over that favours some tints for good.
        let (along, across, range) = if self == Self::Line { (0.0, 0.0, pixel) } else { (j * ALONG_STEP, i * ACROSS_STEP, width) };
        // Squared, because multiples of the cell's own number fall into step with some cell sizes.
        let by = |spread: f64| (spread - spread.floor() - 0.5) * range;
        (u + by(i * i * SQUARE_STEP + along), v + by(j * j * SQUARE_STEP + across))
    }

    /// The cut-off of each tint byte, rising from 0 to 1.
    fn cuts(self) -> &'static [f64; 256] {
        match self {
            Self::Round => &ROUND_CUTS,
            Self::Ellipse => &ELLIPSE_CUTS,
            Self::Line | Self::Square | Self::Diamond => &EVEN_CUTS,
        }
    }
}

/// The threshold of the round (`along` 0.5) and elliptical dots.
fn cosine_threshold(along: f64, u: f64, v: f64) -> f64 {
    0.5 + 0.5 * (along * cos_turns(u) + (1.0 - along) * cos_turns(v))
}

/// The distance from `v` to the nearest whole number, `0.0..=0.5`.
fn to_whole(v: f64) -> f64 {
    (v - v.round()).abs()
}

/// The cosine of an angle in full turns. Only exact IEEE operations, unlike `f64::cos`, so a
/// screen is the same on every platform; within 1e-11 of the cosine.
fn cos_turns(turns: f64) -> f64 {
    // The sine of `z`, -π/2 to π/2, as its Taylor series up to z^15.
    let z = (0.25 - to_whole(turns)) * TAU;
    let square = z * z;
    let mut sum = 1.0;
    for divisor in [210.0, 156.0, 110.0, 72.0, 42.0, 20.0, 6.0] {
        sum = 1.0 - square / divisor * sum;
    }
    z * sum
}

/// The cut-offs for [`cosine_threshold`]: for each tint byte, the threshold below which that share
/// of the cell lies.
fn cosine_cuts(along: f64) -> [f64; 256] {
    /// Columns a quarter of the cell is summed over.
    const COLUMNS: usize = 128;
    let cosine = |column: f64| cos_turns(column / (2 * COLUMNS) as f64);
    let edges: Vec<f64> = (0..=COLUMNS).map(|i| cosine(i as f64)).collect();
    let middles: Vec<f64> = (0..COLUMNS).map(|i| cosine(i as f64 + 0.5)).collect();
    // Along a column the threshold passes `cut` where the cosine across it passes one value.
    let share = |cut: f64| middles.iter().map(|c| above(&edges, (1.0 - 2.0 * cut - along * c) / (1.0 - along))).sum::<f64>() / COLUMNS as f64;
    std::array::from_fn(|tint| match tint {
        0 => 0.0,
        255 => 1.0,
        _ => {
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..30 {
                let middle = f64::midpoint(low, high);
                if share(middle) < tint as f64 / 255.0 { low = middle } else { high = middle }
            }
            f64::midpoint(low, high)
        }
    })
}

/// How much of the falling curve through `edges`, evenly spaced points, is above `value`: 0 to 1.
fn above(edges: &[f64], value: f64) -> f64 {
    let count = edges.partition_point(|edge| *edge > value);
    match (count.checked_sub(1).and_then(|last| edges.get(last)), edges.get(count)) {
        (None, _) => 0.0,
        (_, None) => 1.0,
        (Some(over), Some(under)) => ((count - 1) as f64 + (over - value) / (over - under)) / (edges.len() - 1) as f64,
    }
}

/// Why a plate can't be screened.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum ScreenError {
    /// The resolution is zero, negative, infinite or NaN.
    #[error("the resolution must be positive and finite, not {0} dpi")]
    Resolution(f32),
    /// The frequency is zero, negative, infinite or NaN.
    #[error("the screen frequency must be positive and finite, not {0} lpi")]
    Frequency(f64),
    /// The cells would be smaller than two pixels.
    #[error("a screen frequency of {frequency} lpi is too high for {dpi} dpi")]
    TooFine { frequency: f64, dpi: f32 },
    /// The angle is infinite or NaN.
    #[error("the screen angle must be finite, not {0} degrees")]
    Angle(f64),
    /// The band has no plate for the ink.
    #[error("the band has no plate for this ink")]
    NoPlate,
    /// The plate is empty, or doesn't hold a byte for each of the band's pixels.
    #[error("the plate's size is not the band's width and height")]
    PlateSize,
    /// The screened band can't be allocated.
    #[error("not enough memory for the screened band")]
    Memory,
}

/// A halftone screen for one ink's plate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    /// The step in cells one pixel to the right makes along the screen angle.
    cos: f64,
    /// The step in cells one pixel down makes along the screen angle.
    sin: f64,
    /// The size of a pixel in cells.
    pixel: f64,
    shape: DotShape,
}

impl Screen {
    /// A screen of round dots for plates at `dpi` ([`Plates::dpi`](craft_prepress::Plates::dpi), the
    /// resolution they rendered at): `frequency` cells per inch, at most half of `dpi`, turned
    /// clockwise on the page by `angle` degrees.
    ///
    /// One cell of `n` pixels a side shows about `n²` steps between paper and solid.
    pub fn new(dpi: f32, frequency: f64, angle: f64) -> Result<Self, ScreenError> {
        if !dpi.is_finite() || dpi <= 0.0 {
            return Err(ScreenError::Resolution(dpi));
        }
        if !frequency.is_finite() || frequency <= 0.0 {
            return Err(ScreenError::Frequency(frequency));
        }
        if !angle.is_finite() {
            return Err(ScreenError::Angle(angle));
        }
        let pixel = frequency / f64::from(dpi);
        if pixel > MAX_CELLS_PER_PIXEL {
            return Err(ScreenError::TooFine { frequency, dpi });
        }
        let turns = angle.rem_euclid(360.0) / 360.0;
        Ok(Self { cos: cos_turns(turns) * pixel, sin: cos_turns(turns - 0.25) * pixel, pixel, shape: DotShape::default() })
    }

    /// The same screen with dots of `shape`.
    pub fn with_shape(self, shape: DotShape) -> Self {
        Self { shape, ..self }
    }

    /// Screens `ink`'s plate of `band`. Bands of one page join without a seam; for
    /// [`plates`](craft_prepress::plates())' whole page, make a band with `top` 0. A tint of 0 inks nothing
    /// and a tint of 255 every pixel. Never panics.
    pub fn band(&self, band: &Band, ink: InkId) -> Result<Screened, ScreenError> {
        let plates = &band.plates;
        let plane = plates.plane(ink).ok_or(ScreenError::NoPlate)?;
        if plane.is_empty() || u64::from(plates.width) * u64::from(plates.height) != plane.len() as u64 {
            return Err(ScreenError::PlateSize);
        }
        let width = usize::try_from(plates.width).map_err(|_| ScreenError::PlateSize)?;
        let row_bytes = width.div_ceil(8);
        // At most a byte per pixel, so no larger than the plane.
        let len = row_bytes * (plane.len() / width);
        let mut bits = Vec::new();
        bits.try_reserve_exact(len).map_err(|_| ScreenError::Memory)?;
        bits.resize(len, 0_u8);
        let cuts = self.shape.cuts();
        for (row, (tints, out)) in plane.chunks_exact(width).zip(bits.chunks_exact_mut(row_bytes)).enumerate() {
            let y = f64::from(band.top) + row as f64;
            for (column, (eight, byte)) in tints.chunks(8).zip(out).enumerate() {
                for (bit, tint) in eight.iter().enumerate() {
                    if self.inks(*tint, cuts, (column * 8 + bit) as f64, y) {
                        *byte |= 0x80_u8 >> bit;
                    }
                }
            }
        }
        Ok(Screened { top: band.top, width: plates.width, height: plates.height, row_bytes, bits })
    }

    /// Whether a pixel of `tint` at (`x`, `y`) on the page is inked.
    fn inks(&self, tint: u8, cuts: &[f64; 256], x: f64, y: f64) -> bool {
        match tint {
            0 => false,
            255 => true,
            _ => {
                let (u, v) = (x * self.cos + y * self.sin, y * self.cos - x * self.sin);
                let (u, v) = self.shape.moved(u, v, self.pixel, self.cos.abs() + self.sin.abs());
                self.shape.threshold(u, v) < cuts[usize::from(tint)]
            }
        }
    }
}

/// A screened band of one plate, from [`Screen::band`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Screened {
    /// The band's first row on the page, from the top.
    pub top: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Bytes per row: `width` bits, padded to a whole byte.
    pub row_bytes: usize,
    /// One bit per pixel, 1 where the pixel is inked: rows from the top, the leftmost pixel in
    /// the highest bit, padding bits 0.
    pub bits: Vec<u8>,
}

impl Screened {
    /// The band as a plate plane, a byte per pixel as in [`Plates::planes`](craft_prepress::Plates::planes):
    /// 255 where the pixel is inked, else 0. Empty when it can't be allocated.
    pub fn tints(&self) -> Vec<u8> {
        let (width, height) = (self.width as usize, self.height as usize);
        let mut tints = Vec::new();
        if tints.try_reserve_exact(width.saturating_mul(height)).is_err() {
            return tints;
        }
        for row in self.bits.chunks_exact(self.row_bytes.max(1)).take(height) {
            let pixels = row.iter().flat_map(|byte| (0..8).map(move |bit| if byte & (0x80_u8 >> bit) == 0 { 0_u8 } else { 255 }));
            tints.extend(pixels.take(width));
        }
        tints
    }
}
