//! Image Color Settings in PDF export: a named source profile and an image's own intent.
use std::sync::Arc;

use craft_pdf::syntax::Pdf;
use craft_pdf::syntax::object::{Array, Name, Object};
use designcraft_color::cms::{self, Intent};
use designcraft_compose::Cache;
use designcraft_doc::{Asset, AssetId, Content, Document, Graphic, ImageColor, ImageProfile, Item, ItemId, Shape, SpreadRef};
use designcraft_geom::{Affine, Rect, shapes};
use designcraft_pdf::{
    ColorConversion, CompressionSettings, ImageCodec, ImageCompression, OutputSettings, PdfOptions, export_pdf, export_pdf_with_report,
};

fn untagged_png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 60, 30, 255]));
    let mut bytes = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
    bytes
}

fn rgb_jpeg() -> Vec<u8> {
    let mut jpeg = Vec::new();
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(2, 2, image::Rgb([200, 60, 30])))
        .write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
        .unwrap();
    jpeg
}

fn named(profile: &str) -> ImageColor {
    ImageColor { profile: ImageProfile::Named(profile.into()), intent: None }
}

fn doc_with_image(color: ImageColor) -> Document {
    doc_with(untagged_png(), "photo.png", "image/png", Some(color))
}

/// A document with one placed image of `data`, with Image Color Settings `color`.
fn doc_with(data: Vec<u8>, name: &str, mime: &str, color: Option<ImageColor>) -> Document {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let aid = AssetId(d.alloc());
    d.assets.insert(
        aid,
        Arc::new(Asset {
            id: aid,
            name: name.into(),
            mime: mime.into(),
            data: designcraft_doc::AssetData::embedded(data),
            pixels: Some((2, 2)),
            ..Default::default()
        }),
    );
    place(&mut d, aid, 36.0, color);
    d
}

/// Places asset `aid` 100 pt wide at `x`, with Image Color Settings `color`.
fn place(d: &mut Document, aid: AssetId, x: f64, color: Option<ImageColor>) {
    let id = ItemId(d.alloc());
    let mut item = Item::new(id, d.default_layer(), Shape::Rectangle, shapes::rectangle(Rect::new(x, 36.0, x + 100.0, 136.0)));
    item.content = Content::Graphic(Graphic {
        layer_options: None,
        asset: aid,
        size: (100.0, 100.0),
        xf: Affine::translate((x, 36.0)),
        clip: None,
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        transparency: Default::default(),
        color,
    });
    d.insert_item(SpreadRef::Doc(0), item, None).unwrap();
}

/// The `/Filter` of each image XObject ("none" without one).
fn image_filters(bytes: &[u8]) -> Vec<String> {
    let pdf = Pdf::new(bytes.to_vec()).expect("parse");
    pdf.objects()
        .into_iter()
        .filter_map(|o| o.into_stream())
        .filter(|s| s.dict().get::<Name>("Subtype").is_some_and(|n| n.as_str() == "Image"))
        .map(|s| s.dict().get::<Name>("Filter").map_or("none".into(), |n| n.as_str().to_string()))
        .collect()
}

/// The decoded samples of each image XObject.
fn image_samples(bytes: &[u8]) -> Vec<Vec<u8>> {
    let pdf = Pdf::new(bytes.to_vec()).expect("parse");
    pdf.objects()
        .into_iter()
        .filter_map(|o| o.into_stream())
        .filter(|s| s.dict().get::<Name>("Subtype").is_some_and(|n| n.as_str() == "Image"))
        .map(|s| s.decoded().expect("decode").into_owned())
        .collect()
}

/// The ICC profiles of the image XObjects' `/ICCBased` colour spaces.
fn image_profiles(bytes: &[u8]) -> Vec<Vec<u8>> {
    let pdf = Pdf::new(bytes.to_vec()).expect("parse");
    pdf.objects()
        .into_iter()
        .filter_map(|o| o.into_stream())
        .filter(|s| s.dict().get::<Name>("Subtype").is_some_and(|n| n.as_str() == "Image"))
        .filter_map(|s| {
            let cs = s.dict().get::<Array<'_>>("ColorSpace")?;
            let mut items = cs.iter::<Object<'_>>();
            (items.next()?.into_name()?.as_ref() == b"ICCBased").then_some(())?;
            Some(items.next()?.into_stream()?.decoded().ok()?.into_owned())
        })
        .collect()
}

#[test]
fn a_named_profile_is_written_as_the_images_icc_based_space() {
    let d = doc_with_image(ImageColor { profile: ImageProfile::Named(cms::ADOBE_RGB.into()), intent: None });
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { compress: false, ..Default::default() }).unwrap();
    let named = cms::profile_icc(cms::ADOBE_RGB).unwrap();
    let written = image_profiles(&bytes);
    assert_eq!(written.len(), 1, "one ICC-based image");
    let p = craft_cms::Profile::parse(&written[0]).unwrap();
    assert_eq!(p.color_space, craft_cms::ColorSpace::Rgb);
    assert!(p.same_colors(&named), "the named profile, not another");
}

#[test]
fn an_images_own_intent_is_warned_about_only_when_written_unconverted() {
    let d = doc_with_image(ImageColor { profile: ImageProfile::DocumentDefault, intent: Some(Intent::Perceptual) });
    let warned = |output: OutputSettings| {
        let r = export_pdf_with_report(&d, &Cache::new(), &PdfOptions { output, ..Default::default() }).unwrap();
        r.warnings.iter().any(|w| w.contains("own rendering intent"))
    };
    assert!(warned(OutputSettings::default()));
    assert!(!warned(OutputSettings { conversion: ColorConversion::Destination, ..Default::default() }));
}

#[test]
fn pdfx4_writes_the_profile_values_for_dark_rgb_neutrals() {
    let image = image::RgbImage::from_fn(256, 1, |x, _| image::Rgb([x as u8; 3]));
    let mut png = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let d = doc_with(png, "neutral-ramp.png", "image/png", None);
    let destination = cms::GENERIC_CMYK;
    let bytes = export_pdf(
        &d,
        &Cache::new(),
        &PdfOptions {
            standard: designcraft_pdf::Standard::PdfX4,
            compress: false,
            output: OutputSettings { conversion: ColorConversion::PreserveNumbers, destination: destination.into(), ..Default::default() },
            ..Default::default()
        },
    )
    .unwrap();
    let samples = image_samples(&bytes);
    let [inks] = samples.as_slice() else { panic!("expected a single image XObject") };
    assert_eq!(inks.len(), 256 * 4);
    let settings = cms::Cms::default();
    let settings = settings.settings();
    let profile = cms::profile_icc(destination).unwrap();
    let transform = craft_cms::Transform::new(craft_cms::builtin::srgb(), &profile, settings.image_intent().into(), settings.bpc).unwrap();
    for (input, pixel) in inks.as_chunks::<4>().0.iter().enumerate() {
        let mut reference = [0.0; 4];
        transform.eval(&[input as f32 / 255.0; 3], &mut reference).unwrap();
        for (&ink, expected) in pixel.iter().zip(reference) {
            assert!((f32::from(ink) - 255.0 * expected.clamp(0.0, 1.0)).abs() <= 0.51, "grey {input}: {pixel:?}");
        }
    }
}

/// Document Default on a grey image drops its embedded grey profile, as the screen does.
#[test]
fn pdfx4_preserves_or_converts_a_transparent_k_only_tiff_by_policy() {
    let inks: Vec<u8> = (0..=255).flat_map(|k| [0, 0, 0, k]).collect();
    let alpha: Vec<u8> = (0..=255).rev().collect();
    let samples: Vec<u8> = inks.as_chunks::<4>().0.iter().zip(&alpha).flat_map(|(&[c, m, y, k], &a)| [c, m, y, k, a]).collect();
    let mut tiff = Vec::new();
    let mut writer = tiff::encoder::TiffEncoder::new(std::io::Cursor::new(&mut tiff)).unwrap();
    let mut image = writer.new_image::<tiff::encoder::colortype::CMYKA8>(256, 1).unwrap();
    image.encoder().write_tag(tiff::tags::Tag::ExtraSamples, &[2u16][..]).unwrap();
    image.write_data(&samples).unwrap();
    let d = doc_with(tiff, "black-ramp.tif", "image/tiff", None);
    let destination = cms::GENERIC_CMYK;
    let export = |conversion| {
        let report = export_pdf_with_report(
            &d,
            &Cache::new(),
            &PdfOptions {
                standard: designcraft_pdf::Standard::PdfX4,
                compress: false,
                output: OutputSettings { conversion, destination: destination.into(), ..Default::default() },
                ..Default::default()
            },
        )
        .unwrap();
        let mut images = image_samples(&report.bytes);
        images.sort_by_key(Vec::len);
        assert_eq!(images.len(), 2, "{:?}", report.warnings);
        assert_eq!(images[0], alpha, "the image's soft mask keeps its samples");
        images.pop().unwrap()
    };
    assert_eq!(export(ColorConversion::PreserveNumbers), inks);
    let converted = export(ColorConversion::Destination);
    assert_ne!(converted, inks);
    assert_eq!(converted.len(), inks.len());

    let cms = cms::Cms::default();
    let settings = cms.settings();
    let source = cms.cmyk_icc_profile().unwrap();
    let destination = cms::profile_icc(destination).unwrap();
    let transform = craft_cms::Transform::new(&source, &destination, settings.image_intent().into(), settings.bpc).unwrap();
    for (input, pixel) in converted.as_chunks::<4>().0.iter().enumerate() {
        let mut reference = [0.0; 4];
        transform.eval(&[0.0, 0.0, 0.0, input as f32 / 255.0], &mut reference).unwrap();
        for (&ink, expected) in pixel.iter().zip(reference) {
            assert!((f32::from(ink) - 255.0 * expected.clamp(0.0, 1.0)).abs() <= 0.51, "K {input}: {pixel:?}");
        }
    }
}

#[test]
fn document_default_writes_a_grey_image_without_its_embedded_profile() {
    use image::ImageEncoder;
    let mut png = Vec::new();
    let mut enc = image::codecs::png::PngEncoder::new(&mut png);
    enc.set_icc_profile(craft_cms::builtin::linear_gray().to_bytes().to_vec()).unwrap();
    enc.write_image(&[40, 90, 140, 200], 2, 2, image::ExtendedColorType::L8).unwrap();
    let d = doc_with(png, "grey.png", "image/png", Some(ImageColor { profile: ImageProfile::DocumentDefault, intent: None }));
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { compress: false, ..Default::default() }).unwrap();
    assert_eq!(image_filters(&bytes).len(), 1, "one image");
    assert!(image_profiles(&bytes).is_empty());
}

/// An untagged RGB JPEG in a document whose RGB space isn't sRGB still passes through as JPEG,
/// tagged with the document RGB profile.
#[test]
fn an_untagged_jpeg_passes_through_tagged_with_the_document_rgb_profile() {
    let mut d = doc_with(rgb_jpeg(), "photo.jpg", "image/jpeg", None);
    d.color_profiles.rgb = Some(cms::DocProfile { name: cms::ADOBE_RGB.into(), asset: None });
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { compress: false, ..Default::default() }).unwrap();
    assert_eq!(image_filters(&bytes), ["DCTDecode"]);
    let written = image_profiles(&bytes);
    assert_eq!(written.len(), 1);
    assert!(craft_cms::Profile::parse(&written[0]).unwrap().same_colors(&cms::profile_icc(cms::ADOBE_RGB).unwrap()));
}

/// PDF/A takes RGB only: a CMYK image with its own CMYK profile goes in as RGB pixels, never as
/// an RGB image carrying the CMYK profile.
#[test]
fn pdf_a_writes_a_cmyk_image_with_its_own_profile_as_rgb() {
    let tiff = crate::image_fixtures::cmyk_tiff(None, false);
    let d = doc_with(tiff, "inks.tif", "image/tiff", Some(ImageColor { profile: ImageProfile::Named(cms::GENERIC_CMYK.into()), intent: None }));
    let opts = PdfOptions { compress: false, standard: designcraft_pdf::Standard::PdfA2b, ..Default::default() };
    let bytes = export_pdf(&d, &Cache::new(), &opts).unwrap();
    let written = image_profiles(&bytes);
    assert_eq!(written.len(), 1, "one ICC-based image");
    assert_eq!(craft_cms::Profile::parse(&written[0]).unwrap().color_space, craft_cms::ColorSpace::Rgb);
}

/// PDF/X-4 converts an image whose profile PDF 1.6 can't carry into sRGB with the image's own
/// intent: it isn't counted among images written unconverted.
#[test]
fn pdf_x_conversion_of_an_images_own_profile_uses_its_intent() {
    let named = cms::profile_icc(cms::ADOBE_RGB).unwrap().to_bytes().to_vec();
    assert!(named[8] == 4 && named[9] >> 4 > 1, "the built-in profile is newer than PDF 1.6 takes");
    let d = doc_with_image(ImageColor { profile: ImageProfile::Named(cms::ADOBE_RGB.into()), intent: Some(Intent::Perceptual) });
    let opts = PdfOptions { compress: false, standard: designcraft_pdf::Standard::PdfX4, ..Default::default() };
    let r = export_pdf_with_report(&d, &Cache::new(), &opts).unwrap();
    assert_eq!(image_filters(&r.bytes).len(), 1, "one image");
    assert!(!r.warnings.iter().any(|w| w.contains("own rendering intent")), "{:?}", r.warnings);
}

/// An image with Image Color Settings is read in the exported document's colour context, not the
/// shown document's: that document's CMYK profile gives a CMYK image its RGB in PDF/A.
#[test]
fn an_image_with_its_own_settings_is_read_in_the_exported_documents_colour_context() {
    let export = |cmyk: Option<&str>| {
        let color = ImageColor { profile: ImageProfile::DocumentDefault, intent: Some(Intent::Perceptual) };
        let mut d = doc_with(crate::image_fixtures::cmyk_tiff(None, false), "inks.tif", "image/tiff", Some(color));
        d.color_profiles.cmyk = cmyk.map(|name| cms::DocProfile { name: name.into(), asset: None });
        let opts = PdfOptions { compress: false, standard: designcraft_pdf::Standard::PdfA2b, ..Default::default() };
        image_samples(&export_pdf(&d, &Cache::new(), &opts).unwrap())
    };
    let (working, device) = (export(None), export(Some(cms::DEVICE_CMYK)));
    assert_eq!((working.len(), device.len()), (1, 1), "one image in each");
    assert_ne!(working, device, "the exported document's CMYK profile reads the inks");
}

/// Compression's JPEG codec applies to images with a profile of their own (a JPEG passes
/// through), and two placements of one file with different profiles stay two images, each with
/// its profile.
#[test]
fn images_with_their_own_profiles_take_the_jpeg_codec_and_stay_apart() {
    let jpeg_codec = ImageCompression { compression: ImageCodec::Jpeg, ..Default::default() };
    let compression = CompressionSettings { color: jpeg_codec.clone(), gray: jpeg_codec, ..Default::default() };
    for (data, name, mime) in [(untagged_png(), "photo.png", "image/png"), (rgb_jpeg(), "photo.jpg", "image/jpeg")] {
        let mut d = doc_with(data, name, mime, Some(named(cms::ADOBE_RGB)));
        let aid = *d.assets.keys().next().unwrap();
        place(&mut d, aid, 160.0, Some(named(cms::DISPLAY_P3)));
        let opts = PdfOptions { compress: false, compression: compression.clone(), ..Default::default() };
        let bytes = export_pdf(&d, &Cache::new(), &opts).unwrap();
        assert_eq!(image_filters(&bytes), ["DCTDecode", "DCTDecode"], "{name}");
        let written = image_profiles(&bytes);
        for profile in [cms::ADOBE_RGB, cms::DISPLAY_P3] {
            let want = cms::profile_icc(profile).unwrap();
            assert!(written.iter().any(|w| craft_cms::Profile::parse(w).unwrap().same_colors(&want)), "{name}: {profile}");
        }
    }
}

/// An RGB image with a profile of its own takes the Compression class of its pixels: neutral
/// pixels keep the grey class's lossless codec while colour ones take the colour class's JPEG,
/// and both keep the RGB profile.
#[test]
fn neutral_pixels_with_their_own_rgb_profile_take_the_grey_compression() {
    let png = |rgb: [u8; 3]| {
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
        let mut bytes = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
        bytes
    };
    let compression = CompressionSettings {
        color: ImageCompression { compression: ImageCodec::Jpeg, ..Default::default() },
        gray: ImageCompression { compression: ImageCodec::Zip, ..Default::default() },
        ..Default::default()
    };
    let export = |data: Vec<u8>| {
        let d = doc_with(data, "photo.png", "image/png", Some(named(cms::ADOBE_RGB)));
        export_pdf(&d, &Cache::new(), &PdfOptions { compress: false, compression: compression.clone(), ..Default::default() }).unwrap()
    };
    let (colour, neutral) = (export(png([200, 60, 30])), export(png([128, 128, 128])));
    assert_eq!(image_filters(&colour), ["DCTDecode"], "colour pixels take the colour class's JPEG");
    let filters = image_filters(&neutral);
    assert_eq!(filters.len(), 1, "one image");
    assert_ne!(filters[0], "DCTDecode", "neutral pixels stay lossless");
    let want = cms::profile_icc(cms::ADOBE_RGB).unwrap();
    for bytes in [&colour, &neutral] {
        let written = image_profiles(bytes);
        assert_eq!(written.len(), 1);
        assert!(craft_cms::Profile::parse(&written[0]).unwrap().same_colors(&want), "the RGB profile stays");
    }
}
