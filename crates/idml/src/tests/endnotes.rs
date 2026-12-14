//! Endnotes in IDML (#3941, #2753): references in the body text, their text in the story marked `IsEndnoteStory`, and
//! `EndnoteOption` in `designmap.xml`. The packages are built here, in the shape of the IDML schemas generated with
//! InDesign 2026's `app.generateIDMLSchema()` and the sample in #3941.

use super::*;

const PKG: &str = r#"xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="16.0""#;

/// A body story whose paragraph holds `refs` (`Endnote` elements) between sentences, an endnote story holding `ranges`
/// (`EndnoteRange` elements, separated by returns), and `option` in `designmap.xml`.
fn package(refs: &[&str], ranges: &[&str], option: &str) -> Vec<u8> {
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
    zip_files(&[
        ("designmap.xml", &map),
        ("Resources/Graphic.xml", GRAPHIC),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Preferences.xml", PREFS),
        ("MasterSpreads/MasterSpread_m1.xml", MASTER),
        ("Spreads/Spread_sp1.xml", SPREAD),
        ("Stories/Story_s1.xml", &story),
        ("Stories/Story_e1.xml", &endnotes),
    ])
}

/// An `EndnoteRange` with `text` after the generated number (an ACE marker) and the separator.
fn range(me: &str, source: &str, text: &str) -> String {
    format!(
        r#"<EndnoteRange Self="{me}" SourceEndnote="{source}"><CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]"><Content><?ACE 4?>	{text}</Content></CharacterStyleRange></EndnoteRange>"#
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
