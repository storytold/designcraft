//! Header-only JPEG XL probing: codestream dimensions, codestream orientation, and EXIF/XMP
//! resolution (plain `Exif`/`xml ` and bounded `brob`-compressed boxes) without decoding pixels.

use std::borrow::Cow;
use std::io::Read;

const CONTAINER_SIGNATURE: &[u8] = b"\0\0\0\x0cJXL \r\n\x87\n";
const MAX_BOXES: usize = 4096;
/// Maximum total decompressed size accepted across `brob`-compressed metadata boxes in one file
/// (8 MiB, matching `craft-jxl`'s `BROB_CAP`).
const METADATA_BROB_CAP: usize = 8 << 20;
/// `SizeHeader` + `ImageMetadata` up through `orientation` takes at most 11 bytes (83 bits).
const HEADER_PREFIX_BYTES: usize = 32;

/// Oriented pixel dimensions and codestream orientation (1–8) parsed from a JPEG XL header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Header {
    pub width: u32,
    pub height: u32,
    pub orientation: u16,
}

/// Parse dimensions and codestream orientation from a bare JPEG XL codestream or ISOBMFF
/// container (`jxlc` / `jxlp`) without decoding frame pixels.
pub(crate) fn probe_header(bytes: &[u8]) -> Option<Header> {
    if bytes.starts_with(&[0xFF, 0x0A]) {
        return parse_codestream_header(bytes);
    }
    if !bytes.starts_with(CONTAINER_SIGNATURE) {
        return None;
    }
    let mut partial = Vec::new();
    for (kind, body) in ContainerBoxes::new(bytes) {
        if kind == b"jxlc" {
            return parse_codestream_header(body);
        }
        if kind == b"jxlp" {
            let index_bytes = body.get(..4)?;
            let index = u32::from_be_bytes([index_bytes[0], index_bytes[1], index_bytes[2], index_bytes[3]]);
            let chunk = body.get(4..)?;
            let need = HEADER_PREFIX_BYTES.saturating_sub(partial.len());
            partial.extend_from_slice(chunk.get(..need).unwrap_or(chunk));
            if partial.len() >= HEADER_PREFIX_BYTES || (index & 0x8000_0000) != 0 {
                return parse_codestream_header(&partial);
            }
        }
    }
    if partial.is_empty() { None } else { parse_codestream_header(&partial) }
}

/// Resolution (DPI) from a JPEG XL container's EXIF and XMP (`Exif`, `xml `, or `brob`-compressed)
/// boxes, oriented by the codestream orientation `jxl-oxide` applies to rendered pixels.
pub(crate) fn resolution(bytes: &[u8]) -> Option<(f64, f64)> {
    let header = probe_header(bytes)?;
    let (exif, xmp) = metadata_payloads(bytes);
    let dpi = craft_image_codecs::resolution::resolution(exif.as_deref(), xmp.as_deref()).map(|(x, y)| (f64::from(x), f64::from(y)))?;
    Some(if (5..=8).contains(&header.orientation) { (dpi.1, dpi.0) } else { dpi })
}

/// First plain or `brob`-compressed `Exif` (TIFF) and `xml ` (UTF-8 XMP) payloads in a JPEG XL
/// container, sharing one [`METADATA_BROB_CAP`] decompression budget.
fn metadata_payloads(bytes: &[u8]) -> (Option<Cow<'_, [u8]>>, Option<Cow<'_, str>>) {
    if !bytes.starts_with(CONTAINER_SIGNATURE) {
        return (None, None);
    }
    let mut exif: Option<Cow<'_, [u8]>> = None;
    let mut xmp: Option<Cow<'_, str>> = None;
    let mut brob_budget = METADATA_BROB_CAP;
    for (kind, body) in ContainerBoxes::new(bytes) {
        if exif.is_none() && kind == b"Exif" {
            exif = tiff_after_offset(body).map(Cow::Borrowed);
        } else if xmp.is_none() && kind == b"xml " {
            xmp = std::str::from_utf8(body).ok().map(Cow::Borrowed);
        } else if kind == b"brob"
            && let Some(inner) = body.get(..4)
            && let Some(compressed) = body.get(4..)
        {
            let want_exif = exif.is_none() && inner == b"Exif";
            let want_xmp = xmp.is_none() && inner == b"xml ";
            if (want_exif || want_xmp) && brob_budget > 0 {
                match inflate_capped(compressed, brob_budget) {
                    Ok(inflated) => {
                        brob_budget = brob_budget.saturating_sub(inflated.len());
                        if want_exif {
                            exif = tiff_after_offset(&inflated).map(|s| Cow::Owned(s.to_vec()));
                        } else if let Ok(text) = String::from_utf8(inflated) {
                            xmp = Some(Cow::Owned(text));
                        }
                    }
                    Err(spent) => {
                        brob_budget = brob_budget.saturating_sub(spent);
                    }
                }
            }
        }
        if exif.is_some() && xmp.is_some() {
            break;
        }
    }
    (exif, xmp)
}

/// Strip the 4-byte big-endian TIFF header offset that leads a JPEG XL `Exif` box body.
fn tiff_after_offset(body: &[u8]) -> Option<&[u8]> {
    let off_bytes = body.get(..4)?;
    let off = u32::from_be_bytes([off_bytes[0], off_bytes[1], off_bytes[2], off_bytes[3]]) as usize;
    body.get(4usize.checked_add(off)?..)
}

/// Reject RFC 7932 large-window Brotli streams (WBITS bits `1, 000, 001`) before decoding.
fn window_is_small(compressed: &[u8]) -> bool {
    let Some(first) = compressed.first() else { return true };
    let wide = first & 1 == 1;
    let long_form = (first >> 1) & 7;
    let short_form = (first >> 4) & 7;
    !(wide && long_form == 0 && short_form == 1)
}

/// Inflate a Brotli stream into at most `cap` bytes; `Err(spent)` carries bytes produced before
/// refusal (large window, stream error, or over `cap`) so the caller can charge its budget.
fn inflate_capped(compressed: &[u8], cap: usize) -> Result<Vec<u8>, usize> {
    if !window_is_small(compressed) {
        return Err(0);
    }
    let limit = u64::try_from(cap).ok().and_then(|c| c.checked_add(1)).ok_or(0usize)?;
    let mut out = Vec::new();
    let read = brotli_decompressor::Decompressor::new(compressed, 4096).take(limit).read_to_end(&mut out);
    if read.is_err() || out.len() > cap {
        return Err(out.len());
    }
    Ok(out)
}

/// Bounded iterator over top-level ISOBMFF boxes after the 12-byte JPEG XL signature box.
struct ContainerBoxes<'a> {
    bytes: &'a [u8],
    pos: usize,
    seen: usize,
}

impl<'a> ContainerBoxes<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: CONTAINER_SIGNATURE.len(), seen: 0 }
    }
}

impl<'a> Iterator for ContainerBoxes<'a> {
    type Item = (&'a [u8], &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        if self.seen >= MAX_BOXES || self.pos >= self.bytes.len() {
            return None;
        }
        let head = self.bytes.get(self.pos..self.pos.checked_add(8)?)?;
        let size32 = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let kind = &head[4..8];
        let (header_len, end) = match size32 {
            0 => (8usize, self.bytes.len()),
            1 => {
                let ext = self.bytes.get(self.pos.checked_add(8)?..self.pos.checked_add(16)?)?;
                let size64 = u64::from_be_bytes([ext[0], ext[1], ext[2], ext[3], ext[4], ext[5], ext[6], ext[7]]);
                let size = usize::try_from(size64).ok().filter(|&s| s >= 16)?;
                let end = self.pos.checked_add(size).filter(|&e| e <= self.bytes.len())?;
                (16usize, end)
            }
            2..=7 => return None,
            n => {
                let end = self.pos.checked_add(n as usize).filter(|&e| e <= self.bytes.len())?;
                (8usize, end)
            }
        };
        if end <= self.pos {
            return None;
        }
        let body = self.bytes.get(self.pos.checked_add(header_len)?..end)?;
        self.pos = end;
        self.seen += 1;
        Some((kind, body))
    }
}

/// Parse ISO/IEC 18181-1 `SizeHeader` and `ImageMetadata.orientation` (LSB-first bitstream).
fn parse_codestream_header(bytes: &[u8]) -> Option<Header> {
    if !bytes.starts_with(&[0xFF, 0x0A]) {
        return None;
    }
    let mut r = BitReader::new(bytes.get(2..)?);
    let div8 = r.bit()?;
    let raw_h = if div8 { r.bits(5)?.checked_add(1)?.checked_mul(8)? } else { read_dim(&mut r)? };
    let ratio = r.bits(3)?;
    let raw_w =
        if ratio == 0 { if div8 { r.bits(5)?.checked_add(1)?.checked_mul(8)? } else { read_dim(&mut r)? } } else { ratio_width(ratio, raw_h)? };
    if raw_w == 0 || raw_h == 0 {
        return None;
    }
    let all_default = r.bit()?;
    let orientation = if all_default {
        1u16
    } else if r.bit()? {
        u16::try_from(r.bits(3)?.checked_add(1)?).ok()?
    } else {
        1u16
    };
    let (width, height) = if (5..=8).contains(&orientation) { (raw_h, raw_w) } else { (raw_w, raw_h) };
    Some(Header { width, height, orientation })
}

fn read_dim(r: &mut BitReader<'_>) -> Option<u32> {
    let bits = match r.bits(2)? {
        0 => 9,
        1 => 13,
        2 => 18,
        _ => 30,
    };
    r.bits(bits)?.checked_add(1)
}

fn ratio_width(ratio: u32, height: u32) -> Option<u32> {
    let h = u64::from(height);
    let w = match ratio {
        1 => h,
        2 => h.checked_mul(12)? / 10,
        3 => h.checked_mul(4)? / 3,
        4 => h.checked_mul(3)? / 2,
        5 => h.checked_mul(16)? / 9,
        6 => h.checked_mul(5)? / 4,
        7 => h.checked_mul(2)?,
        _ => return None,
    };
    u32::try_from(w).ok().filter(|&v| v > 0)
}

/// LSB-first bitstream reader over a slice (up to 30 bits per read).
struct BitReader<'a> {
    bytes: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, bit_pos: 0 }
    }

    fn bit(&mut self) -> Option<bool> {
        Some(self.bits(1)? != 0)
    }

    fn bits(&mut self, count: usize) -> Option<u32> {
        if count > 32 {
            return None;
        }
        let mut out = 0u32;
        for i in 0..count {
            let byte = *self.bytes.get(self.bit_pos / 8)?;
            let bit = u32::from((byte >> (self.bit_pos % 8)) & 1);
            out |= bit << i;
            self.bit_pos = self.bit_pos.checked_add(1)?;
        }
        Some(out)
    }
}
