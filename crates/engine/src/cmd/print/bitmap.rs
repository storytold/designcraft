//! Print as Bitmap: `asBitmap` and `bitmapResolution`, and the job's pages as pictures.

use std::ops::RangeInclusive;

use serde_json::Value;

use super::bool_opt;
use super::color::ColorMode;
use super::graphics::number;
use crate::Result;
use crate::cmd::bad;

/// `bitmapResolution`'s range, in dpi.
pub const BITMAP_RESOLUTIONS: RangeInclusive<f64> = 72.0..=1200.0;
/// `bitmapResolution` when it isn't given.
pub const DEFAULT_BITMAP_RESOLUTION: f64 = 300.0;

/// The job warning for bitmap pages made from a PDF of a standard.
pub(super) const STANDARD_LOST: &str = "Print as Bitmap: the printed pages don't keep the PDF standard";

/// The resolution command `id`'s parameters ask pages to be printed as bitmaps at, `None` when
/// they print as they are. The resolution is checked also where it has no effect.
pub(crate) fn resolution(id: &str, p: &Value) -> Result<Option<f64>> {
    let dpi = number(id, p, "bitmapResolution", BITMAP_RESOLUTIONS)?.unwrap_or(DEFAULT_BITMAP_RESOLUTION);
    Ok(bool_opt(id, p, "asBitmap", false)?.then_some(dpi))
}

/// Refuses the colours bitmap pages can't be written in.
pub(crate) fn check_mode(id: &str, mode: ColorMode) -> Result<()> {
    match mode {
        ColorMode::Unchanged | ColorMode::Rgb | ColorMode::Gray => Ok(()),
        ColorMode::Cmyk => Err(bad(id, "Print as Bitmap writes RGB or grey pages: choose Composite RGB, Composite Gray or Leave Unchanged")),
    }
}

/// The resolution (dpi) the job's driver options set, the lower of two; `None` when they name none.
pub(super) fn printer_resolution(job: &craft_print::Job) -> Option<f64> {
    let (_, value) = job.options.iter().find(|(key, _)| key.eq_ignore_ascii_case("Resolution"))?;
    value.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse::<f64>().ok()).reduce(f64::min).filter(|dpi| *dpi > 0.0)
}

/// A job whose pages are pictures.
#[cfg(not(target_arch = "wasm32"))]
pub(super) struct Bitmaps {
    pub(super) pdf: Vec<u8>,
    /// The resolution each page is drawn at.
    pub(super) dpi: Vec<f64>,
}

/// The pages of `pdf` as pictures at `dpi`, or lower where a page would be too large; grey ones
/// with `gray`. The pages keep their size in points.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn convert(pdf: &[u8], title: &str, dpi: f64, gray: bool) -> designcraft_pdf::Result<Bitmaps> {
    use craft_print::raster::{RasterLimits, raster_grid};
    use designcraft_pdf::{GrayPage, PdfError, RgbPage};

    const LIMITS: RasterLimits = RasterLimits { max_pixels: 120.0e6, max_side: 16_384 };
    let source = designcraft_render::PrintPages::open(pdf).map_err(|e| PdfError::Write(format!("cannot read print pages: {e}")))?;
    let sizes = source.sizes();
    let grids = sizes.iter().map(|&(w, h)| raster_grid(w, h, dpi, LIMITS).map_err(PdfError::Write)).collect::<designcraft_pdf::Result<Vec<_>>>()?;
    let pages = sizes.iter().zip(&grids).enumerate().map(|(index, (&(w, h), grid))| {
        let size = (grid.width, grid.height);
        let pixels = source.render_rgb(index, size).map_err(|e| PdfError::Write(format!("cannot render page {} as a bitmap: {e}", index + 1)))?;
        Ok(RgbPage { points: (w as f32, h as f32), size, pixels })
    });
    let pdf = if gray {
        let gray = |page: RgbPage| GrayPage {
            points: page.points,
            size: page.size,
            pixels: page.pixels.as_chunks::<3>().0.iter().map(|&rgb| super::grayscale::luma(rgb)).collect(),
        };
        designcraft_pdf::gray_pdf(pages.map(|page| page.map(gray)), title)?
    } else {
        designcraft_pdf::rgb_pdf(pages, title)?
    };
    Ok(Bitmaps { pdf, dpi: grids.iter().map(|grid| grid.dpi()).collect() })
}
