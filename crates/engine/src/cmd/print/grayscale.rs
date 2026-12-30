use designcraft_pdf::{Mirror, RasterBudget, RasterPdf, RasterRows, RasterSpace};

use super::separation::Film;

/// The Rec. 709 luma of an opaque pixel.
pub(super) fn luma([r, g, b]: [u8; 3]) -> u8 {
    ((u32::from(r) * 2126 + u32::from(g) * 7152 + u32::from(b) * 722 + 5000) / 10_000) as u8
}

/// Adds the grey `pixels`, `width` a row and a byte each, to `out` as a page of `points`.
pub(super) fn add_page(out: &mut RasterPdf, points: (f64, f64), width: u32, pixels: &[u8], budget: &RasterBudget) -> designcraft_pdf::Result<()> {
    // Equal sRGB channels give neutral output in the queue's PDF filters and viewers.
    let mut rows = RasterRows::new(width, RasterSpace::Rgb, budget)?;
    for part in pixels.chunks((width as usize).saturating_mul(256).max(1)) {
        rows.push(&part.iter().flat_map(|&v| [v; 3]).collect::<Vec<u8>>())?;
    }
    out.page(points, rows, Mirror::default(), None)
}

/// Render and paint the selected print pages like the network path in #1097, independently of
/// whether the target queue honors the driver's color hint. `film` turns each page, `names` names
/// them for an error (by position without one), and their data counts towards `budget`.
pub(crate) fn convert(pdf: &[u8], title: &str, film: Film, names: &[String], budget: &RasterBudget) -> Result<Vec<u8>, String> {
    const DPI: f64 = 300.0;
    let sizes = designcraft_render::pdf_page_sizes(pdf).ok_or("cannot read print pages for grayscale")?;
    let mut out = RasterPdf::default();
    for (index, (w, h)) in sizes.into_iter().enumerate() {
        let name = page_name(names, index);
        let side = (w.max(h) * DPI / 72.0).round().clamp(1.0, 8000.0) as u32;
        let raster = designcraft_render::render_pdf_page_checked(pdf, index, side)
            .map_err(|error| format!("cannot render page {name} in grayscale: {error}"))?;
        let mut pixels: Vec<u8> = raster
            .data()
            .iter()
            .map(|px| {
                // Composite the premultiplied samples onto white before applying Rec. 709 luma.
                let over_white = |channel: u8| (u32::from(channel) + (255 - u32::from(px.a))).min(255);
                luma([px.r, px.g, px.b].map(|c| over_white(c) as u8))
            })
            .collect();
        film.apply(&mut pixels, usize::from(raster.width()));
        add_page(&mut out, (w, h), u32::from(raster.width()), &pixels, budget).map_err(|error| format!("page {name}: {error}"))?;
    }
    out.finish(title).map_err(|error| error.to_string())
}

/// The name of the page at `index`, its position without one.
pub(super) fn page_name(names: &[String], index: usize) -> String {
    names.get(index).cloned().unwrap_or_else(|| (index + 1).to_string())
}
