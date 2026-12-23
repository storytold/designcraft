//! Display colour of placed rasters. Pixels with an embedded ICC profile are converted to sRGB;
//! CMYK pixels go through their own profile, else the working CMYK space. Every raster decode
//! path (JPEG, PNG, TIFF, WebP, PSD) converts here, once, when the image is decoded.
//!
//! Colour management is craft-cms's ([`Profile`], [`Transform`], [`TransformOptions`],
//! [`Intent`], [`Builtin`]); black point compensation is its, as set in the colour settings.
//!
//! Profiles are untrusted input: one that is too large, can't be parsed, doesn't match the
//! pixels or yields no transform is ignored with a log line, and the pixels are shown as the
//! document default reads them (RGB through the working RGB space, grey as is, CMYK through the
//! working CMYK space).
//!
//! A placed image's Image Color Settings pick the source profile ([`SourceChoice`]) and intent
//! ([`to_display_rgba_as`]).

use std::sync::Arc;

use designcraft_color::{Color, cms::Cms};
use image::RgbaImage;

pub use craft_cms::{Builtin, ColorSpace, Intent, Profile, Transform, TransformOptions};

use crate::CmykRaster;

/// Embedded profiles larger than this are ignored.
pub const MAX_ICC_BYTES: usize = 16 << 20;

/// Pixels per conversion call when converting in place (each chunk is copied once).
const CHUNK: usize = 1 << 16;

/// Decoded 8-bit pixels and what their values mean.
pub enum Pixels {
    /// RGB with straight alpha; converted in place.
    Rgb(RgbaImage),
    /// Grey, each pixel `[g, g, g, a]`; converted in place.
    Gray(RgbaImage),
    /// Ink values (0 = no ink).
    Cmyk(CmykRaster),
}

/// How images are shown: the document's RGB and CMYK profiles for pixels read with the document
/// default (`working_rgb` `None`: sRGB, the pixels as decoded; `working_cmyk` `None`: the
/// profile-free formula, for Device CMYK), whether embedded profiles are ignored (colour
/// management off), and the transform options (the document's image intent).
#[derive(Clone, Debug)]
pub struct DisplayColour {
    working_cmyk: Option<Arc<Profile>>,
    working_rgb: Option<Arc<Profile>>,
    ignore_embedded: bool,
    options: TransformOptions,
}

impl DisplayColour {
    pub fn new(working_cmyk: Option<Arc<Profile>>, options: TransformOptions) -> Self {
        Self { working_cmyk, working_rgb: None, ignore_embedded: false, options }
    }

    /// The active colour settings (Edit → Color Settings, with the shown document's profiles):
    /// working spaces, image intent and black point compensation.
    pub fn active() -> Self {
        Self::of(&designcraft_color::cms::active())
    }

    pub fn of(cms: &Cms) -> Self {
        let s = cms.settings();
        Self {
            working_cmyk: cms.cmyk_icc_profile(),
            working_rgb: if cms.rgb_is_srgb() { None } else { designcraft_color::cms::profile_icc(&s.rgb) },
            ignore_embedded: !s.enabled,
            options: TransformOptions { intent: s.image_intent().into(), bpc: s.bpc, ..TransformOptions::default() },
        }
    }

    /// Whether embedded profiles are ignored (colour management is off).
    pub fn ignores_embedded(&self) -> bool {
        self.ignore_embedded
    }
}

/// The source profile a placed raster's pixels are read with (Object › Image Color Settings).
#[derive(Clone, Debug)]
pub enum SourceChoice {
    /// The document's profile for the pixels' model: RGB from the working RGB space, CMYK from
    /// the working CMYK space; grey is shown as is.
    Default,
    /// The file's embedded profile when it has a usable one, else [`SourceChoice::Default`]. A
    /// placed image without Image Color Settings is read this way.
    Embedded,
    /// This profile; one of another colour space than the pixels is ignored with a log line, and
    /// the pixels are read as [`SourceChoice::Default`].
    Profile(Arc<Profile>),
}

/// How one placed image reads its pixels: the source profile and the intent (`None`: the
/// document's image intent).
#[derive(Clone, Debug)]
pub struct ReadAs {
    pub choice: SourceChoice,
    pub intent: Option<Intent>,
}

impl ReadAs {
    /// The embedded profile when usable, else the document default, with the document's image
    /// intent: an image without Image Color Settings.
    pub const STORED: ReadAs = ReadAs { choice: SourceChoice::Embedded, intent: None };

    /// [`to_display_rgba_as`] with these choices and the active display colour.
    pub fn display(&self, px: Pixels, embedded_icc: Option<&[u8]>) -> Option<RgbaImage> {
        self.display_in(px, embedded_icc, &DisplayColour::active())
    }

    /// [`to_display_rgba_as`] with these choices and `display` (a document's colour context).
    pub fn display_in(&self, px: Pixels, embedded_icc: Option<&[u8]>, display: &DisplayColour) -> Option<RgbaImage> {
        to_display_rgba_as(px, embedded_icc, &self.choice, display, self.intent)
    }
}

impl SourceChoice {
    /// The choice of a profile by name (RGB or CMYK, built-in or loaded); `None` when no RGB or
    /// CMYK profile has that name or it has no ICC profile (Device CMYK).
    pub fn named(name: &str) -> Option<Self> {
        named_profile(name).map(Self::Profile)
    }
}

/// The ICC profile of an RGB or CMYK profile name (built-in, loaded, or a name the built-in
/// FOGRA39 profile stands in for). `None` for an unknown name and for Device CMYK, which has no
/// profile.
pub fn named_profile(name: &str) -> Option<Arc<Profile>> {
    designcraft_color::cms::profile_icc(name)
}

/// Straight RGBA8 in display sRGB, read with the embedded profile when it is usable, else the
/// document default ([`to_display_rgba_as`] with [`SourceChoice::Embedded`]). `None` only when a
/// CMYK raster's buffers don't match its size or the output can't be allocated.
pub fn to_display_rgba(px: Pixels, embedded_icc: Option<&[u8]>, display: &DisplayColour) -> Option<RgbaImage> {
    to_display_rgba_as(px, embedded_icc, &SourceChoice::Embedded, display, None)
}

/// Straight RGBA8 in display sRGB, the pixels read with `choice` and converted with `intent`
/// (`None`: the display's image intent). With colour management off (`display` ignores embedded
/// profiles), [`SourceChoice::Embedded`] and [`SourceChoice::Profile`] read as
/// [`SourceChoice::Default`]. `None` only when a
/// CMYK raster's buffers don't match its size or the output can't be allocated.
pub fn to_display_rgba_as(
    px: Pixels,
    embedded_icc: Option<&[u8]>,
    choice: &SourceChoice,
    display: &DisplayColour,
    intent: Option<Intent>,
) -> Option<RgbaImage> {
    let options = TransformOptions { intent: intent.unwrap_or(display.options.intent), ..display.options };
    // The transform from the chosen profile for pixels in `space`; `None`: read them as the
    // document default.
    let chosen = |space: ColorSpace| -> Option<Arc<Transform>> {
        match choice {
            // Colour management off ignores every profile; the graphic keeps its choice.
            SourceChoice::Default => None,
            SourceChoice::Embedded | SourceChoice::Profile(_) if display.ignore_embedded => None,
            SourceChoice::Embedded => embedded_icc.and_then(|icc| to_srgb(&parse(icc, space)?, options)),
            SourceChoice::Profile(p) if p.color_space == space => to_srgb(p, options),
            SourceChoice::Profile(p) => {
                log::warn!("image profile is for {:?}, the pixels are {space:?}: shown with the document default", p.color_space);
                None
            }
        }
    };
    match px {
        Pixels::Rgb(mut img) => {
            let xf = chosen(ColorSpace::Rgb).or_else(|| to_srgb(display.working_rgb.as_deref()?, options));
            if let Some(x) = xf
                && !keeps_rgb(&x)
            {
                let _ = in_place(&mut img, &x);
            }
            Some(img)
        }
        Pixels::Gray(mut img) => {
            if let Some(x) = chosen(ColorSpace::Gray)
                && !keeps_gray(&x)
            {
                let _ = in_place(&mut img, &x);
            }
            Some(img)
        }
        Pixels::Cmyk(raster) => {
            let xf = chosen(ColorSpace::Cmyk).or_else(|| to_srgb(display.working_cmyk.as_deref()?, options));
            cmyk(&raster, xf.as_deref())
        }
    }
}

/// The colour model of a placed raster, as Image Color Settings tell images apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageKind {
    Rgb,
    Cmyk,
    Gray,
    Indexed,
    /// 1 bit per pixel.
    Bitmap,
}

impl ImageKind {
    pub fn id(self) -> &'static str {
        match self {
            ImageKind::Rgb => "rgb",
            ImageKind::Cmyk => "cmyk",
            ImageKind::Gray => "gray",
            ImageKind::Indexed => "indexed",
            ImageKind::Bitmap => "bitmap",
        }
    }

    /// Whether a rendering intent of its own applies (not to grey, indexed and bitmap images).
    pub fn takes_intent(self) -> bool {
        matches!(self, ImageKind::Rgb | ImageKind::Cmyk)
    }

    fn space(self) -> Option<ColorSpace> {
        match self {
            ImageKind::Rgb => Some(ColorSpace::Rgb),
            ImageKind::Cmyk => Some(ColorSpace::Cmyk),
            ImageKind::Gray => Some(ColorSpace::Gray),
            ImageKind::Indexed | ImageKind::Bitmap => None,
        }
    }
}

/// The colour model of the raster `bytes` hold, from its header; `None` for PDF, EPS, SVG and
/// bytes that are no raster image. A raster whose header isn't inspected (WebP) counts as RGB.
pub fn image_kind(bytes: &[u8]) -> Option<ImageKind> {
    use craft_image_codecs::RasterColorType as C;
    if crate::is_pdf(bytes) || crate::is_svg(bytes) || crate::is_eps(bytes) {
        return None;
    }
    // The codec reports a duotone PSD as `Other`, but its pixels decode as grey.
    if crate::psd::is_duotone(bytes) {
        return Some(ImageKind::Gray);
    }
    match craft_image_codecs::inspect_raster(bytes).ok().flatten() {
        Some(info) => Some(match info.color_type {
            C::Bitmap if info.channels == 1 => ImageKind::Bitmap,
            C::Bitmap | C::Gray | C::GrayAlpha => ImageKind::Gray,
            C::Indexed => ImageKind::Indexed,
            C::Cmyk | C::CmykAlpha => ImageKind::Cmyk,
            C::Rgb | C::Rgba | C::Lab | C::Other => ImageKind::Rgb,
        }),
        None => craft_image_codecs::detect(bytes).map(|_| ImageKind::Rgb),
    }
}

/// The name of the profile embedded in the raster `bytes` of `kind` when it is usable for its
/// pixels (it parses, is for the pixels' colour space and converts to sRGB); `None` otherwise,
/// and for indexed and bitmap images, which take no profile.
pub fn embedded_profile_name(bytes: &[u8], kind: ImageKind) -> Option<String> {
    let icc = usable_embedded_icc(bytes, kind)?;
    let p = Profile::parse(&icc).ok()?;
    let desc = p.description.trim_matches(char::from(0)).trim();
    Some(if desc.is_empty() { "Untitled profile".to_string() } else { desc.to_string() })
}

/// The bytes of the profile embedded in the raster `bytes` of `kind`, when it is usable for its
/// pixels (see [`embedded_profile_name`]).
pub fn usable_embedded_icc(bytes: &[u8], kind: ImageKind) -> Option<Vec<u8>> {
    let space = kind.space()?;
    let icc = if crate::is_psd(bytes) { crate::psd::icc_profile(bytes)? } else { crate::embedded_icc(bytes)? };
    to_srgb(&parse(&icc, space)?, TransformOptions::default())?;
    Some(icc)
}

/// Convert straight RGBA8 pixels from `embedded_icc` into sRGB, returning `None` if the profile
/// cannot be parsed as RGB, yields no usable RGB → sRGB transform, or fails during pixel
/// conversion. Unlike [`to_display_rgba`], never falls back to unconverted pixels.
pub fn convert_rgb_to_srgb(mut img: RgbaImage, embedded_icc: &[u8], display: &DisplayColour) -> Option<RgbaImage> {
    let profile = parse(embedded_icc, ColorSpace::Rgb)?;
    let x = to_srgb(&profile, display.options)?;
    if !keeps_rgb(&x) && !in_place(&mut img, &x) {
        return None;
    }
    Some(img)
}

fn parse(icc: &[u8], pixels: ColorSpace) -> Option<Profile> {
    if icc.len() > MAX_ICC_BYTES {
        log::warn!("embedded ICC profile of {} bytes is too large: ignored", icc.len());
        return None;
    }
    match Profile::parse(icc) {
        Ok(p) if p.color_space == pixels => Some(p),
        Ok(p) => {
            log::warn!("embedded ICC profile is for {:?}, the pixels are {pixels:?}: ignored", p.color_space);
            None
        }
        Err(e) => {
            log::warn!("embedded ICC profile can't be read ({e}): ignored");
            None
        }
    }
}

/// A transform from `src` to display sRGB, reusing one built earlier for the same profiles and
/// options (CMYK transforms build a large table).
fn to_srgb(src: &Profile, options: TransformOptions) -> Option<Arc<Transform>> {
    match craft_cms::cached(src, Builtin::Srgb.profile(), options) {
        Ok(x) if x.inputs() == src.channels() && x.outputs() == 3 => Some(x),
        Ok(_) => {
            log::warn!("image ICC profile to sRGB: unexpected channel counts; profile ignored");
            None
        }
        Err(e) => {
            log::warn!("image ICC profile to sRGB: {e}; profile ignored");
            None
        }
    }
}

/// 8-bit display-sRGB pixels (three values each) as ink values (four each) in the working CMYK
/// space, with the colour settings' intent and black point compensation. Device CMYK has no
/// profile and uses the profile-free formula, as does a profile that yields no transform. `None`
/// only when `rgb` isn't whole pixels or the output can't be allocated. The flag says whether the
/// working profile did the conversion, so a caller embeds it only then.
pub fn srgb_to_cmyk8(rgb: &[u8], cms: &Cms) -> Option<(Vec<u8>, bool)> {
    let (pixels, rest) = (rgb.len() / 3, rgb.len() % 3);
    if rest != 0 {
        return None;
    }
    let mut out = Vec::new();
    out.try_reserve_exact(pixels.checked_mul(4)?).ok()?;
    out.resize(pixels * 4, 0);
    let display = DisplayColour::of(cms);
    if let Some(profile) = display.working_cmyk.as_deref() {
        match craft_cms::cached(Builtin::Srgb.profile(), profile, display.options) {
            Ok(x) if x.inputs() == 3 && x.outputs() == 4 => {
                if x.convert_u8(rgb, 3, &mut out, 4, false).is_ok() {
                    return Some((out, true));
                }
                log::warn!("sRGB to CMYK conversion failed; using the profile-free formula");
            }
            Ok(_) => log::warn!("sRGB to CMYK: unexpected channel counts; using the profile-free formula"),
            Err(e) => log::warn!("sRGB to CMYK: {e}; using the profile-free formula"),
        }
    }
    let intent = cms.settings().intent;
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    for (px, ink) in rgb.as_chunks::<3>().0.iter().zip(out.as_chunks_mut::<4>().0) {
        let [r, g, b] = px.map(|v| f32::from(v) / 255.0);
        *ink = cms.srgb_to_cmyk([r, g, b], intent).map(q);
    }
    Some((out, false))
}

/// Convert interleaved pixels (`src_stride` / `dst_stride` values per pixel, colour channels
/// first; the rest of `dst` is left alone). `false` when the buffers don't fit the transform.
fn convert(x: &Transform, src: &[u8], src_stride: usize, dst: &mut [u8], dst_stride: usize) -> bool {
    match x.convert_u8(src, src_stride, dst, dst_stride, false) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("image ICC conversion: {e}; profile ignored");
            false
        }
    }
}

/// Whether an RGB transform leaves every value within 1 of where it was (an sRGB profile): the
/// pixels are then kept exactly as decoded.
fn keeps_rgb(x: &Transform) -> bool {
    const V: [u8; 9] = [0, 32, 64, 96, 128, 160, 192, 224, 255];
    let src: Vec<u8> = V.iter().flat_map(|&r| V.iter().flat_map(move |&g| V.iter().flat_map(move |&b| [r, g, b]))).collect();
    let mut dst = vec![0u8; src.len()];
    convert(x, &src, 3, &mut dst, 3) && src.iter().zip(&dst).all(|(a, b)| a.abs_diff(*b) <= 1)
}

fn keeps_gray(x: &Transform) -> bool {
    let src: Vec<u8> = (0..=255).collect();
    let mut dst = vec![0u8; src.len() * 3];
    convert(x, &src, 1, &mut dst, 3) && src.iter().zip(dst.as_chunks::<3>().0).all(|(g, rgb)| rgb.iter().all(|v| v.abs_diff(*g) <= 1))
}

/// Convert RGBA pixels whose first channels (RGB, or grey for a grey transform) hold the source
/// values; alpha is kept. Returns `false` if any chunk fails to convert.
fn in_place(img: &mut RgbaImage, x: &Transform) -> bool {
    let mut src = Vec::with_capacity(CHUNK * 4);
    for chunk in img.chunks_mut(CHUNK * 4) {
        src.clear();
        src.extend_from_slice(chunk);
        if !convert(x, &src, 4, chunk, 4) {
            return false;
        }
    }
    true
}

/// CMYK inks → RGBA through `x`, or the profile-free formula without one.
fn cmyk(r: &CmykRaster, x: Option<&Transform>) -> Option<RgbaImage> {
    let pixels = usize::try_from(r.width).ok()?.checked_mul(usize::try_from(r.height).ok()?)?;
    let len = pixels.checked_mul(4)?;
    if r.cmyk.len() != len || r.alpha.as_ref().is_some_and(|a| a.len() != pixels) {
        return None;
    }
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(len).ok()?;
    rgba.resize(len, 255);

    let converted = x.is_some_and(|x| convert(x, &r.cmyk, 4, &mut rgba, 4));
    if !converted {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let ink = |v: u8| f32::from(v) / 255.0;
        for (p, &[c, m, y, k]) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(r.cmyk.as_chunks::<4>().0) {
            let [rr, g, b] = Color::cmyk(ink(c), ink(m), ink(y), ink(k)).to_rgb_uncalibrated();
            p[..3].copy_from_slice(&[q(rr), q(g), q(b)]);
        }
    }
    if let Some(alpha) = &r.alpha {
        for (p, &a) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(alpha) {
            p[3] = a;
        }
    }
    RgbaImage::from_raw(r.width, r.height, rgba)
}

#[cfg(test)]
mod tests;
