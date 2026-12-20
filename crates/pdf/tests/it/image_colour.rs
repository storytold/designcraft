//! Image Color Settings in PDF export: a named source profile and an image's own intent.
use std::sync::Arc;

use craft_pdf::syntax::Pdf;
use craft_pdf::syntax::object::{Array, Name, Object};
use designcraft_color::cms::{self, Intent};
use designcraft_compose::Cache;
use designcraft_doc::{Asset, AssetId, Content, Document, Graphic, ImageColor, ImageProfile, Item, ItemId, Shape, SpreadRef};
use designcraft_geom::{Affine, Rect, shapes};
use designcraft_pdf::{ColorConversion, OutputSettings, PdfOptions, export_pdf, export_pdf_with_report};

fn untagged_png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 60, 30, 255]));
    let mut bytes = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
    bytes
}

fn doc_with_image(color: ImageColor) -> Document {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let aid = AssetId(d.alloc());
    let data = untagged_png();
    d.assets.insert(
        aid,
        Arc::new(Asset {
            id: aid,
            name: "photo.png".into(),
            mime: "image/png".into(),
            data: designcraft_doc::AssetData::embedded(data),
            pixels: Some((2, 2)),
            ..Default::default()
        }),
    );
    let id = ItemId(d.alloc());
    let mut item = Item::new(id, d.default_layer(), Shape::Rectangle, shapes::rectangle(Rect::new(36.0, 36.0, 136.0, 136.0)));
    item.content = Content::Graphic(Graphic {
        layer_options: None,
        asset: aid,
        size: (100.0, 100.0),
        xf: Affine::translate((36.0, 36.0)),
        clip: None,
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        color: Some(Arc::new(color)),
    });
    d.insert_item(SpreadRef::Doc(0), item, None).unwrap();
    d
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
