//! Export PDF › Output: colour conversion to a CMYK destination, through craft-cms transforms
//! (sRGB → destination, and working CMYK → destination when CMYK is converted).
//! Raster conversion uses the CMS tables, with exact profile evaluation on the neutral axes.

use std::sync::Arc;

use craft_cms::{Profile, Transform, TransformOptions};
use designcraft_color::Color;
use designcraft_color::cms::{Cms, ColorSettings, Intent};
use designcraft_images::CmykRaster;

use crate::{ColorConversion, OutputSettings, PdfError};

/// Converts an export's colours into the destination CMYK space.
pub(crate) struct CmykConverter {
    /// The document's working spaces: where its colours are defined.
    source: Arc<Cms>,
    /// The working spaces with the destination as CMYK.
    dest: Cms,
    /// Display sRGB → destination CMYK, for solid colours.
    rgb: Arc<Transform>,
    /// Working CMYK → destination CMYK, for solid colours; `None` when CMYK keeps its numbers:
    /// Preserve Numbers, or a destination that is the working CMYK's profile (compared by its ICC
    /// bytes).
    cmyk: Option<Arc<Transform>>,
    /// [`Self::rgb`] and [`Self::cmyk`] with the image intent, for rasters.
    image_rgb: Arc<Transform>,
    image_cmyk: Option<Arc<Transform>>,
    /// Convert to Destination: CMYK rasters with a profile of their own convert from it into
    /// `dest_profile` with `image_opts`.
    to_destination: bool,
    dest_profile: Arc<Profile>,
    /// The image intent (the document's Default Image Intent, else the settings' intent) and
    /// black point compensation.
    image_opts: TransformOptions,
}

/// The ICC profile of `cms`'s CMYK space. Device CMYK has none and is described by the Generic
/// CMYK one, as in the PDF/X output intent.
fn cmyk_profile(cms: &Cms) -> Result<Arc<Profile>, PdfError> {
    match cms.cmyk_icc_profile() {
        Some(p) => Ok(p),
        None => designcraft_color::cms::icc_out::generic_cmyk_profile()
            .map(|p| Arc::new(p.clone()))
            .map_err(|e| PdfError::Write(format!("Output: the Generic CMYK profile is unavailable: {e}"))),
    }
}

impl CmykConverter {
    /// The converter for `output` from the working spaces `source`, `None` without a conversion.
    /// Solid colours convert with the colour settings' rendering intent, rasters with their image
    /// intent; both with the settings' black point compensation.
    /// An unknown destination is an error, not a silent fallback: the PDF would carry other inks
    /// than asked for.
    pub(crate) fn with_source(output: &OutputSettings, source: Arc<Cms>) -> Result<Option<Arc<Self>>, PdfError> {
        if output.conversion == ColorConversion::None {
            return Ok(None);
        }
        let settings: ColorSettings = source.settings().clone();
        let name = match output.destination.trim() {
            "" | crate::DOCUMENT_CMYK => settings.cmyk.clone(),
            d => d.to_string(),
        };
        let dest = Cms::new(&ColorSettings { cmyk: name.clone(), ..settings.clone() })
            .map_err(|e| PdfError::Write(format!("Output: the destination `{name}` can't be used: {e}")))?;
        let opts = TransformOptions { intent: settings.intent.into(), bpc: settings.bpc, precise_float: false };
        let image_opts = TransformOptions { intent: settings.image_intent().into(), ..opts };
        let build = |src: &Profile, dst: &Profile, opts: TransformOptions| {
            craft_cms::cached(src, dst, opts).map_err(|e| PdfError::Write(format!("Output: no conversion into `{name}`: {e}")))
        };
        let dest_profile = cmyk_profile(&dest)?;
        let rgb = build(craft_cms::builtin::srgb(), &dest_profile, opts)?;
        let image_rgb = build(craft_cms::builtin::srgb(), &dest_profile, image_opts)?;
        // By the profile itself, not its name: a name the built-in profile stands in for is that
        // profile, and converting it into itself would still move K-only values.
        let (cmyk, image_cmyk) = match output.conversion {
            ColorConversion::Destination => {
                let working = cmyk_profile(&source)?;
                if working.same_bytes(&dest_profile) {
                    (None, None)
                } else {
                    (Some(build(&working, &dest_profile, opts)?), Some(build(&working, &dest_profile, image_opts)?))
                }
            }
            _ => (None, None),
        };
        let to_destination = output.conversion == ColorConversion::Destination;
        Ok(Some(Arc::new(Self { source, dest, rgb, cmyk, image_rgb, image_cmyk, to_destination, dest_profile, image_opts })))
    }

    /// The destination's colour management: its CMYK is the output intent and blending space.
    pub(crate) fn destination(&self) -> &Cms {
        &self.dest
    }

    /// A vector colour as the destination prints it: RGB through the profiles; CMYK converted
    /// or kept (see [`Self::cmyk_transform`]); grey keeps its value.
    pub(crate) fn color(&self, c: &Color) -> Color {
        let inks = match (*c, &self.cmyk) {
            (Color::Rgb { .. }, _) => convert_one(&self.rgb, &self.source.display_rgb(c)),
            (Color::Cmyk { c, m, y, k }, Some(t)) => convert_one(t, &[c, m, y, k].map(|v| v.clamp(0.0, 1.0))),
            _ => return *c,
        };
        match inks {
            Some([c, m, y, k]) => Color::cmyk(c, m, y, k),
            None => *c,
        }
    }

    /// A straight-alpha sRGB raster as destination inks with the same alpha (`None` when opaque),
    /// with the image intent. `None` when the transform refuses the buffer.
    pub(crate) fn rgb_raster(&self, rgba: &image::RgbaImage) -> Option<CmykRaster> {
        raster_through(&self.image_rgb, rgba)
    }

    /// [`Self::rgb_raster`] with a placed image's own rendering intent (`None`: the image intent).
    pub(crate) fn rgb_raster_as(&self, rgba: &image::RgbaImage, intent: Option<Intent>) -> Option<CmykRaster> {
        let Some(intent) = intent else { return self.rgb_raster(rgba) };
        let t =
            craft_cms::cached(craft_cms::builtin::srgb(), &self.dest_profile, TransformOptions { intent: intent.into(), ..self.image_opts }).ok()?;
        raster_through(&t, rgba)
    }

    /// [`Self::cmyk_transform`] with a placed image's own rendering intent (`None`: the image
    /// intent).
    pub(crate) fn cmyk_transform_as(&self, icc: Option<&[u8]>, intent: Option<Intent>) -> Option<Arc<Transform>> {
        let Some(intent) = intent else { return self.cmyk_transform(icc) };
        if !self.to_destination {
            return None;
        }
        let own = icc.and_then(|b| Profile::parse(b).ok()).filter(|p| p.channels() == 4);
        let src = match own {
            Some(p) => Arc::new(p),
            None => cmyk_profile(&self.source).ok()?,
        };
        if src.same_bytes(&self.dest_profile) {
            return None;
        }
        craft_cms::cached(&src, &self.dest_profile, TransformOptions { intent: intent.into(), ..self.image_opts }).ok()
    }
}

/// A straight-alpha sRGB raster through `t` into inks with the same alpha (`None` when opaque).
fn raster_through(t: &Transform, rgba: &image::RgbaImage) -> Option<CmykRaster> {
    let (width, height) = rgba.dimensions();
    let mut cmyk = vec![0u8; rgba.as_raw().len()];
    convert_raster(t, rgba.as_raw(), &mut cmyk)?;
    // An alpha channel only when a pixel is less than opaque.
    let alpha = rgba.pixels().any(|px| px[3] < 255).then(|| rgba.pixels().map(|px| px[3]).collect());
    Some(CmykRaster { width, height, cmyk, alpha })
}

impl CmykConverter {
    /// The transform that takes CMYK inks described by `icc` (a raster's own CMYK profile;
    /// `None` for working CMYK) into the destination, with the image intent. `None` when the inks keep their numbers:
    /// Preserve Numbers, or a profile that is the destination's. A profile that can't be read as
    /// CMYK or converted from counts as working CMYK. Transforms come from craft-cms's shared
    /// cache, so rasters with the same profile don't rebuild its table.
    pub(crate) fn cmyk_transform(&self, icc: Option<&[u8]>) -> Option<Arc<Transform>> {
        if !self.to_destination {
            return None;
        }
        let own = icc.and_then(|b| Profile::parse(b).ok()).filter(|p| p.channels() == 4);
        match own {
            Some(p) if p.same_bytes(&self.dest_profile) => None,
            Some(p) => craft_cms::cached(&p, &self.dest_profile, self.image_opts).ok().or_else(|| self.image_cmyk.clone()),
            None => self.image_cmyk.clone(),
        }
    }
}

/// A CMYK raster's inks through `t`; `None` when the transform refuses the buffer.
pub(crate) fn convert_inks(t: &Transform, mut r: CmykRaster) -> Option<CmykRaster> {
    let mut out = vec![0u8; r.cmyk.len()];
    convert_raster(t, &r.cmyk, &mut out)?;
    r.cmyk = out;
    Some(r)
}

/// Interpolating across the RGB grey axis or the CMYK K-only axis can change black generation
/// abruptly. Evaluate each encountered axis value through the profile once per raster, retaining
/// the shared bulk conversion for other pixels. RGB input is RGBA here, so alpha is ignored.
fn convert_raster(t: &Transform, src: &[u8], dst: &mut [u8]) -> Option<()> {
    t.convert_u8(src, 4, dst, 4, false).ok()?;
    let rgb = t.inputs() == 3;
    let mut exact_axis = [None; 256];
    for (input, output) in src.as_chunks::<4>().0.iter().zip(dst.as_chunks_mut::<4>().0) {
        let [r, g, b, k] = *input;
        let value = match rgb {
            true if r == g && g == b => r,
            false if r == 0 && g == 0 && b == 0 => k,
            _ => continue,
        };
        let entry = &mut exact_axis[usize::from(value)];
        if entry.is_none() {
            let normalized = input.map(|v| f32::from(v) / 255.0);
            let inks = convert_one(t, &normalized[..t.inputs()])?;
            *entry = Some(inks.map(|ink| (ink * 255.0).round() as u8));
        }
        *output = (*entry)?;
    }
    Some(())
}

/// One colour through `t` into CMYK; `None` when it can't convert.
fn convert_one(t: &Transform, src: &[f32]) -> Option<[f32; 4]> {
    let mut out = [0.0f32; 4];
    t.eval(src, &mut out).ok()?;
    Some(out.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }))
}

/// How this export writes colours: CMYK → RGB (PDF/A without a CMYK output profile, and Output
/// into sRGB, whose RGB converts or keeps its numbers), into the destination CMYK (Output), or
/// each in its own space.
#[derive(Clone, Copy)]
pub(crate) struct ColorOut<'a> {
    pub rgb_only: bool,
    /// Output into sRGB: no plates, so [Registration] is a process colour.
    pub srgb: bool,
    /// Convert to Destination into sRGB from another RGB working space: RGB colours convert too.
    /// Off, RGB keeps its numbers.
    pub to_srgb: bool,
    pub to_cmyk: Option<&'a CmykConverter>,
    /// The document's colour context: CMYK goes to RGB through its CMYK profile.
    pub cms: &'a Cms,
}

impl ColorOut<'_> {
    /// The colour as this export writes it (before PDF/A's CMYK → RGB).
    pub(crate) fn resolve(&self, c: &Color) -> Color {
        match self.to_cmyk {
            Some(conv) if !self.rgb_only => conv.color(c),
            _ if self.to_srgb && matches!(c, Color::Rgb { .. }) => {
                let [r, g, b] = self.cms.display_rgb(c);
                Color::rgb(r, g, b)
            }
            _ => *c,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(conversion: ColorConversion, destination: &str) -> OutputSettings {
        OutputSettings { conversion, destination: destination.into(), ..Default::default() }
    }

    fn converter(conversion: ColorConversion, destination: &str) -> Arc<CmykConverter> {
        CmykConverter::with_source(&output(conversion, destination), Arc::new(Cms::default())).unwrap().unwrap()
    }

    fn inks(c: Color) -> [f32; 4] {
        let Color::Cmyk { c, m, y, k } = c else { panic!("not CMYK: {c:?}") };
        [c, m, y, k]
    }

    #[test]
    fn rgb_becomes_cmyk_and_cmyk_keeps_its_numbers_in_its_own_space() {
        let conv = converter(ColorConversion::Destination, "");
        assert!(conv.cmyk_transform(None).is_none(), "the destination is the working CMYK");
        // Red prints as magenta and yellow, well above cyan and black.
        let [c, m, y, k] = inks(conv.color(&Color::rgb(1.0, 0.0, 0.0)));
        assert!(m > c + 0.4 && y > c + 0.4 && m > k + 0.4 && y > k + 0.4, "{:?}", [c, m, y, k]);
        // CMYK and grey keep their numbers in their own space.
        assert_eq!(conv.color(&Color::cmyk(0.1, 0.2, 0.3, 0.4)), Color::cmyk(0.1, 0.2, 0.3, 0.4));
        assert_eq!(conv.color(&Color::Gray { k: 0.5 }), Color::Gray { k: 0.5 });
        // A raster: white is paper, black a rich black darker in K than in any other ink, and a
        // pixel matches the vector colour; opaque pixels give no alpha, a transparent one keeps it.
        let img = image::RgbaImage::from_fn(3, 1, |x, _| {
            image::Rgba(match x {
                0 => [255, 255, 255, 255],
                1 => [0, 0, 0, 128],
                _ => [51, 153, 102, 255],
            })
        });
        let r = conv.rgb_raster(&img).unwrap();
        assert_eq!((r.width, r.height, r.cmyk.get(..4)), (3, 1, Some(&[0, 0, 0, 0][..])));
        let black = &r.cmyk[4..8];
        assert!(black[3] > 200 && black[..3].iter().all(|v| *v > 0 && *v < black[3]), "{black:?}");
        let exact = inks(conv.color(&Color::rgb(0.2, 0.6, 0.4)));
        for (t, e) in r.cmyk[8..12].iter().zip(exact) {
            assert!((f32::from(*t) - e * 255.0).abs() <= 3.0, "{:?} vs {exact:?}", &r.cmyk[8..12]);
        }
        assert_eq!(r.alpha, Some(vec![255, 128, 255]));
    }

    /// Convert to Destination converts working-space CMYK into another destination; Preserve
    /// Numbers keeps it.
    #[test]
    fn destination_conversion_and_preserve_numbers_differ_for_cmyk() {
        let other = designcraft_color::cms::GENERIC_CMYK;
        let convert = converter(ColorConversion::Destination, other);
        let keep = converter(ColorConversion::PreserveNumbers, other);
        assert!(convert.cmyk_transform(None).is_some() && keep.cmyk_transform(None).is_none());
        let ink = Color::cmyk(0.6, 0.3, 0.1, 0.05);
        assert_eq!(keep.color(&ink), ink);
        let moved = convert.color(&ink);
        assert_ne!(moved, ink, "FOGRA39 → generic CMYK moves the numbers");
        // Paper stays paper, and a raster follows the vector colour.
        let raster = |cmyk: Vec<u8>| CmykRaster { width: 1, height: 1, cmyk, alpha: None };
        let t = convert.cmyk_transform(None).unwrap();
        assert_eq!(convert_inks(&t, raster(vec![0, 0, 0, 0])).unwrap().cmyk, [0, 0, 0, 0]);
        let px = convert_inks(&t, raster(vec![153, 77, 26, 13])).unwrap().cmyk;
        for (t, e) in px.iter().zip(inks(moved)) {
            assert!((f32::from(*t) - e * 255.0).abs() <= 3.0, "{px:?} vs {moved:?}");
        }
        assert!(keep.cmyk_transform(None).is_none());
    }

    #[test]
    fn neutral_ramps_follow_the_destination_profile_at_every_byte_value() {
        let conv = converter(ColorConversion::Destination, designcraft_color::cms::GENERIC_CMYK);
        let working = converter(ColorConversion::Destination, "");
        let rgb = image::RgbaImage::from_fn(256, 2, |x, y| image::Rgba([x as u8, x as u8, x as u8, (y * 255) as u8]));
        let cmyk: Vec<u8> = (0..=255).flat_map(|k| [0, 0, 0, k]).collect();
        let transform = conv.cmyk_transform(None).unwrap();
        let k_ramp = convert_inks(&transform, CmykRaster { width: 256, height: 1, cmyk, alpha: None }).unwrap();
        for converter in [&working, &conv] {
            let out = converter.rgb_raster(&rgb).unwrap();
            let (transparent, opaque) = out.cmyk.split_at(256 * 4);
            assert_eq!(transparent, opaque);
            assert_eq!(out.alpha.unwrap(), [vec![0; 256], vec![255; 256]].concat());
            assert_ramp_matches_profile(&converter.image_rgb, transparent, |v| [v, v, v, 0.0]);
        }
        assert_ramp_matches_profile(&transform, &k_ramp.cmyk, |v| [0.0, 0.0, 0.0, v]);
    }

    fn assert_ramp_matches_profile(t: &Transform, samples: &[u8], input: impl Fn(f32) -> [f32; 4]) {
        for (i, pixel) in samples.as_chunks::<4>().0.iter().enumerate() {
            let input = input(i as f32 / 255.0);
            let mut expected = [0.0; 4];
            t.eval(&input[..t.inputs()], &mut expected).unwrap();
            for (sample, expected) in pixel.iter().zip(expected) {
                assert!((f32::from(*sample) - expected.clamp(0.0, 1.0) * 255.0).abs() <= 0.51, "input {i}: {pixel:?}");
            }
        }
    }

    /// A working CMYK named after a profile the built-in one stands in for is that profile: the
    /// built-in as destination keeps CMYK numbers instead of converting them into themselves.
    #[test]
    fn a_stand_in_name_is_the_same_destination() {
        let settings = ColorSettings { cmyk: "ISO Coated v2 (ECI)".into(), ..Cms::default().settings().clone() };
        let source = Arc::new(Cms::new(&settings).unwrap());
        let output = output(ColorConversion::Destination, designcraft_color::cms::COATED_FOGRA39);
        let conv = CmykConverter::with_source(&output, source).unwrap().unwrap();
        assert!(conv.cmyk_transform(None).is_none());
        assert_eq!(conv.color(&Color::cmyk(0.0, 0.0, 0.0, 1.0)), Color::cmyk(0.0, 0.0, 0.0, 1.0));
    }

    #[test]
    fn no_conversion_no_converter_and_unknown_destinations_are_errors() {
        let source = Arc::new(Cms::default());
        assert!(CmykConverter::with_source(&OutputSettings::default(), source.clone()).unwrap().is_none());
        let unknown = output(ColorConversion::Destination, "No Such Profile");
        assert!(CmykConverter::with_source(&unknown, source.clone()).is_err());
        // "Document CMYK" is the working CMYK.
        let document = output(ColorConversion::Destination, crate::DOCUMENT_CMYK);
        assert!(CmykConverter::with_source(&document, source).unwrap().unwrap().cmyk_transform(None).is_none());
    }
}
