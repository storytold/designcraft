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
    let (fx, n) = super::rasterize_effects(d, &s.cache, &Default::default());
    assert_eq!(n, 2);
    let fx = fx.unwrap();
    assert_eq!(designcraft_compose::frame_specs(&fx, sid)[0].exclusions, before);
    // The objects that keep the wrap don't print; their images do.
    let sp = &fx.spreads[0];
    assert_eq!(sp.items.iter().filter(|it| it.nonprinting).count(), 2);
    assert_eq!(sp.items.iter().filter(|it| !it.nonprinting && it.graphic().is_some()).count(), 2);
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
    item.button = Some(designcraft_doc::ButtonAction::GoToFirstPage);
    item.media = Some(Default::default());
    let story = item.text_frame().unwrap().story;
    let (copy, n) = super::rasterize_effects(&s.doc().unwrap().doc, &s.cache, &Default::default());
    assert_eq!(n, 1);
    let copy = copy.unwrap();
    let stand_in = copy.item(id).unwrap();
    assert_link_stand_in_is_inert(stand_in);
    assert_eq!(stand_in.text_frame().unwrap().story, story);
}

#[test]
fn rasterized_links_clear_interactivity_in_nested_groups() {
    let (mut s, id) = linked_effect_frame();
    let other = s.execute("frame.create", &json!({"rect": [35, 10, 45, 20]})).unwrap()["id"].clone();
    let inner = s.execute("object.group", &json!({"ids": [id.0, other]})).unwrap()["id"].clone();
    let other = s.execute("frame.create", &json!({"rect": [35, 25, 45, 35]})).unwrap()["id"].clone();
    let group = s.execute("object.group", &json!({"ids": [inner, other]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.feather", &json!({"ids": [group], "width": 2})).unwrap();
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let child = d.item_mut(id).unwrap();
    child.form_field = Some(designcraft_doc::FormField {
        kind: designcraft_doc::FieldKind::TextField,
        name: "Field".into(),
        value: String::new(),
        options: Vec::new(),
        multiline: false,
        required: false,
        font_size: 0.0,
    });
    child.button = Some(designcraft_doc::ButtonAction::GoToFirstPage);
    child.media = Some(Default::default());
    let story = child.text_frame().unwrap().story;
    let (copy, n) = super::rasterize_effects(&s.doc().unwrap().doc, &s.cache, &Default::default());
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
        g.layer_options = Some(designcraft_doc::GraphicLayerOptions { layers: vec![layer("A", "true", "false")], ..Default::default() });
        let d = &s.doc().unwrap().doc;
        let (copy, n) = super::rasterize_effects(d, &s.cache, &Default::default());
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
    let (copy, n) = super::rasterize_effects(&s.doc().unwrap().doc, &s.cache, &Default::default());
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
