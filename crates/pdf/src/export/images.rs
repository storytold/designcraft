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
    pub(super) warning: Option<&'static str>,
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

pub(super) const CMYK_FALLBACK_WARNING: &str = "converted to RGB (a CMYK TIFF that uses other inks or is over 256 MiB)";

#[cfg(not(test))]
pub(super) type ImageContentCache = HashMap<Arc<Vec<u8>>, ConvertedImage>;

// Unit tests force collisions through the real cache path; production keeps RandomState.
#[cfg(test)]
pub(super) type ImageContentCache = HashMap<Arc<Vec<u8>>, ConvertedImage, std::hash::BuildHasherDefault<ConstantImageHasher>>;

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
        return Image::from_jpeg(data, mode.interpolate).ok();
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
    // krilla reads PNG, GIF and WebP lazily: a damaged file is accepted here and fails the whole
    // export when the PDF is written. Decoding it first means it is skipped, like any other
    // image that can't be decoded.
    let rgba = if will_tag_srgb && let Some(icc) = own_icc.as_deref().filter(|p| needs_srgb_conversion(p)) {
        designcraft_images::decode_rgb_to_srgb(data, icc)?
    } else {
        designcraft_images::decode_rgba(data)?
    };
    let direct = match fmt {
        Some(craft_image_codecs::Format::Png | craft_image_codecs::Format::Gif | craft_image_codecs::Format::WebP) if will_tag_srgb => None,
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
    // A grey TIFF, BMP… stays DeviceGray, as a grey PNG or JPEG does (#1426).
    if let Some(grey) = GreyImage::new(data) {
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

/// A CMYK raster as a krilla image: its samples are written unchanged as DeviceCMYK, like a
/// CMYK JPEG's. An embedded ICC profile is left out, as it is for JPEGs: the inks are meant for
/// the output intent's press, and tagging them with another CMYK profile would let a RIP
/// convert 100% K to four-colour black.
#[derive(Clone, Hash)]
pub(super) struct CmykImage(pub(super) Arc<designcraft_images::CmykRaster>);

/// A CMYK TIFF as a DeviceCMYK image, downsampled when the colour class asks for it and always
/// lossless (the inks are kept exactly). `None` when it can't be read as CMYK.
pub(super) fn cmyk_tiff(data: &[u8], mode: RasterMode, c: &Compression) -> Option<OrientedImage> {
    let mut r = designcraft_images::decode_cmyk_tiff(data)?;
    // krilla panics when the channel lengths don't match the size.
    let pixels = usize::try_from(r.width).ok()?.checked_mul(usize::try_from(r.height).ok()?)?;
    if r.cmyk.len() != pixels.checked_mul(4)? || r.alpha.as_ref().is_some_and(|a| a.len() != pixels) {
        return None;
    }
    let plan = c.plan(Class::Color, (r.width, r.height), false);
    if plan.size.is_some() {
        // Four 8-bit inks resample like RGBA; alpha like a grey image.
        let cmyk = image::RgbaImage::from_raw(r.width, r.height, std::mem::take(&mut r.cmyk))?;
        let cmyk = plan.resample(image::DynamicImage::ImageRgba8(cmyk)).into_rgba8();
        let alpha = match r.alpha.take() {
            Some(a) => {
                Some(plan.resample(image::DynamicImage::ImageLuma8(image::GrayImage::from_raw(r.width, r.height, a)?)).into_luma8().into_raw())
            }
            None => None,
        };
        r = designcraft_images::CmykRaster { width: cmyk.width(), height: cmyk.height(), cmyk: cmyk.into_raw(), alpha };
    }
    Image::from_custom(CmykImage(Arc::new(r)), mode.interpolate).ok().map(OrientedImage::upright)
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
    /// The image's narrowest placed width in points (`None`: not placed, so never downsampled).
    pub(super) placed: Option<f64>,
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
    /// mean of the source pixels it covers) or subsample (nearest pixel).
    pub(super) fn resample(&self, img: image::DynamicImage) -> image::DynamicImage {
        use crate::Downsample as D;
        use image::imageops::FilterType as F;
        match (self.size, self.downsample) {
            (None, _) | (_, D::None) => img,
            (Some((w, h)), D::Average) => img.thumbnail_exact(w, h),
            (Some((w, h)), D::Subsample) => img.resize_exact(w, h, F::Nearest),
            (Some((w, h)), D::Bicubic) => img.resize_exact(w, h, F::CatmullRom),
        }
    }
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
    /// Monochrome images are always lossless.
    pub(super) fn plan(&self, class: Class, px: (u32, u32), source_jpeg: bool) -> RasterPlan {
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
            let side = |n: u32| (f64::from(n) * k).round().clamp(1.0, f64::from(n)) as u32;
            let (w, h) = (side(px.0), side(px.1));
            (w < px.0 || h < px.1).then_some((w, h))
        })();
        RasterPlan { size, downsample, quality }
    }
}

/// Whether every pixel is black or white: a monochrome image (decoded to grey).
fn is_mono(img: &image::DynamicImage) -> bool {
    !img.color().has_alpha() && img.to_luma8().pixels().all(|p| p[0] == 0 || p[0] == 255)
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
    Image::from_jpeg_with_icc(buf.into(), icc.map(Into::into), mode.interpolate).ok()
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
/// the file has it), and its embedded profile.
fn decode_8bit(data: &[u8]) -> Option<(image::DynamicImage, Option<Vec<u8>>)> {
    use craft_image_codecs::ChannelLayout as L;
    let img = craft_image_codecs::decode(data).ok()?;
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

/// A raster other than a CMYK TIFF per Compression: downsampled when its class asks for it, then
/// JPEG at the class's quality (opaque colour and grey images) or lossless. A JPEG is passed
/// through unless it is downsampled, and a CMYK JPEG always is (its inks are kept). `None` when
/// the image can't be decoded.
pub(super) fn raster(data: &Arc<Vec<u8>>, fmt: Option<craft_image_codecs::Format>, mode: RasterMode, c: &Compression) -> Option<OrientedImage> {
    use craft_image_codecs::RasterColorType as T;
    let is_jpeg = fmt == Some(craft_image_codecs::Format::Jpeg);
    if is_jpeg && designcraft_images::is_cmyk_jpeg(data) {
        return passed_jpeg(data, mode);
    }
    // Formats the shared codecs read are probed from their header. A PSD, which only
    // `designcraft_images` reads, counts as colour that may be transparent.
    let probe = craft_image_codecs::inspect_raster(data).ok().flatten().filter(|_| !designcraft_images::is_psd(data)).map(|info| {
        let grey = matches!(info.color_type, T::Gray | T::GrayAlpha | T::Bitmap);
        // The header gives the stored size; decoding turns the pixels upright.
        let px = if (5..=8).contains(&designcraft_images::orientation(data)) { (info.height, info.width) } else { (info.width, info.height) };
        (px, grey)
    });
    let readable = probe.is_some();
    let Some((px, grey)) = probe.or_else(|| designcraft_images::pixel_size(data).map(|px| (px, false))) else {
        return lossless(data, fmt, mode);
    };
    let plan = c.plan(if grey { Class::Gray } else { Class::Color }, px, is_jpeg);
    // Monochrome is told from the pixels, so a grey image starts in the grey class; it may
    // downsample as monochrome when the grey class doesn't.
    let mono_may_shrink = grey && c.plan(Class::Mono, px, is_jpeg).size.is_some();
    if plan.size.is_none() && !mono_may_shrink {
        // A JPEG is never re-encoded (a second lossy generation) unless it is downsampled.
        if is_jpeg {
            return passed_jpeg(data, mode);
        }
        if plan.quality.is_none() {
            return lossless(data, fmt, mode);
        }
    }
    // Past the RGBA budget nothing is decoded here; `lossless` refuses it too (#1586).
    if designcraft_images::too_large_to_decode(data) {
        return lossless(data, fmt, mode);
    }
    #[cfg(test)]
    {
        RASTER_DECODES.with(|n| n.set(n.get() + 1));
    }
    // Files the shared codecs read keep their own samples (their profile goes along); the others
    // are decoded to display sRGB.
    let decoded =
        if readable { decode_8bit(data) } else { designcraft_images::decode_rgba(data).map(|rgba| (image::DynamicImage::ImageRgba8(rgba), None)) };
    // What can't be decoded here goes in as it is, as it would without Compression.
    let Some((img, own_icc)) = decoded else {
        return lossless(data, fmt, mode);
    };
    let plan = if grey && is_mono(&img) { c.plan(Class::Mono, px, is_jpeg) } else { plan };
    if plan.size.is_none() {
        // Decoded only because it might have been monochrome: a JPEG still isn't re-encoded.
        if is_jpeg {
            return passed_jpeg(data, mode);
        }
        if plan.quality.is_none() {
            return lossless(data, fmt, mode);
        }
    }
    let img = plan.resample(img);
    let icc = own_icc.filter(|p| if grey { is_grey_icc(p) } else { is_rgb_icc(p) });
    let transparent = has_transparency(&img);
    if let Some(q) = plan.quality.filter(|_| !transparent)
        && let Some((buf, out_icc)) = encode_jpeg(&img, grey, q, icc.as_deref(), mode)
    {
        return encoded_jpeg(buf, out_icc, mode).map(OrientedImage::upright);
    }
    // Not downsampled (transparent, or lossless by choice): the file goes in as it is.
    if plan.size.is_none() {
        return lossless(data, fmt, mode);
    }
    let png = Arc::new(encode_png(&img, grey, icc)?);
    lossless(&png, Some(craft_image_codecs::Format::Png), mode)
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

/// The narrowest placed width (points) of each raster asset, over spreads, parent pages and
/// objects anchored in text, parent transforms included: with its pixel width it gives the
/// effective resolution Compression compares. The width is the length of the image's transformed
/// x axis, so a graphic scaled unevenly counts its horizontal scale. Assets holding the same file
/// share the narrowest of their widths, as they share one embedded image. Empty, without walking
/// the document, when no class of `c` downsamples.
pub(super) fn placed_widths(doc: &designcraft_doc::Document, c: &crate::CompressionSettings) -> HashMap<designcraft_doc::AssetId, f64> {
    use designcraft_doc::{Content, Item};
    use designcraft_geom::Affine;
    const MAX_DEPTH: usize = 64;
    fn visit(it: &Item, xf: Affine, out: &mut HashMap<designcraft_doc::AssetId, f64>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        let m = xf * it.xf;
        match &it.content {
            Content::Graphic(g) => {
                let [a, b, ..] = (m * g.xf).as_coeffs();
                let w = g.size.0 * a.hypot(b);
                if w.is_finite() && w > 0.0 {
                    out.entry(g.asset).and_modify(|v| *v = v.min(w)).or_insert(w);
                }
            }
            Content::Group { items } => {
                for child in items {
                    visit(child, m, out, depth + 1);
                }
            }
            _ => {}
        }
    }
    let mut out = HashMap::new();
    if [c.color.downsample, c.gray.downsample, c.mono.downsample].iter().all(|d| *d == crate::Downsample::None) {
        return out;
    }
    for it in doc.spreads.iter().chain(doc.parents.iter()).flat_map(|sp| &sp.items) {
        visit(it, Affine::IDENTITY, &mut out, 0);
    }
    // Anchored objects: their own transform carries their scale.
    let mut stories: Vec<&designcraft_doc::Story> = doc.stories.values().map(AsRef::as_ref).collect();
    while let Some(story) = stories.pop() {
        stories.extend(story.notes.iter().chain(&story.endnotes).map(|n| &n.text));
        stories.extend(story.tables.values().flat_map(|t| t.cells.iter().map(|c| &c.text)));
        for o in &story.objects {
            visit(&o.item, Affine::IDENTITY, &mut out, 0);
        }
    }
    // One file, one embedded image: the narrowest placement of any asset holding it. Only assets
    // of the same length can hold the same file, so only those are compared (embedded bytes by
    // content, linked files as the same version).
    let mut by_len: HashMap<u64, Vec<designcraft_doc::AssetId>> = HashMap::new();
    for id in out.keys() {
        if let Some(a) = doc.assets.get(id) {
            by_len.entry(a.data.len()).or_default().push(*id);
        }
    }
    for ids in by_len.into_values().filter(|ids| ids.len() > 1) {
        let mut by_content: Vec<(&designcraft_doc::AssetData, f64)> = Vec::new();
        for id in &ids {
            if let (Some(a), Some(&w)) = (doc.assets.get(id), out.get(id)) {
                match by_content.iter_mut().find(|(data, _)| **data == a.data) {
                    Some((_, v)) => *v = v.min(w),
                    None => by_content.push((&a.data, w)),
                }
            }
        }
        for id in &ids {
            if let (Some(a), Some(w)) = (doc.assets.get(id), out.get_mut(id))
                && let Some((_, narrowest)) = by_content.iter().find(|(data, _)| **data == a.data)
            {
                *w = *narrowest;
            }
        }
    }
    out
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
            placed_widths: placed_widths(doc, &opts.compression),
            image_conversions: 0,
            pdfs: HashMap::new(),
            variants: HashMap::new(),
            kept_layers: HashMap::new(),
            has_optional_content: false,
            pdf_preparations: 0,
            layer_error: None,
            version: PdfVersion::Pdf17,
            too_new: Vec::new(),
            svgs: HashMap::new(),
            fonts: HashMap::new(),
            reverse_cmaps: HashMap::new(),
            rgb_only: false,
            x1a_process: None,
            tags: Vec::new(),
            story_tags: HashMap::new(),
            tag_story: None,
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
        let first_key = ex.images_by_content.keys().find(|key| key.as_slice() == d.assets[&a1].data.embedded_bytes().unwrap().as_slice()).unwrap();
        assert!(Arc::ptr_eq(first_key, d.assets[&a1].data.embedded_bytes().unwrap()), "cache keys share the original encoded payload");
        ex.images_by_content.clear();
        assert_eq!(ex.load_image(a1).unwrap().image.size(), (2, 1));
        assert_eq!(ex.image_conversions, 2, "the AssetId cache remains the first lookup");
        assert!(ex.images_by_content.is_empty());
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

    // Serialize the converted raster without an archival validator so the RGB-only pixel
    // contract stays independent of main's existing PDF/A interpolation validation failure.
    fn image_color_samples(image: Image) -> (String, Vec<u8>) {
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
        assert!(Arc::ptr_eq(key, d.assets[&a].data.embedded_bytes().unwrap()));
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

    /// A raster past the RGBA budget is refused before `raster` decodes it to recompress (#1586).
    #[test]
    fn a_raster_past_the_budget_is_not_decoded() {
        let mode = RasterMode { interpolate: false, tag_rgb: false };
        let settings = crate::CompressionSettings::default();
        let jpeg = Compression { settings: &settings, legacy_jpeg: true, placed: None };
        let decodes = || RASTER_DECODES.with(std::cell::Cell::get);
        let start = decodes();
        let fmt = Some(craft_image_codecs::Format::Png);
        assert!(raster(&Arc::new(crate::tests::blank_png(16_385)), fmt, mode, &jpeg).is_none());
        assert_eq!(decodes(), start);
        assert!(raster(&Arc::new(crate::tests::blank_png(9)), fmt, mode, &jpeg).is_some());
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
}
