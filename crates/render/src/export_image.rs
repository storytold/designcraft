//! Rendered pages as exported image files: the colour space a file stores its pixels in, and the
//! print resolution it records.

use craft_image_codecs::{ChannelLayout, EncodeOptions, Format, Image};

use crate::Rendered;

/// The colour space an exported image stores its pixels in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageColor {
    /// Display sRGB, as rendered.
    #[default]
    Rgb,
    /// Ink values in the working CMYK space of the colour settings, with that profile embedded
    /// when it has one. JPEG only.
    Cmyk,
    /// One lightness value per pixel.
    Gray,
}

/// Grey of an sRGB colour, from its gamma-encoded values (Rec. 601 luma, as most image editors'
/// grayscale conversion).
fn luma([r, g, b]: [u8; 3]) -> u8 {
    ((u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114 + 500) / 1000) as u8
}

impl Rendered {
    /// Opaque RGB: pixels laid over white.
    fn rgb_on_white(&self, label: &str) -> Option<Vec<u8>> {
        let rgba = self.straight_rgba_padded(label)?;
        Some(
            rgba.as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| {
                    let a = u32::from(p[3]);
                    let mix = |c: u8| ((u32::from(c) * a + 255 * (255 - a)) / 255) as u8;
                    [mix(p[0]), mix(p[1]), mix(p[2])]
                })
                .collect(),
        )
    }

    fn encoded(&self, mut img: Image, dpi: Option<(f64, f64)>, format: Format, options: &EncodeOptions) -> Result<Vec<u8>, String> {
        if let Some((x, y)) = dpi.filter(|(x, y)| x.is_finite() && *x > 0.0 && y.is_finite() && *y > 0.0) {
            img.meta.dpi = Some((x as f32, y as f32));
        }
        craft_image_codecs::encode(&img, format, options).map_err(|e| e.to_string())
    }

    /// A PNG in `color` (RGB or grey; alpha is kept) that records `ppi` as its print resolution.
    pub fn to_png_as(&self, color: ImageColor, ppi: Option<f64>) -> Result<Vec<u8>, String> {
        self.to_png_with_dpi(color, ppi.map(|p| (p, p)))
    }

    /// A PNG in `color` (RGB or grey; alpha is kept) that records `(x, y)` ppi as its print
    /// resolution.
    pub fn to_png_with_dpi(&self, color: ImageColor, dpi: Option<(f64, f64)>) -> Result<Vec<u8>, String> {
        let rgba = self.straight_rgba_padded("PNG encode").ok_or("the image is empty or too large")?;
        let (layout, data) = match color {
            ImageColor::Rgb => (ChannelLayout::Rgba, rgba),
            ImageColor::Gray => (ChannelLayout::GrayA, rgba.as_chunks::<4>().0.iter().flat_map(|p| [luma([p[0], p[1], p[2]]), p[3]]).collect()),
            ImageColor::Cmyk => return Err("PNG has no CMYK; use JPEG for CMYK images".into()),
        };
        let img = Image::from_u8(self.width, self.height, layout, data).map_err(|e| e.to_string())?;
        self.encoded(img, dpi, Format::Png, &EncodeOptions::default())
    }

    /// A JPEG of `quality` (1–100) in `color`, laid over white, that records `ppi` as its print
    /// resolution. CMYK carries the working CMYK profile.
    pub fn to_jpeg_as(&self, quality: u8, color: ImageColor, ppi: Option<f64>) -> Result<Vec<u8>, String> {
        self.to_jpeg_with_dpi(quality, color, ppi.map(|p| (p, p)))
    }

    /// A JPEG of `quality` (1–100) in `color`, laid over white, that records `(x, y)` ppi as its
    /// print resolution. CMYK carries the working CMYK profile.
    pub fn to_jpeg_with_dpi(&self, quality: u8, color: ImageColor, dpi: Option<(f64, f64)>) -> Result<Vec<u8>, String> {
        let rgb = self.rgb_on_white("JPEG encode").ok_or("the image is empty or too large")?;
        // The RGB copy is let go as soon as the converted one exists: a page holds at most the
        // rendered pixels, one copy and the encoder's buffers.
        let (layout, data, icc) = match color {
            ImageColor::Rgb => (ChannelLayout::Rgb, rgb, None),
            ImageColor::Gray => {
                let grey = rgb.as_chunks::<3>().0.iter().map(|p| luma(*p)).collect();
                (ChannelLayout::Gray, grey, None)
            }
            ImageColor::Cmyk => {
                let cms = designcraft_color::cms::active();
                let (inks, by_profile) = designcraft_images::colour::srgb_to_cmyk8(&rgb, &cms).ok_or("the CMYK image could not be allocated")?;
                // A profile the conversion did not use does not describe these inks.
                let icc = if by_profile { cms.cmyk_icc_profile().map(|p| p.to_bytes().to_vec()) } else { None };
                (ChannelLayout::Cmyk, inks, icc)
            }
        };
        let mut img = Image::from_u8(self.width, self.height, layout, data).map_err(|e| e.to_string())?;
        img.icc = icc;
        self.encoded(img, dpi, Format::Jpeg, &EncodeOptions { jpeg_quality: quality.clamp(1, 100), ..Default::default() })
    }
}
