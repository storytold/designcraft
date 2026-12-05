use std::io::{Cursor, Read};

use designcraft_doc::build::NewDocument;
use designcraft_doc::geom::Rect;
use designcraft_doc::{Document, ParaFormat, SpreadRef};
use designcraft_epub::{EpubOptions, export_epub};

#[test]
fn text_languages_set_the_root_and_mark_what_differs() {
    let mut doc = Document::new(&NewDocument::default());
    let layer = doc.default_layer();
    let german = "Ein langer deutscher Absatz, der den Text beherrscht. English words";
    let (_, a) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 300.0, 100.0), layer, german, ParaFormat::default()).unwrap();
    let english = german.find("English").unwrap();
    let (_, b) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 120.0, 300.0, 200.0), layer, "Court texte", ParaFormat::default()).unwrap();
    let english = german.find("English").unwrap();
    // German through the paragraph style, English and French as local language on top.
    doc.styles_mut().paragraph.iter_mut().for_each(|p| p.chars.language = Some("German: 2006 Reform".into()));
    doc.story_mut(a).unwrap().format_chars(english..german.len(), |f| f.over.language = Some("English: USA".into()));
    doc.story_mut(b).unwrap().format_chars(0..11, |f| f.over.language = Some("French".into()));

    let mut zip = zip::ZipArchive::new(Cursor::new(export_epub(&doc, &EpubOptions::default()).unwrap())).unwrap();
    let mut read = |path: &str| {
        let mut text = String::new();
        zip.by_name(path).unwrap().read_to_string(&mut text).unwrap();
        text
    };
    let content = read("OEBPS/content.xhtml");
    let root = content.split("<body").next().unwrap();
    assert!(root.contains("xml:lang=\"de"), "{root}");
    assert!(read("OEBPS/content.opf").contains(">de"));
    let body = content.split("<body").nth(1).unwrap();
    for (tag, word) in [("en", "English words"), ("fr", "Court texte")] {
        let before = &body[..body.find(word).unwrap()];
        let open = &before[before.rfind('<').unwrap()..];
        assert!(open.contains(&format!(" lang=\"{tag}")) && open.contains(&format!("xml:lang=\"{tag}")), "{open}");
    }
    assert!(!body.contains("lang=\"de"), "text in the root language needs no mark: {body}");
}
