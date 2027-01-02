//! The files an IDML package links its graphics to: what File › Place takes comes in, and what it
//! refuses is named in a warning. Every picture here is written out by the test.

use std::path::Path;

use serde_json::{Value, json};

use crate::{Session, cmd};

const SIZE: (u8, u8) = (4, 3);

/// The pixels of every picture here, row by row: no two alike, each sample below 0xC0 (a byte
/// that stands for itself in PCX).
fn pixels() -> Vec<[u8; 3]> {
    (0..SIZE.0 * SIZE.1).map(|i| [10 + i * 12, 150 - i * 10, 40 + i * 5]).collect()
}

/// Targa: uncompressed 24-bit colour, top row first.
fn tga() -> Vec<u8> {
    let mut out = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, SIZE.0, 0, SIZE.1, 0, 24, 0x20];
    out.extend(pixels().iter().flat_map(|[r, g, b]| [*b, *g, *r]));
    out
}

/// PCX: three 8-bit planes a row, no run longer than one.
fn pcx() -> Vec<u8> {
    let mut out = vec![0u8; 128];
    out[..4].copy_from_slice(&[0x0a, 5, 1, 8]);
    (out[8], out[10]) = (SIZE.0 - 1, SIZE.1 - 1);
    (out[65], out[66]) = (3, SIZE.0);
    for row in pixels().chunks(SIZE.0.into()) {
        for plane in 0..3 {
            out.extend(row.iter().map(|px| px[plane]));
        }
    }
    out
}

/// Netpbm: a binary PPM.
fn ppm() -> Vec<u8> {
    let mut out = format!("P6\n{} {}\n255\n", SIZE.0, SIZE.1).into_bytes();
    out.extend(pixels().concat());
    out
}

/// QOI: each pixel in full.
fn qoi() -> Vec<u8> {
    let mut out = b"qoif".to_vec();
    out.extend([0, 0, 0, SIZE.0, 0, 0, 0, SIZE.1, 3, 0]);
    out.extend(pixels().iter().flat_map(|[r, g, b]| [0xfe, *r, *g, *b]));
    out.extend([0, 0, 0, 0, 0, 0, 0, 1]);
    out
}

/// A document with a graphic placed from the file at `path`.
fn placed(path: &Path) -> crate::Result<Session> {
    let mut s = Session::new();
    s.execute("file.new", &json!({}))?;
    s.execute("file.place", &json!({"path": path.to_string_lossy(), "x": 36, "y": 36, "width": 72}))?;
    cmd::native_links::wait(&mut s);
    Ok(s)
}

/// Writes `s` as an IDML package at `package` that links its graphics.
fn write_package(s: &mut Session, package: &Path) {
    s.execute("file.exportIdml", &json!({"path": package.to_string_lossy(), "embedImages": false})).unwrap();
}

/// A package beside no picture yet, whose graphics all link to a `name` that is gone: `copies` of them.
fn package_linking(dir: &Path, name: &str, copies: usize) -> std::path::PathBuf {
    let away = dir.join("author");
    std::fs::create_dir_all(&away).unwrap();
    std::fs::write(away.join(name), tga()).unwrap();
    let mut s = placed(&away.join(name)).unwrap();
    for _ in 1..copies {
        s.execute("edit.duplicate", &json!({})).unwrap();
    }
    std::fs::create_dir_all(dir.join("package")).unwrap();
    let package = dir.join("package").join("x.idml");
    write_package(&mut s, &package);
    std::fs::remove_dir_all(away).unwrap();
    package
}

fn open(package: &Path) -> (Session, Vec<String>) {
    let mut s = Session::new();
    let opened = s.execute("file.openIdml", &json!({"path": package.to_string_lossy()})).unwrap();
    cmd::native_links::wait(&mut s);
    let warnings = opened["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect();
    (s, warnings)
}

fn links(s: &mut Session) -> Vec<Value> {
    s.execute("links.list", &json!({})).unwrap().as_array().unwrap().clone()
}

fn page_png(s: &mut Session) -> Value {
    s.execute("file.exportPng", &json!({"pages": [1], "ppi": 72})).unwrap()["images"][0]["base64"].clone()
}

/// A picture beside the package, in a format with no type of its own in the document, comes in as
/// File › Place brings it: linked, up to date, the same size and drawn the same (#4838).
#[test]
fn a_package_brings_in_the_linked_pictures_that_place_takes() {
    for (name, bytes) in [("a.tga", tga()), ("a.pcx", pcx()), ("a.ppm", ppm()), ("a.qoi", qoi())] {
        let dir = tempfile::tempdir().unwrap();
        let picture = dir.path().join(name);
        std::fs::write(&picture, &bytes).unwrap();
        let mut by_hand = placed(&picture).unwrap();
        let package = dir.path().join("x.idml");
        write_package(&mut by_hand, &package);

        let (mut opened, warnings) = open(&package);
        assert!(warnings.is_empty(), "{name}: {warnings:?}");
        assert_eq!(links(&mut opened)[0]["status"], "ok", "{name}");
        let asset = |s: &Session| s.doc().unwrap().doc.assets.values().next().unwrap().clone();
        let (ours, theirs) = (asset(&by_hand), asset(&opened));
        assert!(theirs.data.is_linked(), "{name}");
        assert_eq!((&theirs.mime, theirs.pixels), (&ours.mime, ours.pixels), "{name}");
        let (drawn, expected) = (page_png(&mut opened), page_png(&mut by_hand));
        assert!(expected.is_string(), "{name}");
        assert_eq!(drawn, expected, "{name}: drawn as placed");

        // A page placed from the package takes the picture with it.
        let mut target = Session::new();
        target.execute("file.new", &json!({})).unwrap();
        target.execute("file.place", &json!({"path": package.to_string_lossy(), "layoutPage": 1, "x": 0, "y": 0})).unwrap();
        assert!(!asset(&target).data.is_empty(), "{name}");
    }
}

/// A file File › Place refuses is not taken for the picture a package links to, whatever its
/// name: its graphic stays without one, and one warning names the file however often it is linked.
#[test]
fn a_linked_file_that_is_no_picture_is_named_in_a_warning() {
    let cut = |mut bytes: Vec<u8>, len: usize| {
        bytes.truncate(len);
        bytes
    };
    let cases = [
        ("notes.tga", b"Notes for the printer, renamed by mistake.".to_vec()),
        ("cut.tga", cut(tga(), 10)),
        // Whole headers, with the pixels after them cut short.
        ("half.tga", cut(tga(), 24)),
        ("half.qoi", cut(qoi(), 20)),
        ("cut.pcx", cut(pcx(), 130)),
        ("cut.png", b"\x89PNG\r\n\x1a\n".to_vec()),
    ];
    for (name, bytes) in cases {
        let dir = tempfile::tempdir().unwrap();
        let package = package_linking(dir.path(), name, 2);
        let beside = package.with_file_name(name);
        std::fs::write(&beside, &bytes).unwrap();
        assert!(placed(&beside).is_err(), "{name}: File › Place refuses it");

        let (mut s, warnings) = open(&package);
        assert_eq!(warnings.iter().filter(|w| w.contains(name)).count(), 1, "{name}: {warnings:?}");
        let rows = links(&mut s);
        assert!(!rows.is_empty() && rows.iter().all(|l| l["status"] == "missing"), "{name}: {rows:?}");
        assert!(s.doc().unwrap().doc.assets.values().all(|a| a.data.is_empty()), "{name}");
    }
}

/// Embed has nothing to put in the document for a link no picture was read from, whether its file
/// was refused or absent: it says the file is missing, and the graphic stays missing as it was.
#[test]
fn a_link_nothing_was_read_from_is_not_embedded() {
    for refused in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let package = package_linking(dir.path(), "logo.png", 1);
        if refused {
            std::fs::write(package.with_file_name("logo.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        }
        let (mut s, warnings) = open(&package);
        assert_eq!(warnings.iter().any(|w| w.contains("logo.png")), refused, "{warnings:?}");
        let asset = |s: &Session| s.doc().unwrap().doc.assets.values().next().unwrap().clone();
        let before = asset(&s);
        assert!(before.proxy.is_none(), "refused: {refused}");
        assert_eq!(links(&mut s)[0]["status"], "missing", "refused: {refused}");

        let e = s.execute("links.embed", &json!({"asset": before.id.0})).map_err(|e| e.to_string());
        assert!(e.as_ref().is_err_and(|e| e.contains("missing")), "refused: {refused}: {e:?}");
        assert_eq!(asset(&s), before, "refused: {refused}");
        assert_eq!(links(&mut s)[0]["status"], "missing", "refused: {refused}");
    }
}

/// A file that is no picture, where the link points, doesn't hide the picture in the package's
/// Links folder, and nothing is said of it.
#[test]
fn a_picture_further_on_is_found_past_a_file_that_is_none() {
    let dir = tempfile::tempdir().unwrap();
    let package = package_linking(dir.path(), "a.tga", 1);
    std::fs::write(package.with_file_name("a.tga"), b"not a picture").unwrap();
    let kept = package.with_file_name("Links").join("a.tga");
    std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
    std::fs::write(&kept, tga()).unwrap();
    let (s, warnings) = open(&package);
    assert!(warnings.is_empty(), "{warnings:?}");
    let doc = &s.doc().unwrap().doc;
    assert_eq!(doc.assets.values().next().unwrap().link.as_deref().map(Path::new), Some(kept.as_path()));
}

/// `package`, with its graphics linking to `uri` as it is written there.
fn relink_package(package: &Path, uri: &str) {
    use std::io::{Read, Write};
    let bytes = std::fs::read(package).unwrap();
    let mut from = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut to = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..from.len() {
        let mut part = from.by_index(i).unwrap();
        let (name, method) = (part.name().unwrap().to_string(), part.compression());
        let mut body = Vec::new();
        part.read_to_end(&mut body).unwrap();
        if name.starts_with("Spreads/") {
            let xml = String::from_utf8(body).unwrap();
            let mut pieces = xml.split("LinkResourceURI=\"");
            let mut out = pieces.next().unwrap().to_string();
            for piece in pieces {
                let (_, rest) = piece.split_once('"').unwrap();
                out.push_str(&format!("LinkResourceURI=\"{uri}\"{rest}"));
            }
            body = out.into_bytes();
        }
        to.start_file(name, zip::write::SimpleFileOptions::default().compression_method(method)).unwrap();
        to.write_all(&body).unwrap();
    }
    std::fs::write(package, to.finish().unwrap().into_inner()).unwrap();
}

/// A link that is only a file name, to a file Place refuses, stays a link: it is listed as
/// missing, as its warning says, and can be relinked. With the file absent or good such a link
/// comes in as it did: no link, or linked to the file.
#[test]
fn a_refused_file_linked_by_its_name_alone_is_listed_as_missing() {
    for uri in ["logo.png", "file:logo.png"] {
        let dir = tempfile::tempdir().unwrap();
        let package = package_linking(dir.path(), "logo.png", 2);
        relink_package(&package, uri);
        let beside = package.with_file_name("logo.png");

        let (mut absent, warnings) = open(&package);
        assert!(warnings.is_empty(), "{uri}: {warnings:?}");
        let rows = links(&mut absent);
        assert!(!rows.is_empty() && rows.iter().all(|l| l["status"] == "embedded" && l["path"].is_null()), "{uri}: {rows:?}");

        std::fs::write(&beside, tga()).unwrap();
        let (mut good, warnings) = open(&package);
        assert!(warnings.is_empty(), "{uri}: {warnings:?}");
        let rows = links(&mut good);
        assert!(!rows.is_empty() && rows.iter().all(|l| l["status"] == "ok"), "{uri}: {rows:?}");

        std::fs::write(&beside, b"\x89PNG\r\n\x1a\n").unwrap();
        let (mut refused, warnings) = open(&package);
        assert_eq!(warnings.iter().filter(|w| w.contains("logo.png") && w.contains("missing")).count(), 1, "{uri}: {warnings:?}");
        let rows = links(&mut refused);
        assert!(!rows.is_empty() && rows.iter().all(|l| l["status"] == "missing"), "{uri}: {rows:?}");
        assert!(rows.iter().all(|l| l["path"].as_str().is_some_and(|p| Path::new(p) == beside)), "{uri}: {rows:?}");
        // So does one that comes with a page placed from the package.
        let mut target = Session::new();
        target.execute("file.new", &json!({})).unwrap();
        target.execute("file.place", &json!({"path": package.to_string_lossy(), "layoutPage": 1, "x": 0, "y": 0})).unwrap();
        cmd::native_links::wait(&mut target);
        let rows = links(&mut target);
        assert!(!rows.is_empty() && rows.iter().all(|l| l["status"] == "missing"), "{uri}: {rows:?}");

        let found = dir.path().join("found");
        std::fs::create_dir_all(&found).unwrap();
        std::fs::write(found.join("logo.png"), tga()).unwrap();
        refused.execute("links.relinkFolder", &json!({"dir": found.to_string_lossy()})).unwrap();
        cmd::native_links::wait(&mut refused);
        let rows = links(&mut refused);
        assert!(rows.iter().all(|l| l["status"] == "ok"), "{uri}: {rows:?}");
    }
}
