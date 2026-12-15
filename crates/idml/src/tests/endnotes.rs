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
    let parts: Vec<(&str, String)> = [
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
    .collect();
    zip_files(&parts.iter().map(|(n, t)| (*n, t.as_str())).collect::<Vec<_>>())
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
