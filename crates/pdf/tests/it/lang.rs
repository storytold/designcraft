//! Tagged PDF export says which language its text is in.

use designcraft_compose::Cache;
use designcraft_doc::build::NewDocument;
use designcraft_doc::{Document, ParaFormat, SpreadRef};
use designcraft_geom::Rect;
use designcraft_pdf::{PdfOptions, export_pdf};

/// A mostly German story with one English paragraph and one French word, as a PDF with all
/// whitespace removed, so that keys and values read as `/Lang(de-DE)`.
fn squeezed(tagged: bool) -> String {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let text = "Das ist der erste Absatz mit dem Wort bonjour darin.\nThis one is English.\nUnd noch ein deutscher Absatz.";
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(50.0, 50.0, 500.0, 400.0), lid, text, ParaFormat::default()).unwrap();
    let story = d.story_mut(sid).unwrap();
    let mut set = |range: std::ops::Range<usize>, language: &str| story.format_chars(range, |f| f.over.language = Some(language.into()));
    set(0..text.len(), "de-DE");
    let word = text.find("bonjour").unwrap();
    set(word..word + "bonjour".len(), "fr-FR");
    let english = text.find("This").unwrap();
    set(english..english + "This one is English.".len(), "en-US");
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged, compress: false, ..PdfOptions::default() }).unwrap();
    String::from_utf8_lossy(&bytes).chars().filter(|c| !c.is_ascii_whitespace()).collect()
}

#[test]
fn tagged_export_marks_the_languages_of_the_document_its_paragraphs_and_runs() {
    let pdf = squeezed(true);
    let catalog = pdf.split("endobj").find(|object| object.contains("/Type/Catalog")).unwrap();
    assert!(catalog.contains("/Lang(de-DE)"), "{catalog}");
    let element = pdf.split("endobj").filter(|object| object.contains("/Type/StructElem") && object.contains("/Lang(en-US)")).count();
    assert_eq!(element, 1, "the English paragraph");
    // A marked-content property list ends where its sequence begins: `/MCID 1/Lang(fr-FR)>>BDC`.
    assert!(pdf.contains("/Lang(fr-FR)>>BDC"), "the French word");
    assert!(!pdf.contains("/Lang(de-DE)>>BDC"), "German runs inherit");
}
