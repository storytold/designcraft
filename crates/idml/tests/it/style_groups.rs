//! Style groups through IDML: nested groups of every kind, and groups with no style in them.

use std::io::Read;

use craft_xml::Local;
use designcraft_doc::build::NewDocument;
use designcraft_doc::{CellStyle, Document, StyleKind};
use designcraft_idml::{export_idml, import_idml};

/// The `Resources/Styles.xml` part of an IDML package.
fn styles_xml(idml: &[u8]) -> craft_xml::El {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(idml)).unwrap();
    let mut bytes = Vec::new();
    zip.by_name("Resources/Styles.xml").unwrap().read_to_end(&mut bytes).unwrap();
    craft_xml::parse(&bytes).unwrap()
}

#[test]
fn empty_and_nested_style_groups_round_trip() {
    let mut doc = Document::new(&NewDocument::default());
    let st = doc.styles_mut();
    st.cell.push(CellStyle { name: "Tables/Body/Grid".into(), ..Default::default() });
    st.groups.of_mut(StyleKind::Paragraph).push("Front/Empty".into());

    let idml = export_idml(&doc);

    // The cell style sits in its nested group, as paragraph styles do.
    let xml = styles_xml(&idml);
    let body = xml.find_all(Local("CellStyleGroup")).find(|g| g.attr("Name") == Some("Body")).expect("a cell style group for Body");
    assert!(body.find(Local("CellStyle")).is_some(), "Grid is inside Body");

    let back = import_idml(&idml).unwrap();
    assert!(back.styles.cell.iter().any(|c| c.name == "Tables/Body/Grid"), "the grouped cell style comes back");
    assert!(back.styles.groups_of(StyleKind::Paragraph).iter().any(|g| g == "Front/Empty"), "the empty group comes back");
}

/// Groups `A:B` and `A/B` escape to the same id: each group element still gets its own `Self`.
#[test]
fn style_groups_whose_paths_escape_alike_get_their_own_ids() {
    let mut doc = Document::new(&NewDocument::default());
    let st = doc.styles_mut();
    st.cell.push(CellStyle { name: "A:B/One".into(), ..Default::default() });
    st.cell.push(CellStyle { name: "A/B/Two".into(), ..Default::default() });

    let xml = styles_xml(&export_idml(&doc));
    let ids: Vec<&str> = xml.find_all(Local("CellStyleGroup")).filter_map(|g| g.attr("Self")).collect();
    let unique: std::collections::HashSet<&str> = ids.iter().copied().collect();
    assert!(ids.len() >= 3, "groups A:B, A and A/B are written: {ids:?}");
    assert_eq!(unique.len(), ids.len(), "{ids:?}");
}
