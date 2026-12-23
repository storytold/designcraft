//! Tagged PDF export says which language its text is in.

use designcraft_compose::Cache;
use designcraft_doc::build::NewDocument;
use designcraft_doc::{Document, ParaFormat, SpreadRef};
use designcraft_geom::Rect;
use designcraft_pdf::{PdfOptions, export_pdf};

/// A mostly German story with one English paragraph and one French word, as a PDF with all
/// whitespace removed, so that keys and values read as `/Lang(de-DE)`.
fn squeezed(tagged: bool) -> String {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let text = "Das ist der erste Absatz mit dem Wort bonjour darin.\nThis one is English.\nUnd noch ein deutscher Absatz.";
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(50.0, 50.0, 500.0, 400.0), lid, text, ParaFormat::default()).unwrap();
    let story = d.story_mut(sid).unwrap();
    let mut set = |range: std::ops::Range<usize>, language: &str| story.format_chars(range, |f| f.over.language = Some(language.into()));
    set(0..text.len(), "de-DE");
    let word = text.find("bonjour").unwrap();
    set(word..word + "bonjour".len(), "fr-FR");
    let english = text.find("This").unwrap();
    set(english..english + "This one is English.".len(), "en-US");
    let bytes = export_pdf(&d, &Cache::new(), &PdfOptions { tagged, compress: false, ..PdfOptions::default() }).unwrap();
    String::from_utf8_lossy(&bytes).chars().filter(|c| !c.is_ascii_whitespace()).collect()
}

#[test]
fn tagged_export_marks_the_languages_of_the_document_its_paragraphs_and_runs() {
    let pdf = squeezed(true);
    let catalog = pdf.split("endobj").find(|object| object.contains("/Type/Catalog")).unwrap();
    assert!(catalog.contains("/Lang(de-DE)"), "{catalog}");
    let element = pdf.split("endobj").filter(|object| object.contains("/Type/StructElem") && object.contains("/Lang(en-US)")).count();
    assert_eq!(element, 1, "the English paragraph");
    // A marked-content property list ends where its sequence begins: `/MCID 1/Lang(fr-FR)>>BDC`.
    assert!(pdf.contains("/Lang(fr-FR)>>BDC"), "the French word");
    assert!(!pdf.contains("/Lang(de-DE)>>BDC"), "German runs inherit");
}

/// A tagged export of `d` with all whitespace removed.
fn squeeze(d: &Document) -> String {
    let bytes = export_pdf(d, &Cache::new(), &PdfOptions { tagged: true, compress: false, ..PdfOptions::default() }).unwrap();
    String::from_utf8_lossy(&bytes).chars().filter(|c| !c.is_ascii_whitespace()).collect()
}

fn english(text: &str) -> (Document, designcraft_doc::StoryId) {
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(50.0, 50.0, 500.0, 400.0), lid, text, ParaFormat::default()).unwrap();
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.language = Some("en-US".into()));
    (d, sid)
}

#[test]
fn list_items_say_their_language_over_labels_and_inside_other_language_items() {
    let text = "Ein deutscher Punkt\nAn English item inside the German one, long enough to be the document's language.";
    let (mut d, sid) = english(text);
    let story = d.story_mut(sid).unwrap();
    story.format_chars(0..text.find('\n').unwrap(), |f| f.over.language = Some("de-DE".into()));
    for (p, level) in story.paras.iter_mut().zip([1, 2]) {
        p.para.list_type = Some(designcraft_doc::ListType::Numbers);
        p.para.list_level = Some(level);
    }
    let pdf = squeeze(&d);
    let items = |lang: &str| pdf.split("endobj").filter(|o| o.contains("/S/LI/") && o.contains(lang)).count();
    assert_eq!(items("/Lang(de-DE)"), 1, "the German item, label and all");
    assert_eq!(items("/Lang(en-US)"), 1, "the English item inside it");
    assert!(!pdf.contains("/Lang(en-US)>>BDC"), "the German item's label inherits");
}

#[test]
fn a_language_set_by_a_grep_style_marks_the_run() {
    let (mut d, sid) = english("Say bonjour to the people in this English sentence.");
    std::sync::Arc::make_mut(&mut d.styles).character.push(designcraft_doc::CharacterStyle {
        name: "French".into(),
        based_on: None,
        chars: designcraft_doc::CharAttrs { language: Some("fr-FR".into()), ..Default::default() },
        shortcut: String::new(),
    });
    let story = d.story_mut(sid).unwrap();
    // The style's language has to show through: no override on the text itself.
    story.format_chars(0..story.len(), |f| f.over.language = None);
    story.paras[0].para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: "French".into(), pattern: "bonjour".into() }]);
    assert!(squeeze(&d).contains("/Lang(fr-FR)>>BDC"));
}

/// A character style that sets only a language.
fn language_style(d: &mut Document, name: &str, language: &str) {
    std::sync::Arc::make_mut(&mut d.styles).character.push(designcraft_doc::CharacterStyle {
        name: name.into(),
        based_on: None,
        chars: designcraft_doc::CharAttrs { language: Some(language.into()), ..Default::default() },
        shortcut: String::new(),
    });
}

#[test]
fn a_grep_style_over_all_the_text_sets_the_document_and_paragraph_language() {
    let text = "An English sentence that a GREP style turns French all the way through.";
    let (mut d, sid) = english(text);
    language_style(&mut d, "French", "fr-FR");
    d.story_mut(sid).unwrap().paras[0].para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: "French".into(), pattern: ".+".into() }]);
    // The style sits under the text's own formatting: take the English override off.
    d.story_mut(sid).unwrap().format_chars(0..text.len(), |f| f.over.language = None);
    let pdf = squeeze(&d);
    let catalog = pdf.split("endobj").find(|object| object.contains("/Type/Catalog")).unwrap();
    assert!(catalog.contains("/Lang(fr-FR)"), "{catalog}");
    assert!(!pdf.contains("/Lang(en-US)"), "nothing is English");
    assert!(!pdf.contains("/Lang(fr-FR)>>BDC"), "the paragraph is French: its runs inherit");
    assert!(!pdf.split("endobj").any(|object| object.contains("/Type/StructElem") && object.contains("/Lang(")), "so do its elements");
}

#[test]
fn a_grep_style_over_a_whole_paragraph_sets_that_paragraphs_language() {
    let text = "Das ist der erste deutsche Absatz, lang genug.\nUnd das ist der zweite deutsche Absatz, auch lang.\nCeci est un paragraphe.";
    let (mut d, sid) = english(text);
    language_style(&mut d, "French", "fr-FR");
    let story = d.story_mut(sid).unwrap();
    story.format_chars(0..text.len(), |f| f.over.language = Some("de-DE".into()));
    story.paras[2].para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: "French".into(), pattern: ".+".into() }]);
    // A style sits under the characters' own language: take it off the third paragraph's.
    story.format_chars(text.rfind("Ceci").unwrap()..text.len(), |f| f.over.language = None);
    let pdf = squeeze(&d);
    let catalog = pdf.split("endobj").find(|object| object.contains("/Type/Catalog")).unwrap();
    assert!(catalog.contains("/Lang(de-DE)"), "{catalog}");
    let elements = pdf.split("endobj").filter(|object| object.contains("/Type/StructElem") && object.contains("/Lang(fr-FR)")).count();
    assert_eq!(elements, 1, "the paragraph the style makes French");
    assert!(!pdf.contains("/Lang(fr-FR)>>BDC"), "its runs inherit from it");
    assert!(!pdf.contains("/Lang(en-US)"), "nothing is English");
}

/// A tagged export of `d` as `standard`, as bytes.
fn tagged_as(d: &Document, standard: designcraft_pdf::Standard) -> Vec<u8> {
    export_pdf(d, &Cache::new(), &PdfOptions { tagged: true, compress: false, standard, ..PdfOptions::default() }).unwrap()
}

/// The `/Lang` the catalog of `bytes` has.
fn catalog_language(bytes: &[u8]) -> Option<String> {
    let squeezed: String = String::from_utf8_lossy(bytes).chars().filter(|c| !c.is_ascii_whitespace()).collect();
    // An incremental update repeats the catalog: the last one counts.
    let catalog = squeezed.split("endobj").filter(|object| object.contains("/Type/Catalog")).last()?;
    let at = catalog.find("/Lang(")? + "/Lang(".len();
    Some(catalog[at..].split(')').next()?.to_string())
}

#[test]
fn the_catalog_keeps_its_language_through_pdfx1a_and_the_other_standards() {
    let (d, _) = english("Das ist ein deutscher Absatz, lang genug für eine Sprache.");
    let mut d = d;
    let sid = *d.stories.keys().next().unwrap();
    let len = d.story_mut(sid).unwrap().len();
    d.story_mut(sid).unwrap().format_chars(0..len, |f| f.over.language = Some("de-DE".into()));
    for standard in
        [designcraft_pdf::Standard::None, designcraft_pdf::Standard::PdfA2b, designcraft_pdf::Standard::PdfX4, designcraft_pdf::Standard::PdfX1a]
    {
        let bytes = tagged_as(&d, standard);
        assert_eq!(catalog_language(&bytes).as_deref(), Some("de-DE"), "{standard:?}");
        if standard == designcraft_pdf::Standard::PdfX1a {
            assert_eq!(designcraft_pdf::check_pdfx1a(&bytes), Vec::<String>::new(), "still PDF/X-1a with the language put back");
        }
    }
}

#[test]
fn a_list_label_in_another_language_does_not_outvote_untagged_text() {
    // German by default; the numbered paragraph style is English, and its text is [No Language].
    let text = "Ein Absatz ohne Sprache, nur die Nummer davor ist englisch.";
    let mut d = Document::new(&NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(50.0, 50.0, 500.0, 400.0), lid, text, ParaFormat::default()).unwrap();
    let styles = d.styles_mut();
    styles.paragraph.iter_mut().find(|s| s.name == designcraft_doc::story::BASIC_PARAGRAPH).unwrap().chars.language = Some("de-DE".into());
    styles.paragraph.push(designcraft_doc::ParagraphStyle {
        name: "Numbered".into(),
        based_on: None,
        next_style: None,
        para: designcraft_doc::ParaAttrs { list_type: Some(designcraft_doc::ListType::Numbers), ..Default::default() },
        chars: designcraft_doc::CharAttrs { language: Some("en-US".into()), ..Default::default() },
        shortcut: String::new(),
    });
    let story = d.story_mut(sid).unwrap();
    story.paras[0].style = "Numbered".into();
    story.format_chars(0..text.len(), |f| f.over.language = Some("[No Language]".into()));
    let bytes = tagged_as(&d, designcraft_pdf::Standard::None);
    assert_eq!(catalog_language(&bytes).as_deref(), Some("de-DE"));
}

#[test]
fn text_that_draws_nothing_does_not_count_towards_the_catalog_language() {
    // 100 German letters with no fill and no stroke, then 10 painted English ones.
    let (german, english) = ("der Haus ".repeat(12)[..100].to_string(), "the book ".repeat(2)[..10].to_string());
    let text = format!("{german}{english}");
    let catalog = |painted: bool| {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(50.0, 50.0, 500.0, 400.0), lid, &text, ParaFormat::default()).unwrap();
        let story = d.story_mut(sid).unwrap();
        story.format_chars(0..german.len(), |f| {
            f.over.language = Some("de-DE".into());
            if !painted {
                f.over.fill = Some(designcraft_color::swatch::NONE.into());
                f.over.stroke = Some(designcraft_color::swatch::NONE.into());
            }
        });
        story.format_chars(german.len()..text.len(), |f| f.over.language = Some("en-US".into()));
        catalog_language(&tagged_as(&d, designcraft_pdf::Standard::None))
    };
    assert_eq!(catalog(false).as_deref(), Some("en-US"), "the unpainted German is not text that is shown");
    assert_eq!(catalog(true).as_deref(), Some("de-DE"), "painted, the German is most of the text");
}

#[test]
fn paragraph_ignores_hidden_deleted_and_unpainted_text() {
    let mut wrong = Vec::new();
    for case in ["hidden", "deleted", "unpainted"] {
        let (mut d, sid) = english("Deutschbook");
        d.conditions.push(designcraft_doc::Condition { name: "Draft".into(), color: [0; 3], visible: false });
        d.story_mut(sid).unwrap().format_chars(0..7, |f| {
            f.over.language = Some("de-DE".into());
            match case {
                "hidden" => f.over.conditions = Some(vec!["Draft".into()]),
                "deleted" => f.over.change = Some(designcraft_doc::ChangeMark::Deleted),
                _ => {
                    f.over.fill = Some(designcraft_color::swatch::NONE.into());
                    f.over.stroke = Some(designcraft_color::swatch::NONE.into());
                }
            }
        });
        let pdf = squeeze(&d);
        assert!(pdf.split("endobj").any(|o| o.contains("/Type/Catalog") && o.contains("/Lang(en-US)")));
        if pdf.split("endobj").any(|o| o.contains("/Type/StructElem") && o.contains("/Lang(de-DE)")) {
            wrong.push(case);
        }
    }
    assert!(wrong.is_empty(), "German paragraph for {wrong:?}");
}

#[test]
fn paragraph_counts_only_exported_frames() {
    let mut d = Document::new(&NewDocument { pages: 2, facing_pages: false, ..Default::default() });
    let text = format!("Deutsch{}book", designcraft_doc::story::FRAME_BREAK);
    let rect = Rect::new(50.0, 50.0, 500.0, 400.0);
    let lid = d.default_layer();
    let (a, sid) = d.add_text_frame(SpreadRef::Doc(0), rect, lid, &text, ParaFormat::default()).unwrap();
    let (b, _) = d.add_text_frame(SpreadRef::Doc(1), rect, lid, "", ParaFormat::default()).unwrap();
    d.thread(a, b).unwrap();
    let st = d.story_mut(sid).unwrap();
    st.format_chars(0..7, |f| f.over.language = Some("de-DE".into()));
    st.format_chars(text.len() - 4..text.len(), |f| f.over.language = Some("en-US".into()));
    for (pages, lang) in [(None, "de-DE"), (Some(vec![1]), "en-US")] {
        let opts = PdfOptions { pages, tagged: true, compress: false, ..Default::default() };
        let bytes = export_pdf(&d, &Cache::new(), &opts).unwrap();
        assert_eq!(catalog_language(&bytes).as_deref(), Some(lang));
        let pdf: String = String::from_utf8_lossy(&bytes).chars().filter(|c| !c.is_ascii_whitespace()).collect();
        assert!(pdf.contains("/Lang(en-US)>>BDC") || lang == "en-US");
        assert!(!pdf.split("endobj").any(|o| o.contains("/Type/StructElem") && o.contains("/Lang(")), "paragraph should inherit {lang}");
    }
}

#[test]
fn catalog_and_paragraph_ties_prefer_the_first_drawn_language() {
    for (first, second) in [("de-DE", "en-US"), ("en-US", "de-DE")] {
        let (mut d, sid) = english("abcdWXYZ");
        let st = d.story_mut(sid).unwrap();
        st.format_chars(0..4, |f| f.over.language = Some(first.into()));
        st.format_chars(4..8, |f| f.over.language = Some(second.into()));
        let pdf = squeeze(&d);
        let catalog = pdf.split("endobj").find(|o| o.contains("/Type/Catalog")).unwrap();
        assert!(catalog.contains(&format!("/Lang({first})")), "{catalog}");
        assert!(!pdf.split("endobj").any(|o| o.contains("/Type/StructElem") && o.contains("/Lang(")));
        assert!(pdf.contains(&format!("/Lang({second})>>BDC")));
        assert!(!pdf.contains(&format!("/Lang({first})>>BDC")));
    }
}
