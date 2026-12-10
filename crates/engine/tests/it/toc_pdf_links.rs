//! The lines of a table of contents are links in the exported PDF.

use designcraft_doc::build::NewDocument;
use designcraft_doc::{Document, ParaFormat, ParagraphStyle, SpreadRef};
use designcraft_engine::DocState;
use designcraft_engine::Session;
use designcraft_engine::cmd::base64_decode;
use designcraft_geom::Rect;
use hayro_syntax::object::{Array, Dict, MaybeRef, Name};
use serde_json::json;

/// A table of contents on page 1 for headings on pages 2 and 3, which have the same text.
fn session() -> Session {
    let mut d = Document::new(&NewDocument { pages: 3, facing_pages: false, ..NewDocument::default() });
    let heading = ParagraphStyle { name: "Heading".into(), ..d.styles.paragraph[0].clone() };
    d.styles_mut().paragraph.push(heading);
    let layer = d.default_layer();
    for spread in [1, 2] {
        let format = ParaFormat { style: "Heading".into(), ..Default::default() };
        d.add_text_frame(SpreadRef::Doc(spread), Rect::new(50.0, 50.0, 400.0, 200.0), layer, "Summary", format).unwrap();
    }
    let mut s = Session::new();
    s.add_document(DocState::new(d, None));
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1})).unwrap();
    s
}

/// For each link on the first page, the index of the page it goes to.
fn destinations(s: &mut Session, params: serde_json::Value) -> Vec<usize> {
    let out = s.execute("file.exportPdf", &params).unwrap();
    let pdf = hayro_syntax::Pdf::new(base64_decode(out["base64"].as_str().unwrap())).unwrap();
    let pages: Vec<_> = pdf.pages().iter().map(|p| p.raw().obj_id().unwrap().obj_number).collect();
    let Some(annots) = pdf.pages()[0].raw().get::<Array>(b"Annots") else { return Vec::new() };
    annots
        .iter::<Dict>()
        .map(|a| {
            assert_eq!(a.get::<Name>(b"Subtype").unwrap().as_str(), "Link");
            let dest = a.get::<Array>(b"Dest").or_else(|| a.get::<Dict>(b"A")?.get::<Array>(b"D")).unwrap();
            let Some(MaybeRef::Ref(page)) = dest.raw_iter().next() else { panic!("a destination starts with its page") };
            pages.iter().position(|&n| n == page.obj_number).unwrap()
        })
        .collect()
}

#[test]
fn table_of_contents_lines_link_to_their_headings() {
    let mut s = session();
    for tagged in [false, true] {
        assert_eq!(destinations(&mut s, json!({"tagged": tagged})), [1, 2], "tagged: {tagged}");
    }
}

#[test]
fn print_export_has_no_table_of_contents_links() {
    let mut s = session();
    let params = json!({"standard": "pdfx4", "tagged": true});
    assert_eq!(destinations(&mut s, params.clone()), Vec::<usize>::new());
    let out = s.execute("file.exportPdf", &params).unwrap();
    assert_eq!(designcraft_pdf::check_pdfx4(&base64_decode(out["base64"].as_str().unwrap())), Vec::<String>::new());
}

#[test]
fn an_edited_line_is_not_linked() {
    let mut s = session();
    let toc = s.doc().unwrap().doc.toc.as_ref().unwrap().story;
    let at = s.doc().unwrap().doc.story(toc).unwrap().text.find("Summary").unwrap();
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": at, "end": at + 1, "text": "X"})).unwrap();
    assert_eq!(destinations(&mut s, json!({})), [2]);
}
