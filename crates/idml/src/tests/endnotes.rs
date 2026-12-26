//! Endnotes in IDML (#3941, #2753): references in the body text, their text in the story marked `IsEndnoteStory`, and
//! `EndnoteOption` in `designmap.xml`. The packages are built here, in the shape of the IDML schemas generated with
//! InDesign 2026's `app.generateIDMLSchema()` and the sample in #3941.

use super::*;

const PKG: &str = r#"xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0""#;

/// A body story whose paragraph holds `refs` (`Endnote` elements) between sentences, an endnote story holding `ranges`
/// (`EndnoteRange` elements, separated by returns), and `option` in `designmap.xml`.
fn package(refs: &[&str], ranges: &[&str], option: &str) -> Vec<u8> {
    package_parts(refs, ranges, option, |_, s| s)
}

/// [`package`] with each part changed by `part` (given the part's name and its text).
fn package_parts(refs: &[&str], ranges: &[&str], option: &str, part: impl Fn(&str, String) -> String) -> Vec<u8> {
    let parts = package_files(refs, ranges, option, part);
    zip_files(&parts.iter().map(|(n, t)| (*n, t.as_str())).collect::<Vec<_>>())
}

/// The parts of [`package_parts`], unzipped.
fn package_files(refs: &[&str], ranges: &[&str], option: &str, part: impl Fn(&str, String) -> String) -> Vec<(&'static str, String)> {
    let mut body = String::new();
    for (k, r) in refs.iter().enumerate() {
        body.push_str(&format!(
            r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Sentence {k}.</Content></CharacterStyleRange><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" Position="Superscript">{r}</CharacterStyleRange>"#
        ));
    }
    let story = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><idPkg:Story {PKG}><Story Self="s1"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">{body}</ParagraphStyleRange></Story></idPkg:Story>"#
    );
    let notes = ranges.join(r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Br/></CharacterStyleRange>"#);
    let endnotes = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><idPkg:Story {PKG}><Story Self="e1" IsEndnoteStory="true"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">{notes}</ParagraphStyleRange></Story></idPkg:Story>"#
    );
    let map = DESIGNMAP.replace(
        r#"<idPkg:Story src="Stories/Story_s1.xml"/>"#,
        &format!(r#"<idPkg:Story src="Stories/Story_s1.xml"/><idPkg:Story src="Stories/Story_e1.xml"/>{option}"#),
    );
    // The endnote frame, a text frame of the endnote story.
    let spread = SPREAD.replace(
        r#"<TextFrame Self="t2""#,
        r#"<EndnoteTextFrame Self="ef" ParentStory="e1" PreviousTextFrame="n" NextTextFrame="n" ItemLayer="L1" ItemTransform="1 0 0 1 50 0"><Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray><PathPointType Anchor="0 0"/><PathPointType Anchor="0 100"/><PathPointType Anchor="200 100"/><PathPointType Anchor="200 0"/></PathPointArray></GeometryPathType></PathGeometry></Properties></EndnoteTextFrame><TextFrame Self="t2""#,
    );
    [
        ("designmap.xml", map),
        ("Resources/Graphic.xml", GRAPHIC.to_string()),
        ("Resources/Styles.xml", STYLES.to_string()),
        ("Resources/Preferences.xml", PREFS.to_string()),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER.to_string()),
        ("Spreads/Spread_sp1.xml", spread),
        ("Stories/Story_s1.xml", story),
        ("Stories/Story_e1.xml", endnotes),
    ]
    .into_iter()
    .map(|(name, text)| (name, part(name, text)))
    .collect()
}

/// An `EndnoteRange` with `text` after the generated number (an ACE marker) and a tab, the default separator.
fn range(me: &str, source: &str, text: &str) -> String {
    range_sep(me, source, "\t", text)
}

/// An `EndnoteRange` with `text` after the generated number (an ACE marker) and `separator`.
fn range_sep(me: &str, source: &str, separator: &str, text: &str) -> String {
    format!(
        r#"<EndnoteRange Self="{me}" SourceEndnote="{source}"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content><?ACE 4?>{separator}{text}</Content></CharacterStyleRange></EndnoteRange>"#
    )
}

fn body(d: &Document) -> &designcraft_doc::Story {
    d.stories.values().find(|st| st.text.contains("Sentence")).map(|st| st.as_ref()).expect("the body story")
}

/// The endnotes an IDML package holds come in: each reference in the body text becomes an endnote reference with its
/// text (from the range it names, or the range that names it), without the generated number or separator; the story
/// marked `IsEndnoteStory` is the document's endnote story; and `EndnoteOption` gives the endnote options.
#[test]
fn imports_endnotes_their_text_story_and_options() {
    let option = r#"<EndnoteOption EndnoteTitle="Notes" StartEndnoteNumberAt="3" EndnoteSeparatorText="&#x9;" EndnotePrefix="[" EndnoteSuffix="]"><Properties><EndnoteNumberingStyle type="enumeration">LowerRoman</EndnoteNumberingStyle></Properties></EndnoteOption>"#;
    // The second reference names no range; its range names it.
    let refs = [r#"<Endnote Self="en1" EndnoteTextRange="rg1"/>"#, r#"<Endnote Self="en2"/>"#];
    let ranges = [range("rg1", "en1", "Note one, plain text."), range("rg2", "en2", "Note two.")];
    let r = crate::import_idml_report(&package(&refs, &ranges.iter().map(String::as_str).collect::<Vec<_>>(), option), &|_| None).unwrap();
    let d = &r.document;
    let st = body(d);
    assert_eq!(st.text.matches(designcraft_doc::ENDNOTE_REF).count(), 2, "{:?}", st.text);
    let texts: Vec<&str> = st.endnotes.iter().map(|n| n.text.text.as_str()).collect();
    assert_eq!(texts, ["Note one, plain text.", "Note two."]);
    let esid = d.endnote_story.expect("the endnote story");
    assert_ne!(esid, st.id);
    let o = &d.endnote_options;
    assert_eq!((o.heading.as_str(), o.start_at, o.separator.as_str(), o.prefix.as_str(), o.suffix.as_str()), ("Notes", 3, "\t", "[", "]"));
    assert_eq!(o.style, designcraft_doc::NumberStyle::LowerRoman);
    // The endnote frame's text is generated from the endnotes: each note's text once, nowhere else.
    assert_eq!(d.stories[&esid].text.matches("Note one").count(), 1);
    assert_eq!(d.stories.values().filter(|s| s.text.contains("Note one")).count(), 1);
    assert!(r.warnings.iter().all(|w| !w.contains("endnote")), "{:?}", r.warnings);
}

/// A reference whose text is not in the package, and text no reference points to, are reported, not dropped
/// silently; the reference stays, with an empty endnote.
#[test]
fn reports_endnotes_it_cannot_match() {
    let refs = [r#"<Endnote Self="en1" EndnoteTextRange="gone"/>"#];
    let ranges = [range("rg9", "elsewhere", "Orphan.")];
    let r = crate::import_idml_report(&package(&refs, &ranges.iter().map(String::as_str).collect::<Vec<_>>(), ""), &|_| None).unwrap();
    let st = body(&r.document);
    assert_eq!(st.endnotes.len(), 1);
    assert!(st.endnotes[0].text.text.is_empty());
    assert!(r.warnings.iter().any(|w| w.contains("en1")), "{:?}", r.warnings);
    assert!(r.warnings.iter().any(|w| w.contains("rg9")), "{:?}", r.warnings);
}

/// The endnote story's frame (`EndnoteTextFrame`) comes in as a text frame of the endnote story.
#[test]
fn imports_the_endnote_frame() {
    let refs = [r#"<Endnote Self="en1" EndnoteTextRange="rg1"/>"#];
    let ranges = [range("rg1", "en1", "Note.")];
    let d = import_idml(&package(&refs, &ranges.iter().map(String::as_str).collect::<Vec<_>>(), "")).unwrap();
    let esid = d.endnote_story.unwrap();
    let frame = d.spreads.iter().flat_map(|sp| sp.items.iter()).find(|it| it.text_frame().is_some_and(|t| t.story == esid));
    assert!(frame.is_some(), "no frame shows the endnote story");
    assert_eq!(d.stories[&esid].frames.len(), 1);
}

/// Endnotes go out as IDML endnotes (#2753): an `Endnote` at each reference, the endnote story marked `IsEndnoteStory`
/// holding an `EndnoteRange` per endnote, shown in an `EndnoteTextFrame`, and `EndnoteOption`; and they come back in
/// as they went out: the same texts in the same order, the same options, the endnote story and its frame.
#[test]
fn endnotes_round_trip() {
    let option = r#"<EndnoteOption EndnoteTitle="Notes" StartEndnoteNumberAt="2" EndnoteSeparatorText=". " EndnotePrefix="(" EndnoteSuffix=")"><Properties><EndnoteNumberingStyle type="enumeration">UpperLetters</EndnoteNumberingStyle></Properties></EndnoteOption>"#;
    let refs = [r#"<Endnote Self="en1" EndnoteTextRange="rg1"/>"#, r#"<Endnote Self="en2" EndnoteTextRange="rg2"/>"#];
    // The second endnote has two paragraphs.
    let two = r#"<EndnoteRange Self="rg2" SourceEndnote="en2"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content><?ACE 4?>. First line.</Content><Br/><Content>Second line.</Content></CharacterStyleRange></EndnoteRange>"#;
    let ranges = [range_sep("rg1", "en1", ". ", "Note one."), two.to_string()];
    let first = import_idml(&package(&refs, &ranges.iter().map(String::as_str).collect::<Vec<_>>(), option)).unwrap();
    let bytes = export_idml(&first);
    let stories = zip_text(&bytes, "Stories/");
    assert_eq!(stories.matches("<Endnote ").count(), 2, "{stories}");
    // Each reference's range is superscript: InDesign shows the reference with its range's position.
    let raised = stories
        .match_indices("<Endnote ")
        .filter(|(at, _)| stories[..*at].rfind("<CharacterStyleRange").is_some_and(|csr| stories[csr..*at].contains(r#"Position="Superscript""#)))
        .count();
    assert_eq!(raised, 2, "{stories}");
    assert_eq!(stories.matches("<EndnoteRange ").count(), 2, "{stories}");
    assert_eq!(stories.matches(r#"IsEndnoteStory="true""#).count(), 1, "{stories}");
    assert!(zip_text(&bytes, "designmap.xml").contains("<EndnoteOption "));
    assert!(zip_text(&bytes, "Spreads/").contains("<EndnoteTextFrame "), "the endnote frame");
    let back = crate::import_idml_report(&bytes, &|_| None).unwrap();
    assert!(back.warnings.iter().all(|w| !w.contains("endnote")), "{:?}", back.warnings);
    let d = &back.document;
    let texts = |d: &Document| -> Vec<String> { body(d).endnotes.iter().map(|n| n.text.text.clone()).collect() };
    assert_eq!(texts(d), texts(&first));
    assert_eq!(texts(d), ["Note one.", "First line.\nSecond line."]);
    let (a, b) = (&d.endnote_options, &first.endnote_options);
    assert_eq!(
        (&a.heading, a.start_at, &a.separator, &a.prefix, &a.suffix, a.style),
        (&b.heading, b.start_at, &b.separator, &b.prefix, &b.suffix, b.style)
    );
    let esid = d.endnote_story.expect("the endnote story");
    assert_eq!(d.stories[&esid].frames.len(), 1, "its frame");
    assert!(crate::unwritten(&first).endnotes == 0, "endnotes are written, not lost");
}

/// An inline rectangle in IDML, `id` its `Self`.
fn inline_rect(id: &str) -> String {
    format!(
        r#"<Rectangle Self="{id}" ItemTransform="1 0 0 1 0 0"><Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray><PathPointType Anchor="0 0"/><PathPointType Anchor="0 10"/><PathPointType Anchor="10 10"/><PathPointType Anchor="10 0"/></PathPointArray></GeometryPathType></PathGeometry></Properties><AnchoredObjectSetting AnchoredPosition="InlinePosition"/></Rectangle>"#
    )
}

/// An endnote holding inline objects comes in with them, and the endnote frame shows them: the import doesn't fail, and
/// each object stays in its endnote.
#[test]
fn imports_an_endnote_holding_inline_objects() {
    for n in [1, 2] {
        let objects: String = (0..n).map(|k| format!("{}<Content> and </Content>", inline_rect(&format!("i{k}")))).collect();
        let note = format!(
            r#"<EndnoteRange Self="r1" SourceEndnote="n1"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content><?ACE 4?>	See </Content>{objects}<Content>more.</Content></CharacterStyleRange></EndnoteRange>"#
        );
        let bytes = package(&[r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#], &[&note], "");
        let r = import_idml_report(&bytes, &|_| None);
        let d = r.unwrap_or_else(|e| panic!("{n} object(s): the import failed: {e}")).document;
        d.check().unwrap_or_else(|e| panic!("{n} object(s): {e}"));
        let notes = &body(&d).endnotes;
        assert_eq!(notes.len(), 1, "{n} object(s)");
        assert_eq!(notes[0].text.objects.len(), n, "{n} object(s) in the endnote: {:?}", notes[0].text.text);
        assert!(notes[0].text.text.starts_with("See "), "{n} object(s): {:?}", notes[0].text.text);
        let frame = &d.stories[&d.endnote_story.expect("the endnote story")];
        assert_eq!(frame.objects.len(), n, "{n} object(s) shown in the endnote frame");
    }
}

/// An endnote that starts with an inline object goes out with the number marker and separator before the object, so
/// it comes back with the same text: no separator left after the object.
#[test]
fn an_endnote_starting_with_an_inline_object_round_trips() {
    let note = format!(
        r#"<EndnoteRange Self="r1" SourceEndnote="n1"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content><?ACE 4?>	</Content>{}<Content> after.</Content></CharacterStyleRange></EndnoteRange>"#,
        inline_rect("i0")
    );
    let bytes = package(&[r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#], &[&note], "");
    let d = import_idml(&bytes).unwrap();
    let first = body(&d).endnotes[0].text.text.clone();
    assert!(first.starts_with(designcraft_doc::anchored::OBJECT_MARK), "{first:?}");
    let back = import_idml(&export_idml(&d)).unwrap();
    back.check().unwrap();
    assert_eq!(body(&back).endnotes[0].text.text, first, "the same text after a round trip");
}

/// An endnote frame in a group (export writes it so when the frame is grouped) comes in as the endnote story's frame,
/// as it does on its own.
#[test]
fn imports_a_grouped_endnote_frame() {
    let group = |name: &str, s: String| {
        if !name.starts_with("Spreads/") {
            return s;
        }
        s.replace(r#"<EndnoteTextFrame Self="ef""#, r#"<Group Self="g1" ItemLayer="L1" ItemTransform="1 0 0 1 0 0"><EndnoteTextFrame Self="ef""#)
            .replace("</EndnoteTextFrame>", &format!("</EndnoteTextFrame>{}</Group>", inline_rect("g2")))
    };
    let bytes = package_parts(&[r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#], &[&range("r1", "n1", "Grouped.")], "", group);
    assert!(zip_text(&bytes, "Spreads/").contains(r#"<Group Self="g1""#), "the frame is grouped in the package");
    let d = import_idml(&bytes).unwrap();
    d.check().unwrap();
    let story = d.endnote_story.expect("the endnote story");
    assert_eq!(d.stories[&story].frames.len(), 1, "the grouped endnote frame came in as the endnote story's frame");
}

/// An endnote's text takes the formatting of the paragraph range around its `EndnoteRange` (here a size), as the
/// story's other text does; the range's own character ranges still override it.
#[test]
fn an_endnote_keeps_the_formatting_around_its_range() {
    let sized = |name: &str, s: String| {
        if name != "Stories/Story_e1.xml" {
            return s;
        }
        s.replacen(
            r#"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle">"#,
            r#"<ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle" PointSize="18">"#,
            1,
        )
    };
    let own = r#"<EndnoteRange Self="r2" SourceEndnote="n2"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]" PointSize="9"><Content><?ACE 4?>	Small.</Content></CharacterStyleRange></EndnoteRange>"#;
    let refs = [r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#, r#"<Endnote Self="n2" EndnoteTextRange="r2"/>"#];
    let bytes = package_parts(&refs, &[&range("r1", "n1", "Large."), own], "", sized);
    let d = import_idml(&bytes).unwrap();
    let notes = &body(&d).endnotes;
    let size = |k: usize| notes[k].text.runs().next().and_then(|(_, f)| f.over.size);
    assert_eq!(notes[0].text.text, "Large.");
    assert_eq!(size(0), Some(18.0), "the size of the paragraph range around it");
    assert_eq!(size(1), Some(9.0), "its own character range's size wins");
}

/// DesignCraft has endnotes only in story text. An endnote in a table cell is left out with its text, and the report
/// says so (not that its text had no reference); the cell keeps its own text, the story's other endnotes are as they
/// were, and the document exports without a reference to an endnote that isn't there.
#[test]
fn reports_an_endnote_in_a_table_cell_as_left_out() {
    let cell = r#"<Table Self="tb" BodyRowCount="1" ColumnCount="1"><Row Name="0"/><Column Name="0"/><Cell Name="0:0"><ParagraphStyleRange><CharacterStyleRange><Content>In a cell</Content><Endnote Self="n2" EndnoteTextRange="r2"/></CharacterStyleRange></ParagraphStyleRange></Cell></Table>"#;
    let bytes =
        package(&[r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#, cell], &[&range("r1", "n1", "Body note."), &range("r2", "n2", "Cell note.")], "");
    let r = import_idml_report(&bytes, &|_| None).unwrap();
    let d = &r.document;
    d.check().unwrap();
    let st = body(d);
    assert_eq!(st.endnotes.iter().map(|n| n.text.text.as_str()).collect::<Vec<_>>(), ["Body note."]);
    let cells: Vec<&designcraft_doc::Story> = st.tables.values().flat_map(|t| t.cells.iter().map(|c| &c.text)).collect();
    assert!(cells.iter().any(|c| c.text.contains("In a cell")), "the cell keeps its text");
    assert!(cells.iter().all(|c| !c.text.contains(designcraft_doc::ENDNOTE_REF) && c.endnotes.is_empty()), "no endnote is left in the cell");
    let left_out: Vec<&String> = r.warnings.iter().filter(|w| w.contains("n2") && w.contains("table cell")).collect();
    assert_eq!(left_out.len(), 1, "{:?}", r.warnings);
    assert!(!r.warnings.iter().any(|w| w.contains("r2") && w.contains("no reference")), "{:?}", r.warnings);
    // A cell holding an endnote reference anyway (a file from elsewhere) exports without one to text that isn't there.
    let mut d = d.clone();
    let sid = body(&d).id;
    let st = std::sync::Arc::make_mut(d.stories.get_mut(&sid).unwrap());
    let t = std::sync::Arc::make_mut(st.tables.values_mut().next().unwrap());
    let cell = &mut t.cells[0].text;
    let end = cell.len();
    cell.insert_with(end, &designcraft_doc::ENDNOTE_REF.to_string(), designcraft_doc::CharFormat::default());
    assert_eq!(cell.endnotes.len(), 1);
    let stories = zip_text(&export_idml(&d), "Stories/");
    assert_eq!(stories.matches("<Endnote ").count(), stories.matches("<EndnoteRange ").count(), "every reference has its text");
}

/// The endnote frame follows a change to an endnote's inline object alone (no text or format changing with it).
#[test]
fn the_endnote_frame_follows_a_change_to_an_endnotes_object() {
    let note = format!(
        r#"<EndnoteRange Self="r1" SourceEndnote="n1"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content><?ACE 4?>	See </Content>{}<Content>.</Content></CharacterStyleRange></EndnoteRange>"#,
        inline_rect("i0")
    );
    let mut d = import_idml(&package(&[r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#], &[&note], "")).unwrap();
    let sid = body(&d).id;
    let frame_object = |d: &Document| d.stories[&d.endnote_story.unwrap()].objects[0].item.name.clone();
    assert_ne!(frame_object(&d), "Renamed");
    let st = std::sync::Arc::make_mut(d.stories.get_mut(&sid).unwrap());
    let n = st.endnote_mut(st.endnotes[0].id).unwrap();
    std::sync::Arc::make_mut(&mut n.text.objects[0]).item.name = "Renamed".into();
    d.sync_endnote_story();
    d.check().unwrap();
    assert_eq!(frame_object(&d), "Renamed", "the frame shows the changed object");
    let before = d.stories[&d.endnote_story.unwrap()].clone();
    d.sync_endnote_story();
    assert!(std::sync::Arc::ptr_eq(&before, &d.stories[&d.endnote_story.unwrap()]), "nothing changed: the frame is left as it is");
}

/// An endnote that starts with a cross-reference goes out with the number marker and separator before it, so it comes
/// back with the same text: no separator left after the cross-reference.
#[test]
fn an_endnote_starting_with_a_cross_reference_round_trips() {
    const CSR: &str = r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">"#;
    let note = format!(
        r#"<EndnoteRange Self="r1" SourceEndnote="n1">{CSR}<Content><?ACE 4?>	</Content></CharacterStyleRange><CrossReferenceSource Self="x1" AppliedFormat="n">{CSR}<Content>Section 2</Content></CharacterStyleRange></CrossReferenceSource>{CSR}<Content> says more.</Content></CharacterStyleRange></EndnoteRange>"#
    );
    let d = import_idml(&package(&[r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#], &[&note], "")).unwrap();
    let first = body(&d).endnotes[0].text.text.clone();
    assert!(first.starts_with(designcraft_doc::xref::XREF_MARK), "{first:?}");
    let back = import_idml(&export_idml(&d)).unwrap();
    back.check().unwrap();
    assert_eq!(body(&back).endnotes[0].text.text, first, "the same text after a round trip");
}

/// A cross-reference in an endnote points at its destination, as one in a story does: once the endnote's text is
/// attached, its target is the body's anchor, and it goes out pointing there.
#[test]
fn a_cross_reference_in_an_endnote_points_at_its_destination() {
    const CSR: &str = r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">"#;
    let anchor = r#"<HyperlinkTextDestination Self="htd1" Name="Here"/><Endnote Self="n1" EndnoteTextRange="r1"/>"#;
    let note = format!(
        r#"<EndnoteRange Self="r1" SourceEndnote="n1">{CSR}<Content><?ACE 4?>	See </Content></CharacterStyleRange><CrossReferenceSource Self="x1" AppliedFormat="n">{CSR}<Content>above</Content></CharacterStyleRange></CrossReferenceSource>{CSR}<Content>.</Content></CharacterStyleRange></EndnoteRange>"#
    );
    let link = r#"<Hyperlink Self="h1" Name="To here" Source="x1" Visible="true" DestinationUniqueKey="1"><Properties><Destination type="object">htd1</Destination></Properties></Hyperlink>"#;
    let d = import_idml(&package(&[anchor], &[&note], link)).unwrap();
    d.check().unwrap();
    let st = body(&d);
    assert_eq!(st.anchors.len(), 1, "the body's anchor");
    let target = |st: &designcraft_doc::Story| st.endnotes[0].text.xrefs.first().map(|x| x.target);
    assert_eq!(target(st), Some(st.anchors[0].id), "the endnote's cross-reference points at the body's anchor");
    let back = import_idml(&export_idml(&d)).unwrap();
    let st = body(&back);
    assert_eq!(target(st), Some(st.anchors[0].id), "and still does after a round trip");
}

/// An endnote's paragraph format (here a style of its own, which sets the size) goes out with it, so it comes back the
/// same, not as Endnote Options' paragraph style.
#[test]
fn an_endnotes_paragraph_style_round_trips() {
    let styled = |name: &str, s: String| match name {
        "Resources/Styles.xml" => s.replacen(
            "</RootParagraphStyleGroup>",
            r#"<ParagraphStyle Self="ParagraphStyle/Big note" Name="Big note" PointSize="18"/></RootParagraphStyleGroup>"#,
            1,
        ),
        "Stories/Story_e1.xml" => s.replacen("ParagraphStyle/$ID/NormalParagraphStyle", "ParagraphStyle/Big note", 1),
        _ => s,
    };
    let bytes = package_parts(&[r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#], &[&range("r1", "n1", "Large.")], "", styled);
    let d = import_idml(&bytes).unwrap();
    let style = |d: &Document| body(d).endnotes[0].text.paras[0].style.clone();
    let first = style(&d);
    assert!(first.contains("Big note"), "{first:?}");
    let back = import_idml(&export_idml(&d)).unwrap();
    assert_eq!(style(&back), first, "the endnote's own paragraph style after a round trip");
}

/// The note ranges of kind `kind` (`Footnote` or `EndnoteRange`) in `stories` whose number marker comes before the
/// `Properties` of the character range holding it, against IDML's element order (`Properties` first).
fn number_after_properties(stories: &str, kind: &str) -> Vec<String> {
    let mut wrong = Vec::new();
    for (at, _) in stories.match_indices(&format!("<{kind}")) {
        let rest = &stories[at..];
        let ace = rest.find("<?ACE 4?>").expect("a number marker");
        // The character range that holds the marker.
        let csr = rest[..ace].rfind("<CharacterStyleRange").expect("a range");
        let open = csr + rest[csr..].find('>').unwrap() + 1;
        let first_child = rest[open..].trim_start();
        let end = csr + rest[csr..].find("</CharacterStyleRange>").expect("the range's end");
        if rest[csr..end].contains("<Properties>") && !first_child.starts_with("<Properties>") {
            wrong.push(rest[csr..(ace + 40).min(rest.len())].to_string());
        }
    }
    wrong
}

/// A note whose first run has an override written as `Properties` (a font) goes out with its number marker after those
/// `Properties`: they stay the character range's first child, footnote and endnote alike.
#[test]
fn the_number_marker_goes_after_a_note_ranges_properties() {
    const FONT: &str = r#"<Properties><AppliedFont type="string">Courier New</AppliedFont></Properties>"#;
    let note = format!(
        r#"<EndnoteRange Self="r1" SourceEndnote="n1"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">{FONT}<Content><?ACE 4?>	Typed.</Content></CharacterStyleRange></EndnoteRange>"#
    );
    let mut d = import_idml(&package(&[r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#], &[&note], "")).unwrap();
    // A footnote with the same override, in the body story.
    let sid = d.stories.iter().find(|(_, st)| st.text.contains("Sentence")).map(|(id, _)| *id).unwrap();
    let font = body(&d).endnotes[0].text.char_format_at(0).clone();
    let st = d.story_mut(sid).unwrap();
    st.insert_note(1, "Footnote.", designcraft_doc::ParaFormat::default());
    std::sync::Arc::make_mut(&mut st.notes[0]).text.format_chars(0..9, |f| *f = font.clone());
    let stories = zip_text(&export_idml(&d), "Stories/");
    assert!(stories.contains("Courier New"), "the font is written: {stories}");
    for kind in ["Footnote", "EndnoteRange"] {
        let wrong = number_after_properties(&stories, kind);
        assert!(wrong.is_empty(), "{kind}: {wrong:?}");
    }
}

/// An endnote starting with a cross-reference whose range has `Properties` (a font): the range made for the number
/// marker before it keeps those `Properties`, so the number and separator are in the same font.
#[test]
fn the_number_range_before_a_leading_cross_reference_keeps_its_properties() {
    const FONT: &str = r#"<Properties><AppliedFont type="string">Courier New</AppliedFont></Properties>"#;
    const CSR: &str = r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">"#;
    let note = format!(
        r#"<EndnoteRange Self="r1" SourceEndnote="n1">{CSR}<Content><?ACE 4?>	</Content></CharacterStyleRange><CrossReferenceSource Self="x1" AppliedFormat="n">{CSR}{FONT}<Content>Section 2</Content></CharacterStyleRange></CrossReferenceSource>{CSR}<Content> says more.</Content></CharacterStyleRange></EndnoteRange>"#
    );
    let d = import_idml(&package(&[r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#], &[&note], "")).unwrap();
    let stories = zip_text(&export_idml(&d), "Stories/");
    let range = &stories[stories.find("<EndnoteRange").unwrap()..];
    let ace = range.find("<?ACE 4?>").unwrap();
    let csr = range[..ace].rfind("<CharacterStyleRange").unwrap();
    assert!(range[csr..ace].contains("Courier New"), "the number's range keeps the font: {}", &range[csr..ace + 20]);
    assert!(number_after_properties(&stories, "EndnoteRange").is_empty(), "{stories}");
}

/// `IsEndnoteStory` is an `xsd:boolean`: `1` marks the endnote story as `true` does.
#[test]
fn is_endnote_story_takes_1_as_true() {
    let bytes = package_parts(&[r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#], &[&range("r1", "n1", "Note.")], "", |name, s| {
        if name == "Stories/Story_e1.xml" { s.replace(r#"IsEndnoteStory="true""#, r#"IsEndnoteStory="1""#) } else { s }
    });
    let d = import_idml(&bytes).unwrap();
    let esid = d.endnote_story.expect("the story marked 1 is the endnote story");
    assert_eq!(d.stories[&esid].frames.len(), 1, "with its endnote frame");
}

/// A second story marked `IsEndnoteStory` doesn't replace the first: the first stays the endnote story, and the second
/// is reported as read as an ordinary story.
#[test]
fn a_second_endnote_story_is_reported_not_taken() {
    let second = r#"<?xml version="1.0" encoding="UTF-8"?><idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0"><Story Self="e2" IsEndnoteStory="true"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Other notes</Content></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#;
    let mut files = package_files(&[r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#], &[&range("r1", "n1", "Note.")], "", |name, s| match name {
        "designmap.xml" => s.replace(
            r#"<idPkg:Story src="Stories/Story_e1.xml"/>"#,
            r#"<idPkg:Story src="Stories/Story_e1.xml"/><idPkg:Story src="Stories/Story_e2.xml"/>"#,
        ),
        _ => s,
    });
    files.push(("Stories/Story_e2.xml", second.to_string()));
    let bytes = zip_files(&files.iter().map(|(n, t)| (*n, t.as_str())).collect::<Vec<_>>());
    let r = crate::import_idml_report(&bytes, &|_| None).unwrap();
    let d = &r.document;
    let esid = d.endnote_story.expect("an endnote story");
    assert_eq!(d.stories[&esid].frames.len(), 1, "the first marked story, with the endnote frame, stays the endnote story");
    assert!(d.stories.values().any(|st| st.text.contains("Other notes")), "the second keeps its text");
    assert!(r.warnings.iter().any(|w| w.contains("e2") && w.contains("second endnote story")), "{:?}", r.warnings);
}

/// The endnote frame shows an endnote's cross-references as the endnote does: rebuilt from the endnotes, its text has a
/// cross-reference for each mark, pointing at the same destination (not an unresolved `??`).
#[test]
fn the_endnote_frame_shows_an_endnotes_cross_references() {
    const CSR: &str = r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">"#;
    let anchor = r#"<HyperlinkTextDestination Self="htd1" Name="Here"/><Endnote Self="n1" EndnoteTextRange="r1"/>"#;
    let note = format!(
        r#"<EndnoteRange Self="r1" SourceEndnote="n1">{CSR}<Content><?ACE 4?>	See </Content></CharacterStyleRange><CrossReferenceSource Self="x1" AppliedFormat="n">{CSR}<Content>above</Content></CharacterStyleRange></CrossReferenceSource>{CSR}<Content>.</Content></CharacterStyleRange></EndnoteRange>"#
    );
    let link = r#"<Hyperlink Self="h1" Name="To here" Source="x1" Visible="true" DestinationUniqueKey="1"><Properties><Destination type="object">htd1</Destination></Properties></Hyperlink>"#;
    let d = import_idml(&package(&[anchor], &[&note], link)).unwrap();
    d.check().unwrap();
    let frame = &d.stories[&d.endnote_story.expect("the endnote story")];
    let marks = frame.text.matches(designcraft_doc::xref::XREF_MARK).count();
    assert_eq!((marks, frame.xrefs.len()), (1, 1), "a cross-reference for its mark");
    assert_eq!(frame.xrefs[0], body(&d).endnotes[0].text.xrefs[0], "the endnote's own");
}

/// Saved cross-reference text in an endnote that is exactly what its format generates is dropped, to be generated
/// again, as in story text; text typed over it is kept.
#[test]
fn generated_cross_reference_text_in_an_endnote_is_generated_again() {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(40.0, 40.0, 400.0, 400.0), lid, "Results\nSee", ParaFormat::default()).unwrap();
    let target = d.paragraph_anchor(sid, 0).unwrap();
    d.xref_formats.push(designcraft_doc::XrefFormat { name: "Page".into(), definition: "Page <pageNum />".into() });
    let st = d.story_mut(sid).unwrap();
    let end = st.len();
    let id = st.insert_endnote(end, "See ", ParaFormat::default()).unwrap();
    let note = &mut st.endnote_mut(id).unwrap().text;
    for (at, t) in [(4, "Page <pageNum />, revised"), (4, "Page <pageNum />")] {
        note.insert_xref(at, designcraft_doc::CrossRef { target, format: "Page".into(), text: Some(t.into()), page: Some("1".into()) });
    }
    d.drop_generated_xref_text();
    let got: Vec<Option<&str>> = body_of(&d, sid).endnotes[0].text.xrefs.iter().map(|x| x.text.as_deref()).collect();
    assert_eq!(got, [None, Some("Page <pageNum />, revised")]);
}

fn body_of(d: &Document, sid: designcraft_doc::StoryId) -> &designcraft_doc::Story {
    &d.stories[&sid]
}

const FRAME_CSR: &str = r#"<CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">"#;

/// An inline text frame `a1` showing story `s9`.
const INLINE_FRAME: &str = r#"<TextFrame Self="a1" ParentStory="s9" PreviousTextFrame="n" NextTextFrame="n" ItemTransform="1 0 0 1 0 0"><Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray><PathPointType Anchor="0 0"/><PathPointType Anchor="0 20"/><PathPointType Anchor="60 20"/><PathPointType Anchor="60 0"/></PathPointArray></GeometryPathType></PathGeometry></Properties><AnchoredObjectSetting AnchoredPosition="InlinePosition"/></TextFrame>"#;

/// A package with endnote `n1` (text "Kept.", range `r1`), the endnote texts `more`, story `s9` for [`INLINE_FRAME`],
/// and `links` in `designmap.xml`, imported; it must import, and keep "Kept.".
fn with_frame_story(more: &[&str], links: &str) -> crate::Imported {
    let r = with_ranges(&range("r1", "n1", "Kept."), more, "", links);
    assert_eq!(body(&r.document).endnotes[0].text.text, "Kept.");
    r
}

/// [`with_frame_story`] with range `first` for `n1`, and `body_text` before the reference in the body story.
fn with_ranges(first: &str, more: &[&str], body_text: &str, links: &str) -> crate::Imported {
    let inner = r#"<?xml version="1.0" encoding="UTF-8"?><idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0"><Story Self="s9"><ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/$ID/NormalParagraphStyle"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content>Inner.</Content></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#;
    let ranges: Vec<&str> = std::iter::once(first).chain(more.iter().copied()).collect();
    let refs = format!(r#"{body_text}<Endnote Self="n1" EndnoteTextRange="r1"/>"#);
    let mut files = package_files(&[&refs], &ranges, links, |name, s| match name {
        "designmap.xml" => s.replace(
            r#"<idPkg:Story src="Stories/Story_e1.xml"/>"#,
            r#"<idPkg:Story src="Stories/Story_e1.xml"/><idPkg:Story src="Stories/Story_s9.xml"/>"#,
        ),
        _ => s,
    });
    files.push(("Stories/Story_s9.xml", inner.to_string()));
    let bytes = zip_files(&files.iter().map(|(n, t)| (*n, t.as_str())).collect::<Vec<_>>());
    let r = crate::import_idml_report(&bytes, &|_| None).unwrap_or_else(|e| panic!("the import reports what it dropped, not fail: {e}"));
    r.document.check().unwrap();
    r
}

/// Endnote text dropped for having no reference takes its inline text frame with it: the frame's place in its story's
/// thread goes too, so the import reports the dropped text rather than failing on a frame that isn't there. So does a
/// frame in a footnote of that text.
#[test]
fn dropped_endnote_text_takes_its_inline_text_frame_with_it() {
    let direct = format!(
        r#"<EndnoteRange Self="r9" SourceEndnote="gone">{FRAME_CSR}<Content><?ACE 4?>	Boxed </Content>{INLINE_FRAME}<Content>.</Content></CharacterStyleRange></EndnoteRange>"#
    );
    let in_footnote = format!(
        r#"<EndnoteRange Self="r9" SourceEndnote="gone">{FRAME_CSR}<Content><?ACE 4?>	Noted</Content><Footnote><ParagraphStyleRange>{FRAME_CSR}<Content><?ACE 4?>Boxed </Content>{INLINE_FRAME}</CharacterStyleRange></ParagraphStyleRange></Footnote><Content>.</Content></CharacterStyleRange></EndnoteRange>"#
    );
    for orphan in [direct, in_footnote] {
        let r = with_frame_story(&[&orphan], "");
        assert!(r.warnings.iter().any(|w| w.contains("r9") && w.contains("dropped")), "{:?}", r.warnings);
    }
}

/// A hyperlink from a frame in endnote text that was dropped is dropped too, and reported as such, not made with a
/// source that isn't in the document.
#[test]
fn a_hyperlink_from_a_frame_in_dropped_endnote_text_is_dropped() {
    let orphan = format!(
        r#"<EndnoteRange Self="r9" SourceEndnote="gone">{FRAME_CSR}<Content><?ACE 4?>	Boxed </Content>{INLINE_FRAME}</CharacterStyleRange></EndnoteRange>"#
    );
    let link = r#"<HyperlinkURLDestination Self="u1" Name="Site" DestinationURL="https://example.com/" Hidden="false"/><HyperlinkPageItemSource Self="hs1" Name="box" SourcePageItem="a1" Hidden="false"/><Hyperlink Self="h1" Name="Box link" Source="hs1" Visible="true" DestinationUniqueKey="1"><Properties><Destination type="object">u1</Destination></Properties></Hyperlink>"#;
    let r = with_frame_story(&[&orphan], link);
    assert!(r.document.hyperlinks.is_empty(), "{:?}", r.document.hyperlinks);
    assert!(r.warnings.iter().any(|w| w.contains("Box link") && w.contains("endnote text that was left out")), "{:?}", r.warnings);
}

/// A range name used twice: the first range read stays, with all it holds, and the later one is dropped unread and
/// reported. Its inline frame doesn't get in; nor do the names it shares with the first: a cross-reference's (the
/// first's still points at its destination) or a frame's (a link from the first's frame is kept).
#[test]
fn a_repeated_endnote_range_name_keeps_the_first() {
    let again = format!(
        r#"<EndnoteRange Self="r1" SourceEndnote="n1">{FRAME_CSR}<Content><?ACE 4?>	Boxed </Content>{INLINE_FRAME}</CharacterStyleRange></EndnoteRange>"#
    );
    let r = with_frame_story(&[&again], "");
    assert!(r.warnings.iter().any(|w| w.contains("r1") && w.contains("more than once")), "{:?}", r.warnings);

    // The same cross-reference name in both.
    let xref = |text: &str| {
        format!(
            r#"<EndnoteRange Self="r1" SourceEndnote="n1">{FRAME_CSR}<Content><?ACE 4?>	See </Content></CharacterStyleRange><CrossReferenceSource Self="x1" AppliedFormat="n">{FRAME_CSR}<Content>{text}</Content></CharacterStyleRange></CrossReferenceSource></EndnoteRange>"#
        )
    };
    let link = r#"<Hyperlink Self="h1" Name="To here" Source="x1" Visible="true" DestinationUniqueKey="1"><Properties><Destination type="object">htd1</Destination></Properties></Hyperlink>"#;
    let r = with_ranges(&xref("above"), &[&xref("again")], r#"<HyperlinkTextDestination Self="htd1" Name="Here"/>"#, link);
    let st = body(&r.document);
    assert_eq!(st.endnotes[0].text.xrefs.first().map(|x| x.target), Some(st.anchors[0].id), "the first's cross-reference points at the anchor");

    // The same frame name in both, with a link from it.
    let boxed = format!(
        r#"<EndnoteRange Self="r1" SourceEndnote="n1">{FRAME_CSR}<Content><?ACE 4?>	Boxed </Content>{INLINE_FRAME}</CharacterStyleRange></EndnoteRange>"#
    );
    let link = r#"<HyperlinkURLDestination Self="u1" Name="Site" DestinationURL="https://example.com/" Hidden="false"/><HyperlinkPageItemSource Self="hs1" Name="box" SourcePageItem="a1" Hidden="false"/><Hyperlink Self="h1" Name="Box link" Source="hs1" Visible="true" DestinationUniqueKey="1"><Properties><Destination type="object">u1</Destination></Properties></Hyperlink>"#;
    let r = with_ranges(&boxed, &[&boxed], "", link);
    assert_eq!(r.document.hyperlinks.len(), 1, "the link from the first's frame: {:?}", r.warnings);
}

/// An index topic's See cross-reference doesn't go into the endnote story, even when that story comes first: the
/// endnote frame's text is generated from the endnotes, so a marker there would be lost.
#[test]
fn index_cross_references_stay_out_of_the_endnote_story() {
    let index = r#"<Index Self="ix"><Topic Self="b" Name="Beta"/><Topic Self="a" Name="Alpha"><CrossReference Self="see" ReferencedTopic="b" CrossReferenceType="See"/></Topic></Index>"#;
    let first = |name: &str, s: String| match name {
        // The endnote story first, so it has the lowest story id.
        "designmap.xml" => s.replace(
            r#"<idPkg:Story src="Stories/Story_s1.xml"/><idPkg:Story src="Stories/Story_e1.xml"/>"#,
            r#"<idPkg:Story src="Stories/Story_e1.xml"/><idPkg:Story src="Stories/Story_s1.xml"/>"#,
        ),
        _ => s,
    };
    // Two endnotes: the return between their ranges is left in the endnote story's text when they are taken out.
    let refs = [r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#, r#"<Endnote Self="n2" EndnoteTextRange="r2"/>"#];
    let bytes = package_parts(&refs, &[&range("r1", "n1", "One."), &range("r2", "n2", "Two.")], index, first);
    assert!(
        zip_text(&bytes, "designmap.xml").contains(r#"Story_e1.xml"/><idPkg:Story src="Stories/Story_s1.xml"#),
        "the endnote story is listed first"
    );
    let d = import_idml(&bytes).unwrap();
    d.check().unwrap();
    let refs: usize = d.stories.values().map(|st| st.index_refs.len()).sum();
    assert_eq!(refs, 1, "the See cross-reference is kept");
    assert_eq!(body(&d).index_refs.len(), 1, "in the body story");
}

/// `EndnoteOption` is written in `designmap.xml`'s preferences group, next to the `Preferences` part and before the text
/// variables, layers, spreads and stories, where IDML's package schema puts it.
#[test]
fn endnote_options_go_in_the_designmaps_preferences_group() {
    let d = import_idml(&package(&[r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#], &[&range("r1", "n1", "Note.")], "")).unwrap();
    let map = zip_text(&export_idml(&d), "designmap.xml");
    let at = |what: &str| map.find(what).unwrap_or_else(|| panic!("{what} in {map}"));
    let option = at("<EndnoteOption");
    assert!(at("<idPkg:Preferences") < option, "after the Preferences part");
    for later in ["<TextVariable", "<Layer", "<idPkg:Spread", "<Section", "<idPkg:Story"] {
        assert!(option < at(later), "before {later}");
    }
}

/// `ShowEndnotePrefixSuffix` says where the prefix and suffix show: `NoPrefixSuffix` means there are none, whatever
/// `EndnotePrefix` and `EndnoteSuffix` hold; on the references alone shows them on both, as DesignCraft does, and says
/// so. `StartEndnoteNumberAt` is kept within IDML's 1 to 100000. Export writes where they show, and the number within
/// those bounds.
#[test]
fn endnote_prefix_suffix_shown_and_start_number_bounds() {
    let option = |shown: &str, start: &str| {
        format!(
            r#"<EndnoteOption StartEndnoteNumberAt="{start}" EndnotePrefix="[" EndnoteSuffix="]"><Properties><ShowEndnotePrefixSuffix type="enumeration">{shown}</ShowEndnotePrefixSuffix></Properties></EndnoteOption>"#
        )
    };
    let read = |shown: &str, start: &str| {
        crate::import_idml_report(
            &package(&[r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#], &[&range("r1", "n1", "Note.")], &option(shown, start)),
            &|_| None,
        )
        .unwrap()
    };
    let none = read("NoPrefixSuffix", "999999");
    let o = &none.document.endnote_options;
    assert_eq!((o.prefix.as_str(), o.suffix.as_str()), ("", ""), "not shown, so none");
    assert_eq!(o.start_at, 100_000, "the start number within IDML's bounds");
    let both = read("PrefixSuffixBoth", "4");
    assert_eq!((both.document.endnote_options.prefix.as_str(), both.document.endnote_options.start_at), ("[", 4));
    assert!(!both.warnings.iter().any(|w| w.contains("prefix")), "{:?}", both.warnings);
    let refs_only = read("PrefixSuffixReference", "4");
    assert_eq!(refs_only.document.endnote_options.suffix, "]", "kept");
    assert!(refs_only.warnings.iter().any(|w| w.contains("prefix and suffix show only on the references")), "{:?}", refs_only.warnings);

    // Export.
    let mut d = both.document;
    let written = |d: &Document| zip_text(&export_idml(d), "designmap.xml");
    assert!(written(&d).contains(r#"<ShowEndnotePrefixSuffix type="enumeration">PrefixSuffixBoth</ShowEndnotePrefixSuffix>"#));
    d.endnote_options.prefix.clear();
    d.endnote_options.suffix.clear();
    d.endnote_options.start_at = 250_000;
    let map = written(&d);
    assert!(map.contains(r#"<ShowEndnotePrefixSuffix type="enumeration">NoPrefixSuffix</ShowEndnotePrefixSuffix>"#), "{map}");
    assert!(map.contains(r#"StartEndnoteNumberAt="100000""#), "{map}");
}

/// Content in the endnote story outside its endnote ranges goes when the story's text is generated from the endnotes:
/// an inline frame there (its thread place too), a hyperlink from text there, and an endnote reference there (its
/// endnote too) are left out and reported, and the document stays whole.
#[test]
fn content_outside_endnote_ranges_in_the_endnote_story_is_reported() {
    let loose_frame = format!(r#"{FRAME_CSR}<Content>Loose </Content>{INLINE_FRAME}</CharacterStyleRange>"#);
    let loose_link =
        format!(r#"<HyperlinkTextSource Self="hts1" Name="loose">{FRAME_CSR}<Content>link</Content></CharacterStyleRange></HyperlinkTextSource>"#);
    let loose_ref = format!(r#"{FRAME_CSR}<Endnote Self="n2" EndnoteTextRange="r2"/></CharacterStyleRange>"#);
    let link = r#"<HyperlinkURLDestination Self="u1" Name="Site" DestinationURL="https://example.com/" Hidden="false"/><Hyperlink Self="h1" Name="Loose link" Source="hts1" Visible="true" DestinationUniqueKey="1"><Properties><Destination type="object">u1</Destination></Properties></Hyperlink>"#;
    let r = with_ranges(&range("r1", "n1", "Kept."), &[&loose_frame, &loose_link, &loose_ref, &range("r2", "n2", "Its text.")], "", link);
    let d = &r.document;
    assert_eq!(body(d).endnotes.len(), 1, "the body's endnote");
    assert!(d.hyperlinks.is_empty(), "no link from text that is gone: {:?}", d.hyperlinks);
    assert!(
        !d.stories.values().any(|st| st.text.contains("Its text.") && !st.endnotes.is_empty()),
        "no endnote is made from the reference in the endnote story"
    );
    for what in ["a1", "Loose link", "n2"] {
        assert!(r.warnings.iter().any(|w| w.contains(what)), "{what} reported: {:?}", r.warnings);
    }
}

/// What is counted lost is what isn't written: with the endnote story missing, the references keep their numbers as
/// text (no `Endnote` pointing at an unwritten range) and the endnotes are counted; an endnote in a footnote, never
/// written as one, is counted too.
#[test]
fn endnotes_counted_lost_are_the_ones_not_written() {
    let refs = [r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#, r#"<Endnote Self="n2" EndnoteTextRange="r2"/>"#];
    let d = import_idml(&package(&refs, &[&range("r1", "n1", "One."), &range("r2", "n2", "Two.")], "")).unwrap();
    assert_eq!(crate::unwritten(&d).endnotes, 0, "written with the endnote story");

    // An endnote in a footnote's text.
    let mut nested = d.clone();
    let sid = body(&nested).id;
    let st = nested.story_mut(sid).unwrap();
    st.insert_note(1, "Footnote ", designcraft_doc::ParaFormat::default());
    std::sync::Arc::make_mut(&mut st.notes[0]).text.insert_endnote(9, "Nested.", designcraft_doc::ParaFormat::default()).unwrap();
    assert_eq!(crate::unwritten(&nested).endnotes, 1, "the endnote in the footnote");

    // The endnote story missing.
    let mut missing = d;
    missing.endnote_story = Some(designcraft_doc::StoryId(0x7fff_ffff));
    assert_eq!(crate::unwritten(&missing).endnotes, 2, "nowhere to write them");
    let stories = zip_text(&export_idml(&missing), "Stories/");
    assert!(!stories.contains("<Endnote "), "no reference to a range that isn't written");
}

/// A hyperlink from text in an endnote is reported as such: DesignCraft can't link from endnote text yet, and the
/// message says so rather than calling it a table cell's or a footnote's.
#[test]
fn a_hyperlink_from_endnote_text_is_reported_as_one() {
    let note = format!(
        r#"<EndnoteRange Self="r1" SourceEndnote="n1">{FRAME_CSR}<Content><?ACE 4?>	See </Content></CharacterStyleRange><HyperlinkTextSource Self="hts1" Name="site">{FRAME_CSR}<Content>the site</Content></CharacterStyleRange></HyperlinkTextSource></EndnoteRange>"#
    );
    let link = r#"<HyperlinkURLDestination Self="u1" Name="Site" DestinationURL="https://example.com/" Hidden="false"/><Hyperlink Self="h1" Name="Site link" Source="hts1" Visible="true" DestinationUniqueKey="1"><Properties><Destination type="object">u1</Destination></Properties></Hyperlink>"#;
    let r = with_ranges(&note, &[], "", link);
    assert_eq!(body(&r.document).endnotes[0].text.text, "See the site", "the endnote keeps the link's text");
    assert!(r.warnings.iter().any(|w| w.contains("Site link") && w.contains("text in an endnote")), "{:?}", r.warnings);
}

/// A hyperlink made on the endnote frame's text is written with the endnote text it covers, inside that endnote's
/// range, as it was written with the frame's text before endnotes were written as IDML endnotes. A link with a part on
/// generated text (a number) has that part counted lost, as it can't be written.
#[test]
fn a_hyperlink_on_endnote_frame_text_is_written_in_its_endnote() {
    let refs = [r#"<Endnote Self="n1" EndnoteTextRange="r1"/>"#, r#"<Endnote Self="n2" EndnoteTextRange="r2"/>"#];
    let mut d = import_idml(&package(&refs, &[&range("r1", "n1", "One more."), &range("r2", "n2", "Two more.")], "")).unwrap();
    let esid = d.endnote_story.unwrap();
    let frame = d.stories[&esid].text.clone();
    let two = frame.find("Two").unwrap();
    let one_number = frame.find("One").unwrap() - 2; // the number and the separator before it
    let link = |id: u64, name: &str, start: usize, end: usize| designcraft_doc::Hyperlink {
        id,
        name: name.into(),
        source: designcraft_doc::HyperlinkSource::Text { story: esid, start, end },
        dest: designcraft_doc::HyperlinkDest::Url("https://example.com/".into()),
        visible: false,
    };
    d.hyperlinks.push(link(901, "Two link", two, two + 3));
    assert!(crate::unwritten(&d).is_empty(), "a link wholly in an endnote's text is written");
    d.hyperlinks.push(link(902, "Number link", one_number, one_number + 5));
    assert_eq!(crate::unwritten(&d).endnote_frame_links, 1, "the link starting on a number");

    let bytes = export_idml(&d);
    let stories = zip_text(&bytes, "Stories/");
    let second = &stories[stories.rfind("<EndnoteRange").unwrap()..];
    let source = second.find("<HyperlinkTextSource").expect("the link's source in the second endnote's range");
    let end = source + second[source..].find("</HyperlinkTextSource>").unwrap();
    assert!(second[source..end].contains("Two"), "around its text: {}", &second[source..end]);
    let map = zip_text(&bytes, "designmap.xml");
    for name in ["Two link", "Number link"] {
        assert!(map.contains(&format!(r#"Name="{name}""#)), "{name}: a Hyperlink for its written part");
    }
}
