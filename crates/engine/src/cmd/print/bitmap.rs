//! Print as Bitmap: `asBitmap` and `bitmapResolution`, and the job's pages as pictures.

use std::ops::RangeInclusive;

use serde_json::Value;

use super::bool_opt;
use super::color::ColorMode;
use super::graphics::number;
#[cfg(not(target_arch = "wasm32"))]
use super::separation::Film;
use crate::Result;
use crate::cmd::bad;

/// `bitmapResolution`'s range, in dpi.
pub const BITMAP_RESOLUTIONS: RangeInclusive<f64> = 72.0..=1200.0;
/// `bitmapResolution` when it isn't given.
pub const DEFAULT_BITMAP_RESOLUTION: f64 = 300.0;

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
        ColorMode::Separations => Err(bad(id, "`asBitmap` can't be used with separations: the plates are already bitmaps")),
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
/// with `gray`, turned as it says. The pages keep their size in points. `names` names them for an
/// error, and their data counts towards `budget`.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn convert(
    pdf: &[u8],
    title: &str,
    dpi: f64,
    gray: Option<Film>,
    names: &[String],
    budget: &designcraft_pdf::RasterBudget,
) -> std::result::Result<Bitmaps, String> {
    use super::grayscale::{add_page, luma, page_name};
    use craft_print::raster::{RasterLimits, raster_grid};
    use designcraft_pdf::{Mirror, RasterPdf, RasterRows, RasterSpace};

    const LIMITS: RasterLimits = RasterLimits { max_pixels: 120.0e6, max_side: 16_384 };
    let source = designcraft_render::PrintPages::open(pdf).map_err(|e| format!("cannot read print pages: {e}"))?;
    let mut out = RasterPdf::default();
    let mut drawn = Vec::new();
    for (index, (w, h)) in source.sizes().into_iter().enumerate() {
        let name = page_name(names, index);
        let grid = raster_grid(w, h, dpi, LIMITS)?;
        let mut pixels = source.render_rgb(index, (grid.width, grid.height)).map_err(|e| format!("cannot render page {name} as a bitmap: {e}"))?;
        let added = if let Some(film) = gray {
            pixels = pixels.as_chunks::<3>().0.iter().map(|&rgb| luma(rgb)).collect();
            film.apply(&mut pixels, grid.width as usize);
            add_page(&mut out, (w, h), grid.width, &pixels, budget)
        } else {
            RasterRows::new(grid.width, RasterSpace::Rgb, budget).and_then(|mut rows| {
                rows.push(&pixels)?;
                out.page((w, h), rows, Mirror::default(), None)
            })
        };
        added.map_err(|e| format!("page {name}: {e}"))?;
        drawn.push(grid.dpi());
    }
    Ok(Bitmaps { pdf: out.finish(title).map_err(|e| e.to_string())?, dpi: drawn })
}
