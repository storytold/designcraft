#[cfg(test)]
use super::metadata::civil;
#[cfg(test)]
use super::pipeline::export_pdf_with_report;
use super::{Affine, Image, krilla};
#[cfg(test)]
use super::{
    AssetId, Cache, Content, Document, Exporter, Item, PageSettings, PdfOptions, PdfVersion, Rect, Size, Standard, Writer, registration_tests,
};
use std::collections::HashMap;
use std::sync::Arc;

/// A successful conversion and its name-independent diagnostic. Replayed once for each asset.
#[derive(Clone)]
pub(super) struct ConvertedImage {
    pub(super) image: OrientedImage,
    pub(super) warnings: Vec<&'static str>,
}

/// An image as written to the PDF, with the EXIF/TIFF orientation (1–8) of its pixels there: a
/// file passed through as it is (JPEG, PNG, WebP) keeps its own, which krilla doesn't apply; a
/// decoded one is already upright (1).
#[derive(Clone)]
pub(super) struct OrientedImage {
    pub(super) image: Image,
    pub(super) orientation: u16,
}

impl OrientedImage {
    pub(super) fn upright(image: Image) -> Self {
        Self { image, orientation: 1 }
    }
}

/// How to draw pixels of EXIF/TIFF orientation `o` so that they show upright in a `w` × `h` box,
/// as the canvas shows the decoded (upright) image: the size to draw the image at, and the
/// transform from that box to the upright one. Orientations 5–8 swap the sides.
pub(super) fn upright_placement(o: u16, (w, h): (f64, f64)) -> ((f64, f64), Affine) {
    // Each maps a point (x, y) of the stored image's box to the upright box.
    let (swap, coeffs) = match o {
        2 => (false, [-1.0, 0.0, 0.0, 1.0, w, 0.0]),
        3 => (false, [-1.0, 0.0, 0.0, -1.0, w, h]),
        4 => (false, [1.0, 0.0, 0.0, -1.0, 0.0, h]),
        5 => (true, [0.0, 1.0, 1.0, 0.0, 0.0, 0.0]),
        6 => (true, [0.0, 1.0, -1.0, 0.0, w, 0.0]),
        7 => (true, [0.0, -1.0, -1.0, 0.0, w, h]),
        8 => (true, [0.0, -1.0, 1.0, 0.0, 0.0, h]),
        _ => return ((w, h), Affine::IDENTITY),
    };
    (if swap { (h, w) } else { (w, h) }, Affine::new(coeffs))
}

/// The most decoded CMYK TIFF/PSD sample bytes (width x height x 4) one export reads in, in total:
/// four TIFFs at the 1 GiB (256 Mpx) limit each has, or eight PSDs at their 512 MiB limit. An
/// image past it is skipped with a warning, as one past its own decode limit is.
pub(super) const MAX_CMYK_DECODE_BYTES: u64 = 4 << 30;

/// The most font bytes one export copies into the PDF writer, in total (see `Exporter::font`): a
/// face past it is drawn as outlines, as one the writer can't embed is.
pub(super) const MAX_FONT_COPY_BYTES: u64 = 2 << 30;

pub(super) const CMYK_FALLBACK_WARNING: &str = "converted to RGB (a CMYK TIFF that uses other inks or is over 256 MiB)";

/// [`CMYK_FALLBACK_WARNING`] in an export that converts to an Output destination: the RGB goes
/// on to the destination's CMYK, so the file's own ink values are lost all the same.
pub(super) const CMYK_FALLBACK_CONVERTED_WARNING: &str =
    "its inks couldn't be kept (a CMYK TIFF that uses other inks or is over 256 MiB), so it went through RGB into the Output destination";

/// An image Output colour conversion couldn't decode (or one past the decoding budget) goes in
/// as it is.
pub(super) const DOWNSAMPLE_SKIPPED_WARNING: &str = "not downsampled: resampling an image this large needs more memory than an export may use";
pub(super) const UNCONVERTED_WARNING: &str = "not converted to the Output destination (it couldn't be decoded for it), so it keeps its own colours";

/// A placed PDF or SVG in an export with an Output conversion: drawn as it is.
pub(super) const UNCONVERTED_VECTORS_WARNING: &str =
    "placed PDF and SVG content isn't converted to the Output destination, so it keeps its own colours";

/// A conversion's identity: the bytes converted, the placed width (as `f64` bits) Compression
/// sized it for, so an image downsampled for a small placement is never reused for a larger one,
/// its Image Color Settings ([`ImageColour::key`], 0 for the file as stored) and which of the job's
/// two compressions it takes ([`PdfOptions::compresses_as_placed`]).
pub(super) type ImageContentKey = (Arc<Vec<u8>>, Option<u64>, u64, bool);

#[cfg(not(test))]
pub(super) type ImageContentCache = HashMap<ImageContentKey, ConvertedImage>;

// Unit tests force collisions through the real cache path; production keeps RandomState.
#[cfg(test)]
pub(super) type ImageContentCache = HashMap<ImageContentKey, ConvertedImage, std::hash::BuildHasherDefault<ConstantImageHasher>>;

#[cfg(test)]
#[derive(Default)]
pub(super) struct ConstantImageHasher;

/// The sRGB profile (ICC v2.1) that untagged RGB images carry in PDF/X-4.
pub(crate) static SRGB_ICC: &[u8] = include_bytes!("../../../../assets/icc/sRGB-v2-magic.icc");

/// How raster images are written for the export's standard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RasterMode {
    /// `/Interpolate true`: smoother upscaling in viewers. PDF/X-4 and PDF/A don't allow it.
    pub(super) interpolate: bool,
    /// Give RGB images with no ICC profile of their own the sRGB profile: under PDF/X-4's CMYK
    /// output intent, RGB must be colour-managed.
    pub(super) tag_rgb: bool,
}

/// The ICC profile embedded in an image file, if it has one.
pub(super) fn embedded_icc(data: &[u8]) -> Option<Vec<u8>> {
    craft_image_codecs::embedded_icc(data).ok().flatten()
}

/// The ICC profile of a PNG, GIF or WebP file, read from its headers: unlike [`embedded_icc`],
/// no pixels are decoded.
fn header_icc(data: &[u8]) -> Option<Vec<u8>> {
    use image::ImageDecoder;
    let reader = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().ok()?;
    reader.into_decoder().ok()?.icc_profile().ok().flatten()
}

/// Whether an ICC profile describes RGB (its colour space signature, header bytes 16 to 20).
fn is_rgb_icc(icc: &[u8]) -> bool {
    icc.get(16..20) == Some(b"RGB ".as_slice())
}

/// Whether an ICC profile describes grey.
pub(super) fn is_grey_icc(icc: &[u8]) -> bool {
    icc.get(16..20) == Some(b"GRAY".as_slice())
}

/// Whether an ICC profile describes CMYK.
fn is_cmyk_icc(icc: &[u8]) -> bool {
    icc.get(16..20) == Some(b"CMYK".as_slice())
}

/// Whether krilla embeds `icc` as `/ICCBased` in a PDF 1.6 (PDF/X-4) file.
///
/// krilla's `PdfVersion::Pdf16::supports_icc` checks `major <= 4 && minor <= 1`, so ICC v2.2–2.4
/// and v4.2+ profiles (such as LittleCMS/Pillow sRGB v4.4 or sRGB2014 v2.4) are dropped to
/// `/DeviceRGB` if passed through unchanged.
fn pdf16_accepts_icc(icc: &[u8]) -> bool {
    icc.get(8).is_some_and(|&major| major <= 4) && icc.get(9).is_some_and(|&minor| (minor >> 4) <= 1)
}

/// Whether krilla drops `icc` from a PDF 1.7 file for its minor version alone: ICC v2.3, v2.4,
/// v4.3 and v4.4.
fn needs_pdf17_mark(icc: &[u8]) -> bool {
    icc.len() >= 100 && matches!(icc[8], 2 | 4) && (icc[9] >> 4) > 2
}

/// `icc` as krilla embeds it in PDF 1.7, which takes ICC up to 4.2 and compares the minor version
/// whatever the major one: a newer v2 or v4 profile (craft-cms writes its built-in and Image Color
/// Settings profiles as ICC 4.3) would be dropped to `/DeviceRGB`. Such a profile is marked x.2,
/// with its profile ID cleared (the ID is a digest over the header, version included; zero means
/// "not computed").
pub(super) fn icc_for_pdf17(icc: Arc<Vec<u8>>) -> Arc<Vec<u8>> {
    if !needs_pdf17_mark(&icc) {
        return icc;
    }
    let mut marked = icc.to_vec();
    marked[9] = 0x20;
    marked[84..100].fill(0);
    Arc::new(marked)
}

/// Whether krilla embeds `icc` as an RGB `/ICCBased` space in PDF 1.6.
fn pdf16_accepts_rgb_icc(icc: &[u8]) -> bool {
    is_rgb_icc(icc) && pdf16_accepts_icc(icc)
}

/// Whether `icc` is a readable RGB profile whose colours differ from sRGB (e.g. Display P3 or
/// Adobe RGB), so tagging raw pixels with `SRGB_ICC` without converting them would shift colour.
fn needs_srgb_conversion(icc: &[u8]) -> bool {
    is_rgb_icc(icc)
        && icc.len() <= designcraft_images::colour::MAX_ICC_BYTES
        && craft_cms::Profile::parse(icc)
            .is_ok_and(|p| p.color_space == craft_cms::ColorSpace::Rgb && !p.same_colors(craft_cms::Builtin::Srgb.profile()))
}

/// Whether `data` decodes to grey (with or without alpha), read from its header.
pub(super) fn is_grey(data: &[u8]) -> bool {
    craft_image_codecs::inspect_raster(data).ok().flatten().is_some_and(|info| {
        matches!(
            info.color_type,
            craft_image_codecs::RasterColorType::Bitmap | craft_image_codecs::RasterColorType::Gray | craft_image_codecs::RasterColorType::GrayAlpha
        )
    })
}

/// A JPEG, passed through. With `tag_rgb`, a JPEG keeps its own profile when PDF 1.6 accepts it
/// and its colour space matches the JPEG's channels; an RGB JPEG whose profile PDF 1.6 drops is
/// tagged with sRGB (after converting pixels to sRGB if the profile isn't sRGB), and an untagged
/// RGB JPEG gets sRGB. Grey and CMYK JPEGs without an accepted matching profile stay DeviceGray
/// or DeviceCMYK.
pub(super) fn jpeg(data: krilla::Data, icc: impl FnOnce() -> Option<Vec<u8>>, mode: RasterMode) -> Option<Image> {
    if !mode.tag_rgb {
        // krilla reads the file's own profile, unless it has to be marked for PDF 1.7 first. It
        // is read from the headers, as krilla reads it: the file may be too large to decode.
        return match craft_image_codecs::jpeg_inks::jpeg_icc_profile(data.as_ref()).filter(|p| needs_pdf17_mark(p)) {
            Some(p) => Image::from_jpeg_with_icc(data, Some(icc_for_pdf17(Arc::new(p)).into()), mode.interpolate).ok(),
            None => Image::from_jpeg(data, mode.interpolate).ok(),
        };
    }
    let color = craft_image_codecs::inspect_raster(data.as_ref()).ok().flatten().map(|info| info.color_type);
    let own = icc();
    let keep_own = own.as_deref().is_some_and(|p| {
        pdf16_accepts_icc(p)
            && match color {
                Some(craft_image_codecs::RasterColorType::Gray | craft_image_codecs::RasterColorType::Bitmap) => is_grey_icc(p),
                Some(craft_image_codecs::RasterColorType::Cmyk) => is_cmyk_icc(p),
                _ => is_rgb_icc(p),
            }
    });
    if keep_own {
        return Image::from_jpeg_with_icc(data, own.map(Into::into), mode.interpolate).ok();
    }
    let is_rgb = !matches!(
        color,
        Some(craft_image_codecs::RasterColorType::Gray | craft_image_codecs::RasterColorType::Bitmap | craft_image_codecs::RasterColorType::Cmyk)
    );
    if is_rgb && let Some(p) = own.as_deref().filter(|p| needs_srgb_conversion(p)) {
        let rgba = designcraft_images::decode_rgb_to_srgb(data.as_ref(), p)?;
        return SrgbImage::new(rgba).and_then(|img| Image::from_custom(img, mode.interpolate).ok());
    }
    Image::from_jpeg_with_icc(data, Some(SRGB_ICC.into()), mode.interpolate).ok()
}

pub(super) fn lossless(data: &Arc<Vec<u8>>, fmt: Option<craft_image_codecs::Format>, mode: RasterMode) -> Option<OrientedImage> {
    if designcraft_images::too_large_to_decode(data) {
        return None;
    }
    let i = mode.interpolate;
    let direct_format = matches!(fmt, Some(craft_image_codecs::Format::Png | craft_image_codecs::Format::Gif | craft_image_codecs::Format::WebP));
    let own_icc = if mode.tag_rgb { embedded_icc(data) } else { None };
    let will_tag_srgb = mode.tag_rgb && !is_grey(data) && !(direct_format && own_icc.as_deref().is_some_and(pdf16_accepts_rgb_icc));
    // In PDF 1.7, a file whose profile krilla would drop can't go in as it is.
    let newer_icc = if !mode.tag_rgb && direct_format { header_icc(data).filter(|p| needs_pdf17_mark(p)) } else { None };
    // Its own samples go in under the marked profile, so it needs no display-sRGB decode, only the
    // same decoding budget. One that can't go in this way is decoded below.
    if let Some(icc) = newer_icc.as_deref() {
        if is_grey(data) {
            // `GreyImage::new` marks the file's grey profile itself.
            if let Some(grey) = GreyImage::new(data) {
                return Image::from_custom(grey, i).ok().map(OrientedImage::upright);
            }
        } else if is_rgb_icc(icc)
            && let Some((img, _)) = decode_8bit(data, &designcraft_images::decode_options())
            && let Some(s) = SrgbImage::new(img.into_rgba8())
        {
            let tagged = TaggedRgbImage { rgb: s.rgb, alpha: s.alpha, size: s.size, icc: icc_for_pdf17(Arc::new(icc.to_vec())) };
            return Image::from_custom(tagged, i).ok().map(OrientedImage::upright);
        }
    }
    // krilla reads PNG, GIF and WebP lazily: a damaged file is accepted here and fails the whole
    // export when the PDF is written. Decoding it first means it is skipped, like any other
    // image that can't be decoded.
    let rgba = if will_tag_srgb && let Some(icc) = own_icc.as_deref().filter(|p| needs_srgb_conversion(p)) {
        designcraft_images::decode_rgb_to_srgb(data, icc)?
    } else {
        designcraft_images::decode_rgba(data)?
    };
    let direct = match fmt {
        _ if will_tag_srgb || newer_icc.is_some() => None,
        Some(craft_image_codecs::Format::Png) => Image::from_png(data.clone().into(), i).ok(),
        Some(craft_image_codecs::Format::Gif) => Image::from_gif(data.clone().into(), i).ok(),
        Some(craft_image_codecs::Format::WebP) => Image::from_webp(data.clone().into(), i).ok(),
        _ => None,
    };
    if let Some(image) = direct {
        return Some(OrientedImage { image, orientation: designcraft_images::orientation(data) });
    }
    decoded(data, rgba, mode, own_icc.as_deref().filter(|_| !will_tag_srgb)).map(OrientedImage::upright)
}

/// [`lossless`] for a file krilla doesn't take as it is: its decoded, upright pixels.
fn decoded(data: &[u8], rgba: image::RgbaImage, mode: RasterMode, own_icc: Option<&[u8]>) -> Option<Image> {
    let i = mode.interpolate;
    // A grey TIFF, BMP… stays DeviceGray, as a grey PNG or JPEG does (#1426); so does a grey or
    // bitmap file only `designcraft_images` reads (a PSD), from its neutral composite.
    // A grey PSD with a grey profile keeps its own values and carries the profile, as a grey TIFF
    // does; its display-sRGB `rgba` would be written as DeviceGray levels.
    if let Some((raw, icc)) = designcraft_images::decode_grey_psd_with_profile(data).filter(|(_, icc)| is_grey_icc(icc))
        && let Some(grey) = GreyImage::from_neutral(&raw)
    {
        return Image::from_custom(GreyImage { icc: Some(icc_for_pdf17(Arc::new(icc))), ..grey }, i).ok();
    }
    if let Some(grey) = GreyImage::new(data).or_else(|| is_grey(data).then(|| GreyImage::from_neutral(&rgba)).flatten()) {
        return Image::from_custom(grey, i).ok();
    }
    // TIFF, BMP, PSD composites… and, with `tag_rgb`, untagged RGB.
    if mode.tag_rgb {
        let rgba =
            if let Some(icc) = own_icc.filter(|p| needs_srgb_conversion(p)) { designcraft_images::decode_rgb_to_srgb(data, icc)? } else { rgba };
        return SrgbImage::new(rgba).and_then(|img| Image::from_custom(img, i).ok());
    }
    let (w, h) = rgba.dimensions();
    Some(Image::from_rgba8(rgba.into_raw(), w, h))
}

/// An RGB raster tagged with the sRGB profile, for PDF/X-4.
#[derive(Clone, Hash)]
pub(super) struct SrgbImage {
    pub(super) rgb: Arc<Vec<u8>>,
    /// Only when some pixel is not opaque.
    pub(super) alpha: Option<Arc<Vec<u8>>>,
    pub(super) size: (u32, u32),
}

/// A grey raster as a DeviceGray image (ICCBased when the file has a grey profile of its own), so
/// a page that only holds black prints as black, not as RGB.
#[derive(Clone, Hash)]
pub(super) struct GreyImage {
    pub(super) grey: Arc<Vec<u8>>,
    /// Only when some pixel is not opaque.
    pub(super) alpha: Option<Arc<Vec<u8>>>,
    pub(super) size: (u32, u32),
    pub(super) icc: Option<Arc<Vec<u8>>>,
}

/// A CMYK raster as a krilla image: its samples are written unchanged as DeviceCMYK. A CMYK TIFF's
/// or PSD's embedded ICC profile is left out: the inks are meant for the output intent's press,
/// and tagging them with another CMYK profile would let a RIP convert 100% K to four-colour
/// black. The profile (`.1`) is a CMYK JPEG's own, which its resampled inks keep as the JPEG
/// passed through does.
#[derive(Clone, Hash)]
pub(super) struct CmykImage(pub(super) Arc<designcraft_images::CmykRaster>, pub(super) Option<Arc<Vec<u8>>>);

/// A CMYK TIFF as a DeviceCMYK image (see [`cmyk_inks`]). `None` when it can't be read as CMYK.
pub(super) fn cmyk_tiff(data: &[u8], mode: RasterMode, c: &Compression) -> Option<OrientedImage> {
    cmyk_inks(designcraft_images::decode_cmyk_tiff(data)?, mode, c)
}

/// A CMYK Photoshop file as a DeviceCMYK image of its composite's inks (see [`cmyk_inks`]).
/// `None` when it can't be read as CMYK.
pub(super) fn cmyk_psd(data: &[u8], mode: RasterMode, c: &Compression) -> Option<OrientedImage> {
    cmyk_inks(designcraft_images::decode_cmyk_psd(data)?, mode, c)
}

/// A placed raster's inks as a DeviceCMYK image: downsampled when the colour class asks for it,
/// into the Output destination when it converts CMYK, then a CMYK JPEG at the class's own
/// quality or lossless. The legacy `compress_images` switch never makes these JPEG: it kept
/// their inks exact, and callers rely on that.
fn cmyk_inks(r: designcraft_images::CmykRaster, mode: RasterMode, c: &Compression) -> Option<OrientedImage> {
    let plan = c.plan(Class::Color, (r.width, r.height), false);
    let quality = class_quality(&c.settings.color, false, false);
    let conv = c.to_cmyk.as_deref().and_then(|v| v.cmyk_transform(None));
    cmyk_image(r, None, Some(&plan), quality, conv.as_deref(), CmykOut { mode, marked: false, kept: &c.kept_cmyk }).map(OrientedImage::upright)
}

/// A CMYK JPEG without an APP14 marker: its samples are the inks themselves. The PDF writer
/// inverts every CMYK JPEG it is handed, so passing this one through would print its negative.
fn unmarked_cmyk_jpeg(data: &[u8]) -> bool {
    craft_image_codecs::jpeg_probe::probe_jpeg(data).is_ok_and(|p| p.components == 4 && !p.invert_cmyk)
}

/// A CMYK JPEG: passed through (its inks as they are) unless it is downsampled or converted into
/// another CMYK destination, from its own CMYK profile or else working CMYK; then decoded and
/// written again, at the colour class's quality or lossless. Inks that aren't converted keep the
/// JPEG's own CMYK profile.
///
/// A JPEG without an APP14 marker is never passed through ([`unmarked_cmyk_jpeg`]): it is
/// decoded, and kept lossless unless downsampled or converted.
fn cmyk_jpeg(data: &Arc<Vec<u8>>, mode: RasterMode, c: &Compression) -> Option<OrientedImage> {
    let unmarked = unmarked_cmyk_jpeg(data);
    let pass = || if unmarked { None } else { passed_jpeg(data, mode) };
    let own = craft_image_codecs::jpeg_inks::jpeg_icc_profile(data).filter(|p| is_cmyk_icc(p));
    let conv = c.to_cmyk.as_deref().and_then(|v| v.cmyk_transform(own.as_deref()));
    let Some(px) = designcraft_images::pixel_size(data) else {
        c.unconverted.set(conv.is_some());
        return pass();
    };
    let plan = c.plan(Class::Color, px, true);
    let unchanged = plan.target().is_none() && conv.is_none();
    if unchanged && !unmarked {
        return pass();
    }
    let decoded = if designcraft_images::too_large_to_decode(data) { None } else { designcraft_images::decode_cmyk_jpeg(data) };
    let Some(r) = decoded else {
        c.unconverted.set(conv.is_some());
        return pass();
    };
    let icc = if conv.is_none() { own } else { None };
    let quality = if unchanged { None } else { class_quality(&c.settings.color, false, true) };
    cmyk_image(r, icc, Some(&plan), quality, conv.as_deref(), CmykOut { mode, marked: false, kept: &c.kept_cmyk }).map(OrientedImage::upright)
}

/// How [`cmyk_image`] writes its image and reports what it keeps.
struct CmykOut<'a> {
    mode: RasterMode,
    /// A JPEG without a profile says so ([`own_jpeg`]).
    marked: bool,
    /// Receives the decoded sample bytes that remain in the image.
    kept: &'a std::cell::Cell<u64>,
}

/// Ink values (working CMYK, or the CMYK profile `icc` when given) as a CMYK image: resampled per
/// `plan`, through `conv`, then a CMYK JPEG at `quality` when opaque, else lossless with its alpha.
/// A JPEG with a profile names it ([`own_jpeg`]), and with `marked` one without a profile says so
/// too. `None` when the channels don't match the size.
/// `out.kept` receives the number of decoded sample bytes that remain in the image.
fn cmyk_image(
    mut r: designcraft_images::CmykRaster,
    icc: Option<Vec<u8>>,
    plan: Option<&RasterPlan>,
    quality: Option<u8>,
    conv: Option<&craft_cms::Transform>,
    out: CmykOut<'_>,
) -> Option<Image> {
    let CmykOut { mode, marked, kept } = out;
    // krilla panics when the channel lengths don't match the size.
    let pixels = usize::try_from(r.width).ok()?.checked_mul(usize::try_from(r.height).ok()?)?;
    if r.cmyk.len() != pixels.checked_mul(4)? || r.alpha.as_ref().is_some_and(|a| a.len() != pixels) {
        return None;
    }
    if let Some(plan) = plan.filter(|p| p.target().is_some()) {
        // Four 8-bit inks resample as four channels, weighted by alpha when there is one.
        r = match r.alpha.take() {
            Some(a) => {
                let (width, height, cmyk, alpha) = plan.resample_weighted((r.width, r.height), &r.cmyk, 4, &a)?;
                designcraft_images::CmykRaster { width, height, cmyk, alpha: Some(alpha) }
            }
            None => {
                let cmyk = image::RgbaImage::from_raw(r.width, r.height, std::mem::take(&mut r.cmyk))?;
                let cmyk = plan.resize(&image::DynamicImage::ImageRgba8(cmyk)).into_rgba8();
                designcraft_images::CmykRaster { width: cmyk.width(), height: cmyk.height(), cmyk: cmyk.into_raw(), alpha: None }
            }
        };
    }
    if let Some(conv) = conv {
        r = crate::color_out::convert_inks(conv, r)?;
    }
    if let Some(q) = quality
        && r.alpha.is_none()
        && let Some(buf) = encode_cmyk_jpeg(&r, q)
        && let Some(img) = if marked { own_jpeg(&buf, icc.clone(), mode) } else { stored_jpeg(buf, icc.clone(), mode) }
    {
        kept.set(0);
        return Some(img);
    }
    kept.set((r.cmyk.len() + r.alpha.as_ref().map_or(0, Vec::len)) as u64);
    Image::from_custom(CmykImage(Arc::new(r), icc.map(|p| icc_for_pdf17(Arc::new(p)))), mode.interpolate).ok()
}

/// Inks as a CMYK JPEG at `quality`, through the shared codecs: 4:4:4 (CMYK is never
/// subsampled), Adobe-inverted samples under Adobe's APP14 marker, which the PDF's Decode array
/// (`[1 0 1 0 1 0 1 0]`, written for every CMYK JPEG) turns back. `None` past JPEG's 65 535-pixel
/// sides, or when the inks don't fill the size.
fn encode_cmyk_jpeg(r: &designcraft_images::CmykRaster, quality: u8) -> Option<Vec<u8>> {
    let raw = craft_image_codecs::Image::from_raw(
        r.width,
        r.height,
        craft_image_codecs::ChannelLayout::Cmyk,
        craft_image_codecs::SampleType::U8,
        r.cmyk.clone(),
    )
    .ok()?;
    let options = craft_image_codecs::EncodeOptions { jpeg_quality: quality, ..Default::default() };
    craft_image_codecs::encode(&raw, craft_image_codecs::Format::Jpeg, &options).ok()
}

#[cfg(test)]
thread_local! {
    /// Rasters `raster` has decoded on this thread.
    static RASTER_DECODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Export PDF › Compression as it applies to one image.
pub(super) struct Compression<'a> {
    pub(super) settings: &'a crate::CompressionSettings,
    /// `PdfOptions::compress_images`: JPEG quality 90 for classes whose codec is `auto`.
    pub(super) legacy_jpeg: bool,
    /// The image's widest placed width in points (`None`: not drawn, so never downsampled).
    pub(super) placed: Option<f64>,
    /// Output: colour images go into this destination CMYK.
    pub(super) to_cmyk: Option<Arc<crate::color_out::CmykConverter>>,
    /// PDF/A: no CMYK raster goes in, a CMYK JPEG included.
    pub(super) rgb_only: bool,
    /// Set when an image to convert into `to_cmyk` went in unconverted (it couldn't be decoded,
    /// or is past the decoding budget), for the export's warning.
    pub(super) unconverted: std::cell::Cell<bool>,
    /// Set when a plan left an image at its size because resampling it would pass
    /// [`MAX_RESIZE_SCRATCH`], for the export's warning.
    pub(super) downsample_skipped: std::cell::Cell<bool>,
    /// The decoded CMYK sample bytes (inks and alpha) the finished image keeps, set by
    /// [`cmyk_image`]: 0 for a CMYK JPEG, which keeps none. The export settles its decode budget
    /// charge against it.
    pub(super) kept_cmyk: std::cell::Cell<u64>,
}

/// The most scratch memory resampling one image may take. Decoding has its own budget; this
/// one covers the resampler's working buffer on top of the decoded pixels.
pub(super) const MAX_RESIZE_SCRATCH: u64 = 1 << 30;

/// The scratch bytes resampling a `px` image to `target` takes: bicubic and subsample (`image`'s
/// `resize_exact`) filter rows first into a 32-bit float, four-channel buffer of the source width
/// by the target height, whatever the image's channels; average (`thumbnail_exact`) writes the
/// target directly.
pub(super) fn resize_scratch(px: (u32, u32), target: (u32, u32), downsample: crate::Downsample) -> u64 {
    match downsample {
        crate::Downsample::Bicubic | crate::Downsample::Subsample => u64::from(px.0) * u64::from(target.1) * 16,
        crate::Downsample::Average | crate::Downsample::None => 0,
    }
}

/// The Compression class an image falls in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Class {
    Color,
    Gray,
    Mono,
}

/// How a raster goes into the PDF: resampled with `downsample` to `size` when downsampling
/// applies, and as JPEG at `quality` (`None` = lossless).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RasterPlan {
    pub(super) size: Option<(u32, u32)>,
    pub(super) downsample: crate::Downsample,
    pub(super) quality: Option<u8>,
}

impl RasterPlan {
    /// `img` resampled to the plan's size: bicubic (Catmull-Rom), average (each target pixel the
    /// mean of the source pixels it covers) or subsample (nearest pixel). Colour is weighted by
    /// alpha ([`RasterPlan::resample_weighted`]). `None` only when the image's samples don't
    /// match its size.
    pub(super) fn resample(&self, img: image::DynamicImage) -> Option<image::DynamicImage> {
        if self.target().is_none() {
            return Some(img);
        }
        if !img.color().has_alpha() {
            return Some(self.resize(&img));
        }
        let (w, h) = (img.width(), img.height());
        let (n, pixels) = if img.color().has_color() { (3, img.into_rgba8().into_raw()) } else { (1, img.into_luma_alpha8().into_raw()) };
        // Straight from the interleaved samples to the 16-bit premultiplied colour and alpha, so
        // the 8-bit buffer is freed before anything is resized.
        let mut pre = Vec::with_capacity(pixels.len() / (n + 1) * n);
        let mut alpha16 = Vec::with_capacity(pixels.len() / (n + 1));
        for p in pixels.chunks_exact(n + 1) {
            let a = p[n];
            pre.extend(p[..n].iter().map(|&v| premultiply(v, a)));
            alpha16.push(u16::from(a) * 257);
        }
        drop(pixels);
        let (nw, nh, colour, alpha) = self.resample_premultiplied((w, h), n, pre, alpha16)?;
        let mut out = Vec::with_capacity(alpha.len() * (n + 1));
        for (c, a) in colour.chunks_exact(n).zip(&alpha) {
            out.extend_from_slice(c);
            out.push(*a);
        }
        if n == 1 {
            image::GrayAlphaImage::from_raw(nw, nh, out).map(image::DynamicImage::ImageLumaA8)
        } else {
            image::RgbaImage::from_raw(nw, nh, out).map(image::DynamicImage::ImageRgba8)
        }
    }

    /// 8-bit colour samples (`n` = 1, 3 or 4 a pixel) of a `px` image and their 8-bit alpha,
    /// resampled to the plan's size with the colour weighted by alpha (premultiplied, in 16 bits),
    /// so the colour under transparent pixels doesn't spread into visible ones. The new size,
    /// colour and alpha; `None` when nothing is resampled or the lengths don't match `px`.
    pub(super) fn resample_weighted(&self, px: (u32, u32), colour: &[u8], n: usize, alpha: &[u8]) -> Option<(u32, u32, Vec<u8>, Vec<u8>)> {
        self.target()?;
        let pre: Vec<u16> = colour.chunks_exact(n).zip(alpha).flat_map(|(c, &a)| c.iter().map(move |&v| premultiply(v, a))).collect();
        let alpha16: Vec<u16> = alpha.iter().map(|&a| u16::from(a) * 257).collect();
        self.resample_premultiplied(px, n, pre, alpha16)
    }

    /// [`RasterPlan::resample_weighted`] on 16-bit premultiplied colour and 16-bit alpha, each
    /// buffer freed once it has been resized.
    fn resample_premultiplied(&self, px: (u32, u32), n: usize, pre: Vec<u16>, alpha16: Vec<u16>) -> Option<(u32, u32, Vec<u8>, Vec<u8>)> {
        let colour = match n {
            1 => image::DynamicImage::ImageLuma16(image::ImageBuffer::from_raw(px.0, px.1, pre)?),
            3 => image::DynamicImage::ImageRgb16(image::ImageBuffer::from_raw(px.0, px.1, pre)?),
            4 => image::DynamicImage::ImageRgba16(image::ImageBuffer::from_raw(px.0, px.1, pre)?),
            _ => return None,
        };
        let resized = self.resize(&colour);
        drop(colour);
        let colour: Vec<u16> = match resized {
            image::DynamicImage::ImageLuma16(b) => b.into_raw(),
            image::DynamicImage::ImageRgb16(b) => b.into_raw(),
            image::DynamicImage::ImageRgba16(b) => b.into_raw(),
            _ => return None,
        };
        let alpha = image::DynamicImage::ImageLuma16(image::ImageBuffer::from_raw(px.0, px.1, alpha16)?);
        let alpha = self.resize(&alpha).into_luma16();
        let (w, h) = alpha.dimensions();
        let straight = colour.chunks_exact(n).zip(alpha.as_raw()).flat_map(|(c, &a)| c.iter().map(move |&v| unpremultiply(v, a))).collect();
        let alpha = alpha.as_raw().iter().map(|&a| ((u32::from(a) + 128) / 257) as u8).collect();
        Some((w, h, straight, alpha))
    }

    /// The size the plan resamples to, when it resamples.
    fn target(&self) -> Option<(u32, u32)> {
        self.size.filter(|_| self.downsample != crate::Downsample::None)
    }

    /// `img` resized to the plan's size, each channel on its own.
    fn resize(&self, img: &image::DynamicImage) -> image::DynamicImage {
        use crate::Downsample as D;
        use image::imageops::FilterType as F;
        match (self.size, self.downsample) {
            (None, _) | (_, D::None) => img.clone(),
            (Some((w, h)), D::Average) => img.thumbnail_exact(w, h),
            (Some((w, h)), D::Subsample) => img.resize_exact(w, h, F::Nearest),
            (Some((w, h)), D::Bicubic) => img.resize_exact(w, h, F::CatmullRom),
        }
    }
}

/// An 8-bit sample `v` times 8-bit alpha `a`, in 16 bits.
fn premultiply(v: u8, a: u8) -> u16 {
    ((u32::from(v) * u32::from(a) * 257 + 127) / 255) as u16
}

/// A 16-bit premultiplied sample `v` under 16-bit alpha `a`, as an 8-bit straight sample (0 where
/// nothing shows). A filter that overshoots may leave `v` above `a`: it clamps to full.
fn unpremultiply(v: u16, a: u16) -> u8 {
    if a == 0 { 0 } else { ((u32::from(v) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8 }
}

/// The JPEG quality a class's codec gives an image: `jpeg` always; `auto` only to a JPEG source
/// (which is re-encoded only when downsampled), or quality 90 with `legacy_jpeg`; `zip` never.
pub(super) fn class_quality(class: &crate::ImageCompression, legacy_jpeg: bool, source_jpeg: bool) -> Option<u8> {
    use crate::ImageCodec as C;
    match class.compression {
        C::Jpeg => Some(crate::jpeg_quality(class.quality)),
        C::Auto if legacy_jpeg => Some(90),
        C::Auto if source_jpeg => Some(crate::jpeg_quality(class.quality)),
        // `check_compression` refuses the other codecs before anything is written.
        _ => None,
    }
}

impl Compression<'_> {
    /// The plan for a raster of `px` pixels in `class`; `source_jpeg`: the file is a JPEG.
    /// Monochrome images are always lossless. An image whose resampling would take more than
    /// [`MAX_RESIZE_SCRATCH`] keeps its size, noted in `downsample_skipped`.
    pub(super) fn plan(&self, class: Class, px: (u32, u32), source_jpeg: bool) -> RasterPlan {
        let (plan, skipped) = self.sized_plan(class, px, source_jpeg);
        if skipped {
            self.downsample_skipped.set(true);
        }
        plan
    }

    /// [`Self::plan`], noting nothing: the plan, and whether it keeps the image's size only
    /// because resampling it would pass [`MAX_RESIZE_SCRATCH`].
    pub(super) fn sized_plan(&self, class: Class, px: (u32, u32), source_jpeg: bool) -> (RasterPlan, bool) {
        let s = self.settings;
        let (downsample, to, above, quality) = match class {
            Class::Color => (s.color.downsample, s.color.ppi, s.color.above_ppi, class_quality(&s.color, self.legacy_jpeg, source_jpeg)),
            Class::Gray => (s.gray.downsample, s.gray.ppi, s.gray.above_ppi, class_quality(&s.gray, self.legacy_jpeg, source_jpeg)),
            Class::Mono => (s.mono.downsample, s.mono.ppi, s.mono.above_ppi, None),
        };
        let size = (|| {
            if downsample == crate::Downsample::None || !(to.is_finite() && to > 0.0) || px.0 == 0 || px.1 == 0 {
                return None;
            }
            let placed = self.placed.filter(|w| w.is_finite() && *w > 1e-6)?;
            let ppi = f64::from(px.0) / (placed / 72.0);
            if !ppi.is_finite() || ppi <= above.max(to) {
                return None;
            }
            let k = to / ppi;
            // Rounded up, so the image keeps at least the class's resolution. The small margin
            // keeps a floating-point error from adding a pixel to an exact size.
            let side = |n: u32| (f64::from(n) * k - 1e-9).ceil().clamp(1.0, f64::from(n)) as u32;
            let (w, h) = (side(px.0), side(px.1));
            (w < px.0 || h < px.1).then_some((w, h))
        })();
        let skipped = size.is_some_and(|t| resize_scratch(px, t, downsample) > MAX_RESIZE_SCRATCH);
        (RasterPlan { size: size.filter(|_| !skipped), downsample, quality }, skipped)
    }
}

/// `img` as JPEG at `quality`, with the profile to tag it with: grey stays grey (#1426), and the
/// source's profile `icc` (of the image's kind) goes along. With `tag_rgb`, the JPEG keeps it only
/// when PDF 1.6 accepts it; an RGB image whose profile PDF 1.6 drops and whose colours differ from
/// sRGB is converted to sRGB first.
fn encode_jpeg(img: &image::DynamicImage, grey: bool, quality: u8, icc: Option<&[u8]>, mode: RasterMode) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    use craft_image_codecs::ChannelLayout as L;
    let keep = |p: &[u8]| !mode.tag_rgb || pdf16_accepts_icc(p);
    let (layout, samples, out_icc) = if grey {
        (L::Gray, img.to_luma8().into_raw(), icc.filter(|p| is_grey_icc(p) && keep(p)).map(<[u8]>::to_vec))
    } else if mode.tag_rgb
        && let Some(p) = icc.filter(|p| !pdf16_accepts_rgb_icc(p) && needs_srgb_conversion(p))
    {
        let converted = designcraft_images::colour::convert_rgb_to_srgb(img.to_rgba8(), p, &designcraft_images::colour::DisplayColour::active())?;
        (L::Rgb, image::DynamicImage::ImageRgba8(converted).to_rgb8().into_raw(), None)
    } else {
        (L::Rgb, img.to_rgb8().into_raw(), icc.filter(|p| is_rgb_icc(p) && keep(p)).map(<[u8]>::to_vec))
    };
    let raw = craft_image_codecs::Image::from_raw(img.width(), img.height(), layout, craft_image_codecs::SampleType::U8, samples).ok()?;
    let options = craft_image_codecs::EncodeOptions { jpeg_quality: quality, ..Default::default() };
    let buf = craft_image_codecs::encode(&raw, craft_image_codecs::Format::Jpeg, &options).ok()?;
    Some((buf, out_icc))
}

/// A JPEG this export encoded, tagged with `icc`: under PDF/X-4 as [`jpeg`] tags it, otherwise
/// with `icc` as it is (untagged without one).
fn encoded_jpeg(buf: Vec<u8>, icc: Option<Vec<u8>>, mode: RasterMode) -> Option<Image> {
    if mode.tag_rgb {
        return jpeg(buf.into(), || icc, mode);
    }
    Image::from_jpeg_with_icc(buf.into(), icc.map(|p| icc_for_pdf17(Arc::new(p)).into()), mode.interpolate).ok()
}

/// A JPEG the stored path encoded, as [`encoded_jpeg`] writes it. One with a profile names it
/// ([`own_jpeg`]): the same samples under another profile encode to the same bytes, and krilla
/// tells JPEGs apart by their bytes alone.
fn stored_jpeg(buf: Vec<u8>, icc: Option<Vec<u8>>, mode: RasterMode) -> Option<Image> {
    if icc.is_some() { own_jpeg(&buf, icc, mode) } else { encoded_jpeg(buf, icc, mode) }
}

/// `img` as PNG with `icc`: a downsampled image kept lossless goes in through [`lossless`] as a
/// PNG of the source's channels would.
fn encode_png(img: &image::DynamicImage, grey: bool, icc: Option<Vec<u8>>) -> Option<Vec<u8>> {
    use craft_image_codecs::ChannelLayout as L;
    let (layout, samples) = if grey { (L::GrayA, img.to_luma_alpha8().into_raw()) } else { (L::Rgba, img.to_rgba8().into_raw()) };
    let raw = craft_image_codecs::Image::from_raw(img.width(), img.height(), layout, craft_image_codecs::SampleType::U8, samples).ok()?;
    craft_image_codecs::encode(&raw.with_icc(icc), craft_image_codecs::Format::Png, &Default::default()).ok()
}

/// A JPEG passed through as it is, keeping its orientation.
fn passed_jpeg(data: &Arc<Vec<u8>>, mode: RasterMode) -> Option<OrientedImage> {
    jpeg(data.clone().into(), || embedded_icc(data), mode).map(|image| OrientedImage { image, orientation: designcraft_images::orientation(data) })
}

/// `data` decoded by the shared codecs, upright, to 8-bit grey or RGB samples (with alpha when
/// the file has it), and its embedded profile. CMYK is converted through its profile (or the
/// working CMYK space) to display sRGB, and comes with no profile.
fn decode_8bit(data: &[u8], options: &craft_image_codecs::DecodeOptions) -> Option<(image::DynamicImage, Option<Vec<u8>>)> {
    use craft_image_codecs::ChannelLayout as L;
    let img = craft_image_codecs::decode_with(data, options).ok()?;
    if img.layout().is_cmyk() {
        drop(img);
        return designcraft_images::decode_rgba(data).map(|rgba| (image::DynamicImage::ImageRgba8(rgba), None));
    }
    let layout = match img.layout() {
        L::Gray => L::Gray,
        L::GrayA => L::GrayA,
        l if l.has_alpha() => L::Rgba,
        _ => L::Rgb,
    };
    let (w, h) = img.dimensions();
    let samples = img.convert(layout, craft_image_codecs::SampleType::U8).into_data();
    let out = match layout {
        L::Gray => image::DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, samples)?),
        L::GrayA => image::DynamicImage::ImageLumaA8(image::GrayAlphaImage::from_raw(w, h, samples)?),
        L::Rgba => image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(w, h, samples)?),
        _ => image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(w, h, samples)?),
    };
    Some((out, img.icc))
}

/// A raster other than a CMYK TIFF per Compression and Output: downsampled when its class asks
/// for it, converted into the Output destination (colour images), then JPEG at the class's quality
/// (opaque colour and grey images; CMYK JPEG when converted) or lossless. The class follows the
/// pixels ([`classify`]), except that an image being converted counts as colour. A JPEG is passed
/// through unless it is downsampled or converted; a CMYK JPEG keeps its inks (see `cmyk_jpeg`),
/// except in PDF/A, which takes it as RGB. `None` when the image can't be decoded at all.
pub(super) fn raster(data: &Arc<Vec<u8>>, fmt: Option<craft_image_codecs::Format>, mode: RasterMode, c: &Compression) -> Option<OrientedImage> {
    use craft_image_codecs::RasterColorType as T;
    let is_jpeg = fmt == Some(craft_image_codecs::Format::Jpeg);
    // PDF/A takes no CMYK: a CMYK JPEG is decoded to display sRGB and written again as RGB.
    let cmyk_to_rgb = is_jpeg && designcraft_images::is_cmyk_jpeg(data);
    if cmyk_to_rgb && !c.rgb_only {
        return cmyk_jpeg(data, mode, c);
    }
    let conv = c.to_cmyk.as_deref();
    // Formats the shared codecs read are probed from their header. A PSD, which only
    // `designcraft_images` reads, is sized and told grey or bitmap from its own header. A WebP is
    // sized as it decodes: the decoder ignores an orientation outside the extended format.
    let info = craft_image_codecs::inspect_raster(data).ok().flatten();
    let is_grey_type = |t: T| matches!(t, T::Gray | T::GrayAlpha | T::Bitmap);
    let probe = info.as_ref().filter(|_| !designcraft_images::is_psd(data) && fmt != Some(craft_image_codecs::Format::WebP)).map(|info| {
        // The header gives the stored size; decoding turns the pixels upright.
        let px = if (5..=8).contains(&designcraft_images::orientation(data)) { (info.height, info.width) } else { (info.width, info.height) };
        (px, is_grey_type(info.color_type))
    });
    let other_grey = || info.as_ref().is_some_and(|info| is_grey_type(info.color_type));
    let Some((px, header_grey)) = probe.or_else(|| designcraft_images::pixel_size(data).map(|px| (px, other_grey()))) else {
        return lossless(data, fmt, mode);
    };
    // Output conversion: a colour image goes into the destination CMYK; grey stays grey.
    let converting = conv.is_some() && !header_grey;
    // Whether a plan changes the file: a JPEG is never re-encoded (a second lossy generation)
    // unless it is downsampled or converted.
    let changes = |plan: &RasterPlan| converting || cmyk_to_rgb || plan.size.is_some() || (!is_jpeg && plan.quality.is_some());
    let as_it_is = || if is_jpeg { passed_jpeg(data, mode) } else { lossless(data, fmt, mode) };
    // The pixels are decoded only when a class they may fall in changes the file.
    let classes: &[Class] = if header_grey { &[Class::Gray, Class::Mono] } else { &[Class::Color, Class::Gray, Class::Mono] };
    // A class whose downsampling is skipped for its size still decodes, so the class the pixels
    // fall in decides whether that is warned about.
    let probe = |class: Class| {
        let (plan, skipped) = c.sized_plan(class, px, is_jpeg);
        skipped || changes(&plan)
    };
    if !classes.iter().any(|&class| probe(class)) {
        return as_it_is();
    }
    // What isn't decoded here goes in as it is, as it would without Compression or Output: a
    // JPEG passed through (not a CMYK one into PDF/A), anything else through `lossless`, which
    // refuses what is past the RGBA budget too (#1586).
    let unchanged = || {
        let img = if cmyk_to_rgb { lossless(data, fmt, mode) } else { as_it_is() };
        c.unconverted.set(converting && img.is_some());
        img
    };
    if designcraft_images::too_large_to_decode(data) {
        return unchanged();
    }
    #[cfg(test)]
    {
        RASTER_DECODES.with(|n| n.set(n.get() + 1));
    }
    // Files the shared codecs decode keep their own samples (their profile goes along), whether
    // or not their header could be inspected, and so does a grey PSD with a grey profile, as `lossless` keeps it; the others, and an image to convert, are decoded to display
    // sRGB (a converted image starts from display sRGB, its own profile applied).
    let display = || designcraft_images::decode_rgba(data).map(|rgba| (image::DynamicImage::ImageRgba8(rgba), None));
    let decoded = if converting || cmyk_to_rgb {
        display()
    } else if designcraft_images::is_psd(data) {
        designcraft_images::decode_grey_psd_with_profile(data)
            .filter(|(_, icc)| is_grey_icc(icc))
            .map(|(raw, icc)| (image::DynamicImage::ImageRgba8(raw), Some(icc)))
            .or_else(display)
    } else {
        decode_8bit(data, &Default::default()).or_else(display)
    };
    let Some((img, own_icc)) = decoded else {
        return unchanged();
    };
    let class = if converting { Class::Color } else { classify(&img) };
    // The size the pixels really have: the header's size can differ (a BigTIFF's Orientation tag
    // isn't read from it, yet the decoder applies it).
    let plan = c.plan(class, (img.width(), img.height()), is_jpeg);
    if !changes(&plan) {
        return as_it_is();
    }
    let Some(img) = plan.resample(img) else {
        return unchanged();
    };
    if let Some(conv) = conv.filter(|_| converting) {
        // A converted raster is CMYK JPEG only at its class's own Image Quality: the legacy
        // `compressImages` alone never makes a CMYK raster JPEG.
        let quality = class_quality(&c.settings.color, false, is_jpeg);
        return cmyk_image(conv.rgb_raster(&img.to_rgba8())?, None, None, quality, None, CmykOut { mode, marked: false, kept: &c.kept_cmyk })
            .map(OrientedImage::upright);
    }
    // Neutral pixels go in as grey, unless that would drop the file's RGB profile.
    let grey = class != Class::Color && !own_icc.as_deref().is_some_and(is_rgb_icc);
    let icc = own_icc.filter(|p| if grey { is_grey_icc(p) } else { is_rgb_icc(p) });
    let transparent = has_transparency(&img);
    if let Some(q) = plan.quality.filter(|_| !transparent)
        && let Some((buf, out_icc)) = encode_jpeg(&img, grey, q, icc.as_deref(), mode)
    {
        return stored_jpeg(buf, out_icc, mode).map(OrientedImage::upright);
    }
    // Not downsampled (transparent, or lossless by choice): the file goes in as it is, unless it
    // is a CMYK JPEG on its way to RGB.
    if plan.size.is_none() && !cmyk_to_rgb {
        return lossless(data, fmt, mode);
    }
    match encode_png(&img, grey, icc) {
        Some(png) => lossless(&Arc::new(png), Some(craft_image_codecs::Format::Png), mode),
        // A profile the encoder refuses: the file as it is rather than untagged pixels.
        None => lossless(data, fmt, mode),
    }
}

/// Whether the image file `data` is of the monochrome class of Compression: a 1-bit raster, or one whose every pixel is
/// opaque black or white.
pub fn is_monochrome(data: &[u8]) -> bool {
    designcraft_images::is_bitmap(data)
        || designcraft_images::decode_rgba(data).is_some_and(|img| matches!(classify(&image::DynamicImage::ImageRgba8(img)), Class::Mono))
}

/// The Compression class an image's pixels put it in, whatever its file's colour type:
/// monochrome when every pixel is opaque black or white, grey when every pixel is neutral, colour
/// otherwise.
fn classify(img: &image::DynamicImage) -> Class {
    use image::DynamicImage as D;
    let (mut neutral, mut mono) = (true, true);
    let mut see = |r: u8, g: u8, b: u8, a: u8| {
        neutral &= r == g && g == b;
        mono &= a == 255 && (r == 0 || r == 255);
        neutral
    };
    match img {
        D::ImageLuma8(i) => i.pixels().all(|p| see(p[0], p[0], p[0], 255)),
        D::ImageLumaA8(i) => i.pixels().all(|p| see(p[0], p[0], p[0], p[1])),
        D::ImageRgb8(i) => i.pixels().all(|p| see(p[0], p[1], p[2], 255)),
        D::ImageRgba8(i) => i.pixels().all(|p| see(p[0], p[1], p[2], p[3])),
        i => i.to_rgba8().pixels().all(|p| see(p[0], p[1], p[2], p[3])),
    };
    match (neutral, mono) {
        (false, _) => Class::Color,
        (true, true) => Class::Mono,
        (true, false) => Class::Gray,
    }
}

/// Whether a pixel of `img` is less than opaque, read from its own alpha channel (no copy for
/// the 8-bit layouts).
fn has_transparency(img: &image::DynamicImage) -> bool {
    use image::DynamicImage as D;
    match img {
        D::ImageRgba8(b) => b.pixels().any(|p| p[3] < 255),
        D::ImageLumaA8(b) => b.pixels().any(|p| p[1] < 255),
        i if i.color().has_alpha() => i.to_rgba16().pixels().any(|p| p[3] < u16::MAX),
        _ => false,
    }
}

/// The profile a placed raster is written and converted with, from its Image Color Settings.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum OwnProfile {
    /// As the file stores it (its embedded profile, or none): the export's usual path.
    Stored,
    /// The pixels as they are, described by this ICC profile in place of the file's: a named
    /// profile, or the file's own profile when the image has an intent of its own.
    Icc(Arc<Vec<u8>>),
    /// [`OwnProfile::Icc`] with the document RGB profile (not sRGB), for RGB pixels read with the
    /// document default. Every such placement takes the same profile, so an untagged JPEG can
    /// pass through tagged with it as the stored path passes JPEGs through.
    DocumentRgb(Arc<Vec<u8>>),
    /// The pixels as they are without the file's profile: the document default where it adds no
    /// profile (sRGB, working CMYK, grey), and embedded profiles with colour management off.
    Untagged,
}

/// How a placed raster goes into the PDF: its profile and its own rendering intent.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ImageColour {
    pub(super) own: OwnProfile,
    pub(super) intent: Option<designcraft_color::cms::Intent>,
}

/// The warning for images written unconverted with an intent of their own: vendored krilla
/// writes no `/Intent` on image XObjects.
pub(super) fn own_intent_warning(n: usize) -> String {
    if n == 1 {
        "1 image has its own rendering intent; it is used when colours are converted, and isn't recorded in the PDF".into()
    } else {
        format!("{n} images have their own rendering intent; it is used when colours are converted, and isn't recorded in the PDF")
    }
}

/// The count in an [`own_intent_warning`], `None` for other warnings.
pub(super) fn own_intent_count(w: &str) -> Option<usize> {
    (w == own_intent_warning(1)).then_some(1).or_else(|| {
        let (n, _) = w.split_once(' ')?;
        let n = n.parse().ok()?;
        (w == own_intent_warning(n)).then_some(n)
    })
}

impl ImageColour {
    pub(super) const STORED: ImageColour = ImageColour { own: OwnProfile::Stored, intent: None };

    /// The colour of a placed raster `data` with Image Color Settings `color` in a document whose
    /// colour context is `cms`. PDF, EPS and SVG, and indexed and bitmap images, go in as stored;
    /// grey, indexed and bitmap images take no intent of their own.
    pub(super) fn of(data: &[u8], color: Option<&designcraft_doc::ImageColor>, cms: &designcraft_color::cms::Cms) -> Self {
        use designcraft_doc::ImageProfile;
        use designcraft_images::colour::ImageKind;
        let Some(kind) = designcraft_images::colour::image_kind(data).filter(|k| !matches!(k, ImageKind::Indexed | ImageKind::Bitmap)) else {
            return Self::STORED;
        };
        let intent = color.and_then(|c| c.intent).filter(|_| kind.takes_intent());
        let usable = || designcraft_images::colour::usable_embedded_icc(data, kind);
        let space = match kind {
            ImageKind::Cmyk => craft_cms::ColorSpace::Cmyk,
            ImageKind::Gray => craft_cms::ColorSpace::Gray,
            _ => craft_cms::ColorSpace::Rgb,
        };
        // The document's profile for the pixels' model.
        let default = || {
            let doc_rgb = (kind == ImageKind::Rgb && !cms.rgb_is_srgb()).then(|| designcraft_color::cms::profile_icc(&cms.settings().rgb)).flatten();
            match doc_rgb {
                Some(p) => OwnProfile::DocumentRgb(Arc::new(p.to_bytes().to_vec())),
                None if embedded_icc(data).is_some() => OwnProfile::Untagged,
                None => OwnProfile::Stored,
            }
        };
        let embedded = || {
            if !cms.settings().enabled {
                default()
            } else if usable().is_some() {
                OwnProfile::Stored
            } else {
                default()
            }
        };
        let own = match color.map(|c| &c.profile) {
            None | Some(ImageProfile::Embedded) => embedded(),
            Some(ImageProfile::DocumentDefault) => default(),
            Some(ImageProfile::Named(name)) => match designcraft_color::cms::profile_icc(name).filter(|p| p.color_space == space) {
                Some(p) => OwnProfile::Icc(Arc::new(p.to_bytes().to_vec())),
                None => {
                    log::warn!("image profile `{name}` isn't available for this image; written with the document default");
                    default()
                }
            },
        };
        // An intent of its own applies when the pixels are converted, which the stored path does
        // with the settings' intent: such an image takes the path below, with its own profile.
        let own = match own {
            OwnProfile::Stored if intent.is_some() => usable().map_or(OwnProfile::Untagged, |icc| OwnProfile::Icc(Arc::new(icc))),
            own => own,
        };
        Self { own, intent }
    }

    /// Part of the content cache key: 0 for the file as stored.
    pub(super) fn key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        if *self == Self::STORED {
            return 0;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut h);
        h.finish().max(1)
    }
}

/// An RGB raster tagged with an ICC profile other than sRGB (Image Color Settings).
#[derive(Clone, Hash)]
pub(super) struct TaggedRgbImage {
    rgb: Arc<Vec<u8>>,
    alpha: Option<Arc<Vec<u8>>>,
    size: (u32, u32),
    icc: Arc<Vec<u8>>,
}

impl krilla::image::CustomImage for TaggedRgbImage {
    fn color_channel(&self) -> &[u8] {
        &self.rgb
    }
    fn alpha_channel(&self) -> Option<&[u8]> {
        self.alpha.as_deref().map(Vec::as_slice)
    }
    fn bits_per_component(&self) -> krilla::image::BitsPerComponent {
        krilla::image::BitsPerComponent::Eight
    }
    fn size(&self) -> (u32, u32) {
        self.size
    }
    fn icc_profile(&self) -> Option<&[u8]> {
        Some(&self.icc)
    }
    fn color_space(&self) -> krilla::image::ImageColorspace {
        krilla::image::ImageColorspace::Rgb
    }
}

/// A placed raster whose Image Color Settings replace the file's profile ([`OwnProfile::Icc`],
/// [`OwnProfile::Untagged`]): its pixels as they are, described by that profile (or none), or
/// converted from it into the Output destination with the image's intent, read in the export's
/// colour context `cms`. Returns the image and whether it was converted. Compression applies as
/// on the stored path: a JPEG left at its size and unconverted passes through, other opaque
/// pixels take their class's JPEG quality, and the rest go in lossless. Every JPEG written here
/// names its profile ([`own_jpeg`]). `None` when the image can't be decoded.
pub(super) fn with_own_profile(
    data: &Arc<Vec<u8>>,
    mode: RasterMode,
    c: &Compression,
    colour: &ImageColour,
    cms: &designcraft_color::cms::Cms,
) -> (Option<OrientedImage>, bool) {
    use designcraft_images::colour::{DisplayColour, ImageKind, ReadAs, SourceChoice};
    let icc = match &colour.own {
        OwnProfile::Stored => return (None, false),
        OwnProfile::Icc(b) | OwnProfile::DocumentRgb(b) => Some(b.clone()),
        OwnProfile::Untagged => None,
    };
    if designcraft_images::too_large_to_decode(data) {
        return (None, false);
    }
    let intent = colour.intent.map(craft_cms::Intent::from);
    let display = DisplayColour::of(cms);
    let is_jpeg = craft_image_codecs::detect(data) == Some(craft_image_codecs::Format::Jpeg);
    // A JPEG that Compression leaves at its size, passed through tagged with `icc`.
    let passed = |class: Class, icc: Option<Vec<u8>>| {
        if !jpeg_at_its_size(data, class, c) || unmarked_cmyk_jpeg(data) {
            return None;
        }
        own_jpeg(data, icc, mode).map(|image| OrientedImage { image, orientation: designcraft_images::orientation(data) })
    };
    let kind = designcraft_images::colour::image_kind(data);
    match kind {
        Some(ImageKind::Cmyk) if !c.rgb_only => {
            let conv = c.to_cmyk.as_deref().and_then(|v| v.cmyk_transform_as(icc.as_deref().map(Vec::as_slice), colour.intent));
            let converted = conv.is_some();
            let keep = if converted { None } else { icc.map(|b| icc_for_pdf17(b).to_vec()) };
            if !converted && let Some(img) = passed(Class::Color, keep.clone()) {
                return (Some(img), false);
            }
            let r = if designcraft_images::is_cmyk_jpeg(data) {
                designcraft_images::decode_cmyk_jpeg(data)
            } else if designcraft_images::is_cmyk_psd(data) {
                designcraft_images::decode_cmyk_psd(data)
            } else {
                designcraft_images::decode_cmyk_tiff(data)
            };
            let Some(r) = r else { return (None, false) };
            let plan = c.plan(Class::Color, (r.width, r.height), is_jpeg);
            // As the stored path writes inks: the legacy `compress_images` alone never makes them JPEG.
            // An unmarked JPEG that isn't resampled or converted was not passed through above.
            let kept = unmarked_cmyk_jpeg(data) && plan.target().is_none() && !converted;
            let quality = if kept { None } else { class_quality(&c.settings.color, false, is_jpeg) };
            (
                cmyk_image(r, keep, Some(&plan), quality, conv.as_deref(), CmykOut { mode, marked: true, kept: &c.kept_cmyk })
                    .map(OrientedImage::upright),
                converted,
            )
        }
        Some(ImageKind::Gray) => {
            // The grey values with the chosen profile in place of the file's (none for the
            // document default), resampled and compressed with the grey settings as the stored
            // path does.
            let icc = icc.map(icc_for_pdf17);
            if let Some(img) = passed(Class::Gray, icc.as_deref().cloned()) {
                return (Some(img), false);
            }
            let Some(g) = GreyImage::new(data) else { return (None, false) };
            let plan = c.plan(Class::Gray, g.size, is_jpeg);
            let Some(g) = GreyImage { icc, ..g }.resampled(&plan) else { return (None, false) };
            let jpeg = plan.quality.filter(|_| g.alpha.is_none()).and_then(|q| {
                let img = image::DynamicImage::ImageLuma8(image::GrayImage::from_raw(g.size.0, g.size.1, g.grey.to_vec())?);
                let (buf, out) = encode_jpeg(&img, true, q, g.icc.as_deref().map(Vec::as_slice), mode)?;
                own_jpeg(&buf, out, mode)
            });
            let img = jpeg.or_else(|| Image::from_custom(g, mode.interpolate).ok());
            (img.map(OrientedImage::upright), false)
        }
        _ => {
            // RGB (and CMYK into PDF/A, which takes RGB only): the pixels read with the chosen
            // profile, into display sRGB with the image's intent when they are converted.
            let source = match icc.as_deref().and_then(|b| craft_cms::Profile::parse(b).ok()) {
                Some(p) => SourceChoice::Profile(Arc::new(p)),
                None => SourceChoice::Default,
            };
            let shown = || designcraft_images::decode_rgba_in(data, &ReadAs { choice: source.clone(), intent }, &display);
            let resampled = |rgba: image::RgbaImage| {
                let plan = c.plan(Class::Color, rgba.dimensions(), is_jpeg);
                plan.resample(image::DynamicImage::ImageRgba8(rgba)).map(|i| i.into_rgba8())
            };
            if let Some(conv) = c.to_cmyk.as_deref() {
                let Some(rgba) = shown().and_then(resampled) else { return (None, false) };
                // As the stored path converts: a CMYK JPEG only at the colour class's own quality.
                let quality = class_quality(&c.settings.color, false, is_jpeg);
                let img = conv
                    .rgb_raster_as(&rgba, colour.intent)
                    .and_then(|r| cmyk_image(r, None, None, quality, None, CmykOut { mode, marked: true, kept: &c.kept_cmyk }));
                return (img.map(OrientedImage::upright), true);
            }
            let quality = class_quality(&c.settings.color, c.legacy_jpeg, is_jpeg);
            let srgb_image = |rgba: image::RgbaImage| SrgbImage::new(rgba).and_then(|i| Image::from_custom(i, mode.interpolate).ok());
            let converted_srgb = |rgba: image::RgbaImage| rgb_jpeg_or(rgba, Some(SRGB_ICC), quality, mode, srgb_image);
            // CMYK into RGB-only output: no RGB image can carry its CMYK profile, so it goes in
            // as sRGB, converted from the chosen profile with the image's intent.
            if kind == Some(ImageKind::Cmyk) {
                return (shown().and_then(resampled).and_then(converted_srgb).map(OrientedImage::upright), true);
            }
            if let OwnProfile::DocumentRgb(doc_rgb) = &colour.own
                && colour.intent.is_none()
                && let Some(img) = jpeg_tagged(data, doc_rgb, mode, c)
            {
                return (Some(img), false);
            }
            // As stored: read through sRGB itself, which leaves the values as they are.
            let srgb = SourceChoice::Profile(Arc::new(craft_cms::Builtin::Srgb.profile().clone()));
            let raw = || designcraft_images::decode_rgba_in(data, &ReadAs { choice: srgb.clone(), intent: None }, &display);
            // Unconverted pixels take the Compression class they fall in, as on the stored path
            // (neutral RGB pixels keep their RGB profile, with the grey settings): resampled and
            // at the JPEG quality of that class. A JPEG passes through without being decoded when
            // no class leaves the size it has. The probe notes no skipped downsampling: only the
            // class the image goes in under can warn about it.
            let unchanged_in_any_class = jpeg_upright_px(data)
                .is_some_and(|px| [Class::Color, Class::Gray, Class::Mono].into_iter().all(|k| c.sized_plan(k, px, true).0.size.is_none()));
            let classed = || {
                let img = image::DynamicImage::ImageRgba8(raw()?);
                let class = classify(&img);
                Some((class, c.plan(class, (img.width(), img.height()), is_jpeg), img))
            };
            let (img, converted) = match icc {
                // PDF/X-4 (PDF 1.6) drops a profile newer than ICC 4.1: sRGB pixels instead.
                Some(icc) if mode.tag_rgb && !pdf16_accepts_rgb_icc(&icc) => (shown().and_then(resampled).and_then(converted_srgb), true),
                Some(icc) => {
                    let icc = icc_for_pdf17(icc);
                    let pass = |class: Class| passed(class, Some(icc.to_vec()));
                    if unchanged_in_any_class && let Some(img) = pass(Class::Color) {
                        return (Some(img), false);
                    }
                    let Some((class, plan, img)) = classed() else { return (None, false) };
                    if let Some(img) = pass(class) {
                        return (Some(img), false);
                    }
                    let tagged = |rgba: image::RgbaImage| {
                        SrgbImage::new(rgba)
                            .map(|s| TaggedRgbImage { rgb: s.rgb, alpha: s.alpha, size: s.size, icc: icc.clone() })
                            .and_then(|i| Image::from_custom(i, mode.interpolate).ok())
                    };
                    let quality = plan.quality;
                    (plan.resample(img).and_then(|img| rgb_jpeg_or(img.into_rgba8(), Some(icc.as_slice()), quality, mode, tagged)), false)
                }
                None => {
                    if unchanged_in_any_class && let Some(img) = passed(Class::Color, None) {
                        return (Some(img), false);
                    }
                    let Some((class, plan, img)) = classed() else { return (None, false) };
                    if let Some(img) = passed(class, None) {
                        return (Some(img), false);
                    }
                    let lossless = |rgba: image::RgbaImage| {
                        if mode.tag_rgb {
                            return srgb_image(rgba);
                        }
                        let (w, h) = rgba.dimensions();
                        Some(Image::from_rgba8(rgba.into_raw(), w, h))
                    };
                    let quality = plan.quality;
                    (plan.resample(img).and_then(|img| rgb_jpeg_or(img.into_rgba8(), None, quality, mode, lossless)), false)
                }
            };
            (img.map(OrientedImage::upright), converted)
        }
    }
}

/// Opaque RGB pixels for [`with_own_profile`] as a JPEG at `quality` tagged with `icc`
/// ([`own_jpeg`]); else, or when the JPEG can't be written, `lossless` of them.
fn rgb_jpeg_or(
    rgba: image::RgbaImage,
    icc: Option<&[u8]>,
    quality: Option<u8>,
    mode: RasterMode,
    lossless: impl FnOnce(image::RgbaImage) -> Option<Image>,
) -> Option<Image> {
    let img = image::DynamicImage::ImageRgba8(rgba);
    if let Some(q) = quality
        && !has_transparency(&img)
        && let Some((buf, out)) = encode_jpeg(&img, false, q, icc, mode)
        && let Some(jpeg) = own_jpeg(&buf, out, mode)
    {
        return Some(jpeg);
    }
    lossless(img.into_rgba8())
}

/// JPEG `bytes` tagged with `icc` as [`encoded_jpeg`] tags it, for a placement with Image Color
/// Settings or a recompressed image with a profile. The bytes carry a comment naming `icc` (or no
/// profile): krilla tells JPEGs apart by their bytes alone, and the same pixels under another
/// profile, or untagged as the stored path writes them, must stay a separate image.
fn own_jpeg(bytes: &[u8], icc: Option<Vec<u8>>, mode: RasterMode) -> Option<Image> {
    encoded_jpeg(jpeg_marked(bytes, icc.as_deref())?, icc, mode)
}

/// JPEG `bytes` with a comment (COM) segment naming the profile `icc` by its hash, after the
/// leading application segments; `None` when they don't start a JPEG or a segment runs past their
/// end.
fn jpeg_marked(bytes: &[u8], icc: Option<&[u8]>) -> Option<Vec<u8>> {
    use std::hash::{Hash, Hasher};
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    icc.hash(&mut h);
    let text = format!("profile {:016x}", h.finish());
    let mut at = 2;
    while let Some(&[0xFF, 0xE0..=0xEF, hi, lo, ..]) = bytes.get(at..) {
        at += 2 + usize::from(u16::from_be_bytes([hi, lo]));
    }
    let len = u16::try_from(text.len() + 2).ok()?;
    let mut out = Vec::with_capacity(bytes.len() + text.len() + 4);
    out.extend_from_slice(bytes.get(..at)?);
    out.extend_from_slice(&[0xFF, 0xFE]);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(text.as_bytes());
    out.extend_from_slice(&bytes[at..]);
    Some(out)
}

/// Whether `data` is a JPEG that Compression leaves at its size in `class`.
fn jpeg_at_its_size(data: &[u8], class: Class, c: &Compression) -> bool {
    jpeg_upright_px(data).is_some_and(|px| c.plan(class, px, true).size.is_none())
}

/// The pixel size of JPEG `data` as placed (upright); `None` for other data or an unreadable header.
fn jpeg_upright_px(data: &[u8]) -> Option<(u32, u32)> {
    if craft_image_codecs::detect(data) != Some(craft_image_codecs::Format::Jpeg) {
        return None;
    }
    let info = craft_image_codecs::inspect_raster(data).ok().flatten()?;
    // The header gives the stored size; the placement shows it upright.
    Some(if (5..=8).contains(&designcraft_images::orientation(data)) { (info.height, info.width) } else { (info.width, info.height) })
}

/// An untagged RGB JPEG passed through as it is, tagged with `icc`, when Compression leaves it at
/// its size and PDF/X-4 (PDF 1.6) accepts the profile; `None` otherwise. Placements that share
/// the JPEG's bytes must share `icc` too: krilla tells JPEGs apart by their bytes alone.
fn jpeg_tagged(data: &Arc<Vec<u8>>, icc: &Arc<Vec<u8>>, mode: RasterMode, c: &Compression) -> Option<OrientedImage> {
    if craft_image_codecs::detect(data) != Some(craft_image_codecs::Format::Jpeg)
        || embedded_icc(data).is_some()
        || (mode.tag_rgb && !pdf16_accepts_rgb_icc(icc))
        || !jpeg_at_its_size(data, Class::Color, c)
    {
        return None;
    }
    let image = Image::from_jpeg_with_icc(data.clone().into(), Some(icc_for_pdf17(icc.clone()).into()), mode.interpolate).ok()?;
    Some(OrientedImage { image, orientation: designcraft_images::orientation(data) })
}

impl GreyImage {
    /// The grey values (and alpha) resampled to `plan`'s size, the grey weighted by alpha.
    fn resampled(self, plan: &RasterPlan) -> Option<Self> {
        if plan.target().is_none() {
            return Some(self);
        }
        let (w, h) = self.size;
        let (size, grey, alpha) = match &self.alpha {
            Some(a) => {
                let (nw, nh, grey, alpha) = plan.resample_weighted(self.size, &self.grey, 1, a)?;
                ((nw, nh), grey, Some(Arc::new(alpha)))
            }
            None => {
                let img = image::GrayImage::from_raw(w, h, self.grey.to_vec())?;
                let out = plan.resample(image::DynamicImage::ImageLuma8(img))?.into_luma8();
                (out.dimensions(), out.into_raw(), None)
            }
        };
        Some(Self { grey: Arc::new(grey), alpha, size, icc: self.icc })
    }
}

/// A hash that equal [`designcraft_doc::AssetData`] share: embedded bytes by content, a linked
/// file by its version's key.
fn content_hash(data: &designcraft_doc::AssetData) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match data.embedded_bytes() {
        Some(bytes) => bytes.hash(&mut h),
        None => data.key().hash(&mut h),
    }
    h.finish()
}

impl super::Exporter<'_> {
    /// The placed width (points) of each raster asset that Compression compares with its pixel
    /// width: the widest the export draws it on `views` ([`super::Exporter::drawn_widths`]), so
    /// no placement falls below a class's resolution. Assets holding the same file share the
    /// widest of their widths, as they share one embedded image. Empty, without walking the
    /// document, when no class downsamples.
    pub(super) fn placed_widths_on(&mut self, views: &[(usize, super::Rect)]) -> HashMap<designcraft_doc::AssetId, f64> {
        let downsamples =
            |c: &crate::CompressionSettings| [c.color.downsample, c.gray.downsample, c.mono.downsample].iter().any(|d| *d != crate::Downsample::None);
        if !downsamples(&self.opts.compression) && !self.opts.placed_compression.as_ref().is_some_and(downsamples) {
            return HashMap::new();
        }
        let mut out = self.drawn_widths(views);
        let doc = self.doc;
        // Only assets of the same length can hold the same file, so only those are hashed, and
        // only those in one hash bucket compared (embedded bytes by content, linked files as the
        // same version).
        let mut by_len: HashMap<u64, Vec<designcraft_doc::AssetId>> = HashMap::new();
        for id in out.keys() {
            if let Some(a) = doc.assets.get(id) {
                by_len.entry(a.data.len()).or_default().push(*id);
            }
        }
        for ids in by_len.into_values().filter(|ids| ids.len() > 1) {
            let mut buckets: HashMap<u64, Vec<(&designcraft_doc::AssetData, f64)>> = HashMap::new();
            let mut slots = Vec::with_capacity(ids.len());
            for id in ids {
                let (Some(a), Some(&w)) = (doc.assets.get(&id), out.get(&id)) else { continue };
                let hash = content_hash(&a.data);
                let bucket = buckets.entry(hash).or_default();
                let slot = match bucket.iter().position(|(data, _)| **data == a.data) {
                    Some(i) => {
                        bucket[i].1 = bucket[i].1.max(w);
                        i
                    }
                    None => {
                        bucket.push((&a.data, w));
                        bucket.len() - 1
                    }
                };
                slots.push((id, hash, slot));
            }
            for (id, hash, slot) in slots {
                if let Some(&(_, widest)) = buckets.get(&hash).and_then(|b| b.get(slot)) {
                    out.insert(id, widest);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod image_content_cache_tests {
    use super::*;
    use designcraft_doc::Asset;

    fn png(w: u32, h: u32, color: [u8; 4]) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(w, h, image::Rgba(color));
        let mut bytes = Vec::new();
        image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
        bytes
    }
    fn asset(doc: &mut Document, bytes: Vec<u8>, name: &str) -> AssetId {
        let id = AssetId(doc.alloc());
        doc.assets.insert(
            id,
            Arc::new(Asset {
                id,
                name: name.into(),
                mime: "image/png".into(),
                data: designcraft_doc::AssetData::embedded(bytes),
                ..Default::default()
            }),
        );
        id
    }
    fn exporter<'a>(doc: &'a Document, cache: &'a Cache, opts: &'a PdfOptions) -> Exporter<'a> {
        Exporter {
            drawing_items: Vec::new(),
            inks: crate::inks::ink_set(doc),
            doc,
            cache,
            composed: HashMap::new(),
            opts,
            field_items: Default::default(),
            clip: Rect::ZERO,
            warnings: Vec::new(),
            images: HashMap::new(),
            outputs: HashMap::new(),
            images_by_content: ImageContentCache::default(),
            cmyk_decode: crate::export::Budget::new(super::MAX_CMYK_DECODE_BYTES),
            font_copy: crate::export::Budget::new(super::MAX_FONT_COPY_BYTES),
            placed_widths: HashMap::new(),
            image_conversions: 0,
            pdfs: HashMap::new(),
            variants: HashMap::new(),
            kept_layers: HashMap::new(),
            has_optional_content: false,
            show_groups: HashMap::new(),
            pdf_preparations: 0,
            layer_error: None,
            version: PdfVersion::Pdf17,
            too_new: Vec::new(),
            svgs: HashMap::new(),
            fonts: HashMap::new(),
            reverse_cmaps: HashMap::new(),
            used_fonts: HashMap::new(),
            rgb_only: false,
            srgb: false,
            to_cmyk: None,
            x1a_process: None,
            cms: Arc::new(designcraft_color::cms::Cms::default()),
            tags: Vec::new(),
            story_tags: HashMap::new(),
            tag_story: None,
            tag_through: false,
            tag_anchor: None,
            anchored_tags: std::collections::BTreeMap::new(),
            text_area: None,
            para_tags: HashMap::new(),
        }
    }
    #[test]
    fn prepared_pdf_variants_reuse_parsing_by_asset_and_hidden_names() {
        let mut doc = Document::new(&Default::default());
        let cache = Cache::new();
        let opts = PdfOptions::default();
        // One layer, "Hidden", shown by default: hiding it needs a prepared copy, showing it doesn't.
        let content = "/OC /a BDC 0 0 1 rg 0 0 100 100 re f EMC";
        let source = registration_tests::assemble(&[
            "<</Type/Catalog/Pages 2 0 R/OCProperties<</OCGs[5 0 R]>>>>".into(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</Properties<</a 5 0 R>>>>/Contents 4 0 R>>".into(),
            format!("<</Length {}>>\nstream\n{content}\nendstream", content.len()),
            "<</Type/OCG/Name(Hidden)>>".into(),
        ]);
        let a = asset(&mut doc, source.clone(), "a.pdf");
        let b = asset(&mut doc, source, "b.pdf");
        let mut ex = exporter(&doc, &cache, &opts);
        let mut writer = Writer::new(Default::default(), Default::default());
        let mut page = writer.document_mut().start_page_with(PageSettings::new(Size::from_wh(100.0, 100.0).unwrap()));
        let mut surface = page.surface();
        for (id, hidden, count) in [(a, None, 1), (a, None, 1), (a, Some(vec!["Hidden".into()]), 2), (b, None, 3), (a, None, 3)] {
            let graphic = designcraft_doc::Graphic {
                transparency: Default::default(),
                asset: id,
                size: (100.0, 100.0),
                xf: Affine::IDENTITY,
                clip: None,
                auto_fit: Default::default(),
                fit_align: 4,
                crop: [0.0; 4],
                wrap: Default::default(),
                fill: Default::default(),
                layer_options: None,
                color: None,
            };
            ex.graphic_unclipped(&mut surface, &graphic, hidden.as_deref());
            assert!(ex.layer_error.is_none());
            assert_eq!(ex.pdf_preparations, count, "count actual preparations, not writer resource deduplication");
        }
        assert_eq!(ex.variants.len(), 3);
        // a, b, and a with its layer hidden (a copy of its own).
        assert_eq!(ex.pdfs.len(), 3);
        let variant = ex.variants.get(&(a, None)).unwrap();
        assert!(Arc::ptr_eq(&variant.data, doc.assets[&a].data.embedded_bytes().unwrap()));
        surface.finish();
        page.finish();
        assert!(writer.finish().is_ok());
    }
    #[test]
    fn a_refused_kept_layer_choice_is_not_prepared_again() {
        let mut doc = Document::new(&Default::default());
        let cache = Cache::new();
        let opts = PdfOptions::default();
        let content = "/OC /a BDC 0 0 1 rg 0 0 100 100 re f EMC";
        let source = registration_tests::assemble(&[
            "<</Type/Catalog/Pages 2 0 R/OCProperties<</OCGs[5 0 R]>>>>".into(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</Properties<</a 5 0 R>>>>/Contents 4 0 R>>".into(),
            format!("<</Length {}>>\nstream\n{content}\nendstream", content.len()),
            "<</Type/OCG/Name(Hidden)>>".into(),
        ]);
        let id = asset(&mut doc, source, "a.pdf");
        let mut ex = exporter(&doc, &cache, &opts);
        // The PDF has no layer called "Elsewhere": the choice is refused, whatever is drawn after it.
        let (hide, named) = (vec!["Elsewhere".to_string()], vec!["Elsewhere".to_string()]);
        assert!(!ex.takes_kept_layers(id, &hide, &named));
        let first = ex.pdf_preparations;
        assert!(first > 0);
        for _ in 0..3 {
            assert!(!ex.takes_kept_layers(id, &hide, &named));
        }
        assert_eq!(ex.pdf_preparations, first, "a refusal is remembered");
    }
    #[test]
    fn exact_bytes_reuse_conversion_under_real_hash_collisions() {
        use std::hash::{BuildHasher, Hasher};
        let mut d = Document::new(&Default::default());
        let red = png(2, 1, [255, 0, 0, 255]);
        let blue = png(1, 2, [0, 0, 255, 128]);
        let a1 = asset(&mut d, red.clone(), "a1");
        let b1 = asset(&mut d, blue.clone(), "b1");
        let a2 = asset(&mut d, red, "a2");
        let b2 = asset(&mut d, blue, "b2");
        assert!(!Arc::ptr_eq(d.assets[&a1].data.embedded_bytes().unwrap(), d.assets[&a2].data.embedded_bytes().unwrap()));
        let cache = Cache::new();
        let opts = PdfOptions::default();
        let mut ex = exporter(&d, &cache, &opts);
        let mut h1 = ex.images_by_content.hasher().build_hasher();
        h1.write(d.assets[&a1].data.embedded_bytes().unwrap());
        let mut h2 = ex.images_by_content.hasher().build_hasher();
        h2.write(d.assets[&b1].data.embedded_bytes().unwrap());
        assert_eq!(h1.finish(), h2.finish());
        assert_ne!(d.assets[&a1].data, d.assets[&b1].data);
        for (id, count, size) in [(a1, 1, (2, 1)), (b1, 2, (1, 2)), (a2, 2, (2, 1)), (a1, 2, (2, 1)), (b2, 2, (1, 2))] {
            assert_eq!(ex.load_image(id).unwrap().image.size(), size);
            assert_eq!(ex.image_conversions, count, "count actual converter executions, not krilla resource equality");
        }
        assert_eq!(ex.images.len(), 4);
        assert_eq!(ex.images_by_content.len(), 2);
        let first_key = ex.images_by_content.keys().find(|key| key.0.as_slice() == d.assets[&a1].data.embedded_bytes().unwrap().as_slice()).unwrap();
        assert!(Arc::ptr_eq(&first_key.0, d.assets[&a1].data.embedded_bytes().unwrap()), "cache keys share the original encoded payload");
        ex.images_by_content.clear();
        assert_eq!(ex.load_image(a1).unwrap().image.size(), (2, 1));
        assert_eq!(ex.image_conversions, 2, "the AssetId cache remains the first lookup");
        assert!(ex.images_by_content.is_empty());
    }
    /// A 2x2 CMYK TIFF whose first sample is `first`, so each is distinct bytes.
    fn cmyk_tiff_of(first: u8) -> Vec<u8> {
        let mut px = vec![0u8; 16];
        px[0] = first;
        let mut b = Vec::new();
        tiff::encoder::TiffEncoder::new(std::io::Cursor::new(&mut b)).unwrap().write_image::<tiff::encoder::colortype::CMYK8>(2, 2, &px).unwrap();
        b
    }
    #[test]
    fn a_budget_spends_what_is_left_and_refuses_the_rest() {
        let mut b = crate::export::Budget::new(10);
        assert!(b.take(4) && b.take(6));
        assert!(!b.take(1), "nothing is left");
        let mut b = crate::export::Budget::new(10);
        assert!(!b.take(11) && b.take(10), "a refused take spends nothing");
        assert!(!crate::export::Budget::new(u64::MAX - 1).take(u64::MAX));
    }
    #[test]
    fn distinct_cmyk_images_share_one_decode_budget() {
        let mut d = Document::new(&Default::default());
        // Each 2x2 image costs 16 decoded bytes; the budget holds two of them.
        let ids: Vec<AssetId> = (1..=3u8).map(|i| asset(&mut d, cmyk_tiff_of(i), &format!("t{i}"))).collect();
        let again = asset(&mut d, cmyk_tiff_of(1), "t1 again");
        let cache = Cache::new();
        let opts = PdfOptions::default();
        let mut ex = exporter(&d, &cache, &opts);
        ex.cmyk_decode = crate::export::Budget::new(32);
        assert!(ex.load_image(ids[0]).is_some());
        assert!(ex.load_image(ids[1]).is_some());
        assert!(ex.load_image(ids[2]).is_none(), "the third distinct image is past the aggregate budget");
        assert!(ex.warnings.iter().any(|w| w.contains("t3") && w.contains("budget")), "{:?}", ex.warnings);
        assert!(!ex.cmyk_decode.take(1), "nothing is left");
        // The same bytes again are the cached conversion, not a second charge.
        let mut ex = exporter(&d, &cache, &opts);
        ex.cmyk_decode = crate::export::Budget::new(16);
        assert!(ex.load_image(ids[0]).is_some());
        assert!(ex.load_image(again).is_some(), "equal bytes hit the content cache");
    }
    /// A 2x2 CMYK TIFF of a second ink set (InkSet 2): the CMYK decoder refuses it.
    fn other_inks_tiff() -> Vec<u8> {
        use tiff::tags::Tag;
        let mut b = Vec::new();
        let mut enc = tiff::encoder::TiffEncoder::new(std::io::Cursor::new(&mut b)).unwrap();
        let mut image = enc.new_image::<tiff::encoder::colortype::CMYK8>(2, 2).unwrap();
        image.encoder().write_tag(Tag::Unknown(332), 2u16).unwrap();
        image.write_data(&[0u8; 16]).unwrap();
        b
    }
    #[test]
    fn a_cmyk_image_the_decoder_refuses_does_not_use_up_the_decode_budget() {
        let mut d = Document::new(&Default::default());
        let other = asset(&mut d, other_inks_tiff(), "other-inks");
        let ok = asset(&mut d, cmyk_tiff_of(1), "ok");
        let cache = Cache::new();
        let opts = PdfOptions::default();
        let mut ex = exporter(&d, &cache, &opts);
        // Room for one 2x2 image only.
        ex.cmyk_decode = crate::export::Budget::new(16);
        assert!(ex.load_image(other).is_some(), "other inks fall back to RGB");
        assert!(ex.load_image(ok).is_some(), "the refused image kept no CMYK samples, so the allowance is still there");
        assert!(!ex.warnings.iter().any(|w| w.contains("budget")), "{:?}", ex.warnings);
    }
    #[test]
    fn other_inks_take_the_rgb_fallback_even_with_no_decode_budget_left() {
        let mut d = Document::new(&Default::default());
        let other = asset(&mut d, other_inks_tiff(), "other-inks");
        let cache = Cache::new();
        let opts = PdfOptions::default();
        let mut ex = exporter(&d, &cache, &opts);
        ex.cmyk_decode = crate::export::Budget::new(0);
        assert!(ex.load_image(other).is_some(), "the fallback keeps no CMYK samples, so it needs no allowance");
        assert!(!ex.warnings.iter().any(|w| w.contains("budget")), "{:?}", ex.warnings);
    }
    #[test]
    fn a_fallback_into_the_destination_keeps_its_decode_budget_charge() {
        let mut d = Document::new(&Default::default());
        let other = asset(&mut d, other_inks_tiff(), "other-inks");
        let ok = asset(&mut d, cmyk_tiff_of(1), "ok");
        let cache = Cache::new();
        let opts = PdfOptions::default();
        let output = crate::OutputSettings {
            conversion: crate::ColorConversion::Destination,
            destination: designcraft_color::cms::GENERIC_CMYK.into(),
            ..Default::default()
        };
        let mut ex = exporter(&d, &cache, &opts);
        ex.to_cmyk = crate::color_out::CmykConverter::with_source(&output, Arc::new(designcraft_color::cms::Cms::default())).unwrap();
        assert!(ex.to_cmyk.is_some());
        ex.cmyk_decode = crate::export::Budget::new(16);
        assert!(ex.load_image(other).is_some(), "other inks go on to the destination");
        assert!(ex.load_image(ok).is_none(), "the converted CMYK samples are kept, so they use the allowance");
    }
    #[test]
    fn a_jpeg_coded_cmyk_image_gives_its_decode_budget_charge_back() {
        let mut d = Document::new(&Default::default());
        let first = asset(&mut d, cmyk_tiff_of(1), "first");
        let second = asset(&mut d, cmyk_tiff_of(2), "second");
        let cache = Cache::new();
        let mut opts = PdfOptions::default();
        opts.compression.color.compression = crate::ImageCodec::Jpeg;
        let mut ex = exporter(&d, &cache, &opts);
        // Room for one 2x2 image's samples; the JPEG the writer keeps holds none of them.
        ex.cmyk_decode = crate::export::Budget::new(16);
        assert!(ex.load_image(first).is_some());
        assert!(ex.load_image(second).is_some(), "the JPEG kept no decoded samples, so the allowance came back");
        assert!(!ex.warnings.iter().any(|w| w.contains("budget")), "{:?}", ex.warnings);
    }
    #[test]
    fn successful_content_cache_does_not_suppress_failure_names() {
        let mut d = Document::new(&Default::default());
        let a = asset(&mut d, vec![0, 1, 2, 3], "broken-a.png");
        let b = asset(&mut d, vec![0, 1, 2, 3], "broken-b.png");
        let cache = Cache::new();
        let opts = PdfOptions::default();
        let mut ex = exporter(&d, &cache, &opts);
        assert!(ex.load_image(a).is_none());
        assert!(ex.load_image(b).is_none());
        assert!(ex.load_image(a).is_none());
        assert_eq!(ex.image_conversions, 2);
        assert!(ex.images_by_content.is_empty());
        assert_eq!(ex.warnings.len(), 2);
        assert!(ex.warnings[0].contains("broken-a.png"));
        assert!(ex.warnings[1].contains("broken-b.png"));
    }
    #[test]
    fn content_cache_is_scoped_to_each_immutable_options_context() {
        let mut d = Document::new(&Default::default());
        let data = png(2, 2, [240, 20, 30, 255]);
        let a = asset(&mut d, data.clone(), "a");
        let b = asset(&mut d, data, "b");
        let cache = Cache::new();
        for compress_images in [false, true, false] {
            let opts = PdfOptions { compress_images, ..Default::default() };
            let mut ex = exporter(&d, &cache, &opts);
            assert!(ex.load_image(a).is_some());
            assert!(ex.load_image(b).is_some());
            assert_eq!(ex.image_conversions, 1);
            assert_eq!(ex.images_by_content.len(), 1);
        }
    }

    #[test]
    fn successful_cmyk_fallback_replays_each_asset_name_once_and_converts_once() {
        let bytes = crate::image_fixtures::cmyk_tiff(None, true);
        assert!(designcraft_images::is_cmyk_tiff(&bytes));
        assert!(designcraft_images::decode_cmyk_tiff(&bytes).is_none());
        assert!(designcraft_images::decode_rgba(&bytes).is_some());
        let mut d = Document::new(&Default::default());
        let a = asset(&mut d, bytes.clone(), "ink-a.tif");
        let b = asset(&mut d, bytes, "ink-b.tif");
        let cache = Cache::new();
        for compress_images in [false, true] {
            let opts = PdfOptions { compress_images, ..Default::default() };
            let mut ex = exporter(&d, &cache, &opts);
            for id in [a, b, a, b] {
                assert_eq!(ex.load_image(id).unwrap().image.size(), (2, 1));
            }
            assert_eq!(ex.image_conversions, 1);
            assert_eq!(ex.images_by_content.len(), 1);
            assert_eq!(ex.warnings, [format!("ink-a.tif: {CMYK_FALLBACK_WARNING}"), format!("ink-b.tif: {CMYK_FALLBACK_WARNING}")]);
        }
    }

    #[test]
    fn cmyk_alpha_and_rgb_only_context_keep_conversion_counts_and_failures() {
        let cache = Cache::new();
        for alpha in [None, Some(2), Some(1)] {
            let mut d = Document::new(&Default::default());
            let bytes = crate::image_fixtures::cmyk_tiff(alpha, false);
            // RGB-only exports get the RGB the screen shows.
            let screen_rgb: Vec<u8> =
                designcraft_images::decode_rgba(&bytes).map_or_else(Vec::new, |img| img.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect());
            let a = asset(&mut d, bytes.clone(), "a.tif");
            let b = asset(&mut d, bytes, "b.tif");
            for standard in [Standard::None, Standard::PdfA2b, Standard::PdfX4, Standard::PdfA2b, Standard::None] {
                let opts = PdfOptions { standard, ..Default::default() };
                let mut ex = exporter(&d, &cache, &opts);
                ex.rgb_only = standard == Standard::PdfA2b;
                // Every alpha kind decodes as inks, and as RGB for RGB-only exports; associated
                // alpha (1) is made straight, so it gives the same inks as unassociated (2).
                let first = ex.load_image(a).unwrap().image;
                let (space, samples) = image_color_samples(first);
                assert_eq!(space, if ex.rgb_only { "DeviceRGB" } else { "DeviceCMYK" }, "{alpha:?} {standard:?}");
                let want = if ex.rgb_only { screen_rgb.clone() } else { crate::image_fixtures::INKS.to_vec() };
                assert_eq!(samples, want, "{alpha:?} {standard:?}");
                assert!(ex.load_image(b).is_some(), "{alpha:?} {standard:?}");
                assert!(ex.load_image(a).is_some());
                assert_eq!(ex.image_conversions, 1);
                assert_eq!(ex.images_by_content.len(), 1);
                assert!(ex.warnings.is_empty());
            }
        }
    }

    /// The same file placed through two assets at different widths (as two links to copies of it
    /// are) gets enough pixels for each, whichever is drawn first.
    #[test]
    fn equal_bytes_placed_wider_are_not_given_a_smaller_conversion() {
        let mut d = Document::new(&Default::default());
        let bytes = png(100, 100, [240, 20, 30, 255]);
        let small = asset(&mut d, bytes.clone(), "small.png");
        let large = asset(&mut d, bytes, "large.png");
        let cache = Cache::new();
        let color = crate::ImageCompression { downsample: crate::Downsample::Average, ppi: 72.0, above_ppi: 72.0, ..Default::default() };
        let opts = PdfOptions { compression: crate::CompressionSettings { color, ..Default::default() }, ..Default::default() };
        let mut ex = exporter(&d, &cache, &opts);
        // 100 px at 72 ppi: 25 pt needs 25 px, 50 pt 50 px.
        ex.placed_widths.insert(small, 25.0);
        ex.placed_widths.insert(large, 50.0);
        let small_px = ex.load_image(small).unwrap().image.size().0;
        let large_px = ex.load_image(large).unwrap().image.size().0;
        assert!(small_px < 100, "downsampled");
        assert!(large_px >= 50, "{large_px} px for 50 pt at 72 ppi");
    }

    /// An RGB-only export that downsamples a CMYK TIFF gets the colours the screen shows, as one
    /// that doesn't downsample it does.
    #[test]
    fn rgb_only_downsampled_cmyk_tiff_keeps_its_screen_colours() {
        let red_ink = [0u8, 255, 255, 0];
        let mut bytes = Vec::new();
        tiff::encoder::TiffEncoder::new(std::io::Cursor::new(&mut bytes))
            .unwrap()
            .write_image::<tiff::encoder::colortype::CMYK8>(8, 8, &red_ink.repeat(64))
            .unwrap();
        let screen = designcraft_images::decode_rgba(&bytes).unwrap().get_pixel(0, 0).0;
        let mut d = Document::new(&Default::default());
        let a = asset(&mut d, bytes, "a.tif");
        let cache = Cache::new();
        let color = crate::ImageCompression { downsample: crate::Downsample::Average, ppi: 72.0, above_ppi: 72.0, ..Default::default() };
        let opts =
            PdfOptions { standard: Standard::PdfA2b, compression: crate::CompressionSettings { color, ..Default::default() }, ..Default::default() };
        let mut ex = exporter(&d, &cache, &opts);
        ex.rgb_only = true;
        // 8 px over 4 pt: 144 ppi, downsampled to 4 px.
        ex.placed_widths.insert(a, 4.0);
        let image = ex.load_image(a).unwrap().image;
        assert!(image.size().0 < 8, "downsampled");
        let (space, samples) = image_color_samples(image);
        assert_eq!(space, "DeviceRGB");
        let near = |p: &[u8; 3]| p.iter().zip(&screen).all(|(a, b)| a.abs_diff(*b) <= 2);
        assert!(samples.as_chunks::<3>().0.iter().all(near), "{:?} vs {screen:?}", &samples[..3]);
    }

    // Serialize the converted raster without an archival validator so the RGB-only pixel
    // contract stays independent of main's existing PDF/A interpolation validation failure.
    pub(super) fn image_color_samples(image: Image) -> (String, Vec<u8>) {
        use craft_pdf::syntax::object::{Name, Stream};
        let mut pdf = krilla::Document::new();
        let size = Size::from_wh(20.0, 20.0).unwrap();
        let mut page = pdf.start_page_with(PageSettings::new(size));
        let mut surface = page.surface();
        surface.draw_image(image, size);
        surface.finish();
        page.finish();
        let bytes = pdf.finish().unwrap();
        let pdf = craft_pdf::syntax::Pdf::new(bytes).unwrap();
        let stream = pdf
            .objects()
            .into_iter()
            .filter_map(|o| o.into_stream())
            .filter(|s| s.dict().get::<Name>("Subtype").is_some_and(|n| n.as_str() == "Image"))
            // An image with alpha comes with its soft mask, another image; take the masked one.
            .max_by_key(|s| s.dict().get::<Stream<'_>>("SMask").is_some())
            .unwrap();
        (stream.dict().get::<Name>("ColorSpace").unwrap().as_str().to_owned(), stream.decoded().unwrap().into_owned())
    }

    #[test]
    fn content_cache_owns_only_existing_payloads_and_drops_with_exporter() {
        let mut d = Document::new(&Default::default());
        let bytes = png(2, 1, [20, 30, 40, 255]);
        let a = asset(&mut d, bytes.clone(), "a.png");
        let b = asset(&mut d, bytes, "b.png");
        let payload = Arc::downgrade(d.assets[&a].data.embedded_bytes().unwrap());
        let duplicate = Arc::downgrade(d.assets[&b].data.embedded_bytes().unwrap());
        let cache = Cache::new();
        let opts = PdfOptions::default();
        let mut ex = exporter(&d, &cache, &opts);
        assert!(ex.load_image(a).is_some());
        assert!(ex.load_image(b).is_some());
        assert_eq!(duplicate.strong_count(), 1, "a content hit must not retain the second encoded allocation");
        let key = ex.images_by_content.keys().next().unwrap();
        assert!(Arc::ptr_eq(&key.0, d.assets[&a].data.embedded_bytes().unwrap()));
        drop(ex);
        drop(d);
        assert!(payload.upgrade().is_none(), "no converted image or encoded key outlives this exporter");
        assert!(duplicate.upgrade().is_none());
    }
}

#[cfg(test)]
mod eps_tests {
    use super::*;
    use craft_pdf::syntax::object::Name;

    #[test]
    fn eps_tiff_preview_keeps_cmyk_inks_in_pdf() {
        let pixels = vec![0u8, 0, 0, 255, 0, 255, 255, 0];
        let mut tiff = Vec::new();
        tiff::encoder::TiffEncoder::new(std::io::Cursor::new(&mut tiff))
            .unwrap()
            .write_image::<tiff::encoder::colortype::CMYK8>(2, 1, &pixels)
            .unwrap();
        let ps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 2 1\n%%EOF\n";
        let mut eps = vec![0xC5, 0xD0, 0xD3, 0xC6];
        for value in [30usize, ps.len(), 0, 0, 30 + ps.len(), tiff.len()] {
            eps.extend((value as u32).to_le_bytes());
        }
        eps.extend([0xFF, 0xFF]);
        eps.extend_from_slice(ps);
        eps.extend_from_slice(&tiff);
        assert_eq!(designcraft_images::eps_proxy(&eps).unwrap().0, tiff);
        let mut doc = Document::new(&designcraft_doc::build::NewDocument::default());
        let aid = AssetId(doc.alloc());
        doc.assets.insert(
            aid,
            Arc::new(designcraft_doc::Asset {
                id: aid,
                name: "cmyk.eps".into(),
                mime: "application/postscript".into(),
                link: None,
                data: designcraft_doc::AssetData::embedded(eps),
                pixels: Some((2, 1)),
                page: 0,
                ..Default::default()
            }),
        );
        let mut item = Item::new(
            designcraft_doc::ItemId(doc.alloc()),
            doc.default_layer(),
            designcraft_doc::Shape::Rectangle,
            designcraft_geom::shapes::rectangle(Rect::new(72.0, 72.0, 272.0, 172.0)),
        );
        item.content = Content::Graphic(designcraft_doc::Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: aid,
            size: (2.0, 1.0),
            xf: Affine::translate((72.0, 72.0)) * Affine::scale(100.0),
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            clip: None,
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        });
        doc.insert_item(designcraft_doc::SpreadRef::Doc(0), item, None).unwrap();
        for standard in [Standard::None, Standard::PdfX4] {
            let report = export_pdf_with_report(&doc, &Cache::new(), &PdfOptions { standard, ..Default::default() }).unwrap();
            assert!(report.warnings.is_empty(), "{:?}", report.warnings);
            let pdf = craft_pdf::syntax::Pdf::new(report.bytes).unwrap();
            let images: Vec<_> = pdf
                .objects()
                .into_iter()
                .filter_map(|o| o.into_stream())
                .filter(|s| s.dict().get::<Name>("Subtype").is_some_and(|n| n.as_str() == "Image"))
                .map(|s| (s.dict().get::<Name>("ColorSpace").unwrap().as_str().to_string(), s.decoded().unwrap().into_owned()))
                .collect();
            assert_eq!(images, vec![("DeviceCMYK".to_string(), pixels.clone())], "{standard:?}");
        }
    }

    #[test]
    fn civil_dates_match_the_old_cycle_conversion_including_beyond_chrono() {
        use super::civil;
        assert_eq!(civil(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(civil(951_782_400), (2000, 2, 29, 0, 0, 0));
        assert_eq!(civil(1_791_504_000 + 3_723), (2026, 10, 9, 1, 2, 3));
        // Beyond chrono's year range the old `civil` still converted; pin that output, never the
        // epoch. `date_time` is what clamps the year to the PDF `0..=9999` range afterwards.
        assert_eq!(civil(253_402_300_800), (10000, 1, 1, 0, 0, 0));
        assert_eq!(civil(10_000_000_000_000), (318857, 5, 20, 17, 46, 40));
        assert_eq!(civil(-10_000_000_000_000), (-314918, 8, 13, 6, 13, 20));
        assert_eq!(civil(i64::MAX), (292277026596, 12, 4, 15, 30, 7));
        assert_eq!(civil(i64::MIN), (-292277022657, 1, 27, 8, 29, 52));
    }
}

#[cfg(test)]
mod recompress_tests {
    use super::*;

    /// The CMYK JPEG encoder's samples read back as the same inks (Adobe's convention, which the
    /// PDF's Decode array follows).
    #[test]
    fn cmyk_jpeg_round_trips_its_inks() {
        let inks = [255u8, 0, 0, 0, 0, 0, 0, 255, 0, 128, 255, 0, 40, 40, 40, 40];
        let cmyk: Vec<u8> = (0..64).flat_map(|i| inks.chunks(4).nth(i / 16).map(<[u8]>::to_vec).unwrap_or_default()).collect();
        let r = designcraft_images::CmykRaster { width: 8, height: 8, cmyk: cmyk.clone(), alpha: None };
        let jpeg = encode_cmyk_jpeg(&r, 100).unwrap();
        assert!(designcraft_images::is_cmyk_jpeg(&jpeg));
        let back = designcraft_images::decode_cmyk_jpeg(&jpeg).unwrap();
        assert_eq!((back.width, back.height), (8, 8));
        for (a, b) in back.cmyk.iter().zip(&cmyk) {
            assert!(a.abs_diff(*b) <= 3, "{:?} vs {:?}", &back.cmyk[..16], &cmyk[..16]);
        }
        // Past JPEG's size limit: no JPEG (the caller keeps it lossless). At the limit it encodes.
        let wide = |width: u32| designcraft_images::CmykRaster { width, height: 1, cmyk: vec![0; width as usize * 4], alpha: None };
        assert!(encode_cmyk_jpeg(&wide(65_535), 80).is_some());
        assert!(encode_cmyk_jpeg(&wide(70_000), 80).is_none());
    }

    /// A raster past the RGBA budget is refused before `raster` decodes it to recompress (#1586).
    #[test]
    fn a_raster_past_the_budget_is_not_decoded() {
        let mode = RasterMode { interpolate: false, tag_rgb: false };
        let settings = crate::CompressionSettings::default();
        let jpeg = Compression {
            settings: &settings,
            legacy_jpeg: true,
            placed: None,
            to_cmyk: None,
            rgb_only: false,
            unconverted: Default::default(),
            downsample_skipped: Default::default(),
            kept_cmyk: Default::default(),
        };
        let decodes = || RASTER_DECODES.with(std::cell::Cell::get);
        let start = decodes();
        let fmt = Some(craft_image_codecs::Format::Png);
        assert!(raster(&Arc::new(crate::tests::blank_png(16_385)), fmt, mode, &jpeg).is_none());
        assert_eq!(decodes(), start);
        assert!(raster(&Arc::new(crate::tests::blank_png(9)), fmt, mode, &jpeg).is_some());
        assert_eq!(decodes(), start + 1);
    }

    /// Downsampling weights colour by alpha: the colour under transparent pixels (black here)
    /// doesn't darken the visible pixels beside them, for RGBA, grey with alpha and CMYK inks.
    #[test]
    fn downsampling_does_not_darken_the_edges_of_transparent_images() {
        let half = |x: u32| x < 4;
        let rgba = image::RgbaImage::from_fn(8, 8, |x, _| if half(x) { image::Rgba([255; 4]) } else { image::Rgba([0; 4]) });
        let la = image::GrayAlphaImage::from_fn(8, 8, |x, _| if half(x) { image::LumaA([255; 2]) } else { image::LumaA([0; 2]) });
        for downsample in [crate::Downsample::Bicubic, crate::Downsample::Average] {
            let plan = RasterPlan { size: Some((4, 4)), downsample, quality: None };
            let out = plan.resample(image::DynamicImage::ImageRgba8(rgba.clone())).unwrap().into_rgba8();
            for p in out.pixels().filter(|p| p[3] > 0) {
                assert_eq!(&p.0[..3], &[255; 3], "{downsample:?}: {:?}", out.pixels().collect::<Vec<_>>());
            }
            let out = plan.resample(image::DynamicImage::ImageLumaA8(la.clone())).unwrap().into_luma_alpha8();
            assert!(out.pixels().filter(|p| p[1] > 0).all(|p| p[0] == 255), "{downsample:?}");
            // Full ink (0 = none) beside transparent pixels whose inks are 0.
            let cmyk: Vec<u8> = (0..64u32).flat_map(|i| if half(i % 8) { [255; 4] } else { [0; 4] }).collect();
            let alpha: Vec<u8> = (0..64u32).map(|i| if half(i % 8) { 255 } else { 0 }).collect();
            let (.., inks, alpha) = plan.resample_weighted((8, 8), &cmyk, 4, &alpha).unwrap();
            assert!(inks.as_chunks::<4>().0.iter().zip(&alpha).filter(|(_, a)| **a > 0).all(|(c, _)| *c == [255; 4]), "{downsample:?}");
        }
    }

    /// A JPEG a class would downsample but whose pixels can't be decoded goes in as it is, as it
    /// would without Compression, not left out.
    #[test]
    fn a_jpeg_that_cant_be_decoded_to_downsample_is_passed_through() {
        let img = image::RgbImage::from_fn(8, 8, |x, y| image::Rgb([(x * 30) as u8, (y * 30) as u8, 128]));
        let mut jpg = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut jpg), image::ImageFormat::Jpeg).unwrap();
        // Cut right after the scan header: the headers read, the pixels don't.
        let sos = jpg.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
        let sos_len = usize::from(u16::from_be_bytes([jpg[sos + 2], jpg[sos + 3]]));
        jpg.truncate(sos + 2 + sos_len);
        assert!(designcraft_images::decode_rgba(&jpg).is_none());
        let color = crate::ImageCompression { downsample: crate::Downsample::Bicubic, ppi: 72.0, above_ppi: 72.0, ..Default::default() };
        let settings = crate::CompressionSettings { color, ..Default::default() };
        let mode = RasterMode { interpolate: false, tag_rgb: false };
        // 8 px over 4 pt: 144 ppi.
        let c = compression(&settings, 4.0);
        assert!(raster(&Arc::new(jpg), Some(craft_image_codecs::Format::Jpeg), mode, &c).is_some());
    }

    /// Regression: a JPEG passed through in the colour class gives no memory-limit warning for
    /// another class whose downsampling it would have needed too much scratch memory for.
    #[test]
    fn a_passed_jpeg_warns_of_no_downsampling_skipped_in_a_class_it_is_not_in() {
        let img = image::RgbImage::from_fn(8, 8, |x, y| image::Rgb([(x * 30) as u8, (y * 30) as u8, 128]));
        let mut jpg = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut jpg), image::ImageFormat::Jpeg).unwrap();
        // 16 000 x 16 000 px in the frame header (krilla refuses a side past 16 384): the
        // pass-through reads only the headers.
        let sof = jpg.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        jpg[sof + 5..sof + 9].copy_from_slice(&[0x3E, 0x80, 0x3E, 0x80]);
        let px = jpeg_upright_px(&jpg).unwrap();
        assert_eq!(px, (16_000, 16_000));
        let gray = crate::ImageCompression { downsample: crate::Downsample::Bicubic, ppi: 300.0, above_ppi: 450.0, ..Default::default() };
        let settings = crate::CompressionSettings { gray, ..Default::default() };
        // 16 000 px over 1 600 pt: 720 ppi, which Gray would downsample past the scratch limit.
        let c = compression(&settings, 1_600.0);
        assert!(c.sized_plan(Class::Gray, px, true).1, "Gray would skip downsampling");
        let colour = ImageColour { own: OwnProfile::Untagged, intent: None };
        let mode = RasterMode { interpolate: false, tag_rgb: false };
        let (img, _) = with_own_profile(&Arc::new(jpg), mode, &c, &colour, &designcraft_color::cms::Cms::default());
        assert!(img.is_some(), "passed through");
        assert!(!c.downsample_skipped.get(), "no warning for the grey class");
    }

    /// A downsampled image keeps at least its class's resolution when the exact size isn't a
    /// whole number of pixels.
    #[test]
    fn downsampling_keeps_at_least_the_target_resolution() {
        let color = crate::ImageCompression { downsample: crate::Downsample::Bicubic, ppi: 300.0, above_ppi: 450.0, ..Default::default() };
        let settings = crate::CompressionSettings { color, ..Default::default() };
        let placed = 72.1;
        let c = compression(&settings, placed);
        let (w, h) = c.plan(Class::Color, (1200, 900), false).size.expect("downsampled");
        assert!(f64::from(w) / (placed / 72.0) >= 300.0, "{w} px over {placed} pt");
        assert!(f64::from(h) / (placed * 0.75 / 72.0) >= 300.0, "{h} px over {} pt", placed * 0.75);
        assert!(w < 1200 && h < 900);
    }

    /// A JPEG that no class would re-encode or downsample goes in without being decoded to tell
    /// its class; one a class would downsample is decoded.
    #[test]
    fn a_jpeg_no_class_changes_is_not_decoded_to_classify() {
        let mode = RasterMode { interpolate: false, tag_rgb: false };
        let img = image::RgbImage::from_fn(8, 8, |x, y| image::Rgb([(x * 30) as u8, (y * 30) as u8, 128]));
        let mut jpg = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut jpg), image::ImageFormat::Jpeg).unwrap();
        let jpg = Arc::new(jpg);
        let quality = crate::ImageCompression { compression: crate::ImageCodec::Jpeg, ..Default::default() };
        let mut settings = crate::CompressionSettings { color: quality.clone(), gray: quality, ..Default::default() };
        let decodes = || RASTER_DECODES.with(std::cell::Cell::get);
        let fmt = Some(craft_image_codecs::Format::Jpeg);
        let start = decodes();
        // 8 px over 400 pt: 1.44 ppi.
        assert!(
            raster(
                &jpg,
                fmt,
                mode,
                &Compression {
                    settings: &settings,
                    legacy_jpeg: false,
                    placed: Some(400.0),
                    to_cmyk: None,
                    rgb_only: false,
                    unconverted: Default::default(),
                    downsample_skipped: Default::default(),
                    kept_cmyk: Default::default(),
                }
            )
            .is_some()
        );
        assert_eq!(decodes(), start);
        settings.gray = crate::ImageCompression { downsample: crate::Downsample::Bicubic, ppi: 0.72, above_ppi: 1.2, ..settings.gray };
        assert!(
            raster(
                &jpg,
                fmt,
                mode,
                &Compression {
                    settings: &settings,
                    legacy_jpeg: false,
                    placed: Some(400.0),
                    to_cmyk: None,
                    rgb_only: false,
                    unconverted: Default::default(),
                    downsample_skipped: Default::default(),
                    kept_cmyk: Default::default(),
                }
            )
            .is_some()
        );
        assert_eq!(decodes(), start + 1);
    }

    /// A wide-gamut RGB JPEG whose embedded profile PDF 1.6 drops cannot be silently tagged as
    /// sRGB when `decode_rgba` fails; an sRGB-equivalent JPEG still passes through without decoding.
    #[test]
    fn wide_gamut_jpeg_conversion_failure_does_not_fall_back_to_srgb_passthrough() {
        let img = craft_image_codecs::Image::from_raw(
            4,
            2,
            craft_image_codecs::ChannelLayout::Rgb,
            craft_image_codecs::SampleType::U8,
            [60, 200, 60].repeat(8),
        )
        .unwrap();
        let mut bad_scan = craft_image_codecs::encode(&img, craft_image_codecs::Format::Jpeg, &Default::default()).unwrap();
        // Truncate right after the SOS header so header-only parsers succeed while full decode fails.
        let sos = bad_scan.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
        let sos_len = usize::from(u16::from_be_bytes([bad_scan[sos + 2], bad_scan[sos + 3]]));
        bad_scan.truncate(sos + 2 + sos_len);
        assert!(designcraft_images::decode_rgba(&bad_scan).is_none());

        let mode = RasterMode { interpolate: false, tag_rgb: true };
        let p3 = craft_cms::Builtin::DisplayP3.profile().clone().with_encoded_bytes().to_bytes().to_vec();
        assert!(jpeg(bad_scan.clone().into(), || Some(p3), mode).is_none());

        let mut srgb_v44 = craft_cms::Builtin::Srgb.profile().clone().with_encoded_bytes().to_bytes().to_vec();
        srgb_v44[8] = 4;
        srgb_v44[9] = 0x40;
        assert!(jpeg(bad_scan.into(), || Some(srgb_v44), mode).is_some());
    }

    /// Plain PDF 1.7 keeps the profile of an image whose ICC version krilla refuses (2.3, 2.4,
    /// 4.3, 4.4), whether the file is passed through or recompressed.
    #[test]
    fn a_newer_icc_profile_stays_iccbased_in_pdf17() {
        use craft_image_codecs::{ChannelLayout as L, Format as F, SampleType};
        let rgb = craft_cms::Builtin::DisplayP3.profile().clone().with_encoded_bytes().to_bytes().to_vec();
        let grey = craft_cms::Profile::gray(craft_cms::math::D50, craft_cms::Curve::gamma(1.0).unwrap()).unwrap().to_bytes().to_vec();
        let mode = RasterMode { interpolate: false, tag_rgb: false };
        let settings = crate::CompressionSettings::default();
        for version in [[2, 0x30], [2, 0x40], [4, 0x30], [4, 0x40]] {
            for (layout, profile, space) in [(L::Rgb, &rgb, "ICCBased RGB"), (L::Gray, &grey, "ICCBased GRAY")] {
                let mut icc = profile.clone();
                icc[8..10].copy_from_slice(&version);
                let samples = if layout == L::Rgb { [60, 200, 60].repeat(64) } else { vec![90; 64] };
                let raw = craft_image_codecs::Image::from_raw(8, 8, layout, SampleType::U8, samples).unwrap().with_icc(Some(icc));
                let options = craft_image_codecs::EncodeOptions { embed_icc: true, ..Default::default() };
                for fmt in [F::Png, F::Jpeg] {
                    let data = Arc::new(craft_image_codecs::encode(&raw, fmt, &options).unwrap());
                    let image = raster(&data, Some(fmt), mode, &compression(&settings, 8.0)).unwrap().image;
                    assert_eq!(written_space(image), space, "{fmt:?}, ICC {version:?}");
                }
            }
            // A grey Photoshop file. The version is 4 bytes before the profile's class and space.
            let mut psd = crate::tests::grey_psd_with_profile(&[40; 8]);
            let class = psd.windows(8).position(|w| w == b"mntrGRAY").unwrap();
            psd[class - 4..class - 2].copy_from_slice(&version);
            let image = raster(&Arc::new(psd), None, mode, &compression(&settings, 8.0)).unwrap().image;
            assert_eq!(written_space(image), "ICCBased GRAY", "PSD, ICC {version:?}");
        }
    }

    /// The same for a CMYK JPEG, passed through or downsampled, as JPEG or lossless.
    #[test]
    fn a_newer_cmyk_profile_stays_iccbased_in_pdf17() {
        let mut icc = designcraft_color::cms::icc_out::generic_cmyk_icc().unwrap().to_vec();
        icc[8..10].copy_from_slice(&[4, 0x30]);
        let r = designcraft_images::CmykRaster { width: 64, height: 64, cmyk: [0, 0, 0, 255].repeat(64 * 64), alpha: None };
        let data = Arc::new(craft_image_codecs::jpeg_inks::jpeg_with_icc(&encode_cmyk_jpeg(&r, 90).unwrap(), &icc).unwrap());
        let mode = RasterMode { interpolate: false, tag_rgb: false };
        for (downsample, codec) in [
            (crate::Downsample::None, crate::ImageCodec::Auto),
            (crate::Downsample::Bicubic, crate::ImageCodec::Jpeg),
            (crate::Downsample::Bicubic, crate::ImageCodec::Zip),
        ] {
            let color = crate::ImageCompression { downsample, ppi: 72.0, above_ppi: 72.0, compression: codec, ..Default::default() };
            let settings = crate::CompressionSettings { color, ..Default::default() };
            // 64 px over 16 pt: 288 ppi.
            let image = raster(&data, Some(craft_image_codecs::Format::Jpeg), mode, &compression(&settings, 16.0)).unwrap().image;
            assert_eq!(written_space(image), "ICCBased CMYK", "{downsample:?}, {codec:?}");
        }
    }

    /// The profile of a passed-through JPEG is read from its headers, not by decoding it, which a
    /// JPEG too large to decode must not need: one whose scan can't be decoded keeps it too.
    #[test]
    fn a_passed_jpegs_newer_profile_is_read_without_decoding_it() {
        let mut icc = craft_cms::Builtin::DisplayP3.profile().clone().with_encoded_bytes().to_bytes().to_vec();
        icc[8..10].copy_from_slice(&[4, 0x30]);
        let raw = craft_image_codecs::Image::from_raw(
            8,
            8,
            craft_image_codecs::ChannelLayout::Rgb,
            craft_image_codecs::SampleType::U8,
            [60, 200, 60].repeat(64),
        )
        .unwrap()
        .with_icc(Some(icc));
        let options = craft_image_codecs::EncodeOptions { embed_icc: true, ..Default::default() };
        let mut jpg = craft_image_codecs::encode(&raw, craft_image_codecs::Format::Jpeg, &options).unwrap();
        // Cut right after the scan header: the headers read, the pixels don't.
        let sos = jpg.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
        let sos_len = usize::from(u16::from_be_bytes([jpg[sos + 2], jpg[sos + 3]]));
        jpg.truncate(sos + 2 + sos_len);
        assert!(designcraft_images::decode_rgba(&jpg).is_none());
        let image = passed_jpeg(&Arc::new(jpg), RasterMode { interpolate: false, tag_rgb: false }).unwrap().image;
        assert_eq!(written_space(image), "ICCBased RGB");
    }

    /// Images with the same samples and different profiles, recompressed to the same JPEG bytes,
    /// stay separate images, so neither is written with the other's profile.
    #[test]
    fn recompressed_jpegs_with_different_profiles_stay_separate_images() {
        use craft_image_codecs::{ChannelLayout as L, Format as F, SampleType};
        let p3 = craft_cms::Builtin::DisplayP3.profile().clone().with_encoded_bytes().to_bytes().to_vec();
        let srgb = craft_cms::Builtin::Srgb.profile().clone().with_encoded_bytes().to_bytes().to_vec();
        let color = crate::ImageCompression { compression: crate::ImageCodec::Jpeg, ..Default::default() };
        let settings = crate::CompressionSettings { color, ..Default::default() };
        let mode = RasterMode { interpolate: false, tag_rgb: false };
        let [a, b] = [p3, srgb].map(|mut icc| {
            icc[8..10].copy_from_slice(&[4, 0x30]);
            let raw = craft_image_codecs::Image::from_raw(8, 8, L::Rgb, SampleType::U8, [60, 200, 60].repeat(64)).unwrap().with_icc(Some(icc));
            let options = craft_image_codecs::EncodeOptions { embed_icc: true, ..Default::default() };
            let png = Arc::new(craft_image_codecs::encode(&raw, F::Png, &options).unwrap());
            raster(&png, Some(F::Png), mode, &compression(&settings, 8.0)).unwrap().image
        });
        assert_eq!((written_space(a.clone()), written_space(b.clone())), ("ICCBased RGB".to_string(), "ICCBased RGB".to_string()));
        assert!(a != b, "RGB");

        // CMYK JPEGs, downsampled and written again.
        let generic = designcraft_color::cms::icc_out::generic_cmyk_icc().unwrap().to_vec();
        let r = designcraft_images::CmykRaster { width: 64, height: 64, cmyk: [0, 0, 0, 255].repeat(64 * 64), alpha: None };
        let jpeg = encode_cmyk_jpeg(&r, 90).unwrap();
        let color = crate::ImageCompression {
            downsample: crate::Downsample::Bicubic,
            ppi: 72.0,
            above_ppi: 72.0,
            compression: crate::ImageCodec::Jpeg,
            ..Default::default()
        };
        let settings = crate::CompressionSettings { color, ..Default::default() };
        let [a, b] = [generic, craft_cms::builtin::COATED_CMYK_ICC.to_vec()].map(|icc| {
            let data = Arc::new(craft_image_codecs::jpeg_inks::jpeg_with_icc(&jpeg, &icc).unwrap());
            raster(&data, Some(F::Jpeg), mode, &compression(&settings, 16.0)).unwrap().image
        });
        assert!(a != b, "CMYK");
    }

    /// The colour space `image` is written with: a device space's name, or `ICCBased` with its
    /// profile's colour space signature (`ICCBased CMYK`).
    fn written_space(image: Image) -> String {
        use craft_pdf::syntax::object::{Array, Name, Object, Stream};
        let mut pdf = krilla::Document::new();
        let size = Size::from_wh(20.0, 20.0).unwrap();
        let mut page = pdf.start_page_with(PageSettings::new(size));
        let mut surface = page.surface();
        surface.draw_image(image, size);
        surface.finish();
        page.finish();
        let pdf = craft_pdf::syntax::Pdf::new(pdf.finish().unwrap()).unwrap();
        let stream = pdf
            .objects()
            .into_iter()
            .filter_map(|o| o.into_stream())
            .filter(|s| s.dict().get::<Name>("Subtype").is_some_and(|n| n.as_str() == "Image"))
            .max_by_key(|s| s.dict().get::<Stream<'_>>("SMask").is_some())
            .unwrap();
        if let Some(name) = stream.dict().get::<Name>("ColorSpace") {
            return name.as_str().to_owned();
        }
        let space = stream.dict().get::<Array<'_>>("ColorSpace").unwrap();
        let icc = space.iter::<Object<'_>>().nth(1).and_then(Object::into_stream).unwrap().decoded().unwrap().into_owned();
        format!("ICCBased {}", String::from_utf8_lossy(&icc[16..20]).trim_end())
    }

    fn compression(settings: &crate::CompressionSettings, placed: f64) -> Compression<'_> {
        Compression {
            settings,
            legacy_jpeg: false,
            placed: Some(placed),
            to_cmyk: None,
            rgb_only: false,
            unconverted: Default::default(),
            downsample_skipped: Default::default(),
            kept_cmyk: Default::default(),
        }
    }

    /// A CMYK JPEG's own profile describes its inks whether they are passed through or
    /// downsampled, as JPEG or lossless.
    #[test]
    fn a_downsampled_cmyk_jpeg_keeps_its_own_profile() {
        // Marked v2.1, a version every PDF version this export writes takes.
        let mut icc = designcraft_color::cms::icc_out::generic_cmyk_icc().unwrap().to_vec();
        icc[8..10].copy_from_slice(&[2, 0x10]);
        let r = designcraft_images::CmykRaster { width: 64, height: 64, cmyk: [0, 0, 0, 255].repeat(64 * 64), alpha: None };
        let data = Arc::new(craft_image_codecs::jpeg_inks::jpeg_with_icc(&encode_cmyk_jpeg(&r, 90).unwrap(), &icc).unwrap());
        let fmt = Some(craft_image_codecs::Format::Jpeg);
        for tag_rgb in [false, true] {
            let mode = RasterMode { interpolate: false, tag_rgb };
            let unchanged = crate::CompressionSettings::default();
            let kept = written_space(raster(&data, fmt, mode, &compression(&unchanged, 16.0)).unwrap().image);
            assert_eq!(kept, "ICCBased CMYK", "tag_rgb {tag_rgb}");
            for codec in [crate::ImageCodec::Jpeg, crate::ImageCodec::Zip] {
                let color = crate::ImageCompression {
                    downsample: crate::Downsample::Bicubic,
                    ppi: 72.0,
                    above_ppi: 72.0,
                    compression: codec,
                    ..Default::default()
                };
                let settings = crate::CompressionSettings { color, ..Default::default() };
                // 64 px over 16 pt: 288 ppi.
                let choice = compression(&settings, 16.0);
                let image = raster(&data, fmt, mode, &choice).unwrap().image;
                assert!(image.size().0 < 64, "{codec:?}: downsampled");
                let (width, height) = image.size();
                let expected = if matches!(codec, crate::ImageCodec::Zip) { width as u64 * height as u64 * 4 } else { 0 };
                assert_eq!(choice.kept_cmyk.get(), expected, "{codec:?}: decoded samples retained");
                assert_eq!(written_space(image), kept, "{codec:?}, tag_rgb {tag_rgb}");
            }
        }
    }

    /// Downsampling leaves an image at its size, and notes it for a warning, when resampling it
    /// would need more scratch memory than the limit; ordinary images are still resampled.
    #[test]
    fn downsampling_skips_an_image_whose_resampling_scratch_is_too_large() {
        use crate::Downsample as D;
        // The same target from a wider source takes more scratch and crosses the limit first.
        let target = (6_000, 6_000);
        assert!(resize_scratch((8_000, 8_000), target, D::Bicubic) <= MAX_RESIZE_SCRATCH);
        assert!(resize_scratch((16_000, 8_000), target, D::Bicubic) > MAX_RESIZE_SCRATCH);
        let settings = |downsample| crate::CompressionSettings {
            color: crate::ImageCompression { downsample, ppi: 300.0, above_ppi: 300.0, ..Default::default() },
            ..Default::default()
        };
        let bicubic = settings(D::Bicubic);
        // A camera image placed 240 pt wide (1 800 ppi) is downsampled.
        let c = compression(&bicubic, 240.0);
        assert!(c.plan(Class::Color, (6_000, 4_000), false).size.is_some());
        assert!(!c.downsample_skipped.get());
        // A 16 000 px square placed 2 400 pt wide (480 ppi, to 10 000 px) keeps its size.
        let c = compression(&bicubic, 2_400.0);
        assert_eq!(c.plan(Class::Color, (16_000, 16_000), false).size, None);
        assert!(c.downsample_skipped.get());
        // Average downsampling writes the target directly, with no scratch buffer.
        let average = settings(D::Average);
        assert!(compression(&average, 2_400.0).plan(Class::Color, (16_000, 16_000), false).size.is_some());
    }

    /// Convert to Destination converts a CMYK JPEG's inks from its own CMYK profile; only an
    /// untagged one is taken as working CMYK.
    #[test]
    fn a_tagged_cmyk_jpeg_converts_from_its_own_profile() {
        let r = designcraft_images::CmykRaster { width: 8, height: 8, cmyk: [153, 77, 26, 13].repeat(64), alpha: None };
        let untagged = encode_cmyk_jpeg(&r, 100).unwrap();
        let tagged = craft_image_codecs::jpeg_inks::jpeg_with_icc(&untagged, craft_cms::builtin::COATED_CMYK_ICC).unwrap();
        let output = crate::OutputSettings {
            conversion: crate::ColorConversion::Destination,
            destination: designcraft_color::cms::GENERIC_CMYK.into(),
            ..Default::default()
        };
        let to_cmyk = crate::color_out::CmykConverter::with_source(&output, Arc::new(designcraft_color::cms::Cms::default())).unwrap();
        let color = crate::ImageCompression { compression: crate::ImageCodec::Zip, ..Default::default() };
        let settings = crate::CompressionSettings { color, ..Default::default() };
        let c = Compression {
            settings: &settings,
            legacy_jpeg: false,
            placed: Some(16.0),
            to_cmyk,
            rgb_only: false,
            unconverted: Default::default(),
            downsample_skipped: Default::default(),
            kept_cmyk: Default::default(),
        };
        let mode = RasterMode { interpolate: false, tag_rgb: false };
        let inks = |data: Vec<u8>| {
            let image = raster(&Arc::new(data), Some(craft_image_codecs::Format::Jpeg), mode, &c).unwrap().image;
            super::image_content_cache_tests::image_color_samples(image).1[..4].to_vec()
        };
        let (working, own) = (inks(untagged), inks(tagged));
        assert_ne!(working, own, "the same inks in another profile convert to other inks");
    }

    /// A WebP with an RGB profile, recompressed, keeps the profile as other formats the shared
    /// codecs read do.
    #[test]
    fn a_recompressed_webp_keeps_its_rgb_profile() {
        let rgb: Vec<u8> = (0..64u8).flat_map(|i| [i * 4, 255 - i * 4, 128]).collect();
        let raw = craft_image_codecs::Image::from_raw(8, 8, craft_image_codecs::ChannelLayout::Rgb, craft_image_codecs::SampleType::U8, rgb)
            .unwrap()
            .with_icc(Some(SRGB_ICC.to_vec()));
        let webp = craft_image_codecs::encode(&raw, craft_image_codecs::Format::WebP, &Default::default()).unwrap();
        let color = crate::ImageCompression { compression: crate::ImageCodec::Jpeg, ..Default::default() };
        let settings = crate::CompressionSettings { color, ..Default::default() };
        let mode = RasterMode { interpolate: false, tag_rgb: false };
        let image = raster(&Arc::new(webp), Some(craft_image_codecs::Format::WebP), mode, &compression(&settings, 8.0)).unwrap().image;
        assert_eq!(written_space(image), "ICCBased RGB");
    }

    /// A grey PSD with a grey profile keeps its own values and profile when Compression rewrites
    /// it, as JPEG or downsampled lossless, as it does when it goes in as it is.
    #[test]
    fn a_recompressed_grey_psd_keeps_its_profile() {
        let data = Arc::new(crate::tests::grey_psd_with_profile(&[40; 8]));
        let mode = RasterMode { interpolate: false, tag_rgb: false };
        let fmt = craft_image_codecs::detect(&data);
        let unchanged = crate::CompressionSettings::default();
        let kept = written_space(raster(&data, fmt, mode, &compression(&unchanged, 8.0)).unwrap().image);
        assert_eq!(kept, "ICCBased GRAY");
        let jpeg = crate::ImageCompression { compression: crate::ImageCodec::Jpeg, ..Default::default() };
        // 8 px over 2 pt: 288 ppi.
        let smaller = crate::ImageCompression { downsample: crate::Downsample::Average, ppi: 72.0, above_ppi: 72.0, ..Default::default() };
        for gray in [jpeg, smaller] {
            let settings = crate::CompressionSettings { gray, ..Default::default() };
            let image = raster(&data, fmt, mode, &compression(&settings, 2.0)).unwrap().image;
            assert_eq!(written_space(image), kept);
        }
    }
}
