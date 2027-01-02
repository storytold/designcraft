use serde_json::{Value, json};

use crate::Session;

/// Parses `xhtml` as XML and returns the (href, text) of each `a`, none of them in another.
fn links(xhtml: &str) -> Vec<(String, String)> {
    fn walk(e: &craft_xml::El, in_link: bool, out: &mut Vec<(String, String)>) {
        let link = e.name == "a";
        assert!(!(link && in_link), "a link in a link");
        if link {
            out.push((e.attr("href").unwrap_or_default().to_string(), String::new()));
        }
        for n in &e.children {
            match n {
                craft_xml::Node::El(c) => walk(c, link || in_link, out),
                craft_xml::Node::Text(t) if link || in_link => out.last_mut().unwrap().1.push_str(t),
                _ => {}
            }
        }
    }
    let mut strict = craft_xml::Options::local();
    strict.strict = true;
    let root = strict.parse(xhtml.as_bytes()).unwrap_or_else(|e| panic!("{e}: {xhtml}"));
    let mut out = Vec::new();
    walk(&root, false, &mut out);
    out
}

/// The warnings and links of `s` as HTML (its body) and as EPUB, which agree.
fn exported(s: &mut Session) -> (Vec<String>, Vec<(String, String)>) {
    let warnings = |r: &Value| -> Vec<String> { r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect() };
    let html = s.execute("file.exportHtml", &json!({})).unwrap();
    let text = html["text"].as_str().unwrap();
    let body = &text[text.find("<body>").unwrap()..text.find("</html>").unwrap()];
    let epub = s.execute("file.exportEpub", &json!({})).unwrap();
    let bytes = crate::cmd::file::base64_decode(epub["base64"].as_str().unwrap());
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut xhtml = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("OEBPS/content.xhtml").unwrap(), &mut xhtml).unwrap();
    assert_eq!(links(body), links(&xhtml));
    let of_epub: Vec<String> = warnings(&epub).iter().map(|w| w.replace("reflowable EPUB", "HTML")).collect();
    assert_eq!(warnings(&html), of_epub);
    (of_epub, links(body))
}

fn frame(s: &mut Session, text: &str) -> Value {
    s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": text})).unwrap()["story"].clone()
}

/// #5269: a hyperlink made on selected text is a link in both exports, and one they can't write
/// is named in the warnings.
#[test]
fn text_hyperlinks_are_exported_or_reported() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    let story = frame(&mut s, "Visit our site\nand the last page");
    let mut make = |range: [u64; 2], dest: Value| {
        s.execute("text.select", &json!({"story": story, "anchor": range[0], "focus": range[1]})).unwrap();
        s.execute("hyperlink.create", &dest).unwrap();
    };
    make([6, 18], json!({"url": "https://example.com/?a=1&b=2"}));
    make([23, 32], json!({"page": 2, "name": "To the end"}));
    let (warnings, links) = exported(&mut s);
    let site = |t: &str| ("https://example.com/?a=1&b=2".to_string(), t.to_string());
    assert_eq!(links, [site("our site"), site("and")]);
    let [w] = &warnings[..] else { panic!("one warning: {warnings:?}") };
    assert!(w.contains("\"To the end\"") && w.contains("page"), "{w}");
}

/// Many links that can't be written are one warning with their count, and a name as long as a
/// hostile address can be is cut.
#[test]
fn many_unwritten_hyperlinks_are_counted() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let story = frame(&mut s, &"a ".repeat(40));
    let story = designcraft_doc::StoryId(story.as_u64().unwrap());
    s.edit(|d, _| {
        for i in 0..40 {
            let id = d.alloc();
            d.hyperlinks.push(designcraft_doc::Hyperlink {
                id,
                name: format!("link {i} {}", "x".repeat(5000)),
                source: designcraft_doc::HyperlinkSource::Text { story, start: i * 2, end: i * 2 + 1 },
                dest: designcraft_doc::HyperlinkDest::Url("javascript:alert(1)".into()),
                visible: false,
            });
        }
        Ok(())
    })
    .unwrap();
    let (warnings, links) = exported(&mut s);
    assert!(links.is_empty());
    let [w] = &warnings[..] else { panic!("one warning: {}", warnings.len()) };
    assert!(w.starts_with("40 ") && w.contains("link 0 ") && w.len() < 1000, "{w}");
}
