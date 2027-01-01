//! Cross-references whose text is in a table cell, a nested table's cell or a footnote keep their
//! destination through IDML. The packages here are written by hand from the public IDML format.

use std::collections::BTreeMap;

use designcraft_doc::{CrossRef, Table, XREF_MARK};

use super::*;

/// Each cross-reference's destination, by the word before the reference, from every text of the
/// document: stories, table cells at any depth and footnotes.
fn targets(d: &Document) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    for story in d.stories.values() {
        story.for_each_text(&mut |text| {
            for ((at, _), x) in text.text.match_indices(XREF_MARK).zip(&text.xrefs) {
                let word = text.text[..at].split_whitespace().last().unwrap_or_default();
                assert!(out.insert(word.to_string(), x.target).is_none(), "one reference follows {word:?}");
            }
        });
    }
    out
}

/// Asserts that `target` is an anchor of the document, in the paragraph that reads `paragraph`.
fn assert_leads_to(d: &Document, target: u64, paragraph: &str, from: &str) {
    let (sid, at) = d.find_anchor(target).unwrap_or_else(|| panic!("the reference after {from:?} has no destination ({target})"));
    let story = d.story(sid).unwrap();
    let range = story.para_ranges()[story.para_at(at)].clone();
    assert_eq!(designcraft_doc::xref::clean(&story.text[range]), paragraph, "the reference after {from:?}");
}

fn cross_reference_warnings(warnings: &[String]) -> Vec<&String> {
    warnings.iter().filter(|w| w.contains("cross-reference")).collect()
}

#[test]
fn references_in_cells_and_nested_tables_keep_their_destination_through_a_round_trip() {
    let mut d = Document::new(&NewDocument::default());
    let layer = d.default_layer();
    let frame = Rect::new(40.0, 40.0, 400.0, 400.0);
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), frame, layer, "Other\nResults\nStory ", ParaFormat::default()).unwrap();
    // A destination no reference names, so that leading to any anchor at all is not enough.
    d.paragraph_anchor(sid, 0).unwrap();
    let results = d.story(sid).unwrap().text.find("Results").unwrap();
    let target = d.paragraph_anchor(sid, results).unwrap();
    let reference = || CrossRef { target, format: "Paragraph Text".into(), ..Default::default() };

    let mut nested = Table::new(d.alloc(), 1, 1, 0, 0, 80.0);
    let text = &mut nested.cell_mut(0, 0).unwrap().text;
    text.insert(0, "Nested ");
    text.insert_xref(text.len(), reference());
    let mut table = Table::new(d.alloc(), 1, 2, 0, 0, 300.0);
    let text = &mut table.cell_mut(0, 0).unwrap().text;
    text.insert(0, "Cell ");
    text.insert_xref(text.len(), reference());
    table.cell_mut(0, 1).unwrap().text.insert_table(0, nested);
    let story = d.story_mut(sid).unwrap();
    story.insert_xref(story.len(), reference());
    story.insert_table(story.len(), table);
    d.check().unwrap();

    let report = import_idml_report(&export_idml(&d), &|_| None).unwrap();
    let back = report.document;
    back.check().unwrap();
    let targets = targets(&back);
    assert_eq!(targets.keys().collect::<Vec<_>>(), ["Cell", "Nested", "Story"]);
    for (from, target) in &targets {
        assert_leads_to(&back, *target, "Results", from);
    }
    assert!(cross_reference_warnings(&report.warnings).is_empty(), "{:?}", report.warnings);
}

#[test]
fn references_import_their_destination_wherever_their_text_is_and_one_without_is_reported() {
    let range = |body: &str| {
        format!(
            r#"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">{body}</CharacterStyleRange></ParagraphStyleRange>"#
        )
    };
    // A word, then a reference named after it.
    let reference = |word: &str| {
        format!(
            r#"<Content>{word} </Content><CrossReferenceSource Self="x{word}" AppliedFormat="n"><Content>Results</Content></CrossReferenceSource>"#
        )
    };
    // A table of one column with a cell for each of `cells`.
    let table = |me: &str, cells: &[String]| {
        let rows: String = (0..cells.len()).map(|r| format!(r#"<Row Name="{r}" MinimumHeight="24"/>"#)).collect();
        let cells: String = cells.iter().enumerate().map(|(r, body)| format!(r#"<Cell Name="0:{r}">{}</Cell>"#, range(body))).collect();
        format!(r#"<Table Self="{me}" HeaderRowCount="0" FooterRowCount="0">{rows}<Column Name="0" SingleColumnWidth="60"/>{cells}</Table>"#)
    };
    let nested = table("t2", &[reference("Nested")]);
    let story = format!(
        r#"<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0"><Story Self="s1">{}</Story></idPkg:Story>"#,
        range(&format!(
            r#"<HyperlinkTextDestination Self="other" Name="Other"/><Content>Other</Content><Br/><HyperlinkTextDestination Self="results" Name="Results"/><Content>Results</Content><Br/>{}<Footnote>{}</Footnote>{}"#,
            reference("Story"),
            range(&format!("<Content><?ACE 4?></Content>{}", reference("Note"))),
            table("t1", &[reference("Cell"), nested, reference("Lost")]),
        ))
    );
    let links: String = [("Story", "results"), ("Cell", "results"), ("Nested", "results"), ("Note", "results"), ("Lost", "elsewhere")]
        .iter()
        .map(|(word, dest)| {
            format!(r#"<Hyperlink Self="h{word}" Name="{word}" Source="x{word}"><Properties><Destination type="object">{dest}</Destination></Properties></Hyperlink>"#)
        })
        .collect();
    let map = DESIGNMAP.replace("</Document>", &format!("{links}</Document>"));
    let bytes = zip_files(&[
        ("designmap.xml", &map),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", &story),
    ]);

    let report = import_idml_report(&bytes, &|_| None).unwrap();
    let d = report.document;
    d.check().unwrap();
    let mut targets = targets(&d);
    assert_eq!(targets.remove("Lost"), Some(0), "a reference whose destination is not in the package has none");
    assert_eq!(targets.keys().collect::<Vec<_>>(), ["Cell", "Nested", "Note", "Story"]);
    for (from, target) in &targets {
        assert_leads_to(&d, *target, "Results", from);
    }
    let warnings = cross_reference_warnings(&report.warnings);
    assert!(matches!(warnings[..], [w] if w.starts_with("1 cross-reference")), "{:?}", report.warnings);
}
