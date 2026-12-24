//! Proof Colors is one pass over the finished image, whatever colour work came before it.

use std::sync::Arc;

use designcraft_color::BlendMode;
use designcraft_color::cms::{ADOBE_RGB, ProofSetup, ProofTarget};
use designcraft_compose::Cache;
use designcraft_doc::build::NewDocument;
use designcraft_doc::{
    Asset, AssetData, AssetId, BlendSpace, Content, Document, Fill, Graphic, ImageColor, ImageProfile, Item, ItemId, Shape, SpreadRef,
};
use designcraft_geom::{Affine, Rect, shapes};
use designcraft_render::{RenderOptions, Rendered, Renderer, proof_view};

/// An image read with its own profile, its Graphic level half opaque, multiplied over a green
/// frame in a document that blends in CMYK.
fn document(profile: ImageProfile) -> Document {
    let mut d = Document::new(&NewDocument::default());
    d.settings.blend_space = BlendSpace::Cmyk;
    let mut png = Vec::new();
    image::RgbImage::from_pixel(4, 4, image::Rgb([60, 200, 90])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let aid = AssetId(d.alloc());
    d.assets.insert(
        aid,
        Arc::new(Asset {
            id: aid,
            name: "a.png".into(),
            mime: "image/png".into(),
            data: AssetData::embedded(png),
            pixels: Some((4, 4)),
            ..Default::default()
        }),
    );
    let mut graphic = Graphic {
        source_asset: None,
        transparency: Default::default(),
        layer_options: None,
        asset: aid,
        size: (100.0, 100.0),
        xf: Affine::translate((50.0, 50.0)),
        clip: None,
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
        color: Some(ImageColor { profile, intent: None }),
    };
    graphic.transparency.opacity = 0.5;
    graphic.transparency.blend = BlendMode::Multiply;
    let id = ItemId(d.alloc());
    let mut it = Item::new(id, d.default_layer(), Shape::Rectangle, shapes::rectangle(Rect::new(50.0, 50.0, 250.0, 150.0)));
    it.fill = Fill::swatch("C=75 M=5 Y=100 K=0");
    it.content = Content::Graphic(graphic);
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    d
}

#[test]
fn proof_colors_proof_image_profiles_levels_and_ink_passes_once() {
    let setup = ProofSetup { target: ProofTarget::Protanopia, ..Default::default() };
    let mut over_image = Vec::new();
    for profile in [ImageProfile::DocumentDefault, ImageProfile::Named(ADOBE_RGB.into())] {
        let d = document(profile);
        for blend_space_view in [false, true] {
            let cache = Cache::new();
            let mut r = Renderer::new();
            let mut render = |proof: Option<ProofSetup>| -> Rendered {
                r.render_page(&d, &cache, 0, 1.0, false, &RenderOptions { blend_space_view, proof, ..Default::default() }).unwrap()
            };
            let plain = render(None);
            let mut want = plain.clone();
            proof_view(&mut want, &setup);
            assert!(want.pixels != plain.pixels, "the proof changes this page");
            // Twice: the second render may start from the kept ink passes.
            for turn in 0..2 {
                assert!(render(Some(setup.clone())).pixels == want.pixels, "blend space view {blend_space_view}, render {turn}");
            }
            assert!(render(None).pixels == plain.pixels, "the proof leaves nothing behind");
            over_image.push(want.pixel(100, 100));
        }
    }
    assert_ne!(over_image[0], over_image[2], "the image's own profile still shows through the proof");
}
