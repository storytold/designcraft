//! Object › Image Color Settings: refusals, and a placement's own source profile on the canvas.
use designcraft_color::cms;
use designcraft_engine::{Session, cmd::base64_encode};
use designcraft_render::Renderer;
use image::ImageEncoder;
use serde_json::json;

fn png(pixel: [u8; 4], icc: Option<Vec<u8>>) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(8, 8, image::Rgba(pixel));
    let mut out = Vec::new();
    let mut enc = image::codecs::png::PngEncoder::new(&mut out);
    if let Some(icc) = icc {
        enc.set_icc_profile(icc).unwrap();
    }
    enc.write_image(img.as_raw(), 8, 8, image::ExtendedColorType::Rgba8).unwrap();
    out
}

fn grey_png() -> Vec<u8> {
    let img = image::GrayImage::from_pixel(8, 8, image::Luma([90]));
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out).write_image(img.as_raw(), 8, 8, image::ExtendedColorType::L8).unwrap();
    out
}

fn place(s: &mut Session, name: &str, bytes: &[u8], x: f64) -> u64 {
    s.execute("selection.set", &json!({"ids": []})).unwrap();
    s.execute("file.place", &json!({"base64": base64_encode(bytes), "name": name, "x": x, "y": 0, "width": 100})).unwrap()["id"].as_u64().unwrap()
}

fn pixel(s: &Session, x: usize, y: usize) -> [u8; 3] {
    let r = Renderer::new().render_page(&s.doc().unwrap().doc, &s.cache, 0, 1.0, false, &Default::default()).unwrap();
    let i = (y * r.width as usize + x) * 4;
    [r.pixels[i], r.pixels[i + 1], r.pixels[i + 2]]
}

#[test]
fn image_color_settings_refuse_vectors_and_grey_intents_and_decode_each_placement_apart() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 240, "height": 240})).unwrap();

    let pdf = designcraft_pdf::export_pdf(&s.doc().unwrap().doc, &s.cache, &Default::default()).unwrap();
    let placed_pdf = place(&mut s, "page.pdf", &pdf, 0.0);
    let e = s.execute("object.imageColorSettings", &json!({"ids": [placed_pdf], "profile": "default"})).unwrap_err();
    assert!(e.to_string().contains("apply to placed raster images only"), "{e}");
    s.execute("selection.set", &json!({"ids": [placed_pdf]})).unwrap();
    s.execute("edit.clear", &json!({})).unwrap();

    let grey = place(&mut s, "grey.png", &grey_png(), 0.0);
    let e = s.execute("object.imageColorSettings", &json!({"ids": [grey], "intent": "perceptual"})).unwrap_err();
    assert!(e.to_string().contains("rendering intent isn't available"), "{e}");
    s.execute("selection.set", &json!({"ids": [grey]})).unwrap();
    s.execute("edit.clear", &json!({})).unwrap();

    // A tagged RGB image, and a second placement of the same asset beside it.
    let adobe = designcraft_images::colour::named_profile(cms::ADOBE_RGB).unwrap().to_bytes().to_vec();
    let a = place(&mut s, "tagged.png", &png([200, 60, 30, 255], Some(adobe)), 0.0);
    s.execute("transform.move", &json!({"ids": [a], "dx": 120, "dy": 0, "copy": true})).unwrap();
    let b = s.doc().unwrap().selection.items[0].0;
    assert_ne!(a, b);
    let read = s.execute("object.imageColorSettings", &json!({"ids": [a]})).unwrap();
    assert_eq!(read["graphics"][0]["kind"], "rgb");
    let before = (pixel(&s, 50, 50), pixel(&s, 170, 50));
    assert_eq!(before.0, before.1, "the same settings look the same");

    s.execute("object.imageColorSettings", &json!({"ids": [a], "profile": cms::DISPLAY_P3})).unwrap();
    let after = (pixel(&s, 50, 50), pixel(&s, 170, 50));
    assert_ne!(after.0, before.0, "the named profile changes the image");
    assert_eq!(after.1, before.1, "the other placement keeps its look");
}
