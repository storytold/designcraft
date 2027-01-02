//! HTML and reflowable EPUB export write placed pictures in formats browsers and readers show.
//! Every picture here is made in code from a few pixels: no fixture files.

use std::io::Read;
use std::sync::Arc;

use designcraft_doc::{AssetData, AssetId, ItemId};
use designcraft_engine::Session;
use designcraft_engine::cmd::{base64_decode, base64_encode};
use serde_json::{Value, json};

use super::pdf_backend::layered_pdf;

/// 2 × 2 pixels, rows top to bottom: red, green, blue, white.
const PIXELS: [[u8; 3]; 4] = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]];

fn rgba() -> Vec<u8> {
    PIXELS.iter().flat_map(|&[r, g, b]| [r, g, b, 255]).collect()
}

/// An uncompressed RGB TIFF.
fn tiff() -> Vec<u8> {
    // The tags end at byte 134; the three bit depths follow, then the pixels.
    let tags: [(u16, u16, u32, u32); 10] = [
        (256, 4, 1, 2),
        (257, 4, 1, 2),
        (258, 3, 3, 134),
        (259, 3, 1, 1),
        (262, 3, 1, 2),
        (273, 4, 1, 140),
        (277, 3, 1, 3),
        (278, 4, 1, 2),
        (279, 4, 1, 12),
        (284, 3, 1, 1),
    ];
    let mut out = b"II\x2a\0\x08\0\0\0".to_vec();
    out.extend((tags.len() as u16).to_le_bytes());
    for (tag, kind, count, value) in tags {
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(value.to_le_bytes());
    }
    out.extend([0; 4]);
    out.extend([8, 0].repeat(3));
    out.extend(PIXELS.concat());
    out
}

/// The header of a 24-bit BMP of `side` × `side` pixels, rows bottom to top.
fn bmp_header(side: u32) -> Vec<u8> {
    let mut out = b"BM".to_vec();
    for n in [70u32, 0, 54, 40, side, side] {
        out.extend(n.to_le_bytes());
    }
    out.extend([1, 0, 24, 0]);
    out.extend([0; 24]);
    out
}

fn bmp() -> Vec<u8> {
    let mut out = bmp_header(2);
    for row in PIXELS.chunks(2).rev() {
        out.extend(row.iter().flat_map(|&[r, g, b]| [b, g, r]));
        out.extend([0; 2]);
    }
    out
}

/// An uncompressed 24-bit TGA, rows top to bottom.
fn tga() -> Vec<u8> {
    let mut out = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 2, 0, 24, 0x20];
    out.extend(PIXELS.iter().flat_map(|&[r, g, b]| [b, g, r]));
    out
}

/// A flat 8-bit RGB Photoshop document.
fn psd() -> Vec<u8> {
    let mut out = b"8BPS\0\x01\0\0\0\0\0\0\0\x03\0\0\0\x02\0\0\0\x02\0\x08\0\x03".to_vec();
    // No colour table, resources or layers; then uncompressed planes.
    out.extend([0; 14]);
    for channel in 0..3 {
        out.extend(PIXELS.iter().map(|p| p[channel]));
    }
    out
}

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s
}

fn place(s: &mut Session, name: &str, bytes: &[u8]) -> Value {
    s.execute("file.place", &json!({"base64": base64_encode(bytes), "name": name, "x": 10, "y": 10})).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Swap the bytes of a placed picture, as a file damaged after it was placed.
fn set_bytes(s: &mut Session, placed: &Value, bytes: Vec<u8>) {
    let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let id = AssetId(placed["asset"].as_u64().unwrap());
    Arc::make_mut(d.assets.get_mut(&id).unwrap()).data = AssetData::embedded(bytes);
}

/// A picture as an export wrote it.
#[derive(Debug, PartialEq)]
struct Picture {
    mime: String,
    bytes: Vec<u8>,
}

/// The `data:` pictures of an HTML export, and its warnings.
fn html(s: &mut Session) -> (Vec<Picture>, String) {
    let r = s.execute("file.exportHtml", &json!({})).unwrap();
    let text = r["text"].as_str().unwrap();
    let pictures = text
        .split("\"data:")
        .skip(1)
        .map(|uri| {
            let (mime, data) = uri.split('"').next().unwrap().split_once(";base64,").unwrap();
            Picture { mime: mime.into(), bytes: base64_decode(data) }
        })
        .collect();
    (pictures, r["warnings"].to_string())
}

/// The pictures of an EPUB export by file name, with the type its manifest declares, and the
/// export's warnings. Every picture file is declared and every declared one is there.
fn epub(s: &mut Session) -> (Vec<(String, Picture)>, String) {
    let r = s.execute("file.exportEpub", &json!({})).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(base64_decode(r["base64"].as_str().unwrap()))).unwrap();
    let mut opf = String::new();
    z.by_name("OEBPS/content.opf").unwrap().read_to_string(&mut opf).unwrap();
    let attr = |item: &str, name: &str| item.split(&format!(" {name}=\"")).nth(1).unwrap().split('"').next().unwrap().to_string();
    let mut out = Vec::new();
    for item in opf.split("<item ").skip(1).map(|i| format!(" {}", i.split('>').next().unwrap())) {
        let href = attr(&item, "href");
        if href.starts_with("images/") {
            let mut bytes = Vec::new();
            z.by_name(&format!("OEBPS/{href}")).unwrap().read_to_end(&mut bytes).unwrap();
            out.push((href, Picture { mime: attr(&item, "media-type"), bytes }));
        }
    }
    let files = (0..z.len()).filter(|&i| z.by_index(i).unwrap().name().unwrap().starts_with("OEBPS/images/")).count();
    assert_eq!(files, out.len(), "{opf}");
    (out, r["warnings"].to_string())
}

/// Both exports' one picture, which must be the same file; the EPUB's name for it, and the
/// warnings of both.
fn exported(s: &mut Session) -> (Picture, String, String) {
    let (mut web, web_warnings) = html(s);
    let (mut book, book_warnings) = epub(s);
    assert_eq!((web.len(), book.len()), (1, 1), "{web_warnings} {book_warnings}");
    let (name, picture) = book.remove(0);
    assert_eq!(web.remove(0), picture, "HTML and EPUB agree");
    (picture, name, web_warnings + &book_warnings)
}

/// An RGBA pixel of a PNG at a fraction of its width and height.
fn pixel_at(png: &[u8], x: f64, y: f64) -> [u8; 4] {
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let img = designcraft_images::decode_rgba(png).unwrap();
    img.get_pixel((f64::from(img.width()) * x) as u32, (f64::from(img.height()) * y) as u32).0
}

#[test]
fn a_raster_browsers_do_not_show_is_written_as_png() {
    for (name, bytes) in [("scan.tif", tiff()), ("scan.bmp", bmp()), ("scan.tga", tga()), ("scan.psd", psd())] {
        let mut s = session();
        place(&mut s, name, &bytes);
        let before = s.doc().unwrap().doc.clone();
        let (picture, file, warnings) = exported(&mut s);
        assert_eq!(picture.mime, "image/png", "{name}");
        assert!(file.ends_with(".png"), "{name}: {file}");
        assert!(picture.bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "{name}");
        assert_eq!(designcraft_images::decode_rgba(&picture.bytes).unwrap().into_raw(), rgba(), "{name}");
        assert!(!warnings.contains("omitted"), "{name}: {warnings}");
        assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc), "the document keeps its own file");
    }
}

#[test]
fn a_picture_browsers_show_is_written_as_it_is() {
    let art = designcraft_render::Rendered { width: 2, height: 2, pixels: rgba() };
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12"><rect width="12" height="12"/></svg>"#;
    // One black pixel: header, two-colour table, image block, two LZW bytes, trailer.
    let gif = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
    for (ext, mime, bytes) in [
        ("png", "image/png", art.to_png()),
        ("jpg", "image/jpeg", art.to_jpeg(90)),
        ("svg", "image/svg+xml", svg.to_vec()),
        ("gif", "image/gif", gif.to_vec()),
    ] {
        let mut s = session();
        place(&mut s, &format!("art.{ext}"), &bytes);
        let (picture, file, _) = exported(&mut s);
        assert_eq!(picture, Picture { mime: mime.into(), bytes });
        assert!(file.ends_with(&format!(".{ext}")), "{file}");
    }
}

#[test]
fn a_picture_is_declared_by_what_it_holds() {
    let mut s = session();
    let placed = place(&mut s, "art.png", &designcraft_render::Rendered { width: 2, height: 2, pixels: rgba() }.to_png());
    let jpeg = designcraft_render::Rendered { width: 2, height: 2, pixels: rgba() }.to_jpeg(90);
    set_bytes(&mut s, &placed, jpeg.clone());
    let (picture, file, _) = exported(&mut s);
    assert_eq!(picture, Picture { mime: "image/jpeg".into(), bytes: jpeg });
    assert!(file.ends_with(".jpg"), "{file}");
}

#[test]
fn a_placed_pdf_is_written_as_an_image_of_its_page_with_its_layer_choices() {
    let mut s = session();
    let placed = place(&mut s, "flyer.pdf", &layered_pdf("Red"));
    let (picture, file, warnings) = exported(&mut s);
    assert_eq!(picture.mime, "image/png");
    assert!(file.ends_with(".png"), "{file}");
    assert!(!warnings.contains("omitted"), "{warnings}");
    assert_eq!(pixel_at(&picture.bytes, 0.25, 0.5), [0, 0, 255, 255]);
    assert_eq!(pixel_at(&picture.bytes, 0.75, 0.5), [255, 0, 0, 255]);

    // A layer hidden for this placement stays hidden.
    s.execute("object.layerOptions", &json!({"ids": [placed["id"]], "hidden": ["Red"]})).unwrap();
    let (picture, file, _) = exported(&mut s);
    assert_eq!(picture.mime, "image/png");
    assert!(file.ends_with(".png"), "{file}");
    assert_eq!(pixel_at(&picture.bytes, 0.25, 0.5), [0, 0, 255, 255]);
    assert_eq!(pixel_at(&picture.bytes, 0.75, 0.5)[3], 0);
}

#[test]
fn a_picture_that_cannot_be_converted_is_left_out_with_a_warning() {
    // A BMP of 17,000 × 17,000 pixels is over the decoder's limit. It holds enough data for its
    // header to be believed.
    let huge = [bmp_header(17_000), vec![0; 1 << 16]].concat();
    for (name, bytes, reason) in [
        ("huge.bmp", huge, "too large"),
        ("broken.tif", b"II\x2a\0\x08\0\0\0".to_vec(), "unsupported or damaged"),
        ("unknown.dat", b"no picture at all".to_vec(), "unsupported or damaged"),
        ("broken.pdf", b"%PDF-1.7\nnothing".to_vec(), "PDF"),
    ] {
        let mut s = session();
        place(&mut s, "good.tif", &tiff());
        let bad = place(&mut s, name, &bmp());
        set_bytes(&mut s, &bad, bytes);
        // The good picture is the only one in either export.
        let (picture, file, _) = exported(&mut s);
        assert_eq!(picture.mime, "image/png");
        assert!(file.starts_with("images/good"), "{file}");
        for warnings in [html(&mut s).1, epub(&mut s).1] {
            assert!(warnings.contains(name) && warnings.contains(reason) && warnings.contains("omitted"), "{name}: {warnings}");
        }
    }
}

/// A layer choice that can't be applied must not bring the hidden layer back.
#[test]
fn a_pdf_whose_layer_choice_fails_is_left_out_with_a_warning() {
    let mut s = session();
    let placed = place(&mut s, "stale.pdf", &layered_pdf("Red"));
    let id = ItemId(placed["id"].as_u64().unwrap());
    Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(id).unwrap().pdf_hidden_layers = vec!["Red".into()];
    // The file it was made for is replaced by one that can't be read.
    set_bytes(&mut s, &placed, b"%PDF-1.7\nnothing".to_vec());
    let (web, web_warnings) = html(&mut s);
    let (book, book_warnings) = epub(&mut s);
    assert!(web.is_empty() && book.is_empty());
    for warnings in [web_warnings, book_warnings] {
        assert_eq!(warnings.matches("graphic omitted").count(), 1, "{warnings}");
        assert!(warnings.contains("stale.pdf"), "{warnings}");
    }
}

#[test]
fn a_video_poster_is_converted_or_left_out() {
    let mut s = session();
    let video = place(&mut s, "clip.mp4", b"\0\0\0\x18ftypmp42");
    let poster = json!({"base64": base64_encode(&bmp()), "name": "still.bmp"});
    s.execute("media.options", &json!({"ids": [video["id"]], "poster": poster})).unwrap();
    let (book, _) = epub(&mut s);
    assert_eq!(book.len(), 1);
    assert_eq!(book[0].1.mime, "image/png");
    assert_eq!(pixel_at(&book[0].1.bytes, 0.0, 0.0), [255, 0, 0, 255]);

    let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let still = d.assets.values_mut().find(|a| a.name == "still.bmp").unwrap();
    Arc::make_mut(still).data = AssetData::embedded(b"BM".to_vec());
    let (book, warnings) = epub(&mut s);
    assert!(book.is_empty() && warnings.contains("still.bmp"), "{warnings}");
    let text = s.execute("file.exportHtml", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    assert!(text.contains("<video") && !text.contains("poster="), "{text}");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_linked_picture_is_converted_from_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("linked.psd");
    std::fs::write(&file, psd()).unwrap();
    let mut s = session();
    let placed = s.execute("file.place", &json!({"path": file.to_string_lossy()})).unwrap();
    let id = AssetId(placed["asset"].as_u64().unwrap());
    assert!(s.doc().unwrap().doc.assets[&id].data.is_linked());
    let (picture, name, _) = exported(&mut s);
    assert_eq!(picture.mime, "image/png");
    assert!(name.ends_with(".png"), "{name}");
    assert_eq!(designcraft_images::decode_rgba(&picture.bytes).unwrap().into_raw(), rgba());
    assert_eq!(std::fs::read(&file).unwrap(), psd());
}
