use serde_json::json;

use crate::Session;

fn unzip(b64: &str) -> zip::ZipArchive<std::io::Cursor<Vec<u8>>> {
    zip::ZipArchive::new(std::io::Cursor::new(super::super::file::base64_decode(b64))).unwrap()
}

fn read(z: &mut zip::ZipArchive<std::io::Cursor<Vec<u8>>>, name: &str) -> String {
    let mut s = String::new();
    std::io::Read::read_to_string(&mut z.by_name(name).unwrap(), &mut s).unwrap();
    s
}

/// Split Document is stored with the document as one undo step, follows a renamed style, and
/// an export can override it without storing its own.
#[test]
fn epub_split_document_setting() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "One\nText\nTwo\nMore"})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Chapter"})).unwrap();
    for at in [0, 9] {
        s.execute("text.select", &json!({"story": sid, "anchor": at, "focus": at})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Chapter"})).unwrap();
    }
    let files = |s: &mut Session, p: serde_json::Value| {
        let mut z = unzip(s.execute("file.exportEpub", &p).unwrap()["base64"].as_str().unwrap());
        (1..).take_while(|n| z.by_name(&if *n == 1 { "OEBPS/content.xhtml".into() } else { format!("OEBPS/content{n}.xhtml") }).is_ok()).count()
    };
    assert_eq!(s.execute("document.epubSplit", &json!({})).unwrap()["split"], "off");
    assert_eq!(files(&mut s, json!({})), 1, "one content file by default");
    assert!(s.execute("document.epubSplit", &json!({"split": {"style": "Nope"}})).is_err());
    assert!(s.execute("document.epubSplit", &json!({"split": "h1"})).is_err());
    assert!(s.execute("file.exportEpub", &json!({"split": {"style": "Nope"}})).is_err());
    assert_eq!(s.execute("document.epubSplit", &json!({"split": {"style": "Chapter"}})).unwrap()["split"], json!({"style": "Chapter"}));
    assert_eq!(files(&mut s, json!({})), 2);
    assert_eq!(files(&mut s, json!({"split": "off"})), 1);
    assert_eq!(s.doc().unwrap().doc.settings.epub_split, designcraft_doc::EpubSplit::Style("Chapter".into()), "the override isn't stored");
    s.execute("style.paragraph.edit", &json!({"name": "Chapter", "rename": "Part"})).unwrap();
    assert_eq!(s.execute("document.epubSplit", &json!({})).unwrap()["split"], json!({"style": "Part"}));
    assert_eq!(files(&mut s, json!({})), 2);
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.execute("document.epubSplit", &json!({})).unwrap()["split"], "off");
}

#[test]
fn object_export_options() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    // A plain rectangle rasterised for EPUB, centred, after a page break.
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 200, 200], "shape": "ellipse"})).unwrap();
    s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [r["id"]]})).unwrap();
    s.execute("object.exportOptions", &json!({"ids": [r["id"]], "rasterize": true, "align": "center", "pageBreakBefore": true, "altText": "A dot"}))
        .unwrap();
    let e = s.execute("file.exportEpub", &json!({})).unwrap();
    let mut z = unzip(e["base64"].as_str().unwrap());
    let x = read(&mut z, "OEBPS/content.xhtml");
    assert!(x.contains("<figure style=\"text-align:center;page-break-before:always;break-before:page;\"><img") && x.contains("alt=\"A dot\""), "{x}");
    // Tagged PDF: an artifact object adds no figure.
    let pdf = |s: &mut Session| {
        String::from_utf8_lossy(&super::super::file::base64_decode(
            s.execute("file.exportPdf", &json!({"tagged": true})).unwrap()["base64"].as_str().unwrap(),
        ))
        .matches("/S/Figure")
        .count()
    };
    let figures = pdf(&mut s);
    s.execute("object.exportOptions", &json!({"ids": [r["id"]], "artifact": true})).unwrap();
    assert!(pdf(&mut s) < figures);
}

#[test]
fn epub_cover_and_fixed_layout() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "Page one words", "caret": false})).unwrap();
    let r = s.execute("file.exportEpub", &json!({"cover": true})).unwrap();
    assert_eq!(r["warnings"], json!([]), "no images, nothing to report");
    let mut z = unzip(r["base64"].as_str().unwrap());
    let opf = read(&mut z, "OEBPS/content.opf");
    assert!(opf.contains("cover-image") && opf.contains("<itemref idref=\"cover\"/>"));
    assert!(z.by_name("OEBPS/images/cover.png").is_ok());
    let r = s.execute("file.exportFixedEpub", &json!({})).unwrap();
    assert_eq!(r["pages"], 2);
    let mut z = unzip(r["base64"].as_str().unwrap());
    let opf = read(&mut z, "OEBPS/content.opf");
    assert!(opf.contains("rendition:layout\">pre-paginated") && opf.contains("page2.xhtml"));
    let p1 = read(&mut z, "OEBPS/page1.xhtml");
    assert!(p1.contains("width=612, height=792") && p1.contains("Page one words"), "{p1}");
}

#[test]
fn fixed_epub_checks_printing_only_on_the_requested_page() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "First page", "caret": false})).unwrap();
    let d = &s.doc().unwrap().doc;
    let mut calls = 0;
    let mut prints = |id| {
        calls += 1;
        d.item_prints(id)
    };
    assert!(super::formats::page_text(d, &s.cache, 0, &mut prints).as_str().contains("First page"));
    assert!(super::formats::page_text(d, &s.cache, 1, prints).as_str().is_empty());
    assert_eq!(calls, 1);
}

/// Fixed-layout page text leaves out frames in a multi-state object's inactive states.
#[test]
fn fixed_epub_text_skips_inactive_states() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let a = s.execute("frame.create", &json!({"rect": [72, 72, 200, 100], "content": "text", "text": "Active words", "caret": false})).unwrap()["id"]
        .as_u64()
        .unwrap();
    let b =
        s.execute("frame.create", &json!({"rect": [72, 300, 200, 100], "content": "text", "text": "Inactive words", "caret": false})).unwrap()["id"]
            .as_u64()
            .unwrap();
    s.execute("states.create", &json!({"ids": [a, b]})).unwrap();
    let r = s.execute("file.exportFixedEpub", &json!({})).unwrap();
    let mut z = unzip(r["base64"].as_str().unwrap());
    let p1 = read(&mut z, "OEBPS/page1.xhtml");
    assert!(p1.contains("Active words") && !p1.contains("Inactive words"), "{p1}");
}

/// #775: the fallback follows the font's class, and embedFonts packages the stylesheet's fonts
/// (and reports those it can't).
#[test]
fn epub_font_fallbacks_and_embedding() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Sans", "chars": {"fontFamily": "Source Sans 3", "fontStyle": "Regular"}})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Gone", "chars": {"fontFamily": "No Such Font Family", "fontStyle": "Regular"}})).unwrap();
    s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "Words", "caret": false})).unwrap();
    let r = s.execute("file.exportEpub", &json!({})).unwrap();
    let mut z = unzip(r["base64"].as_str().unwrap());
    let css = read(&mut z, "OEBPS/style.css");
    assert!(css.contains("font-family: \"Source Sans 3\", sans-serif;"), "{css}");
    assert!(!css.contains("@font-face") && r["warnings"] == json!([]), "nothing embedded unless asked");
    let r = s.execute("file.exportEpub", &json!({"embedFonts": true})).unwrap();
    let mut z = unzip(r["base64"].as_str().unwrap());
    let css = read(&mut z, "OEBPS/style.css");
    assert!(css.contains("@font-face { font-family: \"Source Sans 3\"; src: url(\"fonts/"), "{css}");
    let opf = read(&mut z, "OEBPS/content.opf");
    let font = opf.split("href=\"fonts/").nth(1).and_then(|r| r.split('"').next()).map(|n| format!("OEBPS/fonts/{n}"));
    assert!(font.as_ref().is_some_and(|f| z.by_name(f).is_ok_and(|e| e.size() > 1000)), "{opf}");
    let warnings = r["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("No Such Font Family")), "{warnings:?}");
    let html = s.execute("file.exportHtml", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    assert!(html.contains("\"Source Sans 3\", sans-serif;"));
}

/// A font whose licence allows embedding bitmaps only (fsType bit 9) is not packaged whole,
/// and a Semibold style asks for the Semibold face's weight, not Bold's.
#[test]
fn epub_embedding_follows_bitmap_only_licences_and_weights() {
    use designcraft_fonts::testing::{font_with, with_fs_type};
    const BITMAP: &str = "DocFont Epub Bitmap Only";
    for fs_type in [0x0200, 0x0208] {
        designcraft_fonts::FontDb::global().add_font(with_fs_type(font_with(&format!("{BITMAP} {fs_type:04x}"), &['W']).unwrap(), fs_type).unwrap());
    }
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    for fs_type in [0x0200, 0x0208] {
        let family = format!("{BITMAP} {fs_type:04x}");
        s.execute("style.paragraph.create", &json!({"name": family, "chars": {"fontFamily": family, "fontStyle": "Regular"}})).unwrap();
    }
    s.execute("style.paragraph.create", &json!({"name": "Semi", "chars": {"fontFamily": "Source Sans 3", "fontStyle": "Semibold"}})).unwrap();
    s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "Words", "caret": false})).unwrap();
    let r = s.execute("file.exportEpub", &json!({"embedFonts": true})).unwrap();
    let mut z = unzip(r["base64"].as_str().unwrap());
    let css = read(&mut z, "OEBPS/style.css");
    assert!(!css.contains(&format!("@font-face {{ font-family: \"{BITMAP}")), "{css}");
    let warnings = r["warnings"].to_string();
    for fs_type in [0x0200, 0x0208] {
        assert!(warnings.contains(&format!("{BITMAP} {fs_type:04x} Regular`: its licence doesn't allow embedding")), "{warnings}");
    }
    let semi = css.lines().find(|l| l.contains(".semi {")).unwrap_or_default();
    assert!(semi.contains("font-weight: 600;"), "{css}");
}

/// #771, #773: a cover image file and an identifier through the command; the package's
/// modified time is the export's.
#[test]
fn epub_cover_image_file_and_identifier() {
    let dir = std::env::temp_dir().join(format!("dc-epub-cover-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let jpg = dir.join("cover.jpg");
    std::fs::write(&jpg, [0xFF, 0xD8, 0xFF, 0xE0, 0, 16]).unwrap();
    let bad = dir.join("cover.txt");
    std::fs::write(&bad, b"not an image").unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "Words", "caret": false})).unwrap();
    let r = s.execute("file.exportEpub", &json!({"coverImage": jpg.to_str().unwrap(), "identifier": "urn:isbn:9780000000002"})).unwrap();
    let mut z = unzip(r["base64"].as_str().unwrap());
    let opf = read(&mut z, "OEBPS/content.opf");
    assert!(opf.contains("<dc:identifier id=\"bookid\">urn:isbn:9780000000002</dc:identifier>"), "{opf}");
    assert!(opf.contains("href=\"images/cover.jpg\" media-type=\"image/jpeg\""), "{opf}");
    assert!(!opf.contains("2026-01-01T00:00:00Z"), "the export time, not a fixed date: {opf}");
    assert!(z.by_name("OEBPS/images/cover.jpg").is_ok());
    assert!(s.execute("file.exportEpub", &json!({"coverImage": bad.to_str().unwrap()})).is_err());
    std::fs::remove_dir_all(&dir).ok();
}

/// The color spaces of every image XObject in `pdf`, as the families and colorant names.
fn image_spaces(pdf: &[u8]) -> Vec<String> {
    use hayro_syntax::object::{Name, Object};
    let file = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
    file.objects()
        .into_iter()
        .filter_map(|o| o.into_stream())
        .filter(|s| s.dict().get::<Name<'_>>(b"Subtype").is_some_and(|n| n.as_ref() == b"Image"))
        .filter_map(|s| match s.dict().get::<Object<'_>>(b"ColorSpace")? {
            Object::Name(n) => Some(n.as_str().to_string()),
            Object::Array(a) => {
                let mut it = a.iter::<Object<'_>>();
                let family = it.next()?.into_name()?.as_str().to_string();
                let names = match it.next() {
                    Some(Object::Array(n)) => n.iter::<Name<'_>>().map(|n| n.as_str().to_string()).collect::<Vec<_>>().join(" "),
                    Some(Object::Name(n)) => n.as_str().to_string(),
                    _ => String::new(),
                };
                Some(format!("{family} {names}"))
            }
            _ => None,
        })
        .collect()
}

/// The (Black, Gold) samples of every flattened DeviceN image that has both colorants.
fn black_and_gold(pdf: &[u8]) -> Vec<(u8, u8)> {
    use hayro_syntax::object::{Array, Name, Object};
    let file = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
    let mut out = Vec::new();
    for st in file.objects().into_iter().filter_map(|o| o.into_stream()) {
        let d = st.dict();
        if d.get::<Name<'_>>(b"Subtype").is_none_or(|n| n.as_ref() != b"Image") || d.get::<i32>(b"BitsPerComponent") != Some(8) {
            continue;
        }
        let Some(cs) = d.get::<Array<'_>>(b"ColorSpace") else { continue };
        let mut it = cs.iter::<Object<'_>>();
        if it.next().and_then(|o| o.into_name()).is_none_or(|n| n.as_ref() != b"DeviceN") {
            continue;
        }
        let Some(Object::Array(names)) = it.next() else { continue };
        let names: Vec<String> = names.iter::<Name<'_>>().map(|n| n.as_str().to_string()).collect();
        let (Some(k), Some(g)) = (names.iter().position(|n| n == "Black"), names.iter().position(|n| n == "Gold")) else { continue };
        let data = st.decoded().unwrap();
        out.extend(data.chunks(names.len()).filter(|px| px.len() == names.len()).map(|px| (px[k], px[g])));
    }
    out
}

/// The shadow coverage gives the rendered pixel back when the PDF draws the object over the
/// shadow, also under a partly transparent object (an anti-aliased edge, a soft-alpha image).
#[test]
fn shadow_coverage_composites_back() {
    for a in (0..=255u32).step_by(15) {
        for s in (0..=255u32).step_by(15) {
            let over = |c: u32| a + (c * (255 - a) + 127) / 255;
            let with = over(s) as u8;
            let c = u32::from(super::shadow_coverage(with, a as u8));
            assert!(over(c).abs_diff(u32::from(with)) <= 1, "object {a}, shadow {s}: coverage {c}");
        }
    }
    assert_eq!(super::shadow_coverage(255, 255), 0);
    assert_eq!(super::shadow_coverage(10, 20), 0);
}

/// PDF/X-1a through craft-prepress: a soft drop shadow over a spot, a 50% object and a
/// knockout group leave no transparency and no RGB; the shadow is flattened in the page's
/// inks (Black over the spot), not exported as an RGB image of the object; text stays text and
/// overprint stays `/op`; `flatten` sets the resolution.
#[test]
fn x1a_export_flattens_in_inks() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("swatch.create", &json!({"name": "Gold", "color": {"c": 0, "m": 30, "y": 90, "k": 10}, "spot": true})).unwrap();
    let bg = s.execute("frame.create", &json!({"rect": [36, 36, 576, 756]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"ids": [bg], "swatch": "Gold"})).unwrap();
    let shadowed = s.execute("frame.create", &json!({"rect": [72, 72, 200, 200]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"ids": [shadowed], "swatch": "C=0 M=100 Y=0 K=0"})).unwrap();
    s.execute("object.dropShadow", &json!({"ids": [shadowed], "on": true, "distance": 8, "size": 6})).unwrap();
    let half = s.execute("frame.create", &json!({"rect": [300, 72, 400, 172]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"ids": [half], "swatch": "C=100 M=0 Y=0 K=0"})).unwrap();
    s.execute("object.opacity", &json!({"ids": [half], "opacity": 0.5})).unwrap();
    let a = s.execute("frame.create", &json!({"rect": [72, 300, 172, 400]})).unwrap()["id"].clone();
    let b = s.execute("frame.create", &json!({"rect": [122, 350, 222, 450]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"ids": [a, b], "swatch": "C=0 M=0 Y=100 K=0"})).unwrap();
    s.execute("object.opacity", &json!({"ids": [a, b], "opacity": 0.5})).unwrap();
    let g = s.execute("object.group", &json!({"ids": [a, b]})).unwrap()["id"].clone();
    s.execute("object.transparencyGroup", &json!({"ids": [g], "knockout": true})).unwrap();
    let op = s.execute("frame.create", &json!({"rect": [300, 300, 400, 400]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"ids": [op], "swatch": "C=0 M=100 Y=0 K=0"})).unwrap();
    s.execute("object.attributes", &json!({"ids": [op], "overprintFill": true})).unwrap();
    s.execute("frame.create", &json!({"rect": [72, 500, 400, 560], "content": "text", "text": "Live text", "caret": false})).unwrap();

    let r = s.execute("file.exportPdf", &json!({"standard": "x1a", "flatten": "low"})).unwrap();
    let pdf = super::super::file::base64_decode(r["base64"].as_str().unwrap());
    let text = String::from_utf8_lossy(&pdf).to_string();
    assert_eq!(designcraft_pdf::check_pdfx1a(&pdf), Vec::<String>::new());
    assert!(pdf.starts_with(b"%PDF-1.4") && text.contains("/GTS_PDFXVersion(PDF/X-1:2003)") && text.contains("/S/GTS_PDFX"));
    assert!(text.contains("/GTS_PDFXConformance(PDF/X-1a:2003)"), "the conformance level");
    let warnings = r["warnings"].to_string();
    assert!(!warnings.contains("soft effects"), "the shadow isn't an RGB image of the object: {warnings}");
    assert!(warnings.contains("at 72 ppi"), "{warnings}");
    let spaces = image_spaces(&pdf);
    assert!(spaces.iter().all(|cs| !cs.contains("RGB") && !cs.contains("ICC")), "{spaces:?}");
    assert!(spaces.iter().any(|cs| cs.starts_with("DeviceN") && cs.contains("Black") && cs.contains("Gold")), "the shadow over the spot: {spaces:?}");
    // The shadow multiplies: the spot stays at 100% where the shadow's black is.
    let shadowed: Vec<(u8, u8)> = black_and_gold(&pdf).into_iter().filter(|(k, _)| *k > 100).collect();
    assert!(!shadowed.is_empty(), "no shadow pixels");
    assert!(shadowed.iter().all(|(_, gold)| *gold >= 250), "the spot under the shadow: {:?}", &shadowed[..shadowed.len().min(8)]);
    assert!(text.contains("/op true") && text.contains("/OPM 1"), "overprint");
    assert!(text.contains("/FontFile"), "the text is still text");
    // The default resolution.
    let r = s.execute("file.exportPdf", &json!({"standard": "x1a"})).unwrap();
    assert!(r["warnings"].to_string().contains("at 300 ppi"), "{}", r["warnings"]);
}

#[test]
fn flattener_rasterises_spreads_with_transparency() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3})).unwrap();
    let id = s.execute("frame.create", &json!({"rect": [100, 100, 300, 300]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [id]})).unwrap();
    // Opaque: nothing to flatten.
    let r = s.execute("file.exportPdf", &json!({"flatten": "low"})).unwrap();
    assert!(r["warnings"].as_array().unwrap().iter().all(|w| !w.as_str().unwrap().contains("flattened")));
    s.execute("object.opacity", &json!({"ids": [id], "opacity": 0.5})).unwrap();
    // Text away from the transparency stays live text.
    s.execute("frame.create", &json!({"rect": [72, 400, 400, 450], "content": "text", "text": "Still vector", "caret": false})).unwrap();
    let r = s.execute("file.exportPdf", &json!({"flatten": "low"})).unwrap();
    let pdf = super::super::file::base64_decode(r["base64"].as_str().unwrap());
    assert!(String::from_utf8_lossy(&pdf).contains("/FontFile"), "the text is still text");
    assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("flattened: 1 ")), "{r}");
    assert_eq!(r["pages"], 3);
    let bytes = super::super::file::base64_decode(r["base64"].as_str().unwrap());
    assert_eq!(designcraft_render::pdf_page_count(&bytes), Some(3));
    // The document itself is untouched.
    assert!(s.doc().unwrap().doc.item(designcraft_doc::ItemId(id.as_u64().unwrap())).is_some());
    assert!(s.execute("file.exportPdf", &json!({"flatten": 5})).is_err());
    // Interactive view options land in the catalog and on the pages.
    let r = s.execute("file.exportPdf", &json!({"fullScreen": true, "pageLayout": "single", "view": "fitPage", "advanceSeconds": 5})).unwrap();
    let t = String::from_utf8_lossy(&super::super::file::base64_decode(r["base64"].as_str().unwrap())).to_string();
    assert!(
        t.contains("/PageMode/FullScreen") && t.contains("/PageLayout/SinglePage") && t.contains("/OpenAction[") && t.contains("/Dur 5.00"),
        "view options"
    );
    assert!(s.execute("file.exportPdf", &json!({"pageLayout": "sideways"})).is_err());
    // Unflattened, the page blends in the document's blend space (CMYK for print).
    let r = s.execute("file.exportPdf", &json!({})).unwrap();
    let text = String::from_utf8_lossy(&super::super::file::base64_decode(r["base64"].as_str().unwrap())).to_string();
    assert_eq!(text.matches("/S/Transparency/CS/DeviceCMYK").count(), 1, "only the page with transparency");
}

/// The flattener rasterises a spread for the parent items that show on it: parent A's
/// transparent item makes page 1 (using A) an image, but not page 2, whose parent B is based
/// on A with Show Parent Items off on B's page.
#[test]
fn flattener_judges_the_parent_items_that_show() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    s.execute("layout.parents.new", &json!({"prefix": "B"})).unwrap();
    let id = s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [100, 100, 300, 300]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [id]})).unwrap();
    s.execute("object.opacity", &json!({"ids": [id], "opacity": 0.5})).unwrap();
    s.execute("layout.parents.options", &json!({"parent": "B", "basedOn": "A"})).unwrap();
    s.execute("layout.pages.applyParent", &json!({"pages": [1], "parent": "B"})).unwrap();
    let flattened = |s: &mut Session| -> Vec<String> {
        let r = s.execute("file.exportPdf", &json!({"flatten": "low"})).unwrap();
        r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).filter(|w| w.contains("flattened")).map(str::to_string).collect()
    };
    assert!(flattened(&mut s).iter().any(|w| w.contains("flattened: 2 ")), "both pages show A's item: {:?}", flattened(&mut s));
    s.edit(|d, _| {
        std::sync::Arc::make_mut(&mut d.parents[1]).pages[0].show_parent_items = false;
        Ok(())
    })
    .unwrap();
    assert!(flattened(&mut s).iter().any(|w| w.contains("flattened: 1 ")), "{:?}", flattened(&mut s));
}

#[test]
fn objects_with_soft_effects_keep_their_text_wrap_in_pdf() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let text = "Words wrap around the objects on this page. ".repeat(60);
    let t = s.execute("frame.create", &json!({"rect": [36, 36, 576, 756], "content": "text", "text": text, "caret": false})).unwrap()["id"]
        .as_u64()
        .unwrap();
    // A feathered frame with a contour wrap of the frame itself.
    let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].clone();
    s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [a]})).unwrap();
    s.execute("object.textWrap", &json!({"ids": [a], "mode": "contour", "contour": "sameAsClipping", "offset": 6})).unwrap();
    // A feathered frame whose placed graphic has a bounding-box wrap.
    let png = designcraft_render::Rendered { width: 40, height: 40, pixels: vec![90; 40 * 40 * 4] }.to_png();
    let b = s.execute("frame.create", &json!({"rect": [300, 400, 400, 500]})).unwrap()["id"].as_u64().unwrap();
    s.execute("file.place", &json!({"base64": super::super::file::base64_encode(&png), "name": "a.png", "frame": b})).unwrap();
    s.execute("object.textWrap", &json!({"ids": [b], "content": true, "mode": "boundingBox", "offset": 6})).unwrap();
    s.execute("object.feather", &json!({"ids": [a, b], "width": 14})).unwrap();

    let d = &s.doc().unwrap().doc;
    let sid = d.item(designcraft_doc::ItemId(t)).and_then(|it| it.text_frame()).unwrap().story;
    let before = designcraft_compose::frame_specs(d, sid)[0].exclusions.clone();
    assert_eq!(before.len(), 2);
    let (fx, n) = super::rasterize_effects(d, &s.cache, &Default::default(), None);
    assert_eq!(n, 2);
    let fx = fx.unwrap();
    assert_eq!(designcraft_compose::frame_specs(&fx, sid)[0].exclusions, before);
    // The objects that keep the wrap don't print; their images do.
    let sp = &fx.spreads[0];
    assert_eq!(sp.items.iter().filter(|it| it.nonprinting).count(), 2);
    assert_eq!(sp.items.iter().filter(|it| !it.nonprinting && it.graphic().is_some()).count(), 2);
}

/// An object too big for a 300 ppi image keeps its soft shadow: it becomes an image at a lower
/// resolution, its shadow following the picture's transparency, not the frame's outline.
#[test]
fn an_oversized_shadowed_picture_is_an_image_shadowed_by_its_transparency() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 2400, "height": 2400})).unwrap();
    let mut pixels = Vec::new();
    for _ in 0..40 {
        for x in 0..40 {
            pixels.extend(if x < 20 { [0, 0, 0, 0] } else { [200, 40, 40, 255] });
        }
    }
    let png = designcraft_render::Rendered { width: 40, height: 40, pixels }.to_png();
    let f = s.execute("frame.create", &json!({"rect": [200, 200, 2200, 2200]})).unwrap()["id"].as_u64().unwrap();
    s.execute("file.place", &json!({"base64": super::super::file::base64_encode(&png), "name": "cut.png", "frame": f})).unwrap();
    s.execute("object.fit", &json!({"mode": "fillProportionally", "ids": [f]})).unwrap();
    s.execute("object.dropShadow", &json!({"ids": [f], "on": true, "distance": 0, "size": 20, "opacity": 1})).unwrap();

    let d = &s.doc().unwrap().doc;
    let frame = d.item(designcraft_doc::ItemId(f)).unwrap().bounds();
    let (fx, n) = super::rasterize_effects(d, &s.cache, &Default::default(), None);
    assert_eq!(n, 1, "the shadowed picture is an image");
    let fx = fx.unwrap();
    let it = fx.spreads[0].items.iter().find(|it| it.graphic().is_some()).unwrap();
    let g = it.graphic().unwrap();
    let to_px = (it.xf * g.xf).inverse();
    let bytes = fx.assets[&g.asset].data.embedded_bytes().unwrap().clone();
    let img = designcraft_images::decode_rgba(&bytes).unwrap();
    let covered = (it.xf * g.xf).transform_rect_bbox(designcraft_geom::Rect::new(0.0, 0.0, f64::from(img.width()), f64::from(img.height())));
    assert_eq!(covered.union(frame), covered, "the image covers the frame");
    let alpha = |x: f64, y: f64| {
        let p = to_px * designcraft_geom::Point::new(x, y);
        img.get_pixel(p.x as u32, p.y as u32)[3]
    };
    assert_eq!(alpha(600.0, 1200.0), 0, "no shadow under the picture's transparent half");
    assert_eq!(alpha(1800.0, 1200.0), 255, "the picture's opaque half");
}

/// A long, thin object is an image no wider than the renderer draws, so the PDF doesn't stretch
/// a cropped image across it.
#[test]
fn a_long_shadowed_strip_is_an_image_the_renderer_draws_whole() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let f = s.execute("frame.create", &json!({"rect": [0, 0, 20000, 4]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"ids": [f], "swatch": "[Black]"})).unwrap();
    s.execute("object.dropShadow", &json!({"ids": [f], "on": true, "distance": 2, "size": 2})).unwrap();

    let d = &s.doc().unwrap().doc;
    let (fx, n) = super::rasterize_effects(d, &s.cache, &Default::default(), None);
    assert_eq!(n, 1, "the shadowed strip is an image");
    let fx = fx.unwrap();
    let it = fx.spreads[0].items.iter().find(|it| it.graphic().is_some()).unwrap();
    let asset = &fx.assets[&it.graphic().unwrap().asset];
    let img = designcraft_images::decode_rgba(asset.data.embedded_bytes().unwrap()).unwrap();
    assert_eq!(Some((img.width(), img.height())), asset.pixels, "the image is the size its frame says");
}

/// The PDF writer draws a group's items with their level opacity and blend but not their soft
/// effects, so a group whose only effect is a child's Fill-level shadow is an effects image, and
/// the image takes in the shadow.
#[test]
fn a_group_whose_child_has_a_fill_shadow_is_an_effects_image() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [300, 100, 400, 200]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [a, b]})).unwrap();
    s.execute("object.effects", &json!({"ids": [a], "level": "fill", "effects": {"dropShadow": {"on": true, "distance": 30, "size": 10}}})).unwrap();
    let g = designcraft_doc::ItemId(s.execute("object.group", &json!({"ids": [a, b]})).unwrap()["id"].as_u64().unwrap());

    let d = &s.doc().unwrap().doc;
    let group = d.item(g).unwrap();
    assert!(!group.effects.any() && group.levels.is_default(), "only the child has an effect");
    let (fx, n) = super::rasterize_effects(d, &s.cache, &Default::default(), None);
    assert_eq!(n, 1, "the group is one effects image");
    let fx = fx.unwrap();
    assert!(fx.item(g).is_none(), "the image replaces the group");
    let image = fx.spreads[0].items.iter().find(|it| it.graphic().is_some()).unwrap().bounds();
    let margin = designcraft_render::effect_outset(group) + group.stroke.extent() + 2.0;
    let alone = group.bounds().inflate(margin, margin);
    assert!(image.union(alone) == image && image.area() > alone.area(), "the image reaches past the group by the child's shadow");
}

/// Replacing a group that holds a frame of a threaded story would take the frame out of the
/// thread, so the group stays as it is, as such a frame on its own does.
#[test]
fn a_group_holding_a_threaded_frame_is_not_an_effects_image() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let f1 = s.execute("frame.create", &json!({"rect": [72, 72, 272, 130], "content": "text", "text": "Words"})).unwrap()["id"].as_u64().unwrap();
    let f2 = s.execute("frame.create", &json!({"rect": [72, 200, 272, 320], "content": "text", "text": ""})).unwrap()["id"].as_u64().unwrap();
    s.execute("text.thread", &json!({"from": f1, "to": f2})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [300, 72, 400, 130]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [r]})).unwrap();
    s.execute("object.effects", &json!({"ids": [r], "level": "fill", "effects": {"dropShadow": {"on": true}}})).unwrap();
    s.execute("object.group", &json!({"ids": [f1, r]})).unwrap();

    let (_, n) = super::rasterize_effects(&s.doc().unwrap().doc, &s.cache, &Default::default(), None);
    assert_eq!(n, 0);
}

/// PowerPoint export keeps a group holding a frame of a threaded story as objects, as it keeps
/// such a frame on its own, and says which effect inside it it can't draw.
#[test]
fn a_group_holding_a_threaded_frame_is_not_rasterised_for_powerpoint() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let f1 = s.execute("frame.create", &json!({"rect": [72, 72, 272, 130], "content": "text", "text": "Words"})).unwrap()["id"].as_u64().unwrap();
    let f2 = s.execute("frame.create", &json!({"rect": [72, 200, 272, 320], "content": "text", "text": ""})).unwrap()["id"].as_u64().unwrap();
    s.execute("text.thread", &json!({"from": f1, "to": f2})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [300, 72, 400, 130]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [r]})).unwrap();
    s.execute("object.effects", &json!({"ids": [r], "level": "fill", "effects": {"dropShadow": {"on": true}}})).unwrap();
    s.execute("object.group", &json!({"ids": [f1, r]})).unwrap();

    let warnings = s.execute("file.exportPptx", &json!({})).unwrap()["warnings"].to_string();
    assert!(!warnings.contains("went in as images"), "the group stays objects: {warnings}");
    assert!(warnings.contains("can't be exported as PowerPoint objects"), "the child's effect is reported: {warnings}");
}

/// An effect switched off after its settings were edited keeps those settings but draws nothing,
/// so a frame whose only effect is its drop shadow still gets the PDF's own shadow mask instead of
/// becoming an image.
#[test]
fn a_switched_off_level_effect_keeps_the_native_shadow() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let f = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"ids": [f], "swatch": "[Black]"})).unwrap();
    s.execute("object.dropShadow", &json!({"ids": [f], "on": true, "distance": 8, "size": 6})).unwrap();
    s.execute("object.effects", &json!({"ids": [f], "level": "fill", "effects": {"innerGlow": {"on": true, "size": 17}}})).unwrap();
    s.execute("object.effects", &json!({"ids": [f], "level": "fill", "effects": {"innerGlow": {"on": false}}})).unwrap();

    let d = &s.doc().unwrap().doc;
    let it = d.item(designcraft_doc::ItemId(f)).unwrap();
    assert!(!it.levels.is_default() && !it.levels.any(), "the fill level keeps the glow's settings, switched off");
    assert!(super::flatten::shadow_masks(d, &s.cache, 72.0).contains_key(&it.id), "the PDF draws the shadow itself");
}

/// The renderer moves and blurs a shadow in spread space, so a shadowed object scaled down inside
/// a group still gets an effects image that takes in the whole shadow.
#[test]
fn a_scaled_down_childs_shadow_fits_in_the_effects_image() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [300, 100, 400, 200]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [a, b]})).unwrap();
    s.execute("object.dropShadow", &json!({"ids": [a], "on": true, "distance": 30, "size": 0})).unwrap();
    {
        let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let x = d.item_mut(designcraft_doc::ItemId(a)).unwrap();
        let c = x.bounds().center();
        x.xf = designcraft_geom::Affine::translate(c.to_vec2())
            * designcraft_geom::Affine::scale(0.1)
            * designcraft_geom::Affine::translate(-c.to_vec2())
            * x.xf;
    }
    s.execute("object.group", &json!({"ids": [a, b]})).unwrap();

    let d = &s.doc().unwrap().doc;
    let child = d.item(designcraft_doc::ItemId(a)).unwrap().bounds();
    let (fx, n) = super::rasterize_effects(d, &s.cache, &Default::default(), None);
    assert_eq!(n, 1, "the group is one effects image");
    let image = fx.unwrap().spreads[0].items.iter().find(|it| it.graphic().is_some()).unwrap().bounds();
    let shadow = child.inflate(30.0, 30.0);
    assert!(image.union(shadow) == image, "the image takes in the shadow, 30 pt away whichever way it falls: {image:?} {shadow:?}");
}

/// A group's effects image covers what prints: a hidden object far away in the group, inside a
/// group of its own that then prints nothing, doesn't widen it.
#[test]
fn a_hidden_object_in_a_group_does_not_widen_its_effects_image() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [100, 500, 200, 600]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [a, b]})).unwrap();
    s.execute("object.dropShadow", &json!({"ids": [a], "on": true, "distance": 8, "size": 6})).unwrap();
    let c = s.execute("frame.create", &json!({"rect": [300, 500, 400, 600]})).unwrap()["id"].as_u64().unwrap();
    let inner = s.execute("object.group", &json!({"ids": [b, c]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.group", &json!({"ids": [a, inner]})).unwrap();
    {
        let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        for id in [b, c] {
            d.item_mut(designcraft_doc::ItemId(id)).unwrap().hidden = true;
        }
    }

    let d = &s.doc().unwrap().doc;
    let hidden = d.item(designcraft_doc::ItemId(b)).unwrap().bounds();
    let (fx, n) = super::rasterize_effects(d, &s.cache, &Default::default(), None);
    assert_eq!(n, 1, "the group is one effects image");
    let image = fx.unwrap().spreads[0].items.iter().find(|it| it.graphic().is_some()).unwrap().bounds();
    assert!(image.y1 < hidden.y0, "the image stops above the hidden object: {image:?} {hidden:?}");
    assert!(image.x0 > 50.0 && image.y0 > 50.0, "the group that prints nothing adds no place of its own: {image:?}");
}

/// An effects image has no widget, so a group holding a button stays as it is and the PDF keeps
/// the button.
#[test]
fn a_group_holding_a_button_is_not_an_effects_image() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [300, 100, 400, 200]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [a, b]})).unwrap();
    s.execute("object.dropShadow", &json!({"ids": [a], "on": true, "distance": 8, "size": 6})).unwrap();
    s.execute("button.set", &json!({"ids": [b], "action": "nextPage"})).unwrap();
    let g = designcraft_doc::ItemId(s.execute("object.group", &json!({"ids": [a, b]})).unwrap()["id"].as_u64().unwrap());

    let (fx, n) = super::rasterize_effects(&s.doc().unwrap().doc, &s.cache, &Default::default(), None);
    assert_eq!(n, 0);
    assert!(fx.is_none_or(|fx| fx.item(g).is_some()), "the group is still there");
    assert_eq!(super::flatten::interactive_effects_kept(&s.doc().unwrap().doc, &Default::default()), 1, "the export says the effects are left out");

    // On a layer that isn't exported nothing of the group is drawn, so there is nothing to say.
    let layer = s.doc().unwrap().doc.item(g).unwrap().layer;
    for (visible, printable, kept) in [(false, true, 0), (true, false, 0), (true, true, 1)] {
        let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let l = d.layers.iter_mut().find(|l| l.id == layer).unwrap();
        (l.visible, l.printable) = (visible, printable);
        let n = super::flatten::interactive_effects_kept(d, &Default::default());
        assert_eq!(n, kept, "a layer that is visible: {visible}, printable: {printable}");
    }
}

/// The backdrop a level blend mode is matted against follows the renderer's order: an object on
/// a lower layer is behind an object on a layer above, wherever it sits in the spread's items.
#[test]
fn a_level_blend_over_a_lower_layer_keeps_its_overlap_colour() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 200, "height": 200, "pages": 1})).unwrap();
    let f = s.execute("frame.create", &json!({"rect": [80, 80, 180, 180]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"ids": [f], "swatch": "C=0 M=0 Y=100 K=0"})).unwrap();
    s.execute("object.effects", &json!({"ids": [f], "levels": {"fill": {"blend": "multiply"}}})).unwrap();
    let b = s.execute("frame.create", &json!({"rect": [20, 20, 120, 120]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"ids": [b], "swatch": "C=100 M=0 Y=0 K=0"})).unwrap();
    s.execute("layer.new", &json!({"name": "Top"})).unwrap();
    let top = s.doc().unwrap().doc.layers[0].id;
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    d.item_mut(designcraft_doc::ItemId(f)).unwrap().layer = top;
    let items = &d.spreads[0].items;
    assert!(items.iter().position(|x| x.id.0 == f) < items.iter().position(|x| x.id.0 == b), "the blended object comes first in the items");

    let d = &s.doc().unwrap().doc;
    let (copy, n) = super::flatten::rasterize_where(d, &s.cache, 72.0, false, |it| designcraft_pptx::needs_raster(d, it));
    assert_eq!(n, 1, "only the blended object is an image");
    let copy = copy.unwrap();
    let page = d.spreads[0].pages[0].bounds();
    let opts = designcraft_render::RenderOptions { printing_only: true, ..Default::default() };
    let mut rr = designcraft_render::Renderer::new();
    let mut colour = |doc: &designcraft_doc::Document, x: f64, y: f64| {
        let img = rr.render_page(doc, &s.cache, 0, 1.0, false, &opts).unwrap();
        let i = (((y - page.y0) as usize) * img.width as usize + (x - page.x0) as usize) * 4;
        [img.pixels[i], img.pixels[i + 1], img.pixels[i + 2]]
    };
    let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(p, q)| p.abs_diff(q) <= 12);
    let (overlap, alone) = (colour(d, 100.0, 100.0), colour(d, 150.0, 150.0));
    assert!(!near(overlap, alone), "the overlap is blended: {overlap:?} {alone:?}");
    assert!(near(colour(&copy, 100.0, 100.0), overlap), "the image keeps the blended overlap");
    assert!(near(colour(&copy, 150.0, 150.0), alone), "and the object's own colour");
}

/// An object with a blend mode keeps it as an effects image, so the image blends with what's
/// behind it as the object did.
#[test]
fn a_blended_object_keeps_its_blend_mode_as_an_effects_image() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let f = s.execute("frame.create", &json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"ids": [f], "swatch": "C=0 M=100 Y=0 K=0"})).unwrap();
    s.execute("object.effects", &json!({"ids": [f], "levels": {"object": {"blend": "multiply"}, "fill": {"effects": {"feather": 6}}}})).unwrap();

    let d = &s.doc().unwrap().doc;
    let blend = d.item(designcraft_doc::ItemId(f)).unwrap().blend;
    assert_ne!(blend, designcraft_color::BlendMode::Normal);
    let (fx, n) = super::rasterize_effects(d, &s.cache, &Default::default(), None);
    assert_eq!(n, 1, "the feathered object is an image");
    let fx = fx.unwrap();
    let it = fx.spreads[0].items.iter().find(|it| it.graphic().is_some()).unwrap();
    assert_eq!(it.blend, blend, "the image has the object's blend mode");
}

/// A fill level's blend mode blends with the objects behind the object, so the image PowerPoint
/// export makes of it keeps the blended colour where they overlap.
#[test]
fn a_level_blend_rasterised_for_powerpoint_keeps_its_overlap_colour() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 200, "height": 200, "pages": 1})).unwrap();
    let b = s.execute("frame.create", &json!({"rect": [20, 20, 120, 120]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"ids": [b], "swatch": "C=100 M=0 Y=0 K=0"})).unwrap();
    // Half opaque, so drawing it a second time inside the image's area would darken it.
    s.execute("object.opacity", &json!({"ids": [b], "opacity": 0.5})).unwrap();
    let f = s.execute("frame.create", &json!({"rect": [80, 80, 180, 180]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"ids": [f], "swatch": "C=0 M=0 Y=100 K=0"})).unwrap();
    s.execute("object.effects", &json!({"ids": [f], "levels": {"fill": {"blend": "multiply"}}})).unwrap();

    let d = &s.doc().unwrap().doc;
    let (copy, n) = super::flatten::rasterize_where(d, &s.cache, 72.0, false, |it| designcraft_pptx::needs_raster(d, it));
    assert_eq!(n, 1, "only the blended object is an image");
    let copy = copy.unwrap();
    let page = d.spreads[0].pages[0].bounds();
    let opts = designcraft_render::RenderOptions { printing_only: true, ..Default::default() };
    let mut rr = designcraft_render::Renderer::new();
    let mut colour = |doc: &designcraft_doc::Document, x: f64, y: f64| {
        let img = rr.render_page(doc, &s.cache, 0, 1.0, false, &opts).unwrap();
        let i = (((y - page.y0) as usize) * img.width as usize + (x - page.x0) as usize) * 4;
        [img.pixels[i], img.pixels[i + 1], img.pixels[i + 2]]
    };
    let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(p, q)| p.abs_diff(q) <= 12);
    let (overlap, alone, behind) = (colour(d, 100.0, 100.0), colour(d, 150.0, 150.0), colour(d, 79.0, 100.0));
    assert!(!near(overlap, alone), "the overlap is blended: {overlap:?} {alone:?}");
    assert!(near(colour(&copy, 100.0, 100.0), overlap), "the image keeps the blended overlap");
    assert!(near(colour(&copy, 150.0, 150.0), alone), "and the object's own colour");
    // Inside the image's margin round the object, over the object behind.
    assert!(near(colour(&copy, 79.0, 100.0), behind), "the object behind is drawn once");
}

/// A picture too large to decode, in an object drawn as an effects image, is reported as the PDF
/// reports it elsewhere, not dropped in silence.
#[test]
fn an_undecodable_picture_in_a_shadowed_frame_is_reported() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let png = designcraft_render::Rendered { width: 4, height: 4, pixels: vec![255; 64] }.to_png();
    let f = s.execute("frame.create", &json!({"rect": [72, 72, 272, 272]})).unwrap()["id"].as_u64().unwrap();
    s.execute("file.place", &json!({"base64": super::super::file::base64_encode(&png), "name": "huge.png", "frame": f})).unwrap();
    s.execute("object.dropShadow", &json!({"ids": [f], "on": true, "distance": 8, "size": 6})).unwrap();
    let side = 17_000u32.to_be_bytes();
    let huge = [b"\x89PNG\r\n\x1a\n".as_slice(), &[0, 0, 0, 13], b"IHDR", &side, &side, &[8, 6, 0, 0, 0], &[0; 4]].concat();
    assert!(designcraft_images::too_large_to_decode(&huge));
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let aid = d.item(designcraft_doc::ItemId(f)).unwrap().graphic().unwrap().asset;
    std::sync::Arc::make_mut(d.assets.get_mut(&aid).unwrap()).data = designcraft_doc::AssetData::embedded(huge);

    let r = s.execute("file.exportPdf", &json!({})).unwrap();
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("soft effects"), "{warnings}");
    assert!(warnings.contains("image `huge.png` could not be decoded"), "{warnings}");
}

/// A 65,536 × 4,097 RGBA PackBits TIFF in 64-row strips: too large to decode in full, yet read at
/// a reduced size (about 16 MiB).
fn oversized_tiff() -> Vec<u8> {
    let (w, h, rows) = (65_536u32, 4_097u32, 64u32);
    // A row of 4 * 65,536 bytes of 200: PackBits runs of 128.
    let row = [129u8, 200].repeat(w as usize * 4 / 128);
    let strips: Vec<Vec<u8>> = (0..h.div_ceil(rows)).map(|i| row.repeat((h - i * rows).min(rows) as usize)).collect();
    let n = strips.len() as u32;
    let mut entries = vec![(256u16, 4u16, 1u32, w), (257, 4, 1, h), (258, 3, 4, 0), (259, 3, 1, 32773), (262, 3, 1, 2), (273, 4, n, 0)];
    entries.extend([(277, 3, 1, 4), (278, 4, 1, rows), (279, 4, n, 0), (338, 3, 1, 2)]);
    let tables = 8 + 2 + entries.len() * 12 + 4;
    let (offsets_at, counts_at) = (tables + 8, tables + 8 + 4 * n as usize);
    let mut next = counts_at + 4 * n as usize;
    let (mut offsets, mut counts) = (Vec::new(), Vec::new());
    for s in &strips {
        offsets.push(next as u32);
        counts.push(s.len() as u32);
        next += s.len();
    }
    for e in &mut entries {
        match e.0 {
            258 => e.3 = tables as u32,
            273 => e.3 = offsets_at as u32,
            279 => e.3 = counts_at as u32,
            _ => {}
        }
    }
    let mut out = b"II*\0".to_vec();
    out.extend(8u32.to_le_bytes());
    out.extend((entries.len() as u16).to_le_bytes());
    for (tag, kind, count, value) in entries {
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(value.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes());
    out.extend([8u16; 4].iter().flat_map(|b| b.to_le_bytes()));
    out.extend(offsets.iter().flat_map(|o| o.to_le_bytes()));
    out.extend(counts.iter().flat_map(|c| c.to_le_bytes()));
    out.extend(strips.concat());
    out
}

/// A picture too large to decode in full, but drawn by the renderer from a reduced decode, is in
/// the effects image: it is not reported as skipped.
#[test]
fn an_oversized_tiff_in_a_shadowed_frame_is_not_reported_as_skipped() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let png = designcraft_render::Rendered { width: 4, height: 4, pixels: vec![255; 64] }.to_png();
    let f = s.execute("frame.create", &json!({"rect": [72, 72, 272, 272]})).unwrap()["id"].as_u64().unwrap();
    s.execute("file.place", &json!({"base64": super::super::file::base64_encode(&png), "name": "scan.tif", "frame": f})).unwrap();
    s.execute("object.dropShadow", &json!({"ids": [f], "on": true, "distance": 8, "size": 6})).unwrap();
    let tiff = oversized_tiff();
    assert!(designcraft_images::too_large_to_decode(&tiff));
    assert!(designcraft_images::decode_rgba_reduced(&tiff, 3).is_some());
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let aid = d.item(designcraft_doc::ItemId(f)).unwrap().graphic().unwrap().asset;
    std::sync::Arc::make_mut(d.assets.get_mut(&aid).unwrap()).data = designcraft_doc::AssetData::embedded(tiff);

    let r = s.execute("file.exportPdf", &json!({})).unwrap();
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("soft effects"), "{warnings}");
    assert!(!warnings.contains("scan.tif"), "{warnings}");
}

/// A picture the effects image doesn't draw, hidden or nonprinting inside a shadowed group, is
/// not reported as skipped.
#[test]
fn an_undrawn_picture_in_a_shadowed_group_is_not_reported() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let png = designcraft_render::Rendered { width: 4, height: 4, pixels: vec![255; 64] }.to_png();
    let side = 17_000u32.to_be_bytes();
    let huge = [b"\x89PNG\r\n\x1a\n".as_slice(), &[0, 0, 0, 13], b"IHDR", &side, &side, &[8, 6, 0, 0, 0], &[0; 4]].concat();
    let mut frames = Vec::new();
    for (i, name) in ["hidden.png", "nonprinting.png"].into_iter().enumerate() {
        let x = 72 + 120 * i as u64;
        let f = s.execute("frame.create", &json!({"rect": [x, 72, x + 100, 172]})).unwrap()["id"].as_u64().unwrap();
        s.execute("file.place", &json!({"base64": super::super::file::base64_encode(&png), "name": name, "frame": f})).unwrap();
        frames.push(f);
    }
    let shape = s.execute("frame.create", &json!({"rect": [72, 200, 172, 300]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.fill", &json!({"ids": [shape], "swatch": "[Black]"})).unwrap();
    let group = s.execute("object.group", &json!({"ids": [frames[0], frames[1], shape]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.dropShadow", &json!({"ids": [group], "on": true, "distance": 8, "size": 6})).unwrap();
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    for (k, f) in frames.into_iter().enumerate() {
        let kid = d.item_mut(designcraft_doc::ItemId(f)).unwrap();
        if k == 0 {
            kid.hidden = true;
        } else {
            kid.nonprinting = true;
        }
        let aid = kid.graphic().unwrap().asset;
        std::sync::Arc::make_mut(d.assets.get_mut(&aid).unwrap()).data = designcraft_doc::AssetData::embedded(huge.clone());
    }

    let r = s.execute("file.exportPdf", &json!({})).unwrap();
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("soft effects"), "{warnings}");
    assert!(!warnings.contains("hidden.png") && !warnings.contains("nonprinting.png"), "{warnings}");
}

/// A placed PNG that only declares a size too large to decode.
fn undecodable_png() -> Vec<u8> {
    let side = 17_000u32.to_be_bytes();
    [b"\x89PNG\r\n\x1a\n".as_slice(), &[0, 0, 0, 13], b"IHDR", &side, &side, &[8, 6, 0, 0, 0], &[0; 4]].concat()
}

/// A shadowed frame placed with distinct pixels, whose file is then swapped for `bytes`.
fn shadowed_picture(s: &mut Session, x: u64, shade: u8, name: &str) -> u64 {
    let png = designcraft_render::Rendered { width: 4, height: 4, pixels: vec![shade; 64] }.to_png();
    let f = s.execute("frame.create", &json!({"rect": [x, 72, x + 100, 172]})).unwrap()["id"].as_u64().unwrap();
    s.execute("file.place", &json!({"base64": super::super::file::base64_encode(&png), "name": name, "frame": f})).unwrap();
    f
}

fn set_file(s: &mut Session, frame: u64, bytes: Vec<u8>) {
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let aid = d.item(designcraft_doc::ItemId(frame)).unwrap().graphic().unwrap().asset;
    std::sync::Arc::make_mut(d.assets.get_mut(&aid).unwrap()).data = designcraft_doc::AssetData::embedded(bytes);
}

/// A shadowed object on a layer that doesn't print reports nothing about its pictures.
#[test]
fn a_shadowed_picture_on_a_nonprinting_layer_is_not_reported() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let shown = shadowed_picture(&mut s, 72, 40, "shown.png");
    let off = shadowed_picture(&mut s, 200, 80, "off.png");
    s.execute("object.dropShadow", &json!({"ids": [shown, off], "on": true, "distance": 8, "size": 6})).unwrap();
    s.execute("layer.new", &json!({"name": "Notes"})).unwrap();
    let notes = s.doc().unwrap().doc.layers[0].id;
    s.execute("layer.set", &json!({"id": notes.0, "printable": false})).unwrap();
    std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(designcraft_doc::ItemId(off)).unwrap().layer = notes;
    set_file(&mut s, off, undecodable_png());

    let r = s.execute("file.exportPdf", &json!({})).unwrap();
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("soft effects"), "{warnings}");
    assert!(!warnings.contains("off.png"), "{warnings}");
}

/// A frame keeps a multi-state group's states when converted, yet draws every object in it, so
/// each inactive state's picture is reported too.
#[test]
fn every_picture_in_a_shadowed_frame_with_states_is_reported() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let a = shadowed_picture(&mut s, 72, 40, "active.png");
    let b = shadowed_picture(&mut s, 200, 80, "inactive.png");
    let ms = s.execute("states.create", &json!({"ids": [a, b]})).unwrap()["id"].as_u64().unwrap();
    let at = s.doc().unwrap().doc.item(designcraft_doc::ItemId(ms)).unwrap().children().iter().position(|c| c.id.0 == a).unwrap();
    s.execute("states.show", &json!({"id": ms, "index": at})).unwrap();
    s.execute("flex.convert", &json!({"ids": [ms]})).unwrap();
    assert!(!s.doc().unwrap().doc.item(designcraft_doc::ItemId(ms)).unwrap().states.is_empty(), "the frame keeps its states");
    s.execute("object.dropShadow", &json!({"ids": [ms], "on": true, "distance": 8, "size": 6})).unwrap();
    set_file(&mut s, b, undecodable_png());

    let r = s.execute("file.exportPdf", &json!({})).unwrap();
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("image `inactive.png` could not be decoded"), "{warnings}");
}

#[test]
fn export_story_as_text_and_rtf() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "One\nTwo"})).unwrap();
    assert!(s.execute("file.exportText", &json!({"frame": r["id"]})).unwrap()["text"] == "One\r\nTwo");
    let html = s.execute("file.exportHtml", &json!({})).unwrap();
    assert!(html["text"].as_str().unwrap().contains("One</p>"));
    let tagged = s.execute("file.exportText", &json!({"frame": r["id"], "format": "tagged"})).unwrap();
    assert!(tagged["text"].as_str().unwrap().contains("<ParaStyle:"));
    let rtf = s.execute("file.exportText", &json!({"frame": r["id"], "format": "rtf"})).unwrap();
    assert!(rtf["text"].as_str().unwrap().starts_with("{\\rtf1"));
    let dir = std::env::temp_dir().join(format!("dc-export-text-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("story.rtf");
    s.execute("file.exportText", &json!({"frame": r["id"], "path": path.to_string_lossy()})).unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().starts_with("{\\rtf1"));
    std::fs::remove_dir_all(&dir).ok();
}

fn linked_effect_frame() -> (Session, designcraft_doc::ItemId) {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 72, "height": 72})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [10, 10, 30, 30], "content": "text", "text": "Link", "caret": false})).unwrap();
    let id = designcraft_doc::ItemId(frame["id"].as_u64().unwrap());
    s.execute("hyperlink.create", &json!({"url": "https://example.com", "ids": [id.0]})).unwrap();
    s.execute("object.feather", &json!({"ids": [id.0], "width": 2})).unwrap();
    (s, id)
}

#[test]
fn rasterized_links_leave_no_stand_in_for_other_formats() {
    let (s, _) = linked_effect_frame();
    let d = &s.doc().unwrap().doc;
    let mut unlinked = (**d).clone();
    unlinked.hyperlinks.clear();
    for keep_wrap in [false, true] {
        let (linked, n) = super::flatten::rasterize_where(d, &s.cache, 144.0, keep_wrap, |_| true);
        let (plain, plain_n) = super::flatten::rasterize_where(&unlinked, &s.cache, 144.0, keep_wrap, |_| true);
        assert_eq!(n, 1);
        assert_eq!(plain_n, 1);
        assert_eq!(linked.unwrap().spreads[0].items.len(), plain.unwrap().spreads[0].items.len(), "keep_wrap={keep_wrap}");
    }
}

fn assert_link_stand_in_is_inert(item: &designcraft_doc::Item) {
    assert!(item.nonprinting, "every stand-in item is nonprinting");
    assert!(item.form_field.is_none(), "stand-ins must not emit form fields");
    assert!(item.button.is_none(), "stand-ins must not emit buttons");
    assert!(item.media.is_none(), "stand-ins must not emit media");
    for child in item.children() {
        assert_link_stand_in_is_inert(child);
    }
}

#[test]
fn rasterized_links_clear_interactivity_on_frames() {
    let (mut s, id) = linked_effect_frame();
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let item = d.item_mut(id).unwrap();
    item.media = Some(Default::default());
    let story = item.text_frame().unwrap().story;
    let (copy, n) = super::rasterize_effects(&s.doc().unwrap().doc, &s.cache, &Default::default(), None);
    assert_eq!(n, 1);
    let copy = copy.unwrap();
    let stand_in = copy.item(id).unwrap();
    assert_link_stand_in_is_inert(stand_in);
    assert_eq!(stand_in.text_frame().unwrap().story, story);
}

#[test]
fn rasterized_links_clear_interactivity_in_nested_groups() {
    let (mut s, id) = linked_effect_frame();
    let field = s.execute("frame.create", &json!({"rect": [35, 10, 45, 20]})).unwrap()["id"].as_u64().unwrap();
    let inner = s.execute("object.group", &json!({"ids": [id.0, field]})).unwrap()["id"].clone();
    let other = s.execute("frame.create", &json!({"rect": [35, 25, 45, 35]})).unwrap()["id"].clone();
    let group = s.execute("object.group", &json!({"ids": [inner, other]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.feather", &json!({"ids": [group], "width": 2})).unwrap();
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    d.item_mut(id).unwrap().media = Some(Default::default());
    // A printed button or form field keeps the group out of the effects image; a hidden one
    // doesn't, and its stand-in copy must not bring it back.
    let child = d.item_mut(designcraft_doc::ItemId(field)).unwrap();
    child.hidden = true;
    child.form_field = Some(designcraft_doc::FormField {
        kind: designcraft_doc::FieldKind::TextField,
        name: "Field".into(),
        value: String::new(),
        options: Vec::new(),
        multiline: false,
        required: false,
        font_size: 0.0,
    });
    child.button = Some(designcraft_doc::Button::single(
        designcraft_doc::ButtonEvent::ReleaseOrTap,
        designcraft_doc::ButtonAction::GoToFirstPage { zoom: Default::default() },
    ));
    let story = d.item(id).unwrap().text_frame().unwrap().story;
    let (copy, n) = super::rasterize_effects(&s.doc().unwrap().doc, &s.cache, &Default::default(), None);
    assert_eq!(n, 1);
    let copy = copy.unwrap();
    assert_link_stand_in_is_inert(copy.item(designcraft_doc::ItemId(group)).unwrap());
    assert_eq!(copy.item(id).unwrap().text_frame().unwrap().story, story);
}

/// The stand-in keeps the frame's story, alt text and effects for link bounds, but being
/// nonprinting none of it reaches a tagged PDF: only the link annotation is added.
#[test]
fn rasterized_link_stand_ins_add_only_the_link_to_tagged_pdf() {
    let tagged = |keep_link: bool| {
        let (mut s, id) = linked_effect_frame();
        s.execute("object.exportOptions", &json!({"ids": [id.0], "altText": "A link"})).unwrap();
        if !keep_link {
            std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc).hyperlinks.clear();
        }
        let r = s.execute("file.exportPdf", &json!({"tagged": true})).unwrap();
        String::from_utf8_lossy(&super::super::file::base64_decode(r["base64"].as_str().unwrap())).into_owned()
    };
    // Whole names only: `/Tabs/S/Parent` on a page with annotations is not a `/S/P` element.
    let count =
        |pdf: &str, tag: &str| pdf.match_indices(tag).filter(|(i, _)| !pdf[i + tag.len()..].starts_with(|c: char| c.is_ascii_alphabetic())).count();
    let (linked, plain) = (tagged(true), tagged(false));
    assert_eq!(count(&linked, "/S/Figure"), 1);
    for tag in ["/S/Figure", "/S/P", "/Alt", "(A link)"] {
        assert_eq!(count(&linked, tag), count(&plain, tag), "{tag}");
    }
    assert!(linked.contains("/Subtype/Link") && !plain.contains("/Subtype/Link"));
}

/// A stand-in is never drawn, so its graphic's imported layer choice must not make the export
/// think the placement still applies it: the document then counts one placement less.
#[test]
fn stand_ins_carry_no_layer_choice_of_their_placed_graphic() {
    for linked in [false, true] {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 200})).unwrap();
        let png = designcraft_render::Rendered { width: 40, height: 40, pixels: vec![90; 40 * 40 * 4] }.to_png();
        let b = s.execute("frame.create", &json!({"rect": [20, 20, 120, 120]})).unwrap()["id"].as_u64().unwrap();
        s.execute("file.place", &json!({"base64": super::super::file::base64_encode(&png), "name": "a.png", "frame": b})).unwrap();
        s.execute("object.textWrap", &json!({"ids": [b], "content": true, "mode": "boundingBox", "offset": 6})).unwrap();
        if linked {
            s.execute("hyperlink.create", &json!({"url": "https://example.com", "ids": [b]})).unwrap();
        }
        s.execute("object.feather", &json!({"ids": [b], "width": 14})).unwrap();
        let layer = |name: &str, original: &str, current: &str| {
            [("Name", name), ("OriginalVisibility", original), ("CurrentVisibility", current)]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        let id = designcraft_doc::ItemId(b);
        let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let item = d.item_mut(id).unwrap();
        let designcraft_doc::Content::Graphic(g) = &mut item.content else { panic!("a placed graphic") };
        g.layer_options = Some(Box::new(designcraft_doc::GraphicLayerOptions { layers: vec![layer("A", "true", "false")], ..Default::default() }));
        let d = &s.doc().unwrap().doc;
        let (copy, n) = super::rasterize_effects(d, &s.cache, &Default::default(), None);
        assert_eq!(n, 1);
        let copy = copy.unwrap();
        let stand_in = copy.item(id).unwrap();
        assert!(stand_in.nonprinting, "linked={linked}");
        assert!(stand_in.graphic().is_some_and(|g| g.layer_options.is_none()), "linked={linked}");
    }
}

#[test]
fn rasterized_links_keep_exactly_one_wrapping_stand_in() {
    let (mut s, id) = linked_effect_frame();
    s.execute("object.textWrap", &json!({"ids": [id.0], "mode": "boundingBox", "offset": 3})).unwrap();
    let before = s.doc().unwrap().doc.item(id).unwrap().wrap.clone();
    let (copy, n) = super::rasterize_effects(&s.doc().unwrap().doc, &s.cache, &Default::default(), None);
    assert_eq!(n, 1);
    let copy = copy.unwrap();
    assert_eq!(copy.spreads[0].items.len(), 2);
    assert_eq!(copy.spreads[0].items.iter().filter(|it| it.nonprinting).count(), 1);
    assert_eq!(copy.item(id).unwrap().wrap, before);
    assert_ne!(before.mode, designcraft_doc::WrapMode::None);
}

/// HTML, EPUB and Text Only carry the text composition generates: cross-references (with their
/// page), list numbers and bullets.
#[test]
fn exports_keep_cross_references_and_list_labels() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Kap", "para": {"listType": "numbers", "numberExpression": "Kapitel ^#: "}})).unwrap();
    s.execute("style.exportTag", &json!({"style": "Kap", "tag": "h1"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Punkt", "para": {"listType": "bullets"}})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Schritt", "para": {"listType": "numbers"}})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 380, 500], "content": "text", "caret": true})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.insert", &json!({"text": "Anfang\nSiehe ", "raw": true})).unwrap();
    s.execute("xref.insert", &json!({"paragraph": "Anfang"})).unwrap();
    s.execute("text.insert", &json!({"text": ".\nApfel\nBirne\nEins\nDazwischen\nZwei", "raw": true})).unwrap();
    let text = s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().text.clone();
    for (word, style) in [("Anfang", "Kap"), ("Apfel", "Punkt"), ("Birne", "Punkt"), ("Eins", "Schritt"), ("Zwei", "Schritt")] {
        let at = text.find(word).unwrap();
        s.execute("text.select", &json!({"story": sid, "anchor": at, "focus": at})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": style})).unwrap();
    }
    let mut z = unzip(s.execute("file.exportEpub", &json!({})).unwrap()["base64"].as_str().unwrap());
    let epub = read(&mut z, "OEBPS/content.xhtml");
    let nav = read(&mut z, "OEBPS/nav.xhtml");
    let css = read(&mut z, "OEBPS/style.css");
    let html = s.execute("file.exportHtml", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    for out in [&epub, &html] {
        assert!(out.contains(">Kapitel 1: Anfang</h1>"), "{out}");
        assert!(out.contains("Siehe \u{201c}Kapitel 1: Anfang\u{201d} on page 1."), "{out}");
        assert!(out.contains("<ul>\n<li class=\"punkt\">Apfel</li>\n<li class=\"punkt\">Birne</li>\n</ul>"), "{out}");
        // The default list carries on from the heading, and past the paragraph between the items.
        assert!(out.contains("<ol>\n<li class=\"schritt\" value=\"2\">Eins</li>\n</ol>"), "{out}");
        assert!(out.contains("<ol>\n<li class=\"schritt\" value=\"3\">Zwei</li>\n</ol>"), "{out}");
    }
    assert!(nav.contains("Kapitel 1: Anfang"), "{nav}");
    assert!(css.contains("li.punkt"), "{css}");
    let txt = s.execute("file.exportText", &json!({"story": sid})).unwrap()["text"].as_str().unwrap().to_string();
    assert!(txt.starts_with("Kapitel 1: Anfang\r\nSiehe \u{201c}Kapitel 1: Anfang\u{201d} on page 1.\r\n\u{2022}\tApfel"), "{txt:?}");
    assert!(txt.contains("2.\tEins\r\nDazwischen\r\n3.\tZwei"), "{txt:?}");
}

/// The destination's page is read before rasterizing replaces its text frame with a picture.
#[test]
fn epub_keeps_the_page_of_a_rasterized_destination() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let a = s.execute("frame.create", &json!({"rect": [36, 36, 380, 200], "content": "text", "text": "Anfang"})).unwrap();
    s.execute("frame.create", &json!({"rect": [36, 220, 380, 400], "content": "text", "caret": true})).unwrap();
    s.execute("text.insert", &json!({"text": "Siehe ", "raw": true})).unwrap();
    s.execute("xref.insert", &json!({"paragraph": "Anfang"})).unwrap();
    s.execute("object.exportOptions", &json!({"ids": [a["id"]], "rasterize": true})).unwrap();
    let mut z = unzip(s.execute("file.exportEpub", &json!({})).unwrap()["base64"].as_str().unwrap());
    let epub = read(&mut z, "OEBPS/content.xhtml");
    assert!(epub.contains("on page 1"), "{epub}");
}

/// A number the browser would write differently ("01." as "1.") stays text.
#[test]
fn html_keeps_a_leading_zero_number() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Nr", "para": {"listType": "numbers", "numberStyle": "arabicLeadingZero"}})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 380, 500], "content": "text", "text": "Eins"})).unwrap();
    s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
    s.execute("style.paragraph.apply", &json!({"name": "Nr"})).unwrap();
    let html = s.execute("file.exportHtml", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    assert!(html.contains(">01.\tEins</li>") && html.contains("<ol style=\"list-style:none\">"), "{html}");
}

/// A list paragraph whose text is all hidden by a condition keeps its bullet or number on the
/// page, so every text export writes the label and the following items count on from it.
#[test]
fn exports_keep_the_label_of_an_all_hidden_list_paragraph() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 380, 500], "content": "text", "text": "Eins\nGeheim\nDrei"})).unwrap();
    let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
    s.execute("style.paragraph.create", &json!({"name": "Schritt", "para": {"listType": "numbers"}})).unwrap();
    let all = s.doc().unwrap().doc.story(sid).unwrap().text.len();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": all})).unwrap();
    s.execute("style.paragraph.apply", &json!({"name": "Schritt"})).unwrap();
    s.execute("condition.new", &json!({"name": "Secret", "visible": false})).unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 5, "focus": 11})).unwrap();
    s.execute("condition.apply", &json!({"name": "Secret"})).unwrap();

    let page: Vec<String> = designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default())
        .frames
        .iter()
        .flat_map(|f| &f.lines)
        // Hidden text stays in the line as zero-width place-holders.
        .map(|l| l.glyphs.iter().filter(|g| g.adv > 0.0).map(|g| g.rendered_char).collect())
        .collect();
    assert!(page.len() == 3 && page[1].starts_with("2.") && !page[1].contains('G') && page[2].starts_with("3."), "{page:?}");

    let mut export = |id: &str, p: serde_json::Value| s.execute(id, &p).unwrap()["text"].as_str().unwrap().to_string();
    let text = export("file.exportText", json!({"story": sid.0}));
    let rtf = export("file.exportText", json!({"story": sid.0, "format": "rtf"}));
    let html = export("file.exportHtml", json!({}));
    for out in [&text, &rtf] {
        assert!(out.contains("2.") && out.contains("3.") && !out.contains("Geheim"), "{out}");
    }
    // The browser draws the numbers: three items, none left out.
    assert!(html.matches("<li ").count() == 3 && !html.contains("Geheim"), "{html}");
    let mut z = unzip(s.execute("file.exportEpub", &json!({})).unwrap()["base64"].as_str().unwrap());
    let epub = read(&mut z, "OEBPS/content.xhtml");
    assert!(epub.matches("<li ").count() == 3 && !epub.contains("Geheim"), "{epub}");
}

fn fixed_language_book() -> (Session, designcraft_doc::ItemId) {
    use designcraft_doc::{ParaFormat, SpreadRef, geom::Rect};

    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let text = "Été\nLong German continuation";
    let (frame, sid) =
        d.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, 72.0, 420.0, 94.0), d.default_layer(), text, ParaFormat::default()).unwrap();
    let story = d.story_mut(sid).unwrap();
    story.format_chars(0.."Été".len(), |f| f.over.language = Some("French".into()));
    story.format_chars("Été\n".len()..text.len(), |f| f.over.language = Some("German".into()));
    (s, frame)
}

fn check_fixed_language(s: &mut Session, french: bool, german: bool) {
    let r = s.execute("file.exportFixedEpub", &json!({})).unwrap();
    let mut z = unzip(r["base64"].as_str().unwrap());
    let page = read(&mut z, "OEBPS/page1.xhtml");
    assert_eq!(page.contains("Été"), french, "{page}");
    assert_eq!(page.contains("Long German"), german, "{page}");
    let tag = if german {
        "de"
    } else if french {
        "fr"
    } else {
        "en"
    };
    let attrs = format!("xml:lang=\"{tag}\" lang=\"{tag}\"");
    assert!(page.contains(&attrs), "{page}");
    let opf = read(&mut z, "OEBPS/content.opf");
    assert!(opf.contains(&format!(">{tag}</dc:language>")), "{opf}");
    let nav = read(&mut z, "OEBPS/nav.xhtml");
    assert!(nav.contains(&attrs), "{nav}");
    if tag != "en" {
        assert!(nav.contains("<h1 lang=\"en\" xml:lang=\"en\">Pages</h1>"), "{nav}");
    }
}

#[test]
fn fixed_epub_language_excludes_overset_text() {
    let (mut s, _) = fixed_language_book();
    check_fixed_language(&mut s, true, false);
}

#[test]
fn fixed_epub_language_follows_printing_linked_frames_and_layers() {
    use designcraft_doc::{LayerId, ParaFormat, SpreadRef, geom::Rect};

    let (mut s, first) = fixed_language_book();
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let mut layer = d.layers[0].clone();
    layer.id = LayerId(d.alloc());
    let (next, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, 160.0, 420.0, 300.0), layer.id, "", ParaFormat::default()).unwrap();
    d.layers.push(layer);
    d.thread(first, next).unwrap();
    check_fixed_language(&mut s, true, true);
    std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(next).unwrap().nonprinting = true;
    check_fixed_language(&mut s, true, false);
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    d.item_mut(next).unwrap().nonprinting = false;
    d.layers.last_mut().unwrap().visible = false;
    check_fixed_language(&mut s, true, false);
    std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc).item_mut(first).unwrap().nonprinting = true;
    check_fixed_language(&mut s, false, false);
    std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc).layers.last_mut().unwrap().visible = true;
    check_fixed_language(&mut s, false, true);
}

/// Footnote and table cell text is in the page image but not in the page's searchable text, so
/// it doesn't set the language even when it is most of what the page shows.
#[test]
fn fixed_epub_language_ignores_footnote_and_cell_text_that_is_not_searchable() {
    use designcraft_doc::StoryId;

    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 420, 600], "content": "text", "caret": true})).unwrap();
    let sid = StoryId(r["story"].as_u64().unwrap());
    s.execute("text.insert", &json!({"text": "English body. "})).unwrap();
    let note = "Eine sehr lange deutsche Fussnote, die den englischen Text deutlich überwiegt.";
    let id = s.execute("footnote.insert", &json!({"text": note})).unwrap()["id"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    let cell = "Ein sehr langer deutscher Zelltext, der den englischen Text ebenfalls überwiegt.";
    s.edit(|d, _| {
        let story = d.story_mut(sid).unwrap();
        story.format_chars(0..story.len(), |f| f.over.language = Some("English: USA".into()));
        let text = &mut story.note_mut(id).unwrap().text;
        text.format_chars(0..text.len(), |f| f.over.language = Some("German".into()));
        let table = std::sync::Arc::make_mut(story.tables.get_mut(&table).unwrap());
        table.cells[0].text.insert(0, cell);
        table.cells[0].text.format_chars(0..cell.len(), |f| f.over.language = Some("German".into()));
        Ok(serde_json::Value::Null)
    })
    .unwrap();
    let cs = s.cache.get(&s.doc().unwrap().doc, sid, None);
    assert!(cs.frames.iter().any(|f| !f.notes.is_empty()) && cs.frames.iter().any(|f| !f.tables.is_empty()), "both are on the page");

    let r = s.execute("file.exportFixedEpub", &json!({})).unwrap();
    let mut z = unzip(r["base64"].as_str().unwrap());
    let page = read(&mut z, "OEBPS/page1.xhtml");
    assert!(page.contains("English body.") && !page.contains("deutsche"), "{page}");
    assert!(page.contains("xml:lang=\"en-US\" lang=\"en-US\""), "{page}");
    let opf = read(&mut z, "OEBPS/content.opf");
    assert!(opf.contains(">en-US</dc:language>"), "{opf}");
}

/// A placed endnote is ordinary text of the endnote frame: it sets that page's language, and
/// counts once towards the book's.
#[test]
fn fixed_epub_language_counts_a_placed_endnote_once() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 420, 600], "content": "text", "caret": true})).unwrap();
    let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
    s.execute("text.insert", &json!({"text": "A short English body. "})).unwrap();
    // Shorter than the English on both pages together, but longer than half of it: counting the
    // note twice would make the book German.
    let note = "Eine deutsche Endnote dazu.";
    let id = s.execute("endnote.insert", &json!({"text": note})).unwrap()["id"].as_u64().unwrap();
    s.edit(|d, _| {
        let story = d.story_mut(sid).unwrap();
        story.format_chars(0..story.len(), |f| f.over.language = Some("English: USA".into()));
        let text = &mut story.endnote_mut(id).unwrap().text;
        text.format_chars(0..text.len(), |f| f.over.language = Some("German".into()));
        let generated = d.endnote_story.unwrap();
        let story = d.story_mut(generated).unwrap();
        let at = story.text.find(note).unwrap();
        story.format_chars(at..at + note.len(), |f| f.over.language = Some("German".into()));
        Ok(serde_json::Value::Null)
    })
    .unwrap();

    let r = s.execute("file.exportFixedEpub", &json!({})).unwrap();
    let mut z = unzip(r["base64"].as_str().unwrap());
    let body = read(&mut z, "OEBPS/page1.xhtml");
    let notes = read(&mut z, "OEBPS/page2.xhtml");
    assert!(body.contains("xml:lang=\"en-US\" lang=\"en-US\"") && !body.contains(note), "{body}");
    assert!(notes.contains("xml:lang=\"de\" lang=\"de\""), "{notes}");
    assert_eq!(notes.matches(note).count(), 1, "{notes}");
    let opf = read(&mut z, "OEBPS/content.opf");
    assert!(opf.contains(">en-US</dc:language>"), "{opf}");
}

#[test]
fn fixed_epub_language_does_not_expand_note_references() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("frame.create", &json!({"rect":[72,72,420,300], "content":"text", "text":"Été", "caret":false})).unwrap();
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let sid = *d.stories.keys().next().unwrap();
    let story = d.story_mut(sid).unwrap();
    story.format_chars(0..story.len(), |f| f.over.language = Some("French".into()));
    let note = "Long German footnote";
    story.insert_note(story.len(), note, Default::default()).unwrap();
    std::sync::Arc::make_mut(&mut story.notes[0]).text.format_chars(0..note.len(), |f| f.over.language = Some("German".into()));
    check_fixed_language(&mut s, true, false);
}

#[test]
fn fixed_epub_language_is_local_to_each_page_even_with_a_metadata_override() {
    use designcraft_doc::{ParaFormat, SpreadRef, geom::Rect};

    let mut s = Session::new();
    s.execute("file.new", &json!({"pages":2,"facingPages":false})).unwrap();
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    for (i, text, lang) in [(0, "Été", "French"), (1, "Guten Morgen", "German")] {
        let (_, id) =
            d.add_text_frame(SpreadRef::Doc(i), Rect::new(72.0, 72.0, 420.0, 300.0), d.default_layer(), text, ParaFormat::default()).unwrap();
        d.story_mut(id).unwrap().format_chars(0..text.len(), |f| f.over.language = Some(lang.into()));
    }
    let r = s.execute("file.exportEpub", &json!({"fixedLayout":true,"language":"it"})).unwrap();
    let mut z = unzip(r["base64"].as_str().unwrap());
    assert!(read(&mut z, "OEBPS/content.opf").contains(">it</dc:language>"));
    assert!(read(&mut z, "OEBPS/nav.xhtml").contains("xml:lang=\"de\""));
    for (n, text, tag) in [(1, "Été", "fr"), (2, "Guten Morgen", "de")] {
        let page = read(&mut z, &format!("OEBPS/page{n}.xhtml"));
        assert!(page.contains(text) && page.contains(&format!("xml:lang=\"{tag}\" lang=\"{tag}\"")), "{page}");
    }
}
