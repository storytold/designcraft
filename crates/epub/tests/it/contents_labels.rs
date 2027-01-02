//! The labels of the EPUB table of contents (`nav.xhtml`) agree with the headings they link to.

use std::io::{Cursor, Read};

use designcraft_doc::build::NewDocument;
use designcraft_doc::geom::Rect;
use designcraft_doc::vars::{TextVariable, Use, VarKind, var_char};
use designcraft_doc::{Document, ExportTag, ParaFormat, SpreadRef, is_story_marker, story};
use designcraft_epub::{EpubOptions, export_epub};

/// A document of one story, every paragraph of it a heading, with `variable` as its only variable.
fn headings(text: &str, variable: TextVariable) -> Document {
    let mut doc = Document::new(&NewDocument::default());
    doc.text_variables = vec![variable];
    doc.styles_mut().export_tags.insert(format!("p:{}", story::BASIC_PARAGRAPH), ExportTag { tag: "h1".into(), ..Default::default() });
    let layer = doc.default_layer();
    doc.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 300.0, 300.0), layer, text, ParaFormat::default()).unwrap();
    doc
}

/// The text between each `open` tag (up to its `>`) and the next `close`, in order.
fn texts(xhtml: &str, open: &str, close: &str) -> Vec<String> {
    let inner = |rest: &str| Some(rest.split_once('>')?.1.split_once(close)?.0.to_string());
    xhtml.split(open).skip(1).filter_map(inner).collect()
}

/// The contents labels and the body's headings of the EPUB of `doc`.
fn labels_and_headings(doc: &Document) -> (Vec<String>, Vec<String>) {
    let mut zip = zip::ZipArchive::new(Cursor::new(export_epub(doc, &EpubOptions::default()).unwrap())).unwrap();
    let mut read = |path: &str| {
        let mut text = String::new();
        zip.by_name(path).unwrap().read_to_string(&mut text).unwrap();
        text
    };
    (texts(&read("OEBPS/nav.xhtml"), "<a ", "</a>"), texts(&read("OEBPS/content.xhtml"), "<h1", "</h1>"))
}

/// A heading's text variable shows its value in the contents too, also when the heading is
/// nothing else; what a user typed from the private-use area stays (#4631).
#[test]
fn a_contents_label_shows_the_value_of_a_variable_in_its_heading() {
    let var = var_char(0).unwrap();
    let product = TextVariable::new("Product", VarKind::Custom { text: "Widgets & Co".into() });
    let (labels, headings) = labels_and_headings(&headings(&format!("About {var} today\n{var}\nIcon \u{E200}\u{F000} set"), product));
    assert!(headings[0].contains("Widgets") && headings[2].contains("\u{E200}\u{F000}"), "{headings:?}");
    assert_eq!(labels, headings);
}

/// A variable without a value here (a running header needs the composed page) leaves no marker
/// in the contents, and a heading that shows nothing gets no entry.
#[test]
fn a_contents_label_leaves_out_a_variable_without_a_value() {
    let var = var_char(0).unwrap();
    let header = VarKind::RunningHeader { style: story::BASIC_PARAGRAPH.into(), use_: Use::FirstOnPage, character: false };
    let (labels, _) = labels_and_headings(&headings(&format!("Before{var}\n{var}\nAfter"), TextVariable::new("Header", header)));
    assert!(!labels.iter().any(|l| l.contains(is_story_marker)), "{labels:?}");
    assert_eq!(labels, ["Before", "After"]);
}
