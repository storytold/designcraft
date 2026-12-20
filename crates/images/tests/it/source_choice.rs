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
