//! Pixel statistics of a region of a page, for automation checks that ask what is drawn there
//! (ink past a cell edge, a fill's colour, which half of a gradient is darker) without image bytes.

use designcraft_compose::Cache;
use designcraft_doc::Document;
use designcraft_geom::Rect;
use serde::{Deserialize, Serialize};

use super::Renderer;
use super::types::{RenderOptions, Rendered};

/// A pixel is ink when its darkest channel is below this: it differs visibly from white paper.
const INK_BELOW: u8 = 240;
/// The most rows or columns a probe grid may have.
pub const MAX_GRID: usize = 64;

/// What to probe: a rect `[x, y, w, h]` in points on its page (the coordinates `table.layout`
/// reports), optionally cut into a grid of `[rows, cols]` regions.
#[derive(Clone, Debug, Deserialize)]
pub struct ProbeRequest {
    pub probe: [f64; 4],
    pub grid: Option<[usize; 2]>,
}

/// The statistics of one region.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RegionStats {
    /// Share of the region's pixels that are ink, 0 to 1.
    pub coverage: f64,
    /// Mean colour of every pixel, sRGB 0–255.
    pub mean: [u8; 3],
    /// Mean colour of the ink pixels only; `None` without ink.
    pub ink: Option<[u8; 3]>,
}

/// A probe's answer: the whole rect's statistics, and with a grid each region's, `grid[row][col]`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Probe {
    pub width: u32,
    pub height: u32,
    #[serde(flatten)]
    pub all: RegionStats,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grid: Option<Vec<Vec<RegionStats>>>,
}

impl Renderer {
    /// Render `req.probe` on document page `abs` at `scale` px/pt, clamped to 0.05–16 as page
    /// renders are (printing items, white paper), and measure it. `Err` names what is wrong with
    /// the request.
    pub fn probe_page(&mut self, doc: &Document, cache: &Cache, abs: usize, scale: f64, req: &ProbeRequest) -> Result<Probe, String> {
        if !scale.is_finite() {
            return Err("`scale` must be a number of pixels per point".into());
        }
        let scale = scale.clamp(0.05, 16.0);
        let [x, y, w, h] = req.probe;
        if !(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return Err("`probe` must be [x, y, w, h] in points with a positive width and height".into());
        }
        let (si, pi) = doc.page_loc(abs).ok_or_else(|| format!("no page {abs}"))?;
        let origin = doc.spreads[si].pages[pi].bounds().origin().to_vec2();
        let area = Rect::new(x, y, x + w, y + h) + origin;
        let [rows, cols] = req.grid.unwrap_or([1, 1]);
        if rows == 0 || cols == 0 || rows > MAX_GRID || cols > MAX_GRID {
            return Err(format!("`grid` must be [rows, cols], each 1 to {MAX_GRID}"));
        }
        let opts = RenderOptions { background: Some([255, 255, 255, 255]), printing_only: true, ..Default::default() };
        let img = self.render_area(doc, cache, si, area, scale, &opts).ok_or("the probe rect is too large to render at this scale")?;
        if rows > img.height as usize || cols > img.width as usize {
            return Err(format!(
                "`grid` [{rows}, {cols}] is finer than the {}×{} pixels the rect renders to: give a higher `scale`",
                img.width, img.height
            ));
        }
        let grid = req
            .grid
            .map(|_| (0..rows).map(|r| (0..cols).map(|c| stats(&img, span(c, cols, img.width), span(r, rows, img.height))).collect()).collect());
        Ok(Probe { width: img.width, height: img.height, all: stats(&img, 0..img.width, 0..img.height), grid })
    }
}

/// Pixel range of part `i` of `n` equal parts of `len` pixels.
fn span(i: usize, n: usize, len: u32) -> std::ops::Range<u32> {
    let at = |k: usize| (k as u64 * len as u64 / n as u64) as u32;
    at(i)..at(i + 1)
}

fn stats(img: &Rendered, xs: std::ops::Range<u32>, ys: std::ops::Range<u32>) -> RegionStats {
    let (mut all, mut ink, mut n, mut inked) = ([0u64; 3], [0u64; 3], 0u64, 0u64);
    for y in ys {
        for x in xs.clone() {
            let i = (y as usize * img.width as usize + x as usize) * 4;
            let Some(&[r, g, b, _]) = img.pixels.get(i..i + 4).and_then(|p| <&[u8; 4]>::try_from(p).ok()) else { continue };
            let px = [r as u64, g as u64, b as u64];
            n += 1;
            (0..3).for_each(|k| all[k] += px[k]);
            if r.min(g).min(b) < INK_BELOW {
                inked += 1;
                (0..3).for_each(|k| ink[k] += px[k]);
            }
        }
    }
    let mean = |sum: [u64; 3], count: u64| sum.map(|v| (v as f64 / count.max(1) as f64).round() as u8);
    RegionStats { coverage: if n == 0 { 0.0 } else { inked as f64 / n as f64 }, mean: mean(all, n), ink: (inked > 0).then(|| mean(ink, inked)) }
}
