//! Reduced-size JPEG decoding (1/2, 1/4, 1/8 through the DCT) for screen proxies.

/// The largest reduction [`decode_reduced`] reads straight from a JPEG's 8×8 blocks: 1/8.
pub(crate) const MAX_SHRINK: u8 = 3;

/// The largest decoded image, in bytes (the `image` crate's default allocation limit).
const MAX_BYTES: usize = 512 << 20;

fn limits() -> craft_jpeg::Limits {
    let mut limits = craft_jpeg::Limits::default();
    limits.max_alloc = MAX_BYTES as u64;
    limits
}

/// Whether a JPEG holds four channels (CMYK or YCCK), read from its header.
pub(crate) fn is_cmyk(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xFF, 0xD8])
        && craft_image_codecs::inspect_raster(bytes)
            .ok()
            .flatten()
            .is_some_and(|info| matches!(info.color_type, craft_image_codecs::RasterColorType::Cmyk))
}

/// Output size of a JPEG reduction without decoding pixels. `None` when the reduced decoder
/// cannot handle the JPEG, including its full-size resource limits.
pub(crate) fn reduced_estimate(bytes: &[u8], shrink: u8) -> Option<(u32, u32, usize)> {
    if !bytes.starts_with(&[0xFF, 0xD8]) || shrink == 0 || shrink > MAX_SHRINK {
        return None;
    }
    let (w, h, peak) = craft_jpeg::reduced_estimate(bytes, &limits(), shrink).ok()?;
    // Turning it upright holds a second RGBA copy, and swaps the sides for 5–8.
    let o = craft_image_codecs::jpeg_probe::strict_exif_orientation(bytes);
    if !(2..=8).contains(&o) {
        return Some((w, h, peak));
    }
    let turned = (w as usize).saturating_mul(h as usize).saturating_mul(4);
    let (w, h) = if o >= 5 { (h, w) } else { (w, h) };
    Some((w, h, peak.saturating_add(turned)))
}

/// A YCbCr, RGB or grayscale JPEG decoded at 1/2^`shrink` of its size, each side rounded up, for
/// `shrink` 1 to [`MAX_SHRINK`]: straight RGBA and whether the image has colour. `None` for CMYK,
/// 12-bit and lossless JPEGs, other formats and anything that doesn't decode. `None` as well for a
/// JPEG whose full size is over the full decode's limit, and for a progressive JPEG whose
/// full-size coefficients take more than [`MAX_BYTES`]; the full decode applies its own limits to
/// those.
pub(crate) fn decode_reduced(bytes: &[u8], shrink: u8) -> Option<(image::RgbaImage, bool)> {
    if !bytes.starts_with(&[0xFF, 0xD8]) || shrink == 0 || shrink > MAX_SHRINK {
        return None;
    }
    let decoded = craft_jpeg::decode_reduced(bytes, &limits(), None, shrink).ok()?;
    let colour = match decoded.components {
        3 => true,
        1 => false,
        _ => return None,
    };
    let craft_jpeg::Samples::U8(px) = decoded.samples else {
        return None;
    };
    let pixels = usize::try_from(decoded.width).ok()?.checked_mul(usize::try_from(decoded.height).ok()?)?;
    let rgba: Vec<u8> = if colour {
        if px.len() != pixels.checked_mul(3)? {
            return None;
        }
        px.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect()
    } else {
        if px.len() != pixels {
            return None;
        }
        px.iter().flat_map(|&v| [v, v, v, 255]).collect()
    };
    // Upright for its EXIF orientation, as the full decode is: the proxy saved with a linked photo and
    // the levels the screen draws come from here.
    let (w, h, rgba) = upright(decoded.width, decoded.height, rgba, craft_image_codecs::jpeg_probe::strict_exif_orientation(bytes))?;
    Some((image::RgbaImage::from_raw(w, h, rgba)?, colour))
}

/// RGBA pixels, `w` × `h`, turned upright for EXIF orientation `o` (1–8; others leave them as
/// they are) → their size and pixels.
fn upright(w: u32, h: u32, rgba: Vec<u8>, o: u16) -> Option<(u32, u32, Vec<u8>)> {
    if !(2..=8).contains(&o) {
        return Some((w, h, rgba));
    }
    let img = craft_image_codecs::Image::from_u8(w, h, craft_image_codecs::ChannelLayout::Rgba, rgba).ok()?.oriented(o).ok()?;
    Some((img.width(), img.height(), img.into_data()))
}
