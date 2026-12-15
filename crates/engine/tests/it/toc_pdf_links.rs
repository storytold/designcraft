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

/// Each link on the first page: the index of the page it goes to and its rectangle.
fn links(s: &mut Session, params: serde_json::Value) -> Vec<(usize, Vec<f32>)> {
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
            let rect = a.get::<Array>(b"Rect").unwrap().iter::<f32>().collect();
            (pages.iter().position(|&n| n == page.obj_number).unwrap(), rect)
        })
        .collect()
}

/// For each link on the first page, the index of the page it goes to.
fn destinations(s: &mut Session, params: serde_json::Value) -> Vec<usize> {
    links(s, params).into_iter().map(|(page, _)| page).collect()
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

#[test]
fn a_line_edited_with_a_leading_space_is_not_linked() {
    let mut s = session();
    let toc = s.doc().unwrap().doc.toc.as_ref().unwrap().story;
    let at = s.doc().unwrap().doc.story(toc).unwrap().text.find("Summary").unwrap();
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": at, "end": at, "text": " "})).unwrap();
    assert_eq!(destinations(&mut s, json!({})), [2]);
}

#[test]
fn a_line_edited_with_a_trailing_space_is_not_linked() {
    let mut s = session();
    let toc = s.doc().unwrap().doc.toc.as_ref().unwrap().story;
    let at = s.doc().unwrap().doc.story(toc).unwrap().text.find("Summary\t2").unwrap() + "Summary\t2".len();
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": at, "end": at, "text": " "})).unwrap();
    assert_eq!(destinations(&mut s, json!({})), [2]);
}

/// `s`'s document, to change.
fn doc_mut(s: &mut Session) -> &mut Document {
    std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc)
}

/// The table's frame (the first of its story).
fn table_frame(s: &Session) -> designcraft_doc::ItemId {
    let d = &s.doc().unwrap().doc;
    d.story(d.toc.as_ref().unwrap().story).unwrap().frames[0]
}

/// A rectangle on page 1, to group a frame with.
fn rectangle(s: &mut Session) -> u64 {
    s.execute("frame.create", &json!({"spread": 0, "rect": [400, 400, 450, 450], "shape": "rectangle"})).unwrap()["id"].as_u64().unwrap()
}

/// `ids` grouped, the group's id.
fn group(s: &mut Session, ids: &[u64]) -> designcraft_doc::ItemId {
    designcraft_doc::ItemId(s.execute("object.group", &json!({"ids": ids})).unwrap()["id"].as_u64().unwrap())
}

/// The table's frame anchored in the text of another frame, a text frame on a layer of its own:
/// the table is no longer on a spread of its own, but its lines are still drawn and still link.
/// `host_spread` is where the host's frame is; `hide_table` runs on the table's frame before it is
/// anchored, `change` on the session, the host's frame and its layer after.
fn anchored_session(
    host_spread: SpreadRef,
    hide_table: impl FnOnce(&mut designcraft_doc::Item),
    change: impl FnOnce(&mut Session, designcraft_doc::ItemId, designcraft_doc::LayerId),
) -> Session {
    let mut d = Document::new(&NewDocument { pages: 3, facing_pages: false, ..NewDocument::default() });
    let heading = ParagraphStyle { name: "Heading".into(), ..d.styles.paragraph[0].clone() };
    d.styles_mut().paragraph.push(heading);
    let layer = d.default_layer();
    for spread in [1, 2] {
        let format = ParaFormat { style: "Heading".into(), ..Default::default() };
        d.add_text_frame(SpreadRef::Doc(spread), Rect::new(50.0, 50.0, 400.0, 200.0), layer, "Summary", format).unwrap();
    }
    let mut host_layer = d.layers[0].clone();
    host_layer.id = designcraft_doc::LayerId(d.alloc());
    host_layer.name = "Host".into();
    let host_layer_id = host_layer.id;
    d.layers.push(host_layer);
    let (host_frame, host) =
        d.add_text_frame(host_spread, Rect::new(20.0, 20.0, 500.0, 700.0), host_layer_id, "Host ", ParaFormat::default()).unwrap();
    let mut s = Session::new();
    s.add_document(DocState::new(d, None));
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "rect": [30, 30, 330, 230]})).unwrap();
    let frame = table_frame(&s);
    hide_table(doc_mut(&mut s).item_mut(frame).unwrap());
    s.execute("anchored.insert", &json!({"ids": [frame.0], "story": host.0})).unwrap();
    assert!(s.doc().unwrap().doc.find(frame).is_none());
    change(&mut s, host_frame, host_layer_id);
    s
}

#[test]
fn a_table_of_contents_anchored_in_another_story_still_links() {
    let mut s = anchored_session(SpreadRef::Doc(0), |_| {}, |_, _, _| {});
    for params in [json!({}), json!({"tagged": true}), json!({"standard": "a2b", "tagged": true})] {
        assert_eq!(destinations(&mut s, params.clone()), [1, 2], "{params}");
    }
}

/// Each of `cases` made `change`, an export that has any link on the first page, plain or tagged.
fn linked<C>(cases: Vec<(&str, C)>, mut make: impl FnMut(C) -> Session) -> Vec<String> {
    let mut linked = Vec::new();
    for (name, case) in cases {
        let mut s = make(case);
        for tagged in [false, true] {
            if !destinations(&mut s, json!({"tagged": tagged})).is_empty() {
                linked.push(format!("{name}, tagged: {tagged}"));
            }
        }
    }
    linked
}

/// The PDF draws an anchored table with its host: nothing of it, and no link, when the host or
/// the table itself is not drawn.
#[test]
fn an_anchored_table_of_contents_that_is_not_drawn_takes_no_link() {
    type Change = Box<dyn FnOnce(&mut Session, designcraft_doc::ItemId, designcraft_doc::LayerId)>;
    let cases: Vec<(&str, (fn(&mut designcraft_doc::Item), Change))> = vec![
        ("hidden layer", (|_| {}, Box::new(|s, _, l| doc_mut(s).layer_mut(l).unwrap().visible = false))),
        ("layer that does not print", (|_| {}, Box::new(|s, _, l| doc_mut(s).layer_mut(l).unwrap().printable = false))),
        ("hidden host", (|_| {}, Box::new(|s, h, _| doc_mut(s).item_mut(h).unwrap().hidden = true))),
        ("nonprinting host", (|_| {}, Box::new(|s, h, _| doc_mut(s).item_mut(h).unwrap().nonprinting = true))),
        ("hidden table", (|t| t.hidden = true, Box::new(|_, _, _| {}))),
        ("nonprinting table", (|t| t.nonprinting = true, Box::new(|_, _, _| {}))),
        (
            "host in a nonprinting group",
            (
                |_| {},
                Box::new(|s, h, _| {
                    let r = rectangle(s);
                    let g = group(s, &[h.0, r]);
                    doc_mut(s).item_mut(g).unwrap().nonprinting = true;
                }),
            ),
        ),
        (
            "host in a hidden group",
            (
                |_| {},
                Box::new(|s, h, _| {
                    let r = rectangle(s);
                    let g = group(s, &[h.0, r]);
                    doc_mut(s).item_mut(g).unwrap().hidden = true;
                }),
            ),
        ),
        (
            "host in a nonprinting group in a group",
            (
                |_| {},
                Box::new(|s, h, _| {
                    let (r1, r2) = (rectangle(s), rectangle(s));
                    let inner = group(s, &[h.0, r1]);
                    let outer = group(s, &[inner.0, r2]);
                    doc_mut(s).item_mut(outer).unwrap().nonprinting = true;
                }),
            ),
        ),
        (
            "host in a group in a hidden group",
            (
                |_| {},
                Box::new(|s, h, _| {
                    let (r1, r2) = (rectangle(s), rectangle(s));
                    let inner = group(s, &[h.0, r1]);
                    let outer = group(s, &[inner.0, r2]);
                    doc_mut(s).item_mut(outer).unwrap().hidden = true;
                }),
            ),
        ),
    ];
    assert_eq!(linked(cases, |(hide, change)| anchored_session(SpreadRef::Doc(0), hide, change)), Vec::<String>::new());
}

/// A host in a group that is drawn leaves the table linked.
#[test]
fn an_anchored_table_of_contents_in_a_group_that_is_drawn_still_links() {
    let mut s = anchored_session(
        SpreadRef::Doc(0),
        |_| {},
        |s, h, _| {
            let r = rectangle(s);
            group(s, &[h.0, r]);
        },
    );
    assert_eq!(destinations(&mut s, json!({"tagged": true})), [1, 2]);
}

/// The PDF does not draw a table of contents' frame that is hidden, or in a group that is, or on a
/// layer that is hidden or does not print: no link on the blank page.
#[test]
fn a_table_of_contents_frame_that_is_hidden_takes_no_link() {
    type Change = Box<dyn FnOnce(&mut Session, designcraft_doc::ItemId)>;
    let cases: Vec<(&str, Change)> = vec![
        ("hidden frame", Box::new(|s, f| doc_mut(s).item_mut(f).unwrap().hidden = true)),
        (
            "hidden layer",
            Box::new(|s, f| {
                let layer = s.doc().unwrap().doc.item(f).unwrap().layer;
                doc_mut(s).layer_mut(layer).unwrap().visible = false;
            }),
        ),
        (
            "layer that does not print",
            Box::new(|s, f| {
                let layer = s.doc().unwrap().doc.item(f).unwrap().layer;
                doc_mut(s).layer_mut(layer).unwrap().printable = false;
            }),
        ),
        (
            "hidden group",
            Box::new(|s, f| {
                let r = rectangle(s);
                let g = group(s, &[f.0, r]);
                doc_mut(s).item_mut(g).unwrap().hidden = true;
            }),
        ),
    ];
    let found = linked(cases, |change| {
        let mut s = session();
        let frame = table_frame(&s);
        change(&mut s, frame);
        s
    });
    assert_eq!(found, Vec::<String>::new());
}

/// A nonprinting frame of a table that is not anchored keeps its links, as any frame does on a
/// document spread: an object flattened for its effects leaves a nonprinting stand-in that carries
/// the links of its frame.
#[test]
fn a_nonprinting_table_of_contents_frame_keeps_its_links() {
    let mut s = session();
    let frame = table_frame(&s);
    doc_mut(&mut s).item_mut(frame).unwrap().nonprinting = true;
    assert_eq!(destinations(&mut s, json!({"tagged": true})), [1, 2]);
    let mut s = session();
    let frame = table_frame(&s);
    let r = rectangle(&mut s);
    let g = group(&mut s, &[frame.0, r]);
    doc_mut(&mut s).item_mut(g).unwrap().nonprinting = true;
    assert_eq!(destinations(&mut s, json!({})), [1, 2]);
}

/// A group that is drawn leaves its table linked.
#[test]
fn a_table_of_contents_frame_in_a_group_that_is_drawn_still_links() {
    let mut s = session();
    let frame = table_frame(&s);
    let r = rectangle(&mut s);
    group(&mut s, &[frame.0, r]);
    assert_eq!(destinations(&mut s, json!({"tagged": true})), [1, 2]);
}

/// What the table writes for a heading is matched exactly: a heading with spaces at its ends, a
/// soft return, a no-break space, a right-to-left mark or a soft hyphen, and a separator with
/// spaces, give lines that still link.
#[test]
fn lines_the_table_wrote_with_odd_whitespace_still_link() {
    for (heading, number, separator) in [
        ("  Sum\u{2028}mary \t", "after", " "),
        ("Summary", "before", "  "),
        ("Summary ", "none", "\t"),
        ("Sum\u{a0}mary", "after", "\t"),
        ("\u{a0}Summary\u{a0}", "after", "\t"),
        ("\u{200f}Summary\u{200f}", "after", "\t"),
        ("Sum\u{ad}mary", "none", "\t"),
    ] {
        let mut d = Document::new(&NewDocument { pages: 3, facing_pages: false, ..NewDocument::default() });
        let style = ParagraphStyle { name: "Heading".into(), ..d.styles.paragraph[0].clone() };
        d.styles_mut().paragraph.push(style);
        let layer = d.default_layer();
        let format = ParaFormat { style: "Heading".into(), ..Default::default() };
        d.add_text_frame(SpreadRef::Doc(1), Rect::new(50.0, 50.0, 400.0, 200.0), layer, heading, format).unwrap();
        let mut s = Session::new();
        s.add_document(DocState::new(d, None));
        let entries = json!([{"style": "Heading", "level": 1, "entryStyle": "Heading", "pageNumber": number, "separator": separator}]);
        s.execute("toc.generate", &json!({"entries": entries, "page": 1})).unwrap();
        assert_eq!(destinations(&mut s, json!({})), [1], "{heading:?} {number} {separator:?}");
    }
}

/// A table anchored in a frame on a parent page gets no link.
#[test]
fn a_table_of_contents_anchored_on_a_parent_page_takes_no_link() {
    let mut s = anchored_session(SpreadRef::Parent(0), |_| {}, |_, _, _| {});
    assert_eq!(destinations(&mut s, json!({})), Vec::<usize>::new());
}

/// A host the PDF draws with an effect on it still carries its anchored table's links.
#[test]
fn an_anchored_table_of_contents_in_a_feathered_host_still_links() {
    let mut s = anchored_session(SpreadRef::Doc(0), |_| {}, |s, h, _| doc_mut(s).item_mut(h).unwrap().effects.gradient_feather.on = true);
    assert_eq!(destinations(&mut s, json!({})), [1, 2]);
}

/// A table of contents on page 1 for `headings` headings called `Summary`, one on each of the
/// pages after it, with or without page numbers.
fn identical_headings(headings: usize, page_numbers: bool) -> Session {
    let mut d = Document::new(&NewDocument { pages: headings + 1, facing_pages: false, ..NewDocument::default() });
    let style = ParagraphStyle { name: "Heading".into(), ..d.styles.paragraph[0].clone() };
    d.styles_mut().paragraph.push(style);
    let layer = d.default_layer();
    for spread in 1..=headings {
        let format = ParaFormat { style: "Heading".into(), ..Default::default() };
        d.add_text_frame(SpreadRef::Doc(spread), Rect::new(50.0, 50.0, 400.0, 200.0), layer, "Summary", format).unwrap();
    }
    let mut s = Session::new();
    s.add_document(DocState::new(d, None));
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "pageNumbers": page_numbers})).unwrap();
    s
}

/// A row typed or copied at the end of the table.
fn add_row(s: &mut Session, row: &str) {
    let toc = s.doc().unwrap().doc.toc.as_ref().unwrap().story;
    let end = s.doc().unwrap().doc.story(toc).unwrap().text.len();
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": end, "end": end, "text": format!("\n{row}")})).unwrap();
}

/// Each heading is the destination of one row of the table: a row beyond them has no link.
#[test]
fn a_copy_of_the_only_row_takes_no_link() {
    let mut s = identical_headings(1, false);
    add_row(&mut s, "Summary");
    assert_eq!(destinations(&mut s, json!({})), [1]);
}

#[test]
fn a_third_row_for_two_headings_of_one_name_takes_no_link() {
    let mut s = identical_headings(2, false);
    add_row(&mut s, "Summary");
    for tagged in [false, true] {
        assert_eq!(destinations(&mut s, json!({"tagged": tagged})), [1, 2], "tagged: {tagged}");
    }
}

#[test]
fn a_copy_of_a_row_with_its_page_number_takes_no_link() {
    let mut s = identical_headings(2, true);
    add_row(&mut s, "Summary\t3");
    add_row(&mut s, "Summary\t4");
    assert_eq!(destinations(&mut s, json!({})), [1, 2]);
    // The same row twice for one heading.
    let mut s = identical_headings(1, true);
    add_row(&mut s, "Summary\t2");
    assert_eq!(destinations(&mut s, json!({})), [1]);
}

/// The headings go to the rows in order: with a row added in front, the rows from the first take
/// them and the last has none. The links are where those two rows are, not just two links.
#[test]
fn the_headings_go_to_the_rows_in_order() {
    let rows = links(&mut identical_headings(2, false), json!({}));
    assert_eq!(rows.len(), 2);
    let mut s = identical_headings(2, false);
    let toc = s.doc().unwrap().doc.toc.as_ref().unwrap().story;
    let at = s.doc().unwrap().doc.story(toc).unwrap().text.find("Summary").unwrap();
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": at, "end": at, "text": "Summary\n"})).unwrap();
    assert_eq!(links(&mut s, json!({})), rows);
}

/// As many rows as headings, in a table nobody has changed, all link.
#[test]
fn as_many_rows_as_headings_all_link() {
    for (headings, page_numbers) in [(1, false), (2, false), (3, false), (2, true)] {
        let mut s = identical_headings(headings, page_numbers);
        let expected: Vec<usize> = (1..=headings).collect();
        assert_eq!(destinations(&mut s, json!({})), expected, "{headings} headings, page numbers: {page_numbers}");
    }
}

/// The table's text, tracked-deleted from `start` to `end`.
fn track_delete(s: &mut Session, start: usize, end: usize) {
    let toc = s.doc().unwrap().doc.toc.as_ref().unwrap().story;
    s.execute("changes.track", &json!({"on": true})).unwrap();
    s.execute("text.select", &json!({"story": toc.0, "anchor": start, "focus": end})).unwrap();
    s.execute("text.delete", &json!({})).unwrap();
}

/// A row whose page number is track-deleted is drawn without it: it no longer reads as the table
/// wrote it, so it has no link, as an edited row has none.
#[test]
fn a_row_with_its_page_number_track_deleted_takes_no_link() {
    let mut s = session();
    let toc = s.doc().unwrap().doc.toc.as_ref().unwrap().story;
    let at = s.doc().unwrap().doc.story(toc).unwrap().text.find("Summary\t2").unwrap() + "Summary\t".len();
    track_delete(&mut s, at, at + 1);
    assert_eq!(destinations(&mut s, json!({})), [2]);
}

/// A row that is track-deleted is not drawn: it takes no heading, so a row that reads the same
/// takes the first one.
#[test]
fn a_track_deleted_row_takes_no_heading() {
    let mut s = identical_headings(2, false);
    let toc = s.doc().unwrap().doc.toc.as_ref().unwrap().story;
    let at = s.doc().unwrap().doc.story(toc).unwrap().text.find("Summary").unwrap();
    track_delete(&mut s, at, at + "Summary\n".len());
    assert_eq!(destinations(&mut s, json!({})), [1]);
}

/// A hyperlink of the document's own on the table's frame, or on a group around it, covers its
/// lines: they get no link of their own. A link on another object does not.
#[test]
fn a_link_on_the_tables_frame_wins_over_its_lines() {
    for in_group in [false, true] {
        let mut s = session();
        let frame = table_frame(&s);
        let target = if in_group {
            let r = rectangle(&mut s);
            group(&mut s, &[frame.0, r]).0
        } else {
            frame.0
        };
        s.execute("hyperlink.create", &json!({"page": 3, "ids": [target]})).unwrap();
        for tagged in [false, true] {
            assert_eq!(destinations(&mut s, json!({"tagged": tagged})), [2], "group: {in_group}, tagged: {tagged}");
        }
    }
    let mut s = session();
    let r = rectangle(&mut s);
    s.execute("hyperlink.create", &json!({"page": 1, "ids": [r]})).unwrap();
    assert_eq!(destinations(&mut s, json!({})), [0, 1, 2]);
}

/// A story threaded through a frame on each page: each heading's line links to the page of the
/// frame that holds the heading.
#[test]
fn headings_in_threaded_frames_link_to_their_own_pages() {
    let mut d = Document::new(&NewDocument { pages: 4, facing_pages: false, ..NewDocument::default() });
    let style = ParagraphStyle { name: "Heading".into(), ..d.styles.paragraph[0].clone() };
    d.styles_mut().paragraph.push(style);
    let layer = d.default_layer();
    let mut previous = None;
    for (spread, name) in [(1, "Alpha"), (2, "Beta"), (3, "Gamma")] {
        let format = ParaFormat { style: "Heading".into(), ..Default::default() };
        let (frame, _) = d.add_text_frame(SpreadRef::Doc(spread), Rect::new(50.0, 50.0, 400.0, 66.0), layer, name, format).unwrap();
        if let Some(from) = previous {
            d.thread(from, frame).unwrap();
        }
        previous = Some(frame);
    }
    let mut s = Session::new();
    s.add_document(DocState::new(d, None));
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1})).unwrap();
    assert_eq!(destinations(&mut s, json!({})), [1, 2, 3]);
}
