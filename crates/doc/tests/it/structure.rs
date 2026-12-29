//! Resolving the stored structure against the layout.

use designcraft_doc::build::NewDocument;
use designcraft_doc::geom::Rect;
use designcraft_doc::{Document, ExportTag, ItemId, ParaFormat, ParaRole, SpreadRef, StoryId, StructRole, XmlContent, pdf_para_role};

fn doc() -> Document {
    Document::new(&NewDocument { facing_pages: false, ..Default::default() })
}

/// A text frame at `y` with the tag `story`.
fn tagged_frame(d: &mut Document, y: f64, text: &str) -> (ItemId, StoryId) {
    let layer = d.layers[0].id;
    let (id, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, y, 300.0, y + 50.0), layer, text, ParaFormat::default()).unwrap();
    d.item_mut(id).unwrap().xml_tag = "story".into();
    (id, sid)
}

#[test]
fn a_stored_order_wins_over_position_and_new_tagged_frames_follow_it() {
    let mut d = doc();
    let (top, _) = tagged_frame(&mut d, 72.0, "Top");
    let (low, _) = tagged_frame(&mut d, 400.0, "Low");
    d.materialize_structure();
    d.xml.root_children.reverse();
    // Between the two on the page, but tagged after the order was stored.
    let (mid, _) = tagged_frame(&mut d, 200.0, "Middle");
    assert_eq!(d.structure_items(), vec![low, top, mid]);
}

#[test]
fn a_threaded_story_is_one_node_until_its_frames_are_gone() {
    let mut d = doc();
    let (a, sid) = tagged_frame(&mut d, 72.0, "Runs on");
    let (b, _) = tagged_frame(&mut d, 400.0, "");
    d.thread(a, b).unwrap();
    let nodes = d.structure();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].content, XmlContent::Story { story: sid });
    d.materialize_structure();
    d.remove_item(a).unwrap();
    // The story lives on in its other frame, which now heads the thread.
    assert_eq!(d.structure_items(), vec![b]);
    d.remove_item(b).unwrap();
    assert!(d.structure().is_empty());
    d.materialize_structure();
    assert!(d.xml.elements.is_empty());
}

#[test]
fn an_explicit_p_export_tag_wins_over_a_heading_story() {
    let mut d = doc();
    let heading = StructRole::Heading(1);
    assert_ne!(pdf_para_role(&d, "Body", heading), ParaRole::P, "an automatic tag falls back to the story's role");
    d.styles_mut().export_tags.insert("p:Body".into(), ExportTag { tag: "p".into(), ..Default::default() });
    assert_eq!(pdf_para_role(&d, "Body", heading), ParaRole::P);
}

#[test]
fn an_artifact_frame_further_down_a_thread_does_not_make_its_story_an_artifact() {
    let mut d = doc();
    let (a, _) = tagged_frame(&mut d, 72.0, "Runs on");
    let (b, _) = tagged_frame(&mut d, 400.0, "");
    d.thread(a, b).unwrap();
    d.item_mut(a).unwrap().xml_tag.clear();
    d.item_mut(b).unwrap().xml_tag = "Artifact".into();
    let nodes = d.structure();
    assert_eq!((nodes.len(), nodes[0].role), (1, StructRole::Story), "{:?}", nodes[0].tag);
}
