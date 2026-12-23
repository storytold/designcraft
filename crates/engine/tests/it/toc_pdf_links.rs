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
    page_links(&pdf)
}

fn page_links(pdf: &hayro_syntax::Pdf) -> Vec<(usize, Vec<f32>)> {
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
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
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
// The explicit link belongs to its row. It does not resolve a different row.
fn a_line_with_its_own_hyperlink_still_takes_its_heading() {
    let mut s = session();
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "pageNumbers": false})).unwrap();
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    let at = s.doc().unwrap().doc.story(toc).unwrap().text.find("Summary").unwrap();
    s.execute("text.select", &json!({"story": toc.0, "anchor": at, "focus": at + "Summary".len()})).unwrap();
    s.execute("hyperlink.create", &json!({"page": 1})).unwrap();
    assert_eq!(destinations(&mut s, json!({})), [0]);
}

/// A page 1 table of contents for `count` headings on page 2, all at one point size so that they
/// fit one tall page each.
fn long_session(count: usize, heading: &str) -> Session {
    let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, width: 400.0, height: 14_000.0, ..NewDocument::default() });
    let mut style = ParagraphStyle { name: "Heading".into(), ..d.styles.paragraph[0].clone() };
    style.chars.size = Some(1.0);
    d.styles_mut().paragraph.push(style);
    let layer = d.default_layer();
    let text = (0..count).map(|i| format!("{heading} {i}")).collect::<Vec<_>>().join("\n");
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
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    let at = s.doc().unwrap().doc.story(toc).unwrap().text.find("Summary").unwrap();
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": at, "end": at, "text": " "})).unwrap();
    assert_eq!(destinations(&mut s, json!({})), [2]);
}

#[test]
fn a_line_edited_with_a_trailing_space_is_not_linked() {
    let mut s = session();
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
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
    d.story(d.tocs.first().unwrap().story).unwrap().frames[0]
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
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    let end = s.doc().unwrap().doc.story(toc).unwrap().text.len();
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": end, "end": end, "text": format!("\n{row}")})).unwrap();
}

/// Both rows identify the same single heading, so both can link to it.
#[test]
fn a_copy_of_the_only_row_links_to_the_same_heading() {
    let mut s = identical_headings(1, false);
    add_row(&mut s, "Summary");
    assert_eq!(destinations(&mut s, json!({})), [1, 1]);
}

#[test]
fn a_third_row_for_two_headings_of_one_name_leaves_all_three_without_a_link() {
    let mut s = identical_headings(2, false);
    add_row(&mut s, "Summary");
    for tagged in [false, true] {
        assert_eq!(destinations(&mut s, json!({"tagged": tagged})), Vec::<usize>::new(), "tagged: {tagged}");
    }
}

/// A displayed page number identifies one heading even if the row is copied.
#[test]
fn a_copy_of_a_row_with_its_page_number_keeps_the_same_destination() {
    let mut s = identical_headings(2, true);
    add_row(&mut s, "Summary\t3");
    add_row(&mut s, "Summary\t4");
    assert_eq!(destinations(&mut s, json!({})), [1, 2, 2]);
    // The same row twice for one heading.
    let mut s = identical_headings(1, true);
    add_row(&mut s, "Summary\t2");
    assert_eq!(destinations(&mut s, json!({})), [1, 1]);
}

/// A row added in front of rows that read the same changes which heading each of them would take:
/// none of them is linked.
#[test]
fn a_row_added_in_front_of_rows_that_read_the_same_links_none_of_them() {
    let mut s = identical_headings(2, false);
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    let at = s.doc().unwrap().doc.story(toc).unwrap().text.find("Summary").unwrap();
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": at, "end": at, "text": "Summary\n"})).unwrap();
    assert_eq!(destinations(&mut s, json!({})), Vec::<usize>::new());
}

/// The numbers resolve the two rows, whose rectangles follow the table’s order.
#[test]
fn the_headings_go_to_the_rows_in_order() {
    let rows = links(&mut identical_headings(2, true), json!({}));
    assert_eq!(rows.iter().map(|r| r.0).collect::<Vec<_>>(), [1, 2]);
    // The first row is the higher one on the page: the top edge of its rectangle is the greater.
    assert!(rows[0].1[3] > rows[1].1[3], "{rows:?}");
}

/// Row count cannot disambiguate identical headings. Displayed page numbers can.
#[test]
fn row_count_cannot_disambiguate_headings() {
    for (headings, page_numbers) in [(1, false), (2, false), (3, false), (2, true)] {
        let mut s = identical_headings(headings, page_numbers);
        let expected: Vec<usize> = if headings == 1 || page_numbers { (1..=headings).collect() } else { Vec::new() };
        assert_eq!(destinations(&mut s, json!({})), expected, "{headings} headings, page numbers: {page_numbers}");
    }
}

/// The table's text, tracked-deleted from `start` to `end`.
fn track_delete(s: &mut Session, start: usize, end: usize) {
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    s.execute("changes.track", &json!({"on": true})).unwrap();
    s.execute("text.select", &json!({"story": toc.0, "anchor": start, "focus": end})).unwrap();
    s.execute("text.delete", &json!({})).unwrap();
}

/// A row whose page number is track-deleted is drawn without it: it no longer reads as the table
/// wrote it, so it has no link, as an edited row has none.
#[test]
fn a_row_with_its_page_number_track_deleted_takes_no_link() {
    let mut s = session();
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    let at = s.doc().unwrap().doc.story(toc).unwrap().text.find("Summary\t2").unwrap() + "Summary\t".len();
    track_delete(&mut s, at, at + 1);
    assert_eq!(destinations(&mut s, json!({})), [2]);
}

/// Removing a row from view leaves the other row just as ambiguous.
#[test]
fn a_track_deleted_row_takes_no_heading() {
    let mut s = identical_headings(2, false);
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    let at = s.doc().unwrap().doc.story(toc).unwrap().text.find("Summary").unwrap();
    track_delete(&mut s, at, at + "Summary\n".len());
    for params in [json!({}), json!({"tagged": true}), json!({"tagged": true, "standard": "pdfa2b"})] {
        assert!(destinations(&mut s, params).is_empty());
    }
    let mut s = identical_headings(2, true);
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    let at = s.doc().unwrap().doc.story(toc).unwrap().text.find("Summary").unwrap();
    track_delete(&mut s, at, at + "Summary\t2\n".len());
    assert_eq!(destinations(&mut s, json!({})), [2]);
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

/// A link of the document's own on the frame that holds an anchored table, or on a group around
/// that frame, covers the table's lines as it covers those of a table on a spread.
#[test]
fn a_link_on_the_host_of_an_anchored_table_wins_over_its_lines() {
    for in_group in [false, true] {
        let mut s = anchored_session(
            SpreadRef::Doc(0),
            |_| {},
            |s, h, _| {
                let target = if in_group {
                    let r = rectangle(s);
                    group(s, &[h.0, r]).0
                } else {
                    h.0
                };
                s.execute("hyperlink.create", &json!({"page": 1, "ids": [target]})).unwrap();
            },
        );
        for tagged in [false, true] {
            assert_eq!(destinations(&mut s, json!({"tagged": tagged})), [0], "group: {in_group}, tagged: {tagged}");
        }
    }
}

/// The title is skipped when the table still has it, even when it reads like an entry, and not
/// when it has been deleted: then the first line is an entry.
#[test]
fn only_a_title_that_is_still_there_is_skipped() {
    let mut s = session();
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": 0, "end": "Contents\n".len(), "text": ""})).unwrap();
    assert_eq!(destinations(&mut s, json!({})), [1, 2]);
    let mut s = identical_headings(1, false);
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "title": "Summary", "pageNumbers": false, "replace": true})).unwrap();
    assert_eq!(destinations(&mut s, json!({})), [1]);
}

/// A table of contents on page 1 for two `Summary` headings on pages 2 and 3, optional page numbers and
/// no title, threaded through a frame for each of its two lines. Returns the frames.
fn two_frame_session(page_numbers: bool) -> (Session, designcraft_doc::ItemId, designcraft_doc::ItemId) {
    let mut d = Document::new(&NewDocument { pages: 3, facing_pages: false, ..NewDocument::default() });
    let style = ParagraphStyle { name: "Heading".into(), ..d.styles.paragraph[0].clone() };
    d.styles_mut().paragraph.push(style);
    let layer = d.default_layer();
    for spread in [1, 2] {
        let format = ParaFormat { style: "Heading".into(), ..Default::default() };
        d.add_text_frame(SpreadRef::Doc(spread), Rect::new(50.0, 50.0, 400.0, 200.0), layer, "Summary", format).unwrap();
    }
    let mut s = Session::new();
    s.add_document(DocState::new(d, None));
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "pageNumbers": page_numbers, "title": "", "rect": [30, 30, 330, 46]}))
        .unwrap();
    let first = table_frame(&s);
    let (second, _) =
        doc_mut(&mut s).add_text_frame(SpreadRef::Doc(0), Rect::new(30.0, 100.0, 330.0, 116.0), layer, "", ParaFormat::default()).unwrap();
    doc_mut(&mut s).thread(first, second).unwrap();
    (s, first, second)
}

/// Hiding the first row does not make the remaining row unambiguous.
#[test]
fn a_line_in_a_hidden_frame_takes_no_heading() {
    let (mut s, first, _) = two_frame_session(false);
    doc_mut(&mut s).item_mut(first).unwrap().hidden = true;
    for params in [json!({}), json!({"tagged": true}), json!({"tagged": true, "standard": "pdfa2b"})] {
        assert!(destinations(&mut s, params).is_empty());
    }
    let (mut s, first, _) = two_frame_session(true);
    assert_eq!(destinations(&mut s, json!({})), [1, 2]);
    doc_mut(&mut s).item_mut(first).unwrap().hidden = true;
    assert_eq!(destinations(&mut s, json!({})), [2]);
}

/// Explicit text links and cross-references find their text where they always did: the stricter
/// placement of the table's own links (an anchored frame whose host is not drawn has none) does
/// not apply to them.
#[test]
fn an_explicit_link_on_the_table_keeps_its_place_when_a_frame_is_anchored_in_an_unprinted_host() {
    let (mut s, first, _) = two_frame_session(false);
    let layer = s.doc().unwrap().doc.default_layer();
    let (_, host) =
        doc_mut(&mut s).add_text_frame(SpreadRef::Doc(0), Rect::new(20.0, 300.0, 500.0, 700.0), layer, "Host ", ParaFormat::default()).unwrap();
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    s.execute("text.select", &json!({"story": toc.0, "anchor": 0, "focus": 4})).unwrap();
    s.execute("hyperlink.create", &json!({"page": 1})).unwrap();
    s.execute("anchored.insert", &json!({"ids": [first.0], "story": host.0})).unwrap();
    let host_frame = s.doc().unwrap().doc.story(host).unwrap().frames[0];
    doc_mut(&mut s).item_mut(host_frame).unwrap().nonprinting = true;
    // The explicit link survives. The other row still matches two headings.
    assert_eq!(destinations(&mut s, json!({})), [0]);
}

/// A line whose heading is on a page that is not exported gets no link; the others go to where
/// their pages are in the file.
#[test]
fn a_heading_on_a_page_that_is_not_exported_takes_no_link() {
    let mut s = session();
    assert_eq!(destinations(&mut s, json!({"pages": "1,3"})), [1]);
}

#[test]
fn deleting_a_title_identical_to_the_first_entry_keeps_the_unique_link() {
    // Removing the title exposes the first entry. Its text still needs a unique match.
    for (heading_count, expected) in [(1, vec![1]), (2, Vec::new())] {
        let mut s = identical_headings(heading_count, false);
        s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "title": "Summary", "pageNumbers": false, "replace": true})).unwrap();
        let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
        s.execute("story.replaceRange", &json!({"story": toc.0, "start": 0, "end": "Summary\n".len(), "text": ""})).unwrap();
        for params in [json!({}), json!({"tagged": true}), json!({"tagged": true, "standard": "pdfa2b"})] {
            assert_eq!(destinations(&mut s, params), expected);
        }
    }
}

#[test]
fn a_copy_cannot_take_the_place_of_a_deleted_entry_after_title_removal() {
    let mut s = identical_headings(3, false);
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "title": "Contents", "pageNumbers": false, "replace": true})).unwrap();
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    let title_end = "Contents\n".len();
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": title_end, "end": title_end + "Summary\n".len(), "text": ""})).unwrap();
    add_row(&mut s, "Summary");
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": 0, "end": title_end, "text": ""})).unwrap();
    // The surviving text and the copy all match more than one heading.
    for params in [json!({}), json!({"tagged": true}), json!({"tagged": true, "standard": "pdfa2b"})] {
        assert_eq!(destinations(&mut s, params), Vec::<usize>::new());
    }
}

#[test]
fn deleting_the_middle_of_three_same_name_entries_leaves_ambiguous_rows() {
    let mut s = identical_headings(3, false);
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    let start = "Contents\nSummary\n".len();
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": start, "end": start + "Summary\n".len(), "text": ""})).unwrap();
    // Deleting the middle row still leaves three matching headings.
    assert!(destinations(&mut s, json!({})).is_empty());
}

#[test]
fn identical_byte_replacement_keeps_generated_links() {
    // An identical edit preserves the match. Two headings without numbers remain ambiguous.
    for (page_numbers, expected) in [(true, vec![1, 2]), (false, Vec::new())] {
        let mut s = identical_headings(2, page_numbers);
        let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
        let original = s.doc().unwrap().doc.story(toc).unwrap().text.clone();
        let at = original.find("Summary").unwrap() + 1;
        let params = [json!({}), json!({"tagged": true}), json!({"tagged": true, "standard": "pdfa2b"})];
        for p in &params {
            assert_eq!(destinations(&mut s, p.clone()), expected);
        }
        s.execute("story.replaceRange", &json!({"story": toc.0, "start": at, "end": at + 1, "text": &original[at..at + 1]})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(toc).unwrap().text, original);
        let got: Vec<_> = params.into_iter().map(|p| destinations(&mut s, p)).collect();
        assert_eq!(got, vec![expected; 3]);
    }
}

#[test]
fn identical_byte_replacement_with_formatted_paste_keeps_its_link() {
    // An identical edit preserves the match. Two headings without numbers remain ambiguous.
    for (page_numbers, expected) in [(true, vec![1, 2]), (false, Vec::new())] {
        let mut s = identical_headings(2, page_numbers);
        let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
        let original = s.doc().unwrap().doc.story(toc).unwrap().text.clone();
        let at = original.find("Summary").unwrap();
        s.execute("text.select", &json!({"story": toc.0, "anchor": at, "focus": at + "Summary".len()})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        assert_eq!(s.execute("edit.paste", &json!({})).unwrap()["formatted"], true);
        assert_eq!(s.doc().unwrap().doc.story(toc).unwrap().text, original);
        assert_eq!(destinations(&mut s, json!({})), expected);
    }
}

#[test]
fn a_formatted_paste_over_the_whole_title_stays_the_title() {
    // Pasted text takes the title's place, so a title that reads like a heading gets no link.
    let mut s = identical_headings(1, false);
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "title": "Contents", "pageNumbers": false, "replace": true})).unwrap();
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    s.execute("text.select", &json!({"story": toc.0, "anchor": 0, "focus": "Contents\n".len()})).unwrap();
    s.execute("text.insert", &json!({"text": "Summary\n"})).unwrap();
    s.execute("text.select", &json!({"story": toc.0, "anchor": 0, "focus": "Summary\n".len()})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("text.insert", &json!({"text": "Contents\n"})).unwrap();
    s.execute("text.select", &json!({"story": toc.0, "anchor": 0, "focus": "Contents\n".len()})).unwrap();
    assert_eq!(s.execute("edit.paste", &json!({})).unwrap()["formatted"], true);
    assert_eq!(s.doc().unwrap().doc.story(toc).unwrap().text, "Summary\nSummary");
    assert_eq!(destinations(&mut s, json!({})), [1]);
}

#[test]
fn changing_the_title_to_the_clipboard_keeps_it_the_title() {
    // Find/Change puts the copy where the title was: a title that reads like a heading gets no link.
    let mut s = identical_headings(1, false);
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "title": "Contents", "pageNumbers": false, "replace": true})).unwrap();
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    s.execute("text.select", &json!({"story": toc.0, "anchor": 0, "focus": "Contents\n".len()})).unwrap();
    s.execute("text.insert", &json!({"text": "Summary\n"})).unwrap();
    s.execute("text.select", &json!({"story": toc.0, "anchor": 0, "focus": "Summary\n".len()})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("text.insert", &json!({"text": "Contents\n"})).unwrap();
    assert_eq!(s.execute("find.change", &json!({"find": "Contents^p", "change": "^c"})).unwrap()["count"], 1);
    assert_eq!(s.doc().unwrap().doc.story(toc).unwrap().text, "Summary\nSummary");
    assert_eq!(destinations(&mut s, json!({})), [1]);
}

#[test]
fn a_row_cut_off_by_a_frame_around_the_table_is_not_linked() {
    // The first frame of the table is pasted into a frame; the second stays on the page.
    for (height, expected) in [(200.0, vec![1, 2, 2]), (44.0, vec![1])] {
        let mut s = wrapped_row_session();
        let first = table_frame(&s);
        thread_new_frame(&mut s, first, Rect::new(30.0, 100.0, 180.0, 160.0));
        let holder =
            s.execute("frame.create", &json!({"spread": 0, "rect": [30, 30, 180, height], "shape": "rectangle"})).unwrap()["id"].as_u64().unwrap();
        let d = doc_mut(&mut s);
        let child = d.take_item(first).unwrap();
        d.item_mut(designcraft_doc::ItemId(holder)).unwrap().content = designcraft_doc::Content::Group { items: vec![child] };
        for tagged in [false, true] {
            assert_eq!(destinations(&mut s, json!({"tagged": tagged})), expected, "height: {height}, tagged: {tagged}");
        }
    }
}

#[test]
fn replacing_a_heading_with_a_lookalike_leaves_the_other_heading_unambiguous() {
    let mut s = identical_headings(2, false);
    let heading = s.doc().unwrap().doc.stories.iter().filter(|(_, story)| story.text == "Summary").map(|(id, _)| *id).min_by_key(|id| id.0).unwrap();
    // Cyrillic Dze resembles an ASCII S but is different text. Both existing rows
    // now identify the sole remaining ASCII heading, on page 3.
    s.execute("story.replaceRange", &json!({"story": heading.0, "start": 0, "end": 1, "text": "Ѕ"})).unwrap();
    for params in [json!({}), json!({"tagged": true}), json!({"tagged": true, "standard": "pdfa2b"})] {
        assert_eq!(destinations(&mut s, params), [2, 2]);
    }
}

#[test]
fn deleting_title_and_first_entry_leaves_the_unique_heading_link() {
    // The deleted first entry and the copy at the end used to shift the links
    // for the group of identical headings in seed 466.
    let mut s = identical_headings(4, false);
    let distinct = s.doc().unwrap().doc.stories.iter().filter(|(_, story)| story.text == "Summary").map(|(id, _)| *id).max_by_key(|id| id.0).unwrap();
    s.execute("story.replaceRange", &json!({"story": distinct.0, "start": 0, "end": 7, "text": "Beta"})).unwrap();
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "title": "Summary", "pageNumbers": false, "replace": true})).unwrap();
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": 0, "end": "Summary\nSummary\n".len(), "text": ""})).unwrap();
    add_row(&mut s, "Summary");
    for params in [json!({}), json!({"tagged": true}), json!({"tagged": true, "standard": "pdfa2b"})] {
        assert_eq!(destinations(&mut s, params), [4]);
    }
}

#[test]
fn heading_whitespace_cannot_hide_a_second_match() {
    let mut s = identical_headings(2, false);
    let heading = s.doc().unwrap().doc.stories.iter().filter(|(_, story)| story.text == "Summary").map(|(id, _)| *id).min_by_key(|id| id.0).unwrap();
    s.execute("story.replaceRange", &json!({"story": heading.0, "start": 7, "end": 7, "text": " ".repeat(5000)})).unwrap();
    // TOC generation trims both headings to "Summary". The long source
    // paragraph still makes the short row ambiguous.
    assert!(destinations(&mut s, json!({})).is_empty());
}

#[test]
fn an_edited_title_matching_an_entry_keeps_only_its_explicit_link() {
    let mut s = identical_headings(1, false);
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "title": "Contents", "pageNumbers": false, "replace": true})).unwrap();
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    let modes = [json!({}), json!({"tagged": true}), json!({"tagged": true, "standard": "pdfa2b"})];
    let entries = modes.each_ref().map(|params| links(&mut s, params.clone()));
    assert!(entries.iter().all(|annotations| annotations.len() == 1 && annotations[0].0 == 1));

    s.execute("story.replaceRange", &json!({"story": toc.0, "start": 0, "end": "Contents".len(), "text": "Summary"})).unwrap();
    for (params, entry) in modes.iter().zip(entries) {
        assert_eq!(links(&mut s, params.clone()), entry);
    }

    s.execute("text.select", &json!({"story": toc.0, "anchor": 0, "focus": "Summary".len()})).unwrap();
    s.execute("hyperlink.create", &json!({"page": 1})).unwrap();
    for params in modes {
        let mut annotations = links(&mut s, params);
        annotations.sort_by(|a, b| b.1[1].total_cmp(&a.1[1]));
        assert_eq!(annotations.iter().map(|(page, _)| *page).collect::<Vec<_>>(), [0, 1]);
    }
}

#[test]
fn freds_inserted_first_row_leaves_only_the_explicit_link() {
    let mut s = identical_headings(2, false);
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    let at = s.doc().unwrap().doc.story(toc).unwrap().text.find("Summary").unwrap();
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": at, "end": at, "text": "Summary\n"})).unwrap();
    let last = at + 2 * "Summary\n".len();
    s.execute("text.select", &json!({"story": toc.0, "anchor": last, "focus": last + "Summary".len()})).unwrap();
    s.execute("hyperlink.create", &json!({"page": 1})).unwrap();
    for params in [json!({}), json!({"tagged": true}), json!({"tagged": true, "standard": "pdfa2b"})] {
        assert_eq!(destinations(&mut s, params), [0]);
    }
}

#[test]
fn legacy_title_edited_to_match_the_first_entry() {
    check_replaced_title(true, "Contents");
}

#[test]
fn replacing_the_title_paragraph_keeps_it_out_of_the_links() {
    check_replaced_title(false, "Contents\n");
}

fn check_replaced_title(legacy: bool, removed: &str) {
    let mut s = identical_headings(1, false);
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "title": "Contents", "pageNumbers": false, "replace": true})).unwrap();
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    if legacy {
        let mut serialized = serde_json::to_value(&s.doc().unwrap().doc).unwrap();
        serialized["stories"][toc.0.to_string()].as_object_mut().unwrap().remove("generatedTocTitle");
        s = Session::new();
        s.add_document(DocState::new(serde_json::from_value(serialized).unwrap(), None));
    }
    let replacement = if removed.ends_with('\n') { "Summary\n" } else { "Summary" };
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": 0, "end": removed.len(), "text": replacement})).unwrap();

    check_entry_link_on_edited_table(&mut s, toc);
}

fn check_entry_link_on_edited_table(s: &mut Session, toc: designcraft_doc::StoryId) {
    // Render the same edited document with only an explicit link on the entry. This
    // measures the correct rectangle even if editing the title changed the layout.
    let mut reference = Session::new();
    reference.add_document(DocState::new(s.doc().unwrap().doc.as_ref().clone(), None));
    let entry = reference.doc().unwrap().doc.story(toc).unwrap().para_ranges()[1].clone();
    reference.execute("text.select", &json!({"story": toc.0, "anchor": entry.start, "focus": entry.end})).unwrap();
    reference.execute("hyperlink.create", &json!({"page": 2})).unwrap();
    doc_mut(&mut reference).tocs.clear();
    for params in [json!({}), json!({"tagged": true}), json!({"tagged": true, "standard": "pdfa2b"})] {
        let expected = links(&mut reference, params.clone());
        assert_eq!(expected.len(), 1);
        assert_eq!(expected[0].0, 1);
        assert_eq!(links(s, params), expected);
    }
}

#[test]
fn replacing_a_whole_table_with_its_own_text_keeps_its_entry_links() {
    let mut s = identical_headings(1, false);
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    let original = s.doc().unwrap().doc.story(toc).unwrap().text.clone();
    s.execute("story.replaceRange", &json!({"story": toc.0, "start": 0, "end": original.len(), "text": original})).unwrap();
    check_entry_link_on_edited_table(&mut s, toc);
}

#[test]
fn separate_tables_keep_their_own_entries_and_title_links() {
    let mut doc = Document::new(&NewDocument { pages: 3, facing_pages: false, ..NewDocument::default() });
    let layer = doc.default_layer();
    for (page, heading, label) in [(1, "Chapter", "Introduction"), (2, "Caption", "Portrait")] {
        let style = ParagraphStyle { name: heading.into(), ..doc.styles.paragraph[0].clone() };
        doc.styles_mut().paragraph.push(style);
        let format = ParaFormat { style: heading.into(), ..Default::default() };
        doc.add_text_frame(SpreadRef::Doc(page), Rect::new(54.0, 60.0, 390.0, 180.0), layer, label, format).unwrap();
    }
    let mut s = Session::new();
    s.add_document(DocState::new(doc, None));
    let tables = [("Chapter", "Introduction", "Chapters", [40, 40, 240, 150]), ("Caption", "Portrait", "Figures", [280, 40, 480, 150])].map(
        |(style, label, title, rect)| {
            let out = s
                .execute("toc.generate", &json!({"page": 1, "styles": [style], "pageNumbers": false, "title": title, "rect": rect, "replace": false}))
                .unwrap();
            let story = out["story"].as_u64().unwrap();
            s.execute("story.replaceRange", &json!({"story": story, "start": 0, "end": title.len()+1, "text": format!("{label}\n")})).unwrap();
            (story, label.len())
        },
    );
    let (second, len) = tables[1];
    let create_link = |s: &mut Session, story: u64, a: usize, b: usize, page: usize| {
        s.execute("text.select", &json!({"story": story, "anchor": a, "focus": b})).unwrap();
        s.execute("hyperlink.create", &json!({"page": page})).unwrap();
    };
    create_link(&mut s, second, 0, len, 1);
    let mut reference = Session::new();
    reference.add_document(DocState::new(s.doc().unwrap().doc.as_ref().clone(), None));
    for (i, (story, len)) in tables.into_iter().enumerate() {
        create_link(&mut reference, story, len + 1, 2 * len + 1, i + 2);
    }
    doc_mut(&mut reference).tocs.clear();
    let ordered = |mut rows: Vec<(usize, Vec<f32>)>| {
        rows.sort_by_key(|row| row.0);
        rows
    };
    for params in [json!({}), json!({"tagged": true}), json!({"tagged": true, "standard": "pdfa2b"})] {
        let expected = ordered(links(&mut reference, params.clone()));
        assert_eq!(expected.iter().map(|row| row.0).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(ordered(links(&mut s, params)), expected);
    }
}

fn moved_heading(x: f64, xf: designcraft_geom::Affine, path: bool, nested: bool, numbers: bool) -> Vec<usize> {
    use designcraft_geom::Affine;
    let mut d = Document::new(&NewDocument { pages: 3, width: 500., height: 700., facing_pages: true, ..Default::default() });
    let style = ParagraphStyle { name: "Heading".into(), ..d.styles.paragraph[0].clone() };
    d.styles_mut().paragraph.push(style);
    let format = ParaFormat { style: "Heading".into(), ..Default::default() };
    let (heading, _) = d.add_text_frame(SpreadRef::Doc(1), Rect::new(x, 89., x + 160., 154.), d.default_layer(), "TEST07", format).unwrap();
    if path {
        d.item_mut(heading).unwrap().text_frame_mut().unwrap().options.path =
            Some(designcraft_doc::PathType { align: designcraft_doc::PathAlign::Descender, ..Default::default() });
    }
    let mut s = Session::new();
    s.add_document(DocState::new(d, None));
    let mut child = heading;
    let inner = Affine::translate((120., -32.)) * Affine::rotate(-0.3);
    for transform in if nested { vec![inner, xf * inner.inverse()] } else { vec![xf] } {
        let rect =
            s.execute("frame.create", &json!({"spread": 1, "rect": [22, 150, 32, 160], "shape": "rectangle"})).unwrap()["id"].as_u64().unwrap();
        child = group(&mut s, &[child.0, rect]);
        doc_mut(&mut s).item_mut(child).unwrap().xf = transform;
    }
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "title": "", "pageNumbers": numbers})).unwrap();
    destinations(&mut s, json!({}))
}

#[test]
fn grouped_heading_matches_the_generated_label_but_links_to_the_painted_page() {
    for numbers in [false, true] {
        assert_eq!(moved_heading(40., designcraft_geom::Affine::translate((500., 0.)), false, false, numbers), [2]);
    }
}

#[test]
fn grouped_heading_ignores_empty_margins_and_keeps_split_ink_on_its_original_page() {
    use designcraft_geom::Affine;
    let targets = [(40., 310.), (540., 310.), (40., 440.), (540., -190.), (40., 810.)]
        .map(|(x, dx)| moved_heading(x, Affine::translate((dx, 0.)), false, false, false));
    // Ink on both pages keeps the page the table prints, which follows the group.
    assert_eq!(targets, [vec![1], vec![2], vec![2], vec![1], vec![2]]);
}

#[test]
fn grouped_heading_on_rotated_path_can_paint_entirely_outside_the_path_box() {
    use designcraft_geom::Affine;
    // The path starts on the right, but the descender alignment puts all the letters on the left.
    for nested in [false, true] {
        let targets = [40., 540.].map(|x| {
            let xf = Affine::translate((500.25, 330.)) * Affine::new([0., -1., 1., 0., 0., 0.]) * Affine::translate((-x, -89.));
            moved_heading(x, xf, true, nested, false)
        });
        assert_eq!(targets, [vec![1], vec![1]]);
    }
}

#[test]
fn grouped_heading_counts_the_ink_in_a_stationary_continuation() {
    let targets = [40., 540.].map(|x| {
        let mut d = Document::new(&NewDocument { pages: 3, width: 500., height: 700., facing_pages: true, ..Default::default() });
        let style = ParagraphStyle { name: "Heading".into(), ..d.styles.paragraph[0].clone() };
        d.styles_mut().paragraph.push(style);
        let format = ParaFormat { style: "Heading".into(), ..Default::default() };
        let spread = SpreadRef::Doc(1);
        let (start, _) =
            d.add_text_frame(spread, Rect::new(40., 82., 110., 98.), d.default_layer(), "Start and continuation of heading", format).unwrap();
        let (end, _) = d.add_text_frame(spread, Rect::new(x, 250., x + 415., 400.), d.default_layer(), "", Default::default()).unwrap();
        d.thread(start, end).unwrap();
        let mut s = Session::new();
        s.add_document(DocState::new(d, None));
        let rect =
            s.execute("frame.create", &json!({"spread": 1, "rect": [22, 150, 32, 160], "shape": "rectangle"})).unwrap()["id"].as_u64().unwrap();
        let g = group(&mut s, &[start.0, rect]);
        doc_mut(&mut s).item_mut(g).unwrap().xf = designcraft_geom::Affine::translate((500., 0.));
        s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "title": "", "pageNumbers": false})).unwrap();
        destinations(&mut s, json!({}))
    });
    // With ink on both pages keep the page the table prints, which follows
    // the group. With all ink on the right that is the same page.
    assert_eq!(targets, [vec![2], vec![2]]);
}

#[test]
fn reject_all_after_replacing_the_table_keeps_the_title_range_and_its_links() {
    let mut s = identical_headings(1, false);
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "title": "Contents", "pageNumbers": false, "replace": true})).unwrap();
    let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
    let len = s.doc().unwrap().doc.story(toc).unwrap().text.len();
    assert_eq!(s.doc().unwrap().doc.story(toc).unwrap().generated_toc_title, Some(0..9));
    s.execute("changes.track", &json!({"on": true})).unwrap();
    s.execute("text.select", &json!({"story": toc.0, "anchor": 0, "focus": len})).unwrap();
    s.execute("text.insert", &json!({"text": "Replaced"})).unwrap();
    s.execute("changes.rejectAll", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(toc).unwrap().generated_toc_title, Some(0..9));
    assert_eq!(links(&mut s, json!({})).len(), 1);
}

#[test]
fn stationary_frame_holding_only_the_break_character_follows_the_heading_to_its_page() {
    let targets = ["\u{E003}Summary", "Summary"].map(|label| {
        let mut d = Document::new(&NewDocument { pages: 3, width: 500., height: 700., facing_pages: true, ..Default::default() });
        let style = ParagraphStyle { name: "Heading".into(), ..d.styles.paragraph[0].clone() };
        d.styles_mut().paragraph.push(style);
        let format = ParaFormat { style: "Heading".into(), ..Default::default() };
        let spread = SpreadRef::Doc(1);
        let (a, _) = d.add_text_frame(spread, Rect::new(40., 82., 200., 120.), d.default_layer(), label, format).unwrap();
        let (b, _) = d.add_text_frame(spread, Rect::new(40., 250., 400., 400.), d.default_layer(), "", Default::default()).unwrap();
        d.thread(a, b).unwrap();
        let mut s = Session::new();
        s.add_document(DocState::new(d, None));
        let rect =
            s.execute("frame.create", &json!({"spread": 1, "rect": [22, 150, 32, 160], "shape": "rectangle"})).unwrap()["id"].as_u64().unwrap();
        let g = group(&mut s, &[b.0, rect]);
        doc_mut(&mut s).item_mut(g).unwrap().xf = designcraft_geom::Affine::translate((500., 0.));
        s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "title": "", "pageNumbers": false})).unwrap();
        destinations(&mut s, json!({}))
    });
    assert_eq!(targets, [vec![2], vec![1]]);
}

#[test]
fn entire_book_rows_cannot_be_resolved_from_local_headings_alone() {
    let mut s = identical_headings(1, false);
    add_row(&mut s, "Summary");
    doc_mut(&mut s).tocs[0].scope = designcraft_doc::TocScope::EntireBook;
    assert!(destinations(&mut s, json!({})).is_empty());
}

#[test]
fn setting_the_whole_story_drops_the_old_title_range() {
    for title in ["", "X\n"] {
        check_whole_story_title(title);
    }
}

fn check_whole_story_title(title: &str) {
    let mut s = session();
    let toc = s.doc().unwrap().doc.tocs[0].story;
    let text = s.doc().unwrap().doc.story(toc).unwrap().text.strip_prefix("Contents\n").unwrap().to_owned();
    s.execute("story.setText", &json!({"story": toc.0, "text": format!("{title}{text}")})).unwrap();
    assert_eq!(destinations(&mut s, json!({})), [1, 2]);
}

fn pasted_heading(on_path: bool) -> Session {
    use designcraft_geom::{Affine, shapes};
    let mut d = Document::new(&NewDocument { pages: 3, width: 500., height: 700., facing_pages: true, ..Default::default() });
    let mut style = ParagraphStyle { name: "Heading".into(), ..d.styles.paragraph[0].clone() };
    if on_path {
        style.chars.fill = Some("[None]".into());
        style.chars.stroke = Some("[Black]".into());
        style.chars.stroke_weight = Some(1.);
    }
    d.styles_mut().paragraph.push(style);
    let format = ParaFormat { style: "Heading".into(), ..Default::default() };
    let (heading, _) = d.add_text_frame(SpreadRef::Doc(1), Rect::new(40., 89., 200., 154.), d.default_layer(), "TEST07", format).unwrap();
    if on_path {
        d.item_mut(heading).unwrap().text_frame_mut().unwrap().options.path = Some(Default::default());
    }
    let mut s = Session::new();
    s.add_document(DocState::new(d, None));
    let rect = s.execute("frame.create", &json!({"spread": 1, "rect": [22, 150, 32, 160], "shape": "rectangle"})).unwrap()["id"].as_u64().unwrap();
    let id = group(&mut s, &[heading.0, rect]);
    let frame = doc_mut(&mut s).item_mut(id).unwrap();
    frame.xf = Affine::translate((500., 0.));
    if !on_path {
        frame.shape = designcraft_doc::Shape::Rectangle;
        frame.path = shapes::rectangle(Rect::new(20.3, 40.7, 240.3, 180.4));
    }
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "title": "", "pageNumbers": false})).unwrap();
    s
}

#[test]
fn fractional_rectangular_clip_keeps_the_moved_destination() {
    assert_eq!(destinations(&mut pasted_heading(false), json!({})), [2]);
}

#[test]
fn stroke_only_path_heading_links_to_the_painted_page() {
    assert_eq!(destinations(&mut pasted_heading(true), json!({})), [2]);
}

/// A generated annotation must never cover unrelated space beside a visible path row.
#[test]
fn a_path_toc_row_has_no_misplaced_generated_annotation() {
    use designcraft_geom::{Affine, BezPath, Shape};
    use hayro_interpret::font::Glyph;
    use hayro_interpret::{
        BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask,
        interpret_page,
    };

    #[derive(Default)]
    struct Ink(Option<Rect>);
    impl Device<'_> for Ink {
        fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
        fn set_blend_mode(&mut self, _: BlendMode) {}
        fn draw_path(&mut self, path: &BezPath, xf: Affine, _: &Paint<'_>, mode: &PathDrawMode) {
            if matches!(mode, PathDrawMode::Fill(_)) {
                let bounds = (xf * path.clone()).bounding_box();
                if bounds.area() > 0.0 {
                    self.0 = Some(self.0.map_or(bounds, |ink| ink.union(bounds)));
                }
            }
        }
        fn push_clip_path(&mut self, _: &ClipPath) {}
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
        fn draw_glyph(&mut self, _: &Glyph<'_>, _: Affine, _: Affine, _: &Paint<'_>, _: &GlyphDrawMode) {}
        fn draw_image(&mut self, _: Image<'_, '_>, _: Affine) {}
        fn pop_clip_path(&mut self) {}
        fn pop_transparency_group(&mut self) {}
    }

    let mut misplaced = Vec::new();
    for (flip, curved) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut s = identical_headings(1, false);
        s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "title": "", "pageNumbers": false, "replace": true})).unwrap();
        let frame = table_frame(&s);
        let item = doc_mut(&mut s).item_mut(frame).unwrap();
        let mut path = BezPath::new();
        path.move_to((250.0, 100.0));
        if curved {
            path.quad_to((244.0, 250.0), (260.0, 400.0));
        } else {
            path.line_to((260.0, 400.0));
        }
        item.path = designcraft_geom::PathData::from_bezpath(&path);
        item.xf = Affine::IDENTITY;
        item.text_frame_mut().unwrap().options.path = Some(designcraft_doc::PathType { flip, ..Default::default() });

        for tagged in [false, true] {
            let out = s.execute("file.exportPdf", &json!({"tagged": tagged})).unwrap();
            let pdf = hayro_syntax::Pdf::new(base64_decode(out["base64"].as_str().unwrap())).unwrap();
            let page = &pdf.pages()[0];
            let cache = InterpreterCache::new();
            let mut context = Context::new(Affine::IDENTITY, Rect::new(0.0, 0.0, 1000.0, 1000.0), &cache, pdf.xref(), InterpreterSettings::default());
            let mut ink = Ink::default();
            interpret_page(page, &mut context, &mut ink);
            let ink = ink.0.expect("the first page contains the painted path row");
            assert!(ink.height() > ink.width(), "expected vertical row ink, got {ink:?}");
            for (_, coords) in page_links(&pdf) {
                let rect = Rect::new(coords[0].into(), coords[1].into(), coords[2].into(), coords[3].into());
                if rect.intersect(ink).area() <= 0.0 {
                    misplaced.push((flip, curved, tagged, rect, ink));
                }
            }
        }
    }
    assert!(misplaced.is_empty(), "annotations missing the ink (flip, curved, tagged, annotation, ink): {misplaced:?}");
}

#[test]
fn a_path_frame_does_not_disable_links_in_the_rest_of_a_threaded_toc() {
    let (mut s, first, _) = two_frame_session(true);
    assert_eq!(destinations(&mut s, json!({})), [1, 2]);
    let frame = doc_mut(&mut s).item_mut(first).unwrap().text_frame_mut().unwrap();
    frame.options.path = Some(designcraft_doc::PathType::default());
    assert_eq!(destinations(&mut s, json!({})), [2]);
}

/// A table without page numbers for a short heading on page 2 and one on page 3 that wraps onto
/// two lines, in a frame with room for the short row and the first line of the long one.
fn wrapped_row_session() -> Session {
    wrapped_row_session_with_headings_on([1, 2])
}

fn wrapped_row_session_with_headings_on(spreads: [usize; 2]) -> Session {
    let mut d = Document::new(&NewDocument { pages: 3, facing_pages: false, ..NewDocument::default() });
    let style = ParagraphStyle { name: "Heading".into(), ..d.styles.paragraph[0].clone() };
    d.styles_mut().paragraph.push(style);
    let layer = d.default_layer();
    let texts = ["Short", "A heading long enough to wrap in the table"];
    for ((spread, text), y) in spreads.into_iter().zip(texts).zip([50.0, 250.0]) {
        let format = ParaFormat { style: "Heading".into(), ..Default::default() };
        d.add_text_frame(SpreadRef::Doc(spread), Rect::new(50.0, y, 400.0, y + 150.0), layer, text, format).unwrap();
    }
    let mut s = Session::new();
    s.add_document(DocState::new(d, None));
    s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "pageNumbers": false, "title": "", "rect": [30, 30, 180, 62]})).unwrap();
    s
}

fn thread_new_frame(s: &mut Session, from: designcraft_doc::ItemId, rect: Rect) -> designcraft_doc::ItemId {
    let d = doc_mut(s);
    let layer = d.default_layer();
    let (frame, _) = d.add_text_frame(SpreadRef::Doc(0), rect, layer, "", ParaFormat::default()).unwrap();
    d.thread(from, frame).unwrap();
    frame
}

#[test]
fn a_wrapped_row_links_only_when_all_of_it_is_drawn() {
    // Overset after the first line: only the short row has a link.
    let mut s = wrapped_row_session();
    for tagged in [false, true] {
        assert_eq!(destinations(&mut s, json!({"tagged": tagged})), [1], "tagged: {tagged}");
    }
    // The rest fits a second frame: both parts link.
    let first = table_frame(&s);
    let second = thread_new_frame(&mut s, first, Rect::new(30.0, 100.0, 180.0, 160.0));
    for tagged in [false, true] {
        assert_eq!(destinations(&mut s, json!({"tagged": tagged})), [1, 2, 2], "tagged: {tagged}");
    }
    // That frame is not drawn.
    doc_mut(&mut s).item_mut(second).unwrap().hidden = true;
    assert_eq!(destinations(&mut s, json!({})), [1]);

    // A hidden frame too small to hold any of the text does not count against the row.
    let mut s = wrapped_row_session();
    let first = table_frame(&s);
    let empty = thread_new_frame(&mut s, first, Rect::new(30.0, 100.0, 180.0, 102.0));
    thread_new_frame(&mut s, empty, Rect::new(30.0, 120.0, 180.0, 180.0));
    doc_mut(&mut s).item_mut(empty).unwrap().hidden = true;
    assert_eq!(destinations(&mut s, json!({})), [1, 2, 2]);
}

#[test]
fn a_wrapped_row_partly_in_a_nonprinting_frame_is_not_linked() {
    for nonprinting_first in [false, true] {
        let mut s = wrapped_row_session();
        let first = table_frame(&s);
        let second = thread_new_frame(&mut s, first, Rect::new(30.0, 100.0, 180.0, 160.0));
        let frame = if nonprinting_first { first } else { second };
        doc_mut(&mut s).item_mut(frame).unwrap().nonprinting = true;
        // The short row is all in the first frame: a nonprinting frame keeps the links of its own rows.
        for tagged in [false, true] {
            assert_eq!(destinations(&mut s, json!({"tagged": tagged})), [1], "first: {nonprinting_first}, tagged: {tagged}");
        }
    }
    // A row that is all in nonprinting frames is linked as before.
    let mut s = wrapped_row_session();
    let first = table_frame(&s);
    let second = thread_new_frame(&mut s, first, Rect::new(30.0, 100.0, 180.0, 160.0));
    for frame in [first, second] {
        doc_mut(&mut s).item_mut(frame).unwrap().nonprinting = true;
    }
    assert_eq!(destinations(&mut s, json!({})), [1, 2, 2]);
}

#[test]
fn a_wrapped_row_whose_rest_is_not_exported_is_not_linked() {
    let mut s = wrapped_row_session_with_headings_on([2, 2]);
    let first = table_frame(&s);
    let (second, _) = {
        let d = doc_mut(&mut s);
        let layer = d.default_layer();
        d.add_text_frame(SpreadRef::Doc(1), Rect::new(30.0, 100.0, 180.0, 160.0), layer, "", ParaFormat::default()).unwrap()
    };
    doc_mut(&mut s).thread(first, second).unwrap();
    assert_eq!(destinations(&mut s, json!({})), [2, 2]);
    assert_eq!(destinations(&mut s, json!({"pages": "1,2,3"})), [2, 2]);
    // Page 2 has the rest of the long row. Page 3 is then the second page of the PDF.
    for tagged in [false, true] {
        assert_eq!(destinations(&mut s, json!({"pages": "1,3", "tagged": tagged})), [1], "tagged: {tagged}");
    }

    // The same for a rest that is off the pages.
    let mut s = wrapped_row_session();
    let first = table_frame(&s);
    thread_new_frame(&mut s, first, Rect::new(700.0, 100.0, 850.0, 160.0));
    assert_eq!(destinations(&mut s, json!({})), [1]);
}

#[test]
fn replacing_the_title_and_the_start_of_an_entry_keeps_the_entry_linked() {
    for (typed, text) in [("Guide\nSum", "Guide\nSummary"), ("Sum", "Summary")] {
        let mut s = identical_headings(1, false);
        s.execute("toc.generate", &json!({"styles": ["Heading"], "page": 1, "title": "Contents", "pageNumbers": false, "replace": true})).unwrap();
        let toc = s.doc().unwrap().doc.tocs.first().unwrap().story;
        s.execute("text.select", &json!({"story": toc.0, "anchor": 0, "focus": "Contents\nSum".len()})).unwrap();
        s.execute("text.insert", &json!({"text": typed})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(toc).unwrap().text, text);
        assert_eq!(destinations(&mut s, json!({})), [1], "{typed:?}");
    }
}
