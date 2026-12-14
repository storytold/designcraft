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

#[test]
fn a_track_deleted_heading_takes_no_link() {
    let mut d = Document::new(&NewDocument { pages: 3, facing_pages: false, ..NewDocument::default() });
    let heading = ParagraphStyle { name: "Heading".into(), ..d.styles.paragraph[0].clone() };
    d.styles_mut().paragraph.push(heading);
    let layer = d.default_layer();
    let mut first = None;
    for spread in [1, 2] {
        let rect = Rect::new(50.0, 50.0, 400.0, 200.0);
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(spread), rect, layer, "Body\nSummary\nBody", ParaFormat::default()).unwrap();
        d.story_mut(sid).unwrap().paras[1].style = "Heading".into();
        first.get_or_insert(sid);
    }
    let mut s = Session::new();
    s.add_document(DocState::new(d, None));
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1})).unwrap();
    s.execute("changes.track", &json!({"on": true})).unwrap();
    s.execute("text.select", &json!({"story": first.unwrap().0, "anchor": 5, "focus": 13})).unwrap();
    s.execute("text.delete", &json!({})).unwrap();
    assert_eq!(destinations(&mut s, json!({})), [2]);
}

#[test]
fn a_line_with_its_own_hyperlink_still_takes_its_heading() {
    let mut s = session();
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "pageNumbers": false})).unwrap();
    let toc = s.doc().unwrap().doc.toc.as_ref().unwrap().story;
    let at = s.doc().unwrap().doc.story(toc).unwrap().text.find("Summary").unwrap();
    s.execute("text.select", &json!({"story": toc.0, "anchor": at, "focus": at + "Summary".len()})).unwrap();
    s.execute("hyperlink.create", &json!({"page": 1})).unwrap();
    assert_eq!(destinations(&mut s, json!({})), [0, 2]);
}

/// A page 1 table of contents for `count` headings on page 2, all at one point size so that they
/// fit one tall page each.
fn long_session(count: usize, heading: &str) -> Session {
    let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, width: 400.0, height: 14_000.0, ..NewDocument::default() });
    let mut style = ParagraphStyle { name: "Heading".into(), ..d.styles.paragraph[0].clone() };
    style.chars.size = Some(1.0);
    d.styles_mut().paragraph.push(style);
    let layer = d.default_layer();
    let text = vec![heading; count].join("\n");
    let format = ParaFormat { style: "Heading".into(), ..Default::default() };
    d.add_text_frame(SpreadRef::Doc(1), Rect::new(0.0, 0.0, 400.0, 14_000.0), layer, &text, format).unwrap();
    let mut s = Session::new();
    s.add_document(DocState::new(d, None));
    let entries = json!([{"style": "Heading", "level": 1, "entryStyle": "Heading"}]);
    s.execute("toc.generate", &json!({"entries": entries, "page": 1, "rect": [0, 0, 400, 14_000]})).unwrap();
    s
}

#[test]
fn a_table_of_contents_of_many_lines_links_every_one() {
    let count = 10_500;
    let mut s = long_session(count, "Summary");
    let found = destinations(&mut s, json!({}));
    assert_eq!(found.len(), count);
    assert!(found.iter().all(|&page| page == 1));
}

#[test]
fn a_heading_too_long_to_match_takes_no_link() {
    let mut s = long_session(3, &"x".repeat(5000));
    assert_eq!(destinations(&mut s, json!({})), Vec::<usize>::new());
}
