//! A swatch applied to a placed greyscale or bitmap image colours it, as in InDesign (#1094):
//! a greyscale pixel is a tint of the swatch as strong as the pixel is dark, and white stays
//! opaque; a bitmap's black takes the swatch and its white lets the frame's fill show through.
//! Colour images, and swatches that no longer exist, leave the image as it is.

use std::sync::Arc;

use designcraft_color::swatch::apply_tint;
use designcraft_compose::Cache;
use designcraft_doc::build::NewDocument;
use designcraft_doc::{Asset, AssetId, Content, Document, Fill, Graphic, Item, ItemId, Shape, SpreadRef, Stroke};
use designcraft_geom::{Affine, Rect, shapes};
use designcraft_render::{RenderOptions, Renderer, color_of};
use image::{ExtendedColorType, ImageEncoder};

const RED: &str = "C=15 M=100 Y=100 K=0";
const CYAN: &str = "C=100 M=0 Y=0 K=0";

fn encode(px: &[u8], w: u32, ct: ExtendedColorType, gif: bool) -> Vec<u8> {
    let mut b = Vec::new();
    let c = std::io::Cursor::new(&mut b);
    if gif {
        image::codecs::gif::GifEncoder::new(c).encode(px, w, 1, ct).unwrap();
    } else {
        image::codecs::png::PngEncoder::new(c).write_image(px, w, 1, ct).unwrap();
    }
    b
}

/// The pixels at the centres of the image's three columns, placed 150 × 50 pt at (100, 100) in a
/// cyan frame, with `fill` applied to the image.
fn shown(file: Vec<u8>, fill: Fill) -> Vec<[u8; 4]> {
    let mut d = Document::new(&NewDocument::default());
    let aid = AssetId(d.alloc());
    d.assets.insert(
        aid,
        Arc::new(Asset {
            page: 0,
            id: aid,
            name: "a".into(),
            mime: "image/png".into(),
            link: None,
            data: designcraft_doc::AssetData::embedded(file),
            pixels: Some((3, 1)),
            ..Default::default()
        }),
    );
    let id = ItemId(d.alloc());
    let mut it = Item::new(id, d.default_layer(), Shape::Rectangle, shapes::rectangle(Rect::new(100.0, 100.0, 250.0, 150.0)));
    it.fill = Fill::swatch(CYAN);
    it.stroke = Stroke::default();
    it.content = Content::Graphic(Graphic {
        transparency: Default::default(),
        source_asset: None,
        layer_options: None,
        asset: aid,
        size: (150.0, 50.0),
        xf: Affine::translate((100.0, 100.0)),
        clip: None,
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill,
        color: None,
    });
    d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
    let mut r = Renderer::new();
    r.threads = 0;
    let img = r.render_page(&d, &Cache::new(), 0, 1.0, false, &RenderOptions::default()).unwrap();
    [125, 175, 225].iter().map(|&x| img.pixel(x, 125)).collect()
}

/// The swatch `name` at `tint` on screen.
fn swatch_rgb(name: &str, tint: f32) -> [u8; 4] {
    let d = Document::new(&NewDocument::default());
    let [r, g, b, a] = color_of(&apply_tint(d.resolve_color(name, 1.0).unwrap(), tint), 1.0).to_rgba8().to_u8_array();
    [r, g, b, a]
}

fn near(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 4)
}

#[test]
fn a_greyscale_image_is_a_tint_of_the_swatch_on_opaque_white() {
    let grey = encode(&[0, 128, 255], 3, ExtendedColorType::L8, false);
    let got = shown(grey.clone(), Fill::swatch(RED));
    assert!(near(got[0], swatch_rgb(RED, 1.0)), "black is the swatch: {got:?}");
    assert!(near(got[1], swatch_rgb(RED, 127.0 / 255.0)), "mid grey is half the swatch: {got:?}");
    // White is 0% of the swatch, opaque: the cyan frame does not show through.
    assert!(near(got[2], swatch_rgb(RED, 0.0)), "white stays white: {got:?}");
    assert!(got[2][0] > 240, "{got:?}");

    // The swatch's tint scales every pixel's.
    let half = shown(grey, Fill { tint: 0.5, ..Fill::swatch(RED) });
    assert!(near(half[0], swatch_rgb(RED, 0.5)), "{half:?}");
}

#[test]
fn a_bitmap_image_shows_the_frame_through_its_white() {
    let bw = [[0u8, 0, 0, 255], [255, 255, 255, 255], [0, 0, 0, 255]].concat();
    let got = shown(encode(&bw, 3, ExtendedColorType::Rgba8, true), Fill::swatch(RED));
    assert!(near(got[0], swatch_rgb(RED, 1.0)) && near(got[2], got[0]), "{got:?}");
    assert!(near(got[1], swatch_rgb(CYAN, 1.0)), "the frame's cyan through the white: {got:?}");
}

#[test]
fn colour_images_and_missing_swatches_are_left_alone() {
    let rgb = encode(&[0, 0, 0, 200, 40, 40, 255, 255, 255], 3, ExtendedColorType::Rgb8, false);
    assert_eq!(shown(rgb.clone(), Fill::swatch(RED)), shown(rgb, Fill::none()));
    // A swatch that was deleted (or never imported): the image as it is.
    let grey = encode(&[0, 128, 255], 3, ExtendedColorType::L8, false);
    let plain = shown(grey.clone(), Fill::none());
    assert_eq!(shown(grey, Fill::swatch("Gone")), plain);
    assert!(plain[0][0] < 10, "the image is drawn: {plain:?}");
}

/// Synthetic 1-bit TIFF (`photometric`: 0 = WhiteIsZero, 1 = BlackIsZero), uncompressed,
/// `width` (a multiple of 8) × `height`, every row repeating `row_bytes`.
fn one_bit_tiff(width: u32, height: u32, photometric: u32, row_bytes: &[u8]) -> Vec<u8> {
    let strip: Vec<u8> = std::iter::repeat_n(row_bytes, height as usize).flatten().copied().collect();
    let ifd_offset = 8u32 + u32::try_from(strip.len()).unwrap();
    let ifd_offset = ifd_offset + (ifd_offset & 1);
    let entries: [(u16, u16, u32); 8] = [
        (256, 3, width),
        (257, 3, height),
        (258, 3, 1),
        (259, 3, 1),
        (262, 3, photometric),
        (273, 4, 8),
        (278, 3, height),
        (279, 4, u32::try_from(strip.len()).unwrap()),
    ];
    let mut t = b"II*\0".to_vec();
    t.extend(ifd_offset.to_le_bytes());
    t.extend(&strip);
    if t.len() % 2 == 1 {
        t.push(0);
    }
    t.extend(u16::try_from(entries.len()).unwrap().to_le_bytes());
    for (tag, kind, value) in entries {
        t.extend(tag.to_le_bytes());
        t.extend(kind.to_le_bytes());
        t.extend(1u32.to_le_bytes());
        if kind == 3 {
            t.extend(u16::try_from(value).unwrap().to_le_bytes());
            t.extend([0, 0]);
        } else {
            t.extend(value.to_le_bytes());
        }
    }
    t.extend(0u32.to_le_bytes());
    t
}

/// A 1-bit TIFF placed with no content fill (`Fill::none()`) and no frame fill over a cyan
/// rectangle behind it: white pixels are transparent (revealing cyan) and black pixels draw
/// black, for both WhiteIsZero and BlackIsZero, and also when decoded via the reduced mip path.
#[test]
fn uncoloured_one_bit_tiff_leaves_white_transparent_over_items_behind() {
    let render_over_cyan = |file: Vec<u8>, px: (u32, u32), fill: Fill| -> ([u8; 4], [u8; 4]) {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        // Solid cyan backdrop behind the graphic frame.
        let mut bg = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(Rect::new(100.0, 100.0, 260.0, 180.0)));
        bg.fill = Fill::swatch(CYAN);
        bg.stroke = Stroke::default();
        d.insert_item(SpreadRef::Doc(0), bg, None).unwrap();

        let aid = AssetId(d.alloc());
        d.assets.insert(
            aid,
            Arc::new(Asset {
                page: 0,
                id: aid,
                name: "dieline.tif".into(),
                mime: "image/tiff".into(),
                link: None,
                data: designcraft_doc::AssetData::embedded(file),
                pixels: Some(px),
                ..Default::default()
            }),
        );
        // Frame with [None] fill on top of the cyan backdrop.
        let mut frame = Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, shapes::rectangle(Rect::new(100.0, 100.0, 260.0, 180.0)));
        frame.fill = Fill::none();
        frame.stroke = Stroke::default();
        frame.content = Content::Graphic(Graphic {
            transparency: Default::default(),
            source_asset: None,
            layer_options: None,
            asset: aid,
            size: (160.0, 80.0),
            xf: Affine::translate((100.0, 100.0)),
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill,
            color: None,
        });
        d.insert_item(SpreadRef::Doc(0), frame, None).unwrap();

        let mut r = Renderer::new();
        r.threads = 0;
        let img = r.render_page(&d, &Cache::new(), 0, 1.0, false, &RenderOptions::default()).unwrap();
        (img.pixel(140, 140), img.pixel(220, 140))
    };

    let cyan = swatch_rgb(CYAN, 1.0);
    let black = swatch_rgb(designcraft_color::swatch::BLACK, 1.0);
    // WhiteIsZero: left half 0 (white -> transparent), right half 1 (black).
    let white_is_zero = one_bit_tiff(8, 1, 0, &[0b0000_1111]);
    let (left, right) = render_over_cyan(white_is_zero.clone(), (8, 1), Fill::none());
    assert!(near(left, cyan), "WhiteIsZero white reveals cyan behind it: {left:?}");
    assert!(near(right, black), "WhiteIsZero black draws [Black]: {right:?}");

    // Deleted swatch on a 1-bit TIFF also falls back to default black with transparent white.
    let (left_gone, right_gone) = render_over_cyan(white_is_zero, (8, 1), Fill::swatch("Gone"));
    assert!(near(left_gone, cyan), "missing swatch keeps white transparent: {left_gone:?}");
    assert!(near(right_gone, black), "missing swatch draws [Black]: {right_gone:?}");

    // BlackIsZero: left half 1 (white -> transparent), right half 0 (black).
    let black_is_zero = one_bit_tiff(8, 1, 1, &[0b1111_0000]);
    let (left, right) = render_over_cyan(black_is_zero, (8, 1), Fill::none());
    assert!(near(left, cyan), "BlackIsZero white reveals cyan behind it: {left:?}");
    assert!(near(right, black), "BlackIsZero black draws [Black]: {right:?}");

    // Wide 1-bit WhiteIsZero TIFF rendered at 160 pt wide exercises the reduced TIFF decode path.
    let mut wide_row = vec![0x00u8; 40];
    wide_row.extend(std::iter::repeat_n(0xFFu8, 40));
    let wide = one_bit_tiff(640, 160, 0, &wide_row);
    let (left, right) = render_over_cyan(wide, (640, 160), Fill::none());
    assert!(near(left, cyan), "reduced-decode 1-bit TIFF white reveals cyan: {left:?}");
    assert!(near(right, black), "reduced-decode 1-bit TIFF black draws [Black]: {right:?}");

    // Non-bitmap rasters with Fill::none() keep opaque white (8-bit grey TIFF and opaque B&W GIF).
    let mut grey_tiff = Vec::new();
    image::codecs::tiff::TiffEncoder::new(std::io::Cursor::new(&mut grey_tiff)).write_image(&[255u8, 0], 2, 1, ExtendedColorType::L8).unwrap();
    let (left_grey, _) = render_over_cyan(grey_tiff, (2, 1), Fill::none());
    assert!(left_grey[0] > 240 && left_grey[1] > 240 && left_grey[2] > 240, "8-bit grey white stays opaque: {left_grey:?}");

    let bw_gif = [[255u8, 255, 255, 255], [0, 0, 0, 255]].concat();
    let (left_gif, _) = render_over_cyan(encode(&bw_gif, 2, ExtendedColorType::Rgba8, true), (2, 1), Fill::none());
    assert!(left_gif[0] > 240 && left_gif[1] > 240 && left_gif[2] > 240, "opaque B&W GIF white stays opaque: {left_gif:?}");
}
