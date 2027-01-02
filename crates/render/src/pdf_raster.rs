use super::types::Rendered;
use super::{Affine, HashMap, Pixmap, Rect, pdf_bounds, pdf_hide_layers, pdf_layers, vello_cpu};
use crate::prepare::Prepared;

/// MIME type guess for encoded image bytes.
/// Is this a PDF file (placed PDFs are graphics)?
pub fn is_pdf(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF")
}

/// Page count of a PDF.
pub fn pdf_page_count(bytes: &[u8]) -> Option<usize> {
    let pdf = craft_pdf::open_slice(bytes, None).ok()?;
    Some(pdf.pages().len())
}

/// Whether the PDF opens only with a password, which placing doesn't ask for. A PDF with only
/// an owner password (printing or copying restricted) opens without one.
pub fn pdf_needs_password(bytes: &[u8]) -> bool {
    use craft_pdf::syntax::{DecryptionError, LoadPdfError};
    matches!(craft_pdf::open_slice(bytes, None), Err(craft_pdf::OpenError::Load(LoadPdfError::Decryption(DecryptionError::PasswordProtected))))
}

/// What to say about a graphic whose size can't be read: a PDF that opens only with a password
/// says so, anything else is unsupported or corrupt.
pub fn unreadable_reason(bytes: &[u8]) -> &'static str {
    if is_pdf(bytes) && pdf_needs_password(bytes) { PASSWORD_PROTECTED } else { "unsupported or corrupt image" }
}

/// [`unreadable_reason`] for a PDF that opens only with a password.
pub const PASSWORD_PROTECTED: &str = "the PDF is password-protected; save a copy without the password and place that";

/// Size of PDF page `page` (0-based), in points, as it shows (crop box, rotation applied).
pub fn pdf_page_size(bytes: &[u8], page: usize) -> Option<(f64, f64)> {
    let pdf = craft_pdf::open_slice(bytes, None).ok()?;
    let p = pdf.pages().get(page)?;
    let (w, h) = p.render_dimensions();
    Some((w as f64, h as f64))
}

/// Sizes of every page of a PDF, as [`pdf_page_size`] gives each: the file is opened once.
pub fn pdf_page_sizes(bytes: &[u8]) -> Option<Vec<(f64, f64)>> {
    let pdf = craft_pdf::open_slice(bytes, None).ok()?;
    Some(
        pdf.pages()
            .iter()
            .map(|p| {
                let (w, h) = p.render_dimensions();
                (w as f64, h as f64)
            })
            .collect(),
    )
}

/// A placed page could not be rasterized completely for export.
#[derive(Debug, thiserror::Error)]
pub enum PdfRasterError {
    #[error("{0}")]
    Input(#[source] craft_pdf::OpenError),
    #[error("{0}")]
    Render(#[from] craft_pdf::raster::Error),
    #[error("the PDF page could not be read or rendered")]
    InvalidPage,
    #[error("PDF page {page} is unavailable; choose an existing page in Image Import Options or place the replacement PDF again")]
    MissingPage { page: usize },
    #[error("the selected PDF layers could not be hidden")]
    LayerRewrite,
    #[error("an image could not be decoded or exceeded the PDF renderer's resource limits; repair or replace this placed PDF before exporting again")]
    ImageDecode,
    #[error("the PDF renderer encountered an unsupported font")]
    UnsupportedFont,
    #[error(
        "the PDF renderer could not read all page content or reached its resource limits; repair or replace this placed PDF before exporting again"
    )]
    ContentTruncated,
}

/// Reject oversized PDFs before placement, layer rewriting or output allocation.
pub fn check_pdf_input_size(size: usize) -> Result<(), PdfRasterError> {
    craft_pdf::check_input_size(size).map_err(PdfRasterError::Input)
}

/// PDF page `page` as PNG, its longer side about `max_side` pixels, with the `hidden` layers off.
/// Only the `shown` part ([`designcraft_doc::Asset::shown_box`]) is kept when given.
/// Returns `None` on the same failures as [`pdf_page_png_checked`].
pub fn pdf_page_png(bytes: &[u8], page: usize, max_side: u32, hidden: &[String], shown: Option<[f64; 4]>) -> Option<Vec<u8>> {
    pdf_page_png_checked(bytes, page, max_side, hidden, shown).ok()
}

/// Rasterize a placed page for export, preserving available interpreter diagnostics.
/// This cannot detect backend approximations that do not emit an interpreter warning.
pub fn pdf_page_png_checked(bytes: &[u8], page: usize, max_side: u32, hidden: &[String], shown: Option<[f64; 4]>) -> Result<Vec<u8>, PdfRasterError> {
    pdf_page_png_options_checked(bytes, page, max_side, (!hidden.is_empty()).then_some(hidden), shown)
}

/// Rasterize with an explicit visibility override: `Some(&[])` enables every layer;
/// `None` retains file defaults. The legacy entry point keeps its empty-list semantics.
pub fn pdf_page_png_options_checked(
    bytes: &[u8],
    page: usize,
    max_side: u32,
    hidden: Option<&[String]>,
    shown: Option<[f64; 4]>,
) -> Result<Vec<u8>, PdfRasterError> {
    check_pdf_input_size(bytes.len())?;
    let data = if let Some(hidden) = hidden {
        std::borrow::Cow::Owned(pdf_hide_layers(bytes, hidden).ok_or(PdfRasterError::LayerRewrite)?)
    } else {
        std::borrow::Cow::Borrowed(bytes)
    };
    let pm = render_pdf_page_checked(&data, page, max_side)?;
    let pm = match shown {
        Some(frac) => crop_pixmap(&pm, frac).ok_or(PdfRasterError::InvalidPage)?,
        None => pm,
    };
    let pixels = pm.data().iter().flat_map(|p| [p.r, p.g, p.b, p.a]).collect();
    Ok(Rendered { width: u32::from(pm.width()), height: u32::from(pm.height()), pixels }.to_png())
}

/// Rasterize a PDF page and fail if the renderer reports lost page content.
pub fn render_pdf_page_checked(bytes: &[u8], page: usize, max_side: u32) -> Result<Pixmap, PdfRasterError> {
    let raster = render_pdf_raster(bytes, page, max_side)?;
    complete(raster.diagnostics)?;
    Ok(raster_pixmap(&raster))
}

/// Rasterize PDF page `page` so its longer side is about `max_side` pixels (screen display).
/// Export callers that need failure diagnostics use [`render_pdf_page_checked`].
pub fn render_pdf_page(bytes: &[u8], page: usize, max_side: u32) -> Option<Pixmap> {
    #[cfg(test)]
    PDF_RENDERS.with(|n| n.set(n.get() + 1));
    let raster = render_pdf_raster(bytes, page, max_side).ok()?;
    Some(raster_pixmap(&raster))
}

fn raster_pixmap(raster: &craft_pdf::raster::Raster) -> Pixmap {
    let data = raster.bytes().as_chunks::<4>().0.iter().map(|c| vello_cpu::color::PremulRgba8 { r: c[0], g: c[1], b: c[2], a: c[3] }).collect();
    Pixmap::from_parts(data, raster.width as u16, raster.height as u16)
}

#[cfg(test)]
thread_local! {
    /// How many PDF pages [`render_pdf_page`] rasterized on this thread.
    pub(crate) static PDF_RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn render_pdf_raster(bytes: &[u8], page: usize, max_side: u32) -> Result<craft_pdf::raster::Raster, PdfRasterError> {
    let pdf = craft_pdf::open_slice(bytes, None).map_err(|e| match e {
        craft_pdf::OpenError::Load(_) => PdfRasterError::InvalidPage,
        other => PdfRasterError::Input(other),
    })?;
    let p = pdf.pages().get(page).ok_or(PdfRasterError::MissingPage { page: page.saturating_add(1) })?;
    let (w, h) = p.render_dimensions();
    let scale = (max_side as f32 / w.max(h).max(1.0)).min(8.0);
    craft_pdf::raster::render(
        p,
        &craft_pdf::raster::RenderCache::new(),
        &craft_pdf::interpret::InterpreterSettings::default(),
        &craft_pdf::raster::Options { scale: [scale; 2], ..Default::default() },
    )
    .map_err(PdfRasterError::Render)
}

/// A PDF about to be printed as pictures, opened once for all its pages.
pub struct PrintPages(craft_pdf::syntax::Pdf);

/// The side of the tiles a page is drawn in: one render holds at most 8192 pixels a side.
const PRINT_TILE: u32 = 4096;

impl PrintPages {
    pub fn open(bytes: &[u8]) -> Result<Self, PdfRasterError> {
        craft_pdf::open_slice(bytes, None).map(Self).map_err(|e| match e {
            craft_pdf::OpenError::Load(_) => PdfRasterError::InvalidPage,
            other => PdfRasterError::Input(other),
        })
    }

    /// Every page's size in points, as [`pdf_page_size`] gives it.
    pub fn sizes(&self) -> Vec<(f64, f64)> {
        self.0.pages().iter().map(|p| p.render_dimensions()).map(|(w, h)| (f64::from(w), f64::from(h))).collect()
    }

    /// Page `page` (0-based) on white paper, filling `width` × `height` pixels exactly: sRGB, three
    /// bytes a pixel, top row first. Fails, as [`render_pdf_page_checked`] does, if the renderer
    /// reports lost page content.
    pub fn render_rgb(&self, page: usize, size: (u32, u32)) -> Result<Vec<u8>, PdfRasterError> {
        self.render_tiles(page, size, PRINT_TILE)
    }

    /// [`Self::render_rgb`] in tiles of at most `tile` pixels a side.
    pub(crate) fn render_tiles(&self, page: usize, (width, height): (u32, u32), tile_side: u32) -> Result<Vec<u8>, PdfRasterError> {
        use craft_pdf::raster;
        let p = self.0.pages().get(page).ok_or(PdfRasterError::MissingPage { page: page.saturating_add(1) })?;
        let (w, h) = p.render_dimensions();
        if width == 0 || height == 0 || !(w > 0.0 && h > 0.0) {
            return Err(PdfRasterError::InvalidPage);
        }
        let row = width as usize * 3;
        let bytes = row.checked_mul(height as usize).ok_or(raster::Error::OutputLimit)?;
        let mut rgb = Vec::new();
        rgb.try_reserve_exact(bytes).map_err(|_| raster::Error::Allocation)?;
        rgb.resize(bytes, 0u8);
        let cache = raster::RenderCache::new();
        let settings = craft_pdf::interpret::InterpreterSettings::default();
        for top in (0..height).step_by(tile_side as usize) {
            for left in (0..width).step_by(tile_side as usize) {
                let size = [(width - left).min(tile_side), (height - top).min(tile_side)];
                let options = raster::Options {
                    scale: [width as f32 / w, height as f32 / h],
                    size: Some(size),
                    offset: [left as f32, top as f32],
                    background: [255; 4],
                    ..Default::default()
                };
                let tile = raster::render(p, &cache, &settings, &options)?;
                complete(tile.diagnostics)?;
                for (y, pixels) in tile.bytes().chunks_exact(size[0] as usize * 4).enumerate() {
                    let start = (top as usize + y) * row + left as usize * 3;
                    let out = rgb.get_mut(start..start + size[0] as usize * 3).ok_or(raster::Error::BufferLength)?;
                    // The paper is opaque, so every pixel is.
                    for (to, from) in out.as_chunks_mut::<3>().0.iter_mut().zip(pixels.as_chunks::<4>().0) {
                        *to = [from[0], from[1], from[2]];
                    }
                }
            }
        }
        Ok(rgb)
    }
}

/// An error for page content the renderer reports it lost.
fn complete(diagnostics: craft_pdf::raster::Diagnostics) -> Result<(), PdfRasterError> {
    if diagnostics.image_decode_failed {
        return Err(PdfRasterError::ImageDecode);
    }
    if diagnostics.unsupported_font {
        return Err(PdfRasterError::UnsupportedFont);
    }
    if diagnostics.content_truncated {
        return Err(PdfRasterError::ContentTruncated);
    }
    Ok(())
}

/// A page box of a PDF page (`crop`, `trim`, `bleed`, `art`, `media`) as (x, y, w, h) in points
/// from the top-left of the page as rendered (its visible crop box); missing boxes fall back to the
/// crop box, as PDF readers do.
pub fn pdf_page_box(bytes: &[u8], page: usize, kind: &str) -> Option<(f64, f64, f64, f64)> {
    use craft_pdf::syntax::object::{Rect as PRect, dict::keys};
    let pdf = craft_pdf::open_slice(bytes, None).ok()?;
    let p = pdf.pages().get(page)?;
    let visible = p.intersected_crop_box();
    let page_box = match kind {
        "media" => p.media_box(),
        "trim" | "bleed" | "art" => {
            let key: &[u8] = match kind {
                "trim" => keys::TRIM_BOX,
                "bleed" => keys::BLEED_BOX,
                _ => keys::ART_BOX,
            };
            p.raw().get::<PRect>(key).map(|b| b.intersect(p.media_box())).unwrap_or(visible)
        }
        _ => visible,
    };
    let transform = Affine::new(p.initial_transform(true).as_coeffs());
    let b = transform.transform_rect_bbox(Rect::new(page_box.x0, page_box.y0, page_box.x1, page_box.y1));
    b.is_finite().then_some((b.x0, b.y0, b.width(), b.height()))
}

/// The part of PDF page `page` that `crop` shows: its left, top, right and bottom edges as
/// fractions of the page as rendered (its visible crop box, rotated as it displays), and its size
/// in points. A box the page doesn't define is its crop box, as PDF readers do. The content boxes
/// are the bounds of what the page draws, found from its drawing operations without rendering it
/// (the whole page when it draws nothing).
pub fn pdf_crop_box(bytes: &[u8], page: usize, crop: designcraft_doc::PdfCrop) -> Option<([f64; 4], (f64, f64))> {
    pdf_crop_box_recorded(bytes, page, crop, None)
}

/// [`pdf_crop_box`], with a Bounding Box crop's box as the document placing the PDF recorded it
/// ([`designcraft_doc::Asset::pdf_recorded_box`]). That box is the crop when it lies on the page
/// and holds all the page draws; else (the file changed since, or no box was recorded) the box is
/// measured.
pub fn pdf_crop_box_recorded(
    bytes: &[u8],
    page: usize,
    crop: designcraft_doc::PdfCrop,
    recorded: Option<[f64; 4]>,
) -> Option<([f64; 4], (f64, f64))> {
    use craft_pdf::syntax::object::{Rect as PRect, dict::keys};
    use designcraft_doc::PdfCrop;
    const WHOLE: [f64; 4] = [0.0, 0.0, 1.0, 1.0];
    let pdf = craft_pdf::open_slice(bytes, None).ok()?;
    let p = pdf.pages().get(page)?;
    let (w, h) = p.render_dimensions();
    let (w, h) = (f64::from(w), f64::from(h));
    if !(w > 0.0 && h > 0.0) {
        return None;
    }
    let frac = match crop {
        PdfCrop::Crop => WHOLE,
        PdfCrop::ContentVisible => pdf_bounds::page_content_bounds(bytes, page).unwrap_or(WHOLE),
        PdfCrop::ContentAll => {
            if pdf_layers::has_optional_content(&pdf) {
                // If all-on rewriting is unsupported, a visible-only box could cut
                // off hidden content. Keep the entire page conservatively instead.
                // The rewrite honours the same input limit as `pdf_hide_layers`.
                check_pdf_input_size(bytes.len())
                    .ok()
                    .and_then(|()| pdf_layers::rewrite_layer_visibility(&pdf, &[]))
                    .and_then(|all_on| pdf_bounds::page_content_bounds(&all_on, page))
                    .unwrap_or(WHOLE)
            } else {
                pdf_bounds::page_content_bounds(bytes, page).unwrap_or(WHOLE)
            }
        }
        PdfCrop::Art | PdfCrop::Trim | PdfCrop::Bleed | PdfCrop::Media => {
            let media = p.media_box();
            let b = match crop {
                PdfCrop::Media => media,
                _ => {
                    let key: &[u8] = match crop {
                        PdfCrop::Trim => keys::TRIM_BOX,
                        PdfCrop::Bleed => keys::BLEED_BOX,
                        _ => keys::ART_BOX,
                    };
                    p.raw().get::<PRect>(key).map(|b| b.intersect(media)).unwrap_or_else(|| p.intersected_crop_box())
                }
            };
            // Into rendered page space (y down, rotated, origin at the crop box).
            let r = Affine::new(p.initial_transform(true).as_coeffs()).transform_rect_bbox(Rect::new(b.x0, b.y0, b.x1, b.y1));
            [r.x0 / w, r.y0 / h, r.x1 / w, r.y1 / h]
        }
    };
    let frac = match recorded.filter(|_| matches!(crop, PdfCrop::ContentVisible | PdfCrop::ContentAll)) {
        Some(b) => {
            let m = p.media_box();
            let to_page = Affine::new(p.initial_transform(true).as_coeffs());
            recorded_crop(Rect::new(m.x0, m.y0, m.x1, m.y1), to_page, (w, h), b, frac).unwrap_or(frac)
        }
        None => frac,
    };
    let size = ((frac[2] - frac[0]) * w, (frac[3] - frac[1]) * h);
    (frac.iter().all(|v| v.is_finite()) && size.0 > 0.0 && size.1 > 0.0).then_some((frac, size))
}

/// The recorded box `b` (x0, y0, x1, y1 in user space) as fractions of the page as rendered
/// (`size`, reached through `to_page`), when it lies within the `media` box and holds `measured`,
/// the fractions of what the page draws. A box recorded for another version of the file passes
/// only while the new drawing still fits in it.
fn recorded_crop(media: Rect, to_page: Affine, (w, h): (f64, f64), b: [f64; 4], measured: [f64; 4]) -> Option<[f64; 4]> {
    // Half a point, for a box written to a file rounded.
    const SLACK: f64 = 0.5;
    let user = Rect::new(b[0], b[1], b[2], b[3]);
    let on_page = user.x0 >= media.x0 - SLACK && user.y0 >= media.y0 - SLACK && user.x1 <= media.x1 + SLACK && user.y1 <= media.y1 + SLACK;
    let r = to_page.transform_rect_bbox(user);
    let [l, t, right, bottom] = measured;
    let holds = r.x0 <= l * w + SLACK && r.y0 <= t * h + SLACK && r.x1 >= right * w - SLACK && r.y1 >= bottom * h - SLACK;
    (on_page && holds && r.is_finite() && r.width() > 0.0 && r.height() > 0.0).then_some([r.x0 / w, r.y0 / h, r.x1 / w, r.y1 / h])
}

/// `frac`, a box as fractions of PDF page `page` as rendered ([`pdf_crop_box`]), in the page's
/// user space: x0, y0, x1, y1 in points, y up. IDML records a Bounding Box crop's
/// `GraphicBounds` this way ([`designcraft_doc::Asset::pdf_recorded_box`]).
pub fn pdf_user_box(bytes: &[u8], page: usize, frac: [f64; 4]) -> Option<[f64; 4]> {
    let pdf = craft_pdf::open_slice(bytes, None).ok()?;
    let p = pdf.pages().get(page)?;
    let (w, h) = p.render_dimensions();
    let (w, h) = (f64::from(w), f64::from(h));
    let to_page = Affine::new(p.initial_transform(true).as_coeffs());
    if !(w > 0.0 && h > 0.0) || to_page.determinant() == 0.0 {
        return None;
    }
    let r = to_page.inverse().transform_rect_bbox(Rect::new(frac[0] * w, frac[1] * h, frac[2] * w, frac[3] * h));
    (r.is_finite() && r.width() > 0.0 && r.height() > 0.0).then_some([r.x0, r.y0, r.x1, r.y1])
}

/// The part of the page a placed PDF shows ([`designcraft_doc::Asset::shown_box`]). A Bounding
/// Box crop that import left unmeasured is measured here, once per file, page, crop and recorded
/// box: that interprets the page's drawing, which only drawing or exporting the graphic needs.
pub fn shown_box(asset: &designcraft_doc::Asset) -> Option<[f64; 4]> {
    match shown_box_now(asset, true) {
        Prepared::Ready(b) => b,
        Prepared::Pending | Prepared::Failed => None,
    }
}

/// [`shown_box`]; without `wait`, a crop still to measure is measured in the background
/// ([`Prepared::Pending`]).
pub(crate) fn shown_box_now(asset: &designcraft_doc::Asset, wait: bool) -> Prepared<Option<[f64; 4]>> {
    if !asset.content_box_pending() {
        return Prepared::Ready(asset.shown_box());
    }
    match content_box(&asset.data, asset.page, asset.pdf_crop, asset.pdf_recorded_box, wait) {
        Prepared::Ready(b) => Prepared::Ready(asset.shown(b)),
        Prepared::Pending => Prepared::Pending,
        Prepared::Failed => Prepared::Ready(None),
    }
}

/// A box measured: the file, page and crop, and the box recorded for it (its bits).
type BoxKey = (designcraft_doc::SourceKey, u32, designcraft_doc::PdfCrop, Option<[u64; 4]>);
type ContentBoxes = HashMap<BoxKey, Option<[f64; 4]>>;

/// Boxes remembered; all are forgotten beyond this (measuring one again costs a render).
const MAX_CONTENT_BOXES: usize = 1024;
static CONTENT_BOXES: std::sync::Mutex<Option<ContentBoxes>> = std::sync::Mutex::new(None);

fn known_content_box(key: &BoxKey) -> Option<Option<[f64; 4]>> {
    CONTENT_BOXES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().and_then(|c| c.get(key).copied())
}

/// Measure the box `key` names in `bytes` (outside the lock) and remember it.
fn measure_content_box(key: BoxKey, bytes: &[u8]) -> Option<[f64; 4]> {
    let b = pdf_crop_box_recorded(bytes, key.1 as usize, key.2, key.3.map(|b| b.map(f64::from_bits))).map(|(frac, _)| frac);
    let mut cache = CONTENT_BOXES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let cache = cache.get_or_insert_with(HashMap::new);
    if cache.len() >= MAX_CONTENT_BOXES {
        cache.clear();
    }
    cache.insert(key, b);
    b
}

/// [`pdf_crop_box_recorded`]'s box, cached by the file's key. With `wait` it is measured here
/// (reading a linked file); without, in the background. A linked file that can't be had isn't
/// asked for again until the links change ([`crate::images::unavailable`]).
fn content_box(
    data: &designcraft_doc::AssetData,
    page: u32,
    crop: designcraft_doc::PdfCrop,
    recorded: Option<[f64; 4]>,
    wait: bool,
) -> Prepared<[f64; 4]> {
    let key = (data.key(), page, crop, recorded.map(|b| b.map(f64::to_bits)));
    let known = |b: Option<[f64; 4]>| b.map_or(Prepared::Failed, Prepared::Ready);
    if let Some(b) = known_content_box(&key) {
        return known(b);
    }
    if crate::images::unavailable(data).is_some() {
        return Prepared::Failed;
    }
    if wait {
        return crate::images::load_bytes(data, false).map_or(Prepared::Failed, |bytes| known(measure_content_box(key, &bytes)));
    }
    let source = data.clone();
    let queued = crate::prepare::later(crate::prepare::job_key(("content box", key)), move || {
        if let Some(bytes) = crate::images::load_bytes(&source, true) {
            measure_content_box(key, &bytes);
        }
    });
    match queued {
        crate::prepare::Queued::Yes => Prepared::Pending,
        crate::prepare::Queued::Ran => known_content_box(&key).map_or(Prepared::Failed, known),
    }
}

/// The part of `pm` inside `frac` (left, top, right, bottom as fractions of it); what lies outside
/// `pm` is transparent.
pub fn crop_pixmap(pm: &Pixmap, frac: [f64; 4]) -> Option<Pixmap> {
    let (pw, ph) = (f64::from(pm.width()), f64::from(pm.height()));
    let [l, t, r, b] = [frac[0] * pw, frac[1] * ph, frac[2] * pw, frac[3] * ph].map(f64::round);
    let (w, h) = (r - l, b - t);
    if !(w >= 1.0 && h >= 1.0 && w <= f64::from(u16::MAX) && h <= f64::from(u16::MAX)) {
        return None;
    }
    let (w, h) = (w as u16, h as u16);
    // A box reaching far outside the page would mostly be transparent padding: it gets no more
    // pixels than a page raster may have.
    if u64::from(w) * u64::from(h) > crate::MAX_PAGE_PIXELS {
        return None;
    }
    let mut out = Pixmap::new(w, h);
    let src = pm.data();
    let dst = out.data_mut();
    for y in 0..usize::from(h) {
        let sy = y as f64 + t;
        if sy < 0.0 || sy >= ph {
            continue;
        }
        for x in 0..usize::from(w) {
            let sx = x as f64 + l;
            if sx < 0.0 || sx >= pw {
                continue;
            }
            let (Some(p), Some(q)) = (src.get(sy as usize * usize::from(pm.width()) + sx as usize), dst.get_mut(y * usize::from(w) + x)) else {
                continue;
            };
            *q = *p;
        }
    }
    Some(out)
}

#[cfg(test)]
mod crop_tests {
    use super::*;

    /// A crop box reaching far outside the page gets no bigger a pixmap than a page may have.
    #[test]
    fn crop_outside_the_page_is_bounded() {
        let pm = Pixmap::new(10, 10);
        assert!(crop_pixmap(&pm, [-0.5, -0.5, 1.5, 1.5]).is_some_and(|c| (c.width(), c.height()) == (20, 20)));
        // 60,000 × 60,000 pixels: within u16 each way, far past the page raster budget.
        assert!(crop_pixmap(&pm, [-3000.0, -3000.0, 3000.0, 3000.0]).is_none());
    }

    /// A Bounding Box crop of a linked PDF is measured off the drawing thread, and one whose file
    /// is missing is read once, not on every frame.
    #[test]
    fn a_linked_crop_is_measured_off_the_drawing_thread_and_a_missing_file_is_read_once() {
        use crate::images::tests::linked;
        use designcraft_doc::PdfCrop;
        let generation = designcraft_doc::asset_data::link_generation();
        let missing = linked::file("mem:/missing-crop.pdf", None, 100);
        let mut failed = false;
        for _ in 0..500 {
            match content_box(&missing, 0, PdfCrop::ContentVisible, None, false) {
                Prepared::Failed => {
                    failed = true;
                    break;
                }
                Prepared::Pending => std::thread::sleep(std::time::Duration::from_millis(10)),
                Prepared::Ready(_) => break,
            }
        }
        assert!(failed);
        for _ in 0..5 {
            assert!(matches!(content_box(&missing, 0, PdfCrop::ContentVisible, None, true), Prepared::Failed));
            assert!(matches!(content_box(&missing, 0, PdfCrop::ContentVisible, None, false), Prepared::Failed));
        }
        if designcraft_doc::asset_data::link_generation() == generation {
            assert_eq!(linked::reads("mem:/missing-crop.pdf"), 1);
        }
        let pdf = crate::pdf_layers::tests::two_layer_pdf();
        let data = linked::file("mem:/crop.pdf", Some(pdf.clone()), pdf.len() as u64);
        let mut measured = None;
        for _ in 0..500 {
            match content_box(&data, 0, PdfCrop::ContentVisible, None, false) {
                Prepared::Ready(b) => {
                    measured = Some(b);
                    break;
                }
                Prepared::Pending => std::thread::sleep(std::time::Duration::from_millis(10)),
                Prepared::Failed => break,
            }
        }
        assert_eq!(measured, pdf_crop_box(&pdf, 0, PdfCrop::ContentVisible).map(|(frac, _)| frac));
    }
}
