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
fn the_preflight_switch_written_by_a_save_is_no_edit() {
    let mut o = Opened::new("preflight-switch");
    o.session.execute("preflight.setOn", &json!({"on": false})).unwrap();
    o.session.execute("file.saveAs", &json!({"path": o.dir.join("saved.designcraft")})).unwrap();
    let (out, result) = o.export(json!({}));
    assert!(out == o.package, "{result}");
    assert_eq!(result["original"], json!({"kept": true, "patchedStories": 0}), "{result}");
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
        if change == "replaced" {
            // The replacement is output data, not a document edit. Require the exact new
            // bytes at both placements and every other byte of every part unchanged.
            let data = designcraft_idml::base64_encode(&std::fs::read(&image).unwrap());
            let contents = format!("<Contents><![CDATA[{data}]]></Contents>");
            let mut restored = parts(&out);
            let mut copies = 0;
            for (_, part) in &mut restored {
                let xml = std::str::from_utf8(part).unwrap();
                copies += xml.matches(&contents).count();
                *part = xml.replace(&contents, "").into_bytes();
            }
            assert_eq!(copies, 2);
            let expected = replace_xml(&o.package, "StoredState=\"Normal\"", "StoredState=\"Embedded\"");
            assert!(restored == parts(&expected), "{change}");
            assert!(result["warnings"].to_string().contains("has changed"));
        } else {
            assert!(out == o.package, "{change}");
        }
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

/// The `<Contents>` element of the first graphic a package embeds.
fn contents(package: &[u8]) -> String {
    parts(package)
        .iter()
        .find_map(|(_, p)| {
            let p = String::from_utf8_lossy(p);
            let from = p.find("<Contents>")?;
            let to = p[from..].find("</Contents>")? + from + "</Contents>".len();
            Some(p[from..to].to_string())
        })
        .unwrap()
}

/// `linked`, a package that only links its files, with `embedded[n]` put into its `n`th graphic.
/// With `bare`, its links are file names without a folder.
fn mixed(linked: &[u8], embedded: &[Option<&str>], bare: bool) -> Vec<u8> {
    let mut seen = 0;
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in parts(linked) {
        let mut text = String::from_utf8(bytes).unwrap();
        let images: Vec<usize> = text.match_indices("<Image ").map(|(at, _)| at).collect();
        let first = seen;
        seen += images.len();
        // From the last one, so that an insertion doesn't move the ones still to come.
        for (n, at) in images.into_iter().enumerate().rev() {
            if let Some(Some(contents)) = embedded.get(first + n) {
                let tag = text[at..].find('>').unwrap() + at + 1;
                text.insert_str(tag, &format!("<Properties>{contents}</Properties>"));
            }
        }
        if bare {
            const URI: &str = "LinkResourceURI=\"";
            let links: Vec<usize> = text.match_indices(URI).map(|(at, _)| at + URI.len()).collect();
            for from in links.into_iter().rev() {
                let to = from + text[from..].find('"').unwrap();
                let slash = from + text[from..to].rfind('/').unwrap() + 1;
                text.replace_range(from..slash, "");
            }
        }
        // The package's first entry is its type, stored as it is.
        let method = if name == "mimetype" { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
        out.start_file(name, zip::write::SimpleFileOptions::default().compression_method(method)).unwrap();
        std::io::Write::write_all(&mut out, text.as_bytes()).unwrap();
    }
    assert_eq!(seen, embedded.len());
    out.finish().unwrap().into_inner()
}

/// A package, with and without its files embedded, of a story with `images` anchored in it in order.
fn anchored_images(images: &[std::path::PathBuf]) -> (Vec<u8>, Vec<u8>) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": "abcdef"})).unwrap();
    s.execute("frame.create", &json!({"rect": [72, 420, 500, 480], "content": "text", "text": "A story with no graphics"})).unwrap();
    for (n, image) in images.iter().enumerate() {
        let placed = s.execute("file.place", &json!({"path": image, "x": 0, "y": 500, "width": 72})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [placed["id"]], "story": frame["story"], "pos": n * 4})).unwrap();
    }
    let package = |embed_images| {
        designcraft_idml::export_idml_with(&s.doc().unwrap().doc, &designcraft_idml::ExportOptions { embed_images, ..Default::default() })
    };
    (package(true), package(false))
}

impl Opened {
    /// Opens `package` instead of the one made so far.
    fn reopen(&mut self, package: Vec<u8>) {
        std::fs::write(self.dir.join("in.idml"), &package).unwrap();
        self.package = package;
        self.session = Session::new();
        self.session.execute("file.open", &json!({"path": self.dir.join("in.idml")})).unwrap();
    }

    /// The images the story's anchored graphics show, as their pixel sizes, in order.
    fn anchored_sizes(&mut self) -> Vec<u32> {
        let doc = &self.session.doc().unwrap().doc;
        let story = doc.stories.values().find(|s| !s.objects.is_empty()).unwrap();
        story.objects.iter().map(|o| doc.assets[&o.item.graphic().unwrap().asset].pixels.unwrap().0).collect()
    }
}

/// Types into another story than the anchored one, and exports over the original.
fn export_after_typing_elsewhere(o: &mut Opened) -> Value {
    let doc = &o.session.doc().unwrap().doc;
    let story = doc.stories.iter().filter(|(_, s)| s.objects.is_empty()).max_by_key(|(_, s)| s.text.len()).map(|(id, _)| id.0).unwrap();
    o.session.execute("story.replaceRange", &json!({"story": story, "start": 0, "end": 0, "text": "Changed "})).unwrap();
    o.export(json!({})).1
}

/// One image anchored in a story and placed in a table cell of it, one of the two holding the image
/// itself and the other only linking the file: opening keeps an embedded and a linked graphic.
#[test]
fn an_embedded_and_a_linked_copy_of_one_file_inside_a_story_stay_as_opened() {
    for (embedded, bare) in [(0, false), (1, false), (0, true), (1, true)] {
        let mut o = Opened::new(&format!("mixed-{embedded}-{bare}"));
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

        let package = |embed_images| {
            designcraft_idml::export_idml_with(&s.doc().unwrap().doc, &designcraft_idml::ExportOptions { embed_images, ..Default::default() })
        };
        let (full, linked) = (package(true), package(false));
        let contents = contents(&full);
        let mut copies = [None; 2];
        copies[embedded] = Some(contents.as_str());
        o.reopen(mixed(&linked, &copies, bare));
        assert_eq!(o.session.doc().unwrap().doc.assets.len(), 2);

        o.type_into_a_story();
        let (_, result) = o.export(json!({}));
        assert_eq!(result["original"], json!({"kept": true, "patchedStories": 1}), "{embedded} {bare}: {result}");
    }
}

/// Links that are bare file names name no folder until the files are found: three files, two of
/// them alike, stay three graphics when read again.
#[test]
fn images_linked_by_file_name_stay_apart_or_together_as_opened() {
    let mut o = Opened::new("bare");
    let images = ["a.png", "b.png", "c.png"].map(|name| o.dir.join(name));
    for (image, side) in images.iter().zip([2, 40, 2]) {
        write_png(image, side);
    }
    let (_, linked) = anchored_images(&images);
    o.reopen(mixed(&linked, &[None; 3], true));
    assert_eq!(o.session.doc().unwrap().doc.assets.len(), 3);
    assert_eq!(o.anchored_sizes(), [2, 40, 2]);

    let result = export_after_typing_elsewhere(&mut o);
    assert_eq!(result["original"], json!({"kept": true, "patchedStories": 1}), "{result}");
}

/// Two different embedded images under one link, and a link to the file the second copies: the
/// three stay apart, each showing its own image, when read again.
#[test]
fn a_linked_copy_stays_apart_from_the_embedded_images_under_its_link() {
    let mut o = Opened::new("copy");
    let image = o.dir.join("logo.png");
    let [first, second] = [2, 40].map(|side| {
        write_png(&image, side);
        contents(&anchored_images(std::slice::from_ref(&image)).0)
    });
    let (_, linked) = anchored_images(&[image.clone(), image.clone(), image.clone()]);
    o.reopen(mixed(&linked, &[Some(&first), Some(&second), None], false));
    assert_eq!(o.session.doc().unwrap().doc.assets.len(), 3);
    assert_eq!(o.anchored_sizes(), [2, 40, 40]);

    let result = export_after_typing_elsewhere(&mut o);
    assert_eq!(result["original"], json!({"kept": true, "patchedStories": 1}), "{result}");
}

/// One file linked under two spellings inside a story: opening resolves both to the one file and
/// makes one graphic of them, so reading the package again must too.
#[test]
fn two_spellings_of_one_link_inside_a_story_stay_one_graphic() {
    let mut o = Opened::new("spellings");
    let image = o.dir.join("logo.png");
    let alias = o.dir.join("other.png");
    write_png(&image, 2);
    write_png(&alias, 2);
    let (_, linked) = anchored_images(&[image.clone(), alias.clone()]);
    std::fs::remove_file(&alias).unwrap();
    // The second link names a folder that isn't there; the file is found beside the package.
    o.reopen(relinked(&linked, "other.png", "elsewhere/logo.png"));
    assert_eq!(o.session.doc().unwrap().doc.assets.len(), 1);

    let result = export_after_typing_elsewhere(&mut o);
    assert_eq!(result["original"], json!({"kept": true, "patchedStories": 1}), "{result}");
}

/// `package` with the link ending in `name` naming `uri_end` instead.
fn relinked(package: &[u8], name: &str, uri_end: &str) -> Vec<u8> {
    replace_xml(package, &format!("/{name}\""), &format!("/{uri_end}\""))
}

fn replace_xml(package: &[u8], from: &str, to: &str) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (part, bytes) in parts(package) {
        let text = String::from_utf8(bytes).unwrap().replace(from, to);
        // The package's first entry is its type, stored as it is.
        let method = if part == "mimetype" { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
        out.start_file(part, zip::write::SimpleFileOptions::default().compression_method(method)).unwrap();
        std::io::Write::write_all(&mut out, text.as_bytes()).unwrap();
    }
    out.finish().unwrap().into_inner()
}

/// An extra entry stands for data the importer has no model for.
fn open_in_idml_mode(name: &str) -> Opened {
    let mut o = Opened::new(name);
    let mut zip = zip::ZipWriter::new_append(std::io::Cursor::new(o.package.clone())).unwrap();
    zip.start_file("Extras/private.xml", zip::write::SimpleFileOptions::default()).unwrap();
    std::io::Write::write_all(&mut zip, b"<extra/>").unwrap();
    o.package = zip.finish().unwrap().into_inner();
    let file = o.dir.join("in.idml");
    std::fs::write(&file, &o.package).unwrap();
    o.session = Session::new();
    o.session.prefs.save_format = designcraft_engine::SaveFormat::Idml;
    o.session.execute("file.open", &json!({"path": file})).unwrap();
    o
}

#[test]
fn plain_idml_save_accounts_for_unimported_parts_and_keeps_the_export_source() {
    let mut o = open_in_idml_mode("plain-save");
    o.type_into_a_story();
    let saved = o.session.execute("file.save", &json!({})).unwrap();
    let disk = std::fs::read(o.dir.join("in.idml")).unwrap();
    let (out, result) = o.export(json!({}));
    assert_eq!(result["original"]["kept"], true);
    let has_extra = |bytes: &[u8]| parts(bytes).iter().any(|(name, data)| name == "Extras/private.xml" && data == b"<extra/>");
    assert!(has_extra(&out));
    assert!(has_extra(&disk) || saved["warnings"].to_string().contains("original IDML package"), "{saved}");
}

#[test]
fn idml_copies_say_they_may_omit_unimported_parts() {
    let mut o = open_in_idml_mode("copies");
    let copy = o.dir.join("copy.idml");
    let saved = o.session.execute("file.saveACopy", &json!({"path": copy})).unwrap();
    assert!(!parts(&std::fs::read(&copy).unwrap()).iter().any(|(name, _)| name == "Extras/private.xml"));
    assert!(saved["warnings"].to_string().contains("original IDML package"), "{saved}");
    let native = o.session.execute("file.saveACopy", &json!({"path": o.dir.join("copy.designcraft")})).unwrap();
    assert!(!native["warnings"].to_string().contains("original IDML package"), "{native}");
    let packaged = o.session.execute("file.package", &json!({"dir": o.dir.join("package")})).unwrap();
    assert!(packaged["warnings"].to_string().contains("original IDML package"), "{packaged}");
    let without = o.session.execute("file.package", &json!({"dir": o.dir.join("no-idml"), "idml": false})).unwrap();
    assert!(!without["warnings"].to_string().contains("original IDML package"), "{without}");
    assert!(std::fs::read(o.dir.join("in.idml")).unwrap() == o.package);
}

#[test]
fn reverting_idml_exports_the_package_now_on_disk() {
    let mut o = open_in_idml_mode("revert");
    o.type_into_a_story();
    let (updated, _) = o.export(json!({}));
    assert!(updated != o.package);
    std::fs::write(o.dir.join("in.idml"), &updated).unwrap();
    o.session.execute("file.revert", &json!({})).unwrap();
    let (out, result) = o.export(json!({}));
    assert_eq!(result["original"]["kept"], true, "warnings: {}", result["warnings"]);
    assert!(out == updated);
}

#[test]
fn exported_links_reopen_away_from_the_source_package() {
    let mut source = Opened::with_linked_image("portable-source");
    let destination = Opened::new("portable-destination");
    let image = source.dir.join("logo.png");
    let expected = std::fs::read(&image).unwrap();
    // Remove the image before reopening so an absolute link cannot mask a missing embed.
    let export = |o: &mut Opened, name: &str, mut params: Value| {
        let path = destination.dir.join(name);
        params["path"] = json!(path);
        let report = o.session.execute("file.exportIdml", &params).unwrap();
        (path, report)
    };
    let default = export(&mut source, "default.idml", json!({}));
    source.type_into_a_story();
    let explicit = export(&mut source, "true.idml", json!({"embedImages": true}));
    let linked = export(&mut source, "false.idml", json!({"embedImages": false}));
    std::fs::remove_file(image).unwrap();
    source.reopen(source.package.clone());
    let missing = export(&mut source, "missing.idml", json!({}));
    for ((path, report), embed) in [(default, true), (explicit, true), (linked, false), (missing, false)] {
        let mut reopened = Session::new();
        reopened.execute("file.open", &json!({"path": path})).unwrap();
        let doc = &reopened.doc().unwrap().doc;
        let mut count = 0;
        for graphic in doc.placed_items().into_iter().filter_map(|item| item.graphic()) {
            let asset = &doc.assets[&graphic.asset];
            if asset.name != "logo.png" {
                continue;
            }
            if embed {
                assert_eq!(asset.data.embedded_bytes().map(|b| b.as_slice()), Some(expected.as_slice()), "{path:?}: {report}");
            } else {
                assert!(asset.link.as_deref().is_some_and(|p| p.ends_with("logo.png")), "{path:?}");
                assert!(asset.data.embedded_bytes().is_none_or(|b| b.is_empty()), "{path:?}");
            }
            count += 1;
        }
        assert_eq!(count, 2, "{path:?}");
        if path.ends_with("false.idml") {
            assert_eq!(report["original"]["kept"], false);
        } else {
            assert_eq!(report["original"]["kept"], true, "{report}");
        }
    }
}

#[test]
fn an_unpatchable_link_rebuilds_with_a_preservation_notice() {
    let mut source = Opened::with_linked_image("unpatchable");
    let image = std::fs::read(source.dir.join("logo.png")).unwrap();
    // A valid alternative spelling outside the byte patcher's supported form.
    source.reopen(replace_xml(&source.package, "StoredState=\"Normal\"", "StoredState='Normal'"));
    let (bytes, result) = source.export(json!({}));
    assert_eq!(result["original"]["kept"], false);
    let warnings = result["warnings"].to_string();
    assert!(warnings.contains("original IDML package is not preserved") && warnings.contains("embedding linked images"), "{warnings}");
    let doc = designcraft_idml::import_idml(&bytes).unwrap();
    let graphics: Vec<_> =
        doc.placed_items().into_iter().filter_map(|item| item.graphic()).filter(|g| doc.assets[&g.asset].name == "logo.png").collect();
    assert_eq!(graphics.len(), 2);
    for g in graphics {
        assert_eq!(doc.assets[&g.asset].data.embedded_bytes().unwrap().as_slice(), image);
    }
}

/// `package` with the text of each entry passed through `edit`.
fn repacked(package: &[u8], edit: impl Fn(&str, String) -> String) -> Vec<u8> {
    use std::io::Write;
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in parts(package) {
        let method = if name == "mimetype" { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
        out.start_file(name.clone(), zip::write::SimpleFileOptions::default().compression_method(method)).unwrap();
        out.write_all(edit(&name, String::from_utf8(bytes).unwrap()).as_bytes()).unwrap();
    }
    out.finish().unwrap().into_inner()
}

fn open_package(o: &mut Opened, package: Vec<u8>) {
    std::fs::write(o.dir.join("in.idml"), &package).unwrap();
    o.session = Session::new();
    o.session.execute("file.open", &json!({"path": o.dir.join("in.idml")})).unwrap();
    o.package = package;
}

/// The designmap may write a part's name other than the archive does; images are still embedded
/// into that entry.
#[test]
fn linked_images_are_embedded_in_parts_the_designmap_names_loosely() {
    for (i, loose) in ["spreads/", "./Spreads/"].into_iter().enumerate() {
        let mut o = Opened::with_linked_image(&format!("loose-parts-{i}"));
        let package =
            repacked(&o.package, |name, text| if name == "designmap.xml" { text.replace("src=\"Spreads/", &format!("src=\"{loose}")) } else { text });
        assert!(package != o.package);
        open_package(&mut o, package);
        let (out, result) = o.export(json!({}));
        assert_eq!(result["original"]["kept"], true, "{loose}: {result}");
        assert!(differing(&o.package, &out).iter().all(|n| n.starts_with("Spreads/")), "{loose}");
        assert!(!differing(&o.package, &out).is_empty(), "{loose}");
    }
}

/// When embedding is refused and the package is rebuilt, a linked file that is gone is still named.
#[test]
fn a_rebuilt_export_still_names_a_linked_file_that_is_gone() {
    let mut o = Opened::with_linked_image("rebuilt-gone");
    let other = o.dir.join("other.png");
    write_png(&other, 3);
    o.session.execute("file.place", &json!({"path": other, "x": 0, "y": 100, "width": 72})).unwrap();
    let (package, _) = o.export(json!({"rewrite": true, "embedImages": false}));
    // A single-quoted attribute on the second image's link: it can't be embedded in place.
    let package = repacked(&package, |_, mut text| {
        if let Some(start) = text.find("other.png").and_then(|at| text[..at].rfind("<Link ")) {
            text.insert_str(start + "<Link ".len(), "X='1' ");
        }
        text
    });
    open_package(&mut o, package);
    std::fs::remove_file(o.dir.join("logo.png")).unwrap();
    let (_, result) = o.export(json!({}));
    assert_eq!(result["original"]["kept"], false, "{result}");
    let warnings = result["warnings"].as_array().unwrap();
    let gone = "the linked file `logo.png` is unavailable and was left as a link";
    assert_eq!(warnings.iter().filter(|w| *w == gone).count(), 1, "{warnings:?}");
    assert!(!warnings.iter().any(|w| w.as_str().unwrap().contains("`other.png`")), "{warnings:?}");
}

/// Every way of rebuilding the package names a placed linked file that is gone, once, and none
/// of them names a file that is there.
#[test]
fn every_rebuilt_export_names_a_linked_file_that_is_gone_once() {
    let gone = "the linked file `logo.png` is unavailable and was left as a link";
    let named = |result: &Value| {
        result["warnings"].as_array().unwrap().iter().filter(|w| w.as_str().unwrap().contains("`logo.png`")).cloned().collect::<Vec<_>>()
    };
    let rebuilds = [("asked", json!({"rewrite": true})), ("links", json!({"embedImages": false})), ("unpatchable", json!({}))];
    for (name, params) in rebuilds {
        let mut o = Opened::with_linked_image(&format!("gone-{name}"));
        if name == "unpatchable" {
            o.session.execute("layout.pages.insert", &json!({})).unwrap();
        }
        let (_, result) = o.export(params.clone());
        assert_eq!(result["original"]["kept"], false, "{name}: {result}");
        assert!(named(&result).is_empty(), "{name}: {result}");
        std::fs::remove_file(o.dir.join("logo.png")).unwrap();
        let (_, result) = o.export(params);
        assert_eq!(named(&result), [json!(gone)], "{name}: {result}");
    }
}

/// A file that was already gone when the package was opened is named by a rebuild too.
#[test]
fn a_rebuilt_export_names_a_linked_file_that_was_gone_at_opening() {
    let mut o = Opened::with_linked_image("gone-at-open");
    std::fs::remove_file(o.dir.join("logo.png")).unwrap();
    let package = o.package.clone();
    open_package(&mut o, package);
    let (_, result) = o.export(json!({"rewrite": true}));
    let gone = json!("the linked file `logo.png` is unavailable and was left as a link");
    assert_eq!(result["warnings"].as_array().unwrap().iter().filter(|w| **w == gone).count(), 1, "{result}");
}
