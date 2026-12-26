//! Photoshop's merged composite, decoded by the shared PSD implementation and colour managed by
//! DesignCraft with a document's colour context.

use craft_psd::header::ColorMode;

use crate::CmykRaster;
use crate::colour::{DisplayColour, Pixels, ReadAs};

/// The largest decoded raster in RGBA bytes.
const MAX_RGBA_BYTES: u64 = 512 << 20;

/// The merged composite as straight RGBA8, read as `read` says in the colour context `display`;
/// `None` when the file is damaged or unsupported.
pub(crate) fn decode(bytes: &[u8], read: &ReadAs, display: &DisplayColour) -> Option<image::RgbaImage> {
    let (file, pixels) = open(bytes)?;
    let header = &file.header;
    if header.color_mode == ColorMode::Cmyk {
        let raster = cmyk(&file, pixels)?;
        return read.display_in(Pixels::Cmyk(raster), file.icc_profile(), display);
    }
    let composite = file.composite_rgba8().ok()?;
    let rgba = image::RgbaImage::from_raw(composite.width, composite.height, composite.data)?;
    match header.color_mode {
        ColorMode::Grayscale | ColorMode::Duotone => read.display_in(Pixels::Gray(rgba), file.icc_profile(), display),
        ColorMode::Rgb => read.display_in(Pixels::Rgb(rgba), file.icc_profile(), display),
        _ => Some(rgba),
    }
}

/// The ICC profile embedded in a Photoshop document; `None` without one or for a damaged file.
pub(crate) fn icc_profile(bytes: &[u8]) -> Option<Vec<u8>> {
    let (file, _) = craft_psd::PsdFile::from_bytes_salvaging(bytes).ok()?;
    file.icc_profile().map(<[u8]>::to_vec)
}

/// A grey or duotone document's composite as the file stores it (no profile applied) with its
/// embedded profile; `None` for other modes, a document without a profile, or a damaged file.
pub(crate) fn decode_grey_with_profile(bytes: &[u8]) -> Option<(image::RgbaImage, Vec<u8>)> {
    let (file, _) = open(bytes)?;
    if !matches!(file.header.color_mode, ColorMode::Grayscale | ColorMode::Duotone) {
        return None;
    }
    let icc = file.icc_profile()?.to_vec();
    let composite = file.composite_rgba8().ok()?;
    Some((image::RgbaImage::from_raw(composite.width, composite.height, composite.data)?, icc))
}

/// A CMYK document's composite as its ink values (0 = no ink) with straight alpha, as [`decode`]
/// would convert them for display; `None` for other modes or a damaged file.
pub(crate) fn decode_cmyk(bytes: &[u8]) -> Option<CmykRaster> {
    let (file, pixels) = open(bytes)?;
    if file.header.color_mode != ColorMode::Cmyk {
        return None;
    }
    cmyk(&file, pixels)
}

/// Whether the file is a Photoshop document (or PSB) in CMYK mode, read from its header.
pub(crate) fn is_cmyk(bytes: &[u8]) -> bool {
    bytes.starts_with(b"8BPS") && bytes.get(24..26) == Some(&[0, 4])
}

/// Whether the file is a Photoshop document (or PSB) in Duotone mode, read from its header. Its
/// pixels decode as grey.
pub(crate) fn is_duotone(bytes: &[u8]) -> bool {
    bytes.starts_with(b"8BPS") && bytes.get(24..26) == Some(&[0, 8])
}

/// The parsed file and its pixel count, `None` when it is damaged, has no pixels or is past the
/// RGBA budget.
fn open(bytes: &[u8]) -> Option<(craft_psd::PsdFile, usize)> {
    let (file, _) = craft_psd::PsdFile::from_bytes_salvaging(bytes).ok()?;
    let header = &file.header;
    let pixels = usize::try_from(header.width).ok()?.checked_mul(usize::try_from(header.height).ok()?)?;
    if pixels == 0 || u64::try_from(pixels).ok()?.checked_mul(4)? > MAX_RGBA_BYTES {
        return None;
    }
    Some((file, pixels))
}

fn cmyk(file: &craft_psd::PsdFile, pixels: usize) -> Option<CmykRaster> {
    let header = &file.header;
    if !matches!(header.depth, 8 | 16) || header.channels < 4 {
        return None;
    }
    let plane = header.row_bytes().checked_mul(usize::try_from(header.height).ok()?)?;
    let decoded = file.decode_merged().ok()?;
    let needed = plane.checked_mul(4)?;
    if decoded.len() < needed {
        return None;
    }
    let alpha_plane = if file.merged_has_alpha() { Some(decoded.get(needed..needed.checked_add(plane)?)?) } else { None };
    let sample = |channel: usize, pixel: usize| -> Option<u8> {
        let bytes_per_sample = usize::from(header.depth / 8);
        let at = channel.checked_mul(plane)?.checked_add(pixel.checked_mul(bytes_per_sample)?)?;
        let value = match header.depth {
            8 => *decoded.get(at)?,
            16 => {
                let v = u16::from_be_bytes(decoded.get(at..at.checked_add(2)?)?.try_into().ok()?);
                ((u32::from(v) * 255 + 32_767) / 65_535) as u8
            }
            _ => return None,
        };
        Some(255 - value)
    };
    let mut inks = Vec::new();
    inks.try_reserve_exact(pixels.checked_mul(4)?).ok()?;
    let mut alpha = Vec::new();
    if alpha_plane.is_some() {
        alpha.try_reserve_exact(pixels).ok()?;
    }
    for p in 0..pixels {
        for channel in 0..4 {
            inks.push(sample(channel, p)?);
        }
        if let Some(plane) = alpha_plane {
            let bytes_per_sample = usize::from(header.depth / 8);
            let at = p.checked_mul(bytes_per_sample)?;
            let a = match header.depth {
                8 => *plane.get(at)?,
                16 => {
                    let v = u16::from_be_bytes(plane.get(at..at.checked_add(2)?)?.try_into().ok()?);
                    ((u32::from(v) * 255 + 32_767) / 65_535) as u8
                }
                _ => return None,
            };
            alpha.push(a);
        }
    }
    let alpha = alpha.iter().any(|&a| a < 255).then_some(alpha);
    Some(CmykRaster { width: header.width, height: header.height, cmyk: inks, alpha })
}

/// ResolutionInfo stores pixels per inch regardless of its display units. Read only the
/// borrowed head within the declared resource section, without allocating or decoding pixels.
/// Preserve the placement policy from #2550: reject incomplete or out-of-range values.
pub(crate) fn resolution(bytes: &[u8]) -> Option<(f64, f64)> {
    let head = craft_psd::HeadView::from_bytes(bytes).ok()?;
    for resource in head.resources() {
        let resource = resource.ok()?;
        if resource.id == craft_psd::resources::ids::RESOLUTION_INFO {
            let info = craft_psd::ResolutionInfo::from_bytes(resource.data).ok()?;
            let (h, v) = (info.h_res(), info.v_res());
            return ((1.0..=10_000.0).contains(&h) && (1.0..=10_000.0).contains(&v)).then_some((h, v));
        }
    }
    None
}

#[cfg(test)]
mod tests;
