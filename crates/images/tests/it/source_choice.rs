//! Image Color Settings: how the source profile choice reads a placed raster's pixels.
use designcraft_color::cms::{self, Cms, ColorSettings};
use designcraft_images::CmykRaster;
use designcraft_images::colour::{DisplayColour, Pixels, SourceChoice, named_profile, to_display_rgba_as};
use image::{Rgba, RgbaImage};

const PX: [u8; 4] = [200, 60, 30, 255];

fn shown(icc: Option<&[u8]>, choice: &SourceChoice, cms: &Cms) -> [u8; 4] {
    let px = Pixels::Rgb(RgbaImage::from_pixel(1, 1, Rgba(PX)));
    to_display_rgba_as(px, icc, choice, &DisplayColour::of(cms), None).unwrap().get_pixel(0, 0).0
}

/// Untagged RGB read with the document default follows the document RGB space.
#[test]
fn document_default_reads_untagged_rgb_in_the_document_rgb_space() {
    let adobe = Cms::new(&ColorSettings { rgb: cms::ADOBE_RGB.into(), ..ColorSettings::default() }).unwrap();
    let srgb = shown(None, &SourceChoice::Default, &Cms::default());
    assert_eq!(srgb, PX, "sRGB leaves the pixels as decoded");
    assert_ne!(shown(None, &SourceChoice::Default, &adobe), srgb);
}

/// With colour management off, an embedded profile is ignored.
#[test]
fn colour_management_off_ignores_the_embedded_profile() {
    let icc = named_profile(cms::ADOBE_RGB).unwrap().to_bytes().to_vec();
    let on = shown(Some(&icc), &SourceChoice::Embedded, &Cms::default());
    assert_ne!(on, PX, "the embedded profile applies");
    let off = Cms::new(&ColorSettings { enabled: false, ..ColorSettings::default() }).unwrap();
    assert_eq!(shown(Some(&icc), &SourceChoice::Embedded, &off), PX);
}

/// With colour management off, an assigned profile is ignored too, for RGB and CMYK pixels.
#[test]
fn colour_management_off_ignores_an_assigned_profile() {
    // The effective settings with colour management off: sRGB and Device CMYK.
    let off = Cms::new(&ColorSettings { enabled: false, cmyk: cms::DEVICE_CMYK.into(), ..ColorSettings::default() }).unwrap();
    let adobe = SourceChoice::named(cms::ADOBE_RGB).unwrap();
    assert_ne!(shown(None, &adobe, &Cms::default()), PX, "the assigned profile applies");
    assert_eq!(shown(None, &adobe, &off), shown(None, &SourceChoice::Default, &off));

    let ink = |choice: &SourceChoice, cms: &Cms| {
        let raster = CmykRaster { width: 1, height: 1, cmyk: vec![255, 40, 0, 0], alpha: None };
        to_display_rgba_as(Pixels::Cmyk(raster), None, choice, &DisplayColour::of(cms), None).unwrap().get_pixel(0, 0).0
    };
    let press = SourceChoice::named(cms::GENERIC_CMYK).unwrap();
    let device = Cms::new(&ColorSettings { cmyk: cms::DEVICE_CMYK.into(), ..ColorSettings::default() }).unwrap();
    assert_ne!(ink(&press, &device), ink(&SourceChoice::Default, &device), "the assigned profile applies");
    assert_eq!(ink(&press, &off), ink(&SourceChoice::Default, &off));
}

/// A flat 8-bit PSD of `mode` (3 = RGB, 8 = duotone) with `channels` raw 2x2 planes.
fn flat_psd(mode: u16, channels: u16) -> Vec<u8> {
    let (w, h) = (2u32, 2u32);
    let mut b = b"8BPS".to_vec();
    b.extend(1u16.to_be_bytes());
    b.extend([0u8; 6]);
    b.extend(channels.to_be_bytes());
    b.extend(h.to_be_bytes());
    b.extend(w.to_be_bytes());
    b.extend(8u16.to_be_bytes());
    b.extend(mode.to_be_bytes());
    // Colour mode data, image resources, layer and mask info: all empty.
    for _ in 0..3 {
        b.extend(0u32.to_be_bytes());
    }
    b.extend(0u16.to_be_bytes());
    b.extend(vec![128u8; (w * h) as usize * channels as usize]);
    b
}

/// A duotone PSD decodes as grey, so Image Color Settings must not offer it RGB profiles.
#[test]
fn a_duotone_psd_is_a_grey_image() {
    use designcraft_images::colour::{ImageKind, image_kind};
    assert_eq!(image_kind(&flat_psd(8, 1)), Some(ImageKind::Gray));
    assert_eq!(image_kind(&flat_psd(3, 3)), Some(ImageKind::Rgb));
}
