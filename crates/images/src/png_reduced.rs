//! Reduced-size PNG decoding (1/2, 1/4, 1/8) for a PNG past the full decode's budget: its rows
//! stream through a box filter, so the full-size image is never held.

use craft_image_codecs::{ChannelLayout, CodecError, Limits, PngDecodeRows, SampleType};
use image::RgbaImage;

use crate::colour::{DisplayColour, Pixels, to_display_rgba};

pub(crate) fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

/// A PNG that only this decoder reads: one past the full decode's budget.
pub(crate) fn applies(bytes: &[u8]) -> bool {
    is_png(bytes) && crate::too_large_to_decode(bytes)
}

/// The most one group of source rows, or the PNG's decoded text, may hold. A group is at most
/// 16 MiB (`2^18` RGBA16 pixels a row, 8 rows); the text is kept until the last row is read.
const MAX_HELD: u64 = 32 << 20;

/// The size and plausibility checks of a full decode; the rows are never all held.
fn limits() -> Limits {
    Limits { max_alloc: MAX_HELD, ..Limits::default() }
}

/// The reduced size at `1 / 2^shrink` and the bytes of one source row, after the decoder's own
/// header and data checks. `None` when the rows can't stream in final order (interlaced or
/// animated) or the reduced image is itself over budget.
fn open(bytes: &[u8], shrink: u8) -> Option<(u32, u32, usize)> {
    open_within(bytes, shrink, &limits())
}

fn open_within(bytes: &[u8], shrink: u8, limits: &Limits) -> Option<(u32, u32, usize)> {
    if !applies(bytes) || !(1..=crate::MAX_REDUCED_SHRINK).contains(&shrink) {
        return None;
    }
    let dec = PngDecodeRows::new_bounded_streaming(bytes, limits).ok()?;
    if !dec.streamable() {
        return None;
    }
    let h = dec.header();
    let step = 1u32 << shrink;
    let (rw, rh) = (h.width.div_ceil(step), h.height.div_ceil(step));
    if crate::over_rgba_budget(rw, rh) {
        return None;
    }
    let sample = if h.sample == SampleType::U16 { 2 } else { 1 };
    let line = usize::try_from(h.width).ok()?.checked_mul(h.layout.channels() * sample)?;
    Some((rw, rh, line))
}

/// Reduced `(width, height, estimated_peak_bytes)` without decoding any pixels: the output, a
/// row of sums, one group of source rows and the decoded text, up to `limits`.
pub(crate) fn reduced_estimate(bytes: &[u8], shrink: u8) -> Option<(u32, u32, usize)> {
    reduced_estimate_within(bytes, shrink, &limits())
}

pub(crate) fn reduced_estimate_within(bytes: &[u8], shrink: u8, limits: &Limits) -> Option<(u32, u32, usize)> {
    let (rw, rh, line) = open_within(bytes, shrink, limits)?;
    let out = usize::try_from(rw).ok()?.checked_mul(usize::try_from(rh).ok()?)?.checked_mul(4)?;
    let sums = usize::try_from(rw).ok()?.checked_mul(32)?;
    let group = line.checked_mul(1 << shrink)?;
    let text = usize::try_from(limits.max_alloc).unwrap_or(usize::MAX);
    Some((rw, rh, out.saturating_add(sums).saturating_add(group).saturating_add(text)))
}

/// [`crate::decode_rgba`] at `1 / 2^shrink` (each side rounded up) for a PNG past its budget.
pub(crate) fn decode_reduced(bytes: &[u8], shrink: u8) -> Option<RgbaImage> {
    open(bytes, shrink)?;
    reduce(bytes, shrink)
}

/// One pixel of a decoded row as 8-bit RGBA.
fn pixel(row: &[u8], x: usize, layout: ChannelLayout, wide: bool) -> [u8; 4] {
    let n = layout.channels();
    let at = |c: usize| -> u8 {
        if wide {
            let i = (x * n + c) * 2;
            let v = u16::from_ne_bytes([row[i], row[i + 1]]);
            u8::try_from((u32::from(v) * 255 + 32_767) / 65_535).unwrap_or(u8::MAX)
        } else {
            row[x * n + c]
        }
    };
    match layout {
        ChannelLayout::Gray => {
            let v = at(0);
            [v, v, v, 255]
        }
        ChannelLayout::GrayA => {
            let v = at(0);
            [v, v, v, at(1)]
        }
        ChannelLayout::Rgb => [at(0), at(1), at(2), 255],
        _ => [at(0), at(1), at(2), at(3)],
    }
}

/// The box filter over any PNG whose rows stream: each `2^shrink` square of pixels averaged with
/// its colour weighted by alpha, so clear pixels don't darken the edge of what they surround.
pub(crate) fn reduce(bytes: &[u8], shrink: u8) -> Option<RgbaImage> {
    reduce_within(bytes, shrink, &limits())
}

/// [`reduce`] under `limits`, which bound one group of rows, not the full-size image.
pub(crate) fn reduce_within(bytes: &[u8], shrink: u8, limits: &Limits) -> Option<RgbaImage> {
    let step = 1usize << shrink;
    let mut dec = PngDecodeRows::new_bounded_streaming(bytes, limits).ok()?;
    if !dec.streamable() {
        return None;
    }
    let h = dec.header();
    let mut sums: Vec<[u64; 4]> = Vec::new();
    let (rw, rh) = (h.width.div_ceil(step as u32), h.height.div_ceil(step as u32));
    let mut out: Vec<u8> = Vec::new();
    out.try_reserve_exact((rw as usize).checked_mul(rh as usize)?.checked_mul(4)?).ok()?;
    let mut rows = |_y0: u32, data: &[u8]| -> Result<(), CodecError> {
        let width = h.width as usize;
        let wide = h.sample == SampleType::U16;
        let line = width * h.layout.channels() * if wide { 2 } else { 1 };
        let cols = width.div_ceil(step);
        sums.clear();
        sums.resize(cols, [0; 4]);
        let mut n_rows = 0u64;
        for row in data.chunks_exact(line) {
            n_rows += 1;
            for x in 0..width {
                let [r, g, b, a] = pixel(row, x, h.layout, wide);
                let a64 = u64::from(a);
                let s = &mut sums[x / step];
                s[0] += u64::from(r) * a64;
                s[1] += u64::from(g) * a64;
                s[2] += u64::from(b) * a64;
                s[3] += a64;
            }
        }
        for (ox, s) in sums.iter().enumerate() {
            let n = n_rows * (step.min(width - ox * step)) as u64;
            let colour = |c: u64| (c + s[3] / 2).checked_div(s[3]).map_or(0, |v| u8::try_from(v).unwrap_or(u8::MAX));
            out.extend([colour(s[0]), colour(s[1]), colour(s[2]), u8::try_from((s[3] + n / 2) / n.max(1)).unwrap_or(u8::MAX)]);
        }
        Ok(())
    };
    let extras = dec.step_stream(u32::try_from(step).ok()?, &mut || true, &mut rows).ok()??;
    if extras.orientation != 1 {
        return None;
    }
    let rgba = RgbaImage::from_raw(rw, rh, out)?;
    let Some(icc) = extras.icc.as_deref() else { return Some(rgba) };
    let px = if h.layout.is_gray() { Pixels::Gray(rgba) } else { Pixels::Rgb(rgba) };
    to_display_rgba(px, Some(icc), &DisplayColour::active())
}
