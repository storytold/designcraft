//! Embedded raster resolution: the density a placed graphic was saved with, so placing honors
//! it instead of assuming 72 ppi (#1991: a 600 px photo saved at 600 dpi places one inch wide).
//! Delegates container resolution probes to `craft-image-codecs` (`file_resolution`, which reads
//! JPEG Photoshop ResolutionInfo -> XMP -> EXIF -> JFIF, PNG eXIf, WebP EXIF, and classic TIFF;
//! plus `exif_resolution`, `png_probe::pixels_per_meter`, and `bmp_probe::pixels_per_meter`) and
//! PSD `ResolutionInfo` to [`crate::psd`]. JPEG EXIF orientation uses the shared strict APP1
//! reader (`jpeg_probe::strict_exif_orientation`: `"Exif\0\0"` with complete segment bounds,
//! before the first scan). GIF and files without (usable) metadata report nothing and keep the
//! pixel-is-a-point size.

/// Dots per inch in x and y, when the file carries usable resolution metadata.
pub fn raster_resolution(bytes: &[u8]) -> Option<(f64, f64)> {
    if bytes.len() < 8 {
        return None;
    }
    if crate::is_jxl(bytes) {
        return jxl_resolution(bytes);
    }
    let dpi = if bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        && let Some(dpi) = png_resolution(bytes)
    {
        Some(dpi)
    } else if bytes.starts_with(b"BM") {
        bmp_resolution(bytes)
    } else if crate::is_psd(bytes) {
        crate::psd::resolution(bytes)
    } else {
        craft_image_codecs::resolution_probe::file_resolution(bytes).map(|(x, y)| (f64::from(x), f64::from(y)))
    }?;
    Some(if (5..=8).contains(&orientation(bytes)) { (dpi.1, dpi.0) } else { dpi })
}

/// The EXIF/TIFF orientation (1–8) of `bytes`, or 1 when absent or unreadable. Decoding turns
/// the pixels upright by it; a file embedded as it is still carries it.
pub fn orientation(bytes: &[u8]) -> u16 {
    if bytes.starts_with(b"\xFF\xD8\xFF") {
        return craft_image_codecs::jpeg_probe::strict_exif_orientation(bytes);
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return craft_image_codecs::png_probe::header(bytes).map_or(1, |(_, _, o)| o);
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return craft_image_codecs::webp_probe::header(bytes).map_or(1, |(_, _, o)| o);
    }
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        return craft_image_codecs::tiff_orientation(bytes);
    }
    1
}

/// Resolution (DPI) of a JPEG XL container's EXIF metadata (plain `Exif` or Brotli-compressed
/// `brob` box), oriented by the codestream orientation `craft-jxl` applies to the pixels.
fn jxl_resolution(bytes: &[u8]) -> Option<(f64, f64)> {
    if !jxl_has_exif_box(bytes) {
        return None;
    }
    let limits = craft_jxl::DecodeLimits {
        max_pixels: crate::MAX_RGBA_BYTES / 4,
        max_tracked_bytes: Some(crate::MAX_RGBA_BYTES),
        max_input_bytes: usize::MAX,
    };
    let decoded = craft_jxl::decode(bytes, limits).ok()?;
    let exif = decoded.metadata.exif.as_deref()?;
    let dpi = craft_image_codecs::resolution::exif_resolution(exif).map(|(x, y)| (f64::from(x), f64::from(y)))?;
    Some(if (5..=8).contains(&decoded.source_orientation) { (dpi.1, dpi.0) } else { dpi })
}

/// Whether a JPEG XL ISOBMFF container carries a plain or `brob`-compressed `Exif` box.
fn jxl_has_exif_box(bytes: &[u8]) -> bool {
    const SIGNATURE: &[u8] = b"\0\0\0\x0cJXL \r\n\x87\n";
    const MAX_BOXES: usize = 4096;
    if !bytes.starts_with(SIGNATURE) {
        return false;
    }
    let mut pos = SIGNATURE.len();
    for _ in 0..MAX_BOXES {
        let Some(head) = bytes.get(pos..pos.saturating_add(8)).filter(|h| h.len() == 8) else {
            break;
        };
        let size32 = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let kind = &head[4..8];
        let (header_len, end) = match size32 {
            0 => (8usize, bytes.len()),
            1 => {
                let Some(ext) = bytes.get(pos.saturating_add(8)..pos.saturating_add(16)).filter(|e| e.len() == 8) else {
                    break;
                };
                let size64 = u64::from_be_bytes([ext[0], ext[1], ext[2], ext[3], ext[4], ext[5], ext[6], ext[7]]);
                let Some(size) = usize::try_from(size64).ok().filter(|&s| s >= 16) else {
                    break;
                };
                let Some(end) = pos.checked_add(size).filter(|&e| e <= bytes.len()) else {
                    break;
                };
                (16usize, end)
            }
            2..=7 => break,
            n => {
                let Some(end) = pos.checked_add(n as usize).filter(|&e| e <= bytes.len()) else {
                    break;
                };
                (8usize, end)
            }
        };
        if kind == b"Exif" {
            return true;
        }
        if kind == b"brob"
            && let Some(body) = bytes.get(pos.saturating_add(header_len)..end)
            && body.get(..4) == Some(b"Exif")
        {
            return true;
        }
        if end <= pos || end == bytes.len() {
            break;
        }
        pos = end;
    }
    false
}

/// PNG `pHYs` pixels-per-metre via the shared probe: meters -> dpi in `f64` (preserving exact
/// placement DPI without `dpi_of_ppm` snapping).
fn png_resolution(bytes: &[u8]) -> Option<(f64, f64)> {
    let (x, y) = craft_image_codecs::png_probe::pixels_per_meter(bytes)?;
    Some((f64::from(x) * 0.0254, f64::from(y) * 0.0254))
}

/// A parsed density is usable when both axes are finite, positive and below the absurdity cap
/// (a corrupt or hostile value falls back to 72 ppi at the call site).
pub fn sane_resolution(dpi: (f64, f64)) -> bool {
    let (dx, dy) = dpi;
    dx.is_finite() && dy.is_finite() && dx >= 1.0 && dy >= 1.0 && dx <= 100_000.0 && dy <= 100_000.0
}

/// Classic TIFF resolution tags of the first IFD: XResolution/YResolution rationals scaled by
/// ResolutionUnit (2 = inch, 3 = cm; a missing unit defaults to inch per the spec).
#[cfg(test)]
pub fn tiff_resolution(tiff: &[u8]) -> Option<(f64, f64)> {
    craft_image_codecs::resolution::exif_resolution(tiff).map(|(x, y)| (f64::from(x), f64::from(y)))
}

// ---------- BMP ----------

/// BITMAPINFOHEADER pixels-per-meter (offset 38/42): meters → dpi.
fn bmp_resolution(bytes: &[u8]) -> Option<(f64, f64)> {
    let (x, y) = craft_image_codecs::bmp_probe::pixels_per_meter(bytes)?;
    Some((f64::from(x) * 0.0254, f64::from(y) * 0.0254))
}
