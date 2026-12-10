//! A document opened from an IDML package is exported over that package: parts nothing changed in
//! stay as they were, and what the package can't carry is said so, not silently rewritten.

use designcraft_engine::Session;
use designcraft_engine::cmd::base64_decode;
use serde_json::{Value, json};

/// A package made from the sample document, written to a file of its own.
struct Opened {
    session: Session,
    package: Vec<u8>,
    dir: std::path::PathBuf,
}

impl Opened {
    fn new(name: &str) -> Opened {
        let dir = std::env::temp_dir().join(format!("dc-idml-over-original-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut sample = Session::new();
        sample.execute("file.newSample", &json!({})).unwrap();
        let package = designcraft_idml::export_idml(&sample.doc().unwrap().doc);
        let file = dir.join("in.idml");
        std::fs::write(&file, &package).unwrap();
        let mut session = Session::new();
        session.execute("file.open", &json!({"path": file})).unwrap();
        Opened { session, package, dir }
    }

    /// [`Opened::new`] with `logo.png`, beside the package, linked from two frames.
    fn with_linked_image(name: &str) -> Opened {
        let mut o = Opened::new(name);
        let image = o.dir.join("logo.png");
        write_png(&image, 2);
        for x in [0, 100] {
            o.session.execute("file.place", &json!({"path": image, "x": x, "y": 0, "width": 72})).unwrap();
        }
        let (package, _) = o.export(json!({"rewrite": true, "embedImages": false}));
        std::fs::write(o.dir.join("in.idml"), &package).unwrap();
        o.session = Session::new();
        o.session.execute("file.open", &json!({"path": o.dir.join("in.idml")})).unwrap();
        o.package = package;
        o
    }

    fn export(&mut self, params: Value) -> (Vec<u8>, Value) {
        let result = self.session.execute("file.exportIdml", &params).unwrap();
        (base64_decode(result["base64"].as_str().unwrap()), result)
    }

    /// Types at the start of the longest story, and returns its id.
    fn type_into_a_story(&mut self) -> u64 {
        let doc = &self.session.doc().unwrap().doc;
        let story = doc.stories.iter().max_by_key(|(_, s)| s.text.len()).map(|(id, _)| id.0).unwrap();
        self.session.execute("story.replaceRange", &json!({"story": story, "start": 0, "end": 0, "text": "Changed "})).unwrap();
        story
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn write_png(path: &std::path::Path, side: u32) {
    let png = designcraft_render::Rendered { width: side, height: side, pixels: vec![200; (side * side * 4) as usize] }.to_png();
    std::fs::write(path, png).unwrap();
}

fn parts(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).unwrap();
    (0..archive.len())
        .map(|i| {
            let mut entry = archive.by_index(i).unwrap();
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut out).unwrap();
            (entry.name().unwrap().into_owned(), out)
        })
        .collect()
}

/// The names of the entries of `b` whose bytes differ from the entry of `a` of the same name.
fn differing(a: &[u8], b: &[u8]) -> Vec<String> {
    let (a, b) = (parts(a), parts(b));
    assert!(a.iter().map(|e| &e.0).eq(b.iter().map(|e| &e.0)), "the entries differ in name or order");
    a.into_iter().zip(b).filter(|(x, y)| x.1 != y.1).map(|(x, _)| x.0).collect()
}

#[test]
fn an_unchanged_document_exports_the_package_it_was_opened_from() {
    let mut o = Opened::new("unchanged");
    let (out, result) = o.export(json!({}));
    assert!(out == o.package, "{result}");
    assert_eq!(result["original"], json!({"kept": true, "patchedStories": 0}));
    assert!(result["warnings"].is_null(), "{result}");
}

#[test]
fn typed_text_changes_only_its_story_part() {
    let mut o = Opened::new("typed");
    o.type_into_a_story();
    let (out, result) = o.export(json!({}));
    assert_eq!(result["original"], json!({"kept": true, "patchedStories": 1}), "{result}");
    let changed = differing(&o.package, &out);
    assert!(changed.len() == 1 && changed[0].starts_with("Stories/"), "{changed:?}");
    // What the export holds is what was typed.
    let reopened = designcraft_idml::import_idml(&out).unwrap();
    assert!(reopened.stories.values().any(|s| s.text.starts_with("Changed ")));
}

#[test]
fn a_change_the_package_cannot_take_is_written_anew_and_named() {
    let mut o = Opened::new("pages");
    o.session.execute("layout.pages.insert", &json!({})).unwrap();
    let (out, result) = o.export(json!({}));
    assert_eq!(result["original"]["kept"], false, "{result}");
    let warnings = result["warnings"].to_string();
    assert!(warnings.contains("not preserved") && warnings.contains("pages"), "{warnings}");
    assert_eq!(designcraft_idml::import_idml(&out).unwrap().page_count(), o.session.doc().unwrap().doc.page_count());
}

#[test]
fn a_new_package_can_be_asked_for_and_says_so() {
    let mut o = Opened::new("rewrite");
    for params in [json!({"rewrite": true}), json!({"embedImages": false})] {
        let (_, result) = o.export(params);
        assert_eq!(result["original"]["kept"], false, "{result}");
        assert!(result["warnings"].to_string().contains("not preserved"), "{result}");
    }
}

#[test]
fn a_document_not_opened_from_a_package_reports_nothing_about_one() {
    let mut s = Session::new();
    s.execute("file.newSample", &json!({})).unwrap();
    let result = s.execute("file.exportIdml", &json!({})).unwrap();
    assert!(result["original"].is_null() && result["warnings"].is_null(), "{result}");
}

#[test]
fn a_linked_file_that_changed_or_went_since_opening_is_no_edit() {
    let mut o = Opened::with_linked_image("linked");
    let image = o.dir.join("logo.png");
    for change in ["replaced", "removed"] {
        if change == "replaced" {
            write_png(&image, 5);
        } else {
            std::fs::remove_file(&image).unwrap();
        }
        let (out, result) = o.export(json!({}));
        assert_eq!(result["original"], json!({"kept": true, "patchedStories": 0}), "{change}: {result}");
        assert!(out == o.package, "{change}");
    }
    o.type_into_a_story();
    let (out, result) = o.export(json!({}));
    assert_eq!(result["original"], json!({"kept": true, "patchedStories": 1}), "{result}");
    let changed = differing(&o.package, &out);
    assert!(changed.len() == 1 && changed[0].starts_with("Stories/"), "{changed:?}");
}

#[test]
fn updating_a_link_is_an_edit() {
    let mut o = Opened::with_linked_image("updated");
    write_png(&o.dir.join("logo.png"), 5);
    o.session.execute("links.update", &json!({})).unwrap();
    let (_, result) = o.export(json!({}));
    assert_eq!(result["original"]["kept"], false, "{result}");
    assert!(result["warnings"].to_string().contains("placed graphics"), "{result}");
}

/// One image anchored in a story and placed in a table cell of it, one of the two holding the image
/// itself and the other only linking the file: opening makes one graphic of the file of both.
#[test]
fn an_embedded_and_a_linked_copy_of_one_file_inside_a_story_stay_one_graphic() {
    for embedded in [0, 1] {
        let mut o = Opened::new(&format!("mixed-{embedded}"));
        let image = o.dir.join("logo.png");
        write_png(&image, 2);
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let frame = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
        s.execute("text.select", &json!({"story": frame["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        s.execute("table.placeGraphic", &json!({"path": image})).unwrap();
        let placed = s.execute("file.place", &json!({"path": image, "x": 0, "y": 500, "width": 72})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [placed["id"]], "story": frame["story"], "pos": 0})).unwrap();

        let package = |embed_images| designcraft_idml::export_idml_with(&s.doc().unwrap().doc, &designcraft_idml::ExportOptions { embed_images });
        let (full, linked) = (package(true), package(false));
        let contents = parts(&full)
            .iter()
            .find_map(|(_, p)| {
                let p = String::from_utf8_lossy(p);
                let from = p.find("<Contents>")?;
                let to = p[from..].find("</Contents>")? + from + "</Contents>".len();
                Some(p[from..to].to_string())
            })
            .unwrap();
        let mut seen = 0;
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in parts(&linked) {
            let mut text = String::from_utf8(bytes).unwrap();
            let images: Vec<usize> = text.match_indices("<Image ").map(|(at, _)| at).collect();
            for at in images {
                if seen == embedded {
                    let tag = text[at..].find('>').unwrap() + at + 1;
                    text.insert_str(tag, &format!("<Properties>{contents}</Properties>"));
                }
                seen += 1;
            }
            // The package's first entry is its type, stored as it is.
            let method = if name == "mimetype" { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
            out.start_file(name, zip::write::SimpleFileOptions::default().compression_method(method)).unwrap();
            std::io::Write::write_all(&mut out, text.as_bytes()).unwrap();
        }
        assert_eq!(seen, 2);
        o.package = out.finish().unwrap().into_inner();
        std::fs::write(o.dir.join("in.idml"), &o.package).unwrap();
        o.session = Session::new();
        o.session.execute("file.open", &json!({"path": o.dir.join("in.idml")})).unwrap();
        assert_eq!(o.session.doc().unwrap().doc.assets.len(), 1);

        o.type_into_a_story();
        let (_, result) = o.export(json!({}));
        assert_eq!(result["original"], json!({"kept": true, "patchedStories": 1}), "{embedded}: {result}");
    }
}
