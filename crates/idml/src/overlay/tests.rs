use designcraft_doc::{CharFormat, PAGE_NUMBER, ParaFormat, Story};

use super::{Refusal, TextEdit, patch_story};

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<idPkg:Story xmlns:idPkg=\"http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging\" DOMVersion=\"20.0\">\r\n\t<Story Self=\"u1\">\r\n\t\t<StoryPreference OpticalMarginAlignment=\"false\" />\r\n";
const TAIL: &str = "\t</Story>\r\n</idPkg:Story>\r\n";

fn part(body: &str) -> Vec<u8> {
    format!("{HEAD}{body}{TAIL}").into_bytes()
}

/// Two paragraph ranges that differ in justification; the first holds a plain and a larger run.
fn sample() -> Vec<u8> {
    part(concat!(
        "<ParagraphStyleRange AppliedParagraphStyle=\"ParagraphStyle/A\" Justification=\"LeftAlign\">\r\n",
        "  <CharacterStyleRange AppliedCharacterStyle=\"CharacterStyle/$ID/[No character style]\">\r\n",
        "    <Properties><AppliedFont type=\"string\">Serif</AppliedFont></Properties>\r\n",
        "    <Content>Tom &amp; Jerry <?ACE 18?> ran</Content>\r\n",
        "    <Br />\r\n",
        "    <Content>Zażółć gęślą</Content>\r\n",
        "  </CharacterStyleRange>\r\n",
        "  <CharacterStyleRange PointSize=\"30\"><Content> big</Content><Br/></CharacterStyleRange>\r\n",
        "</ParagraphStyleRange>\r\n",
        "<ParagraphStyleRange AppliedParagraphStyle=\"ParagraphStyle/B\" Justification=\"CenterAlign\">\r\n",
        "  <CharacterStyleRange FontStyle=\"Italic\"><Content>last words</Content></CharacterStyleRange>\r\n",
        "</ParagraphStyleRange>\r\n",
    ))
}

fn import(xml: &[u8]) -> Story {
    let root = craft_idml::parse_part(xml).unwrap();
    let story = root.children.iter().find_map(|n| match n {
        craft_idml::Node::El(e) if e.name == "Story" => Some(e),
        _ => None,
    });
    crate::import::story_of(craft_idml::model::Story::from_el(story.unwrap()))
}

fn char_formats(s: &Story) -> Vec<CharFormat> {
    let mut at = 0;
    let mut out = Vec::new();
    for run in &s.chars {
        out.extend(s.text[at..at + run.len].chars().map(|_| run.format.clone()));
        at += run.len;
    }
    out
}

/// The character offset of the first `needle` in the imported text.
fn find(xml: &[u8], needle: &str) -> usize {
    let text = import(xml).text;
    text[..text.find(needle).unwrap()].chars().count()
}

fn edit(start: usize, end: usize, text: &str) -> TextEdit {
    TextEdit { range: start..end, text: text.into() }
}

/// Patches, then checks the text, that surviving characters keep their format, that inserted ones
/// have the format of character `like`, and that paragraph `i` of the result is formatted like
/// paragraph `paras[i]` of the original.
fn check(xml: &[u8], e: &TextEdit, like: usize, paras: &[usize]) -> Vec<u8> {
    let out = patch_story(xml, std::slice::from_ref(e)).unwrap();
    let (old, new) = (import(xml), import(&out));
    let mut text: Vec<char> = old.text.chars().collect();
    text.splice(e.range.clone(), e.text.chars());
    assert_eq!(new.text, text.into_iter().collect::<String>());
    let mut formats = char_formats(&old);
    let inserted = vec![formats[like].clone(); e.text.chars().count()];
    formats.splice(e.range.clone(), inserted);
    assert_eq!(char_formats(&new), formats);
    let expected: Vec<ParaFormat> = paras.iter().map(|&i| old.paras[i].clone()).collect();
    assert_eq!(new.paras, expected);
    out
}

/// Everything before the element holding `first` and after the one holding `last` is unchanged.
fn assert_outside(old: &[u8], new: &[u8], first: &str, last: &str) {
    let old = std::str::from_utf8(old).unwrap();
    let new = std::str::from_utf8(new).unwrap();
    let start = old[..old.find(first).unwrap()].rfind('<').unwrap();
    let after = old.find(last).unwrap() + last.len();
    let end = after + old[after..].find('>').unwrap() + 1;
    assert!(new.starts_with(&old[..start]), "bytes before the edit changed");
    assert!(new.ends_with(&old[end..]), "bytes after the edit changed");
}

#[test]
fn the_sample_has_three_differently_formatted_paragraphs() {
    let s = import(&sample());
    assert_eq!(s.paras.len(), 3);
    assert_ne!(s.paras[0], s.paras[2]);
    assert!(s.chars.len() >= 3);
}

#[test]
fn replacing_inside_a_content_leaves_every_other_byte() {
    let xml = sample();
    let at = find(&xml, "Jerry");
    let out = check(&xml, &edit(at, at + 5, "<Mouse> & ]]>"), at, &[0, 1, 2]);
    assert_outside(&xml, &out, "Tom &amp;", " ran</Content>");
    // The untouched entity keeps its spelling.
    assert!(String::from_utf8(out).unwrap().contains("<Content>Tom &amp; "));
}

#[test]
fn special_characters_are_written_and_removed_as_instructions() {
    let xml = sample();
    let number = find(&xml, &PAGE_NUMBER.to_string());
    let out = check(&xml, &edit(number, number + 1, "no."), number, &[0, 1, 2]);
    assert!(!String::from_utf8(out).unwrap().contains("<?ACE"));
    let amp = find(&xml, "&");
    let out = check(&xml, &edit(amp, amp + 1, &PAGE_NUMBER.to_string()), amp, &[0, 1, 2]);
    assert_eq!(String::from_utf8(out).unwrap().matches("<?ACE 18?>").count(), 2);
}

#[test]
fn a_new_line_splits_a_paragraph_and_removing_it_joins_them() {
    let xml = sample();
    let at = find(&xml, "gęślą");
    let split = check(&xml, &edit(at, at, "x\ny"), at - 1, &[0, 1, 1, 2]);
    assert_outside(&xml, &split, "Zażółć", "gęślą</Content>");
    let join = find(&split, "x\ny") + 1;
    check(&split, &edit(join, join + 1, ""), join, &[0, 1, 3]);
}

/// A paragraph made of two paragraph ranges that differ would be read differently by different
/// applications, so no edit may leave one.
#[test]
fn only_paragraphs_formatted_alike_are_joined() {
    let xml = sample();
    let end = find(&xml, "\nlast");
    // The break alone, the break with text around it, and a replacement that runs into the next range.
    for e in [edit(end, end + 1, ""), edit(end - 1, end + 3, ""), edit(end - 1, end + 3, "x"), edit(end - 4, end + 1, "new")] {
        assert!(matches!(patch_story(&xml, std::slice::from_ref(&e)), Err(Refusal::Edit(_))), "{e:?}");
    }
    let range = "<ParagraphStyleRange Justification=\"CenterAlign\"><CharacterStyleRange><Content>one</Content><Br /></CharacterStyleRange></ParagraphStyleRange>";
    let alike = part(&format!("{range}{range}"));
    check(&alike, &edit(3, 4, ""), 3, &[0, 2]);
}

#[test]
fn text_at_the_start_of_a_paragraph_joins_that_paragraph() {
    let xml = sample();
    let at = find(&xml, "last");
    check(&xml, &edit(at, at, "The "), at, &[0, 1, 2]);
    let at = find(&xml, "Zażółć");
    check(&xml, &edit(at, at, "O "), at, &[0, 1, 2]);
}

#[test]
fn whole_paragraphs_and_ranges_can_be_removed() {
    let xml = sample();
    let first = find(&xml, "Zażółć");
    check(&xml, &edit(0, first, ""), 0, &[1, 2]);
    let big = find(&xml, " big");
    check(&xml, &edit(big, big + 4, ""), big, &[0, 1, 2]);
    let len = import(&xml).text.chars().count();
    let last = find(&xml, "last");
    check(&xml, &edit(last, len, ""), last, &[0, 1, 2]);
}

#[test]
fn text_can_be_added_to_an_empty_paragraph_and_an_empty_story() {
    let xml = part(
        "<ParagraphStyleRange><CharacterStyleRange PointSize=\"7\"><Content>a</Content><Br /><Br /><Content>b</Content></CharacterStyleRange></ParagraphStyleRange>",
    );
    check(&xml, &edit(2, 2, "mid"), 0, &[0, 1, 2]);
    let empty =
        part("<ParagraphStyleRange Justification=\"CenterAlign\"><CharacterStyleRange PointSize=\"7\"></CharacterStyleRange></ParagraphStyleRange>");
    let out = patch_story(&empty, &[edit(0, 0, "new")]).unwrap();
    let (old, new) = (import(&empty), import(&out));
    assert_eq!(new.text, "new");
    assert_eq!(new.paras, old.paras);
    assert_eq!(new.chars[0].format, old.chars[0].format);
}

#[test]
fn text_typed_into_a_last_empty_paragraph_takes_that_paragraphs_range() {
    let xml = part(concat!(
        "<ParagraphStyleRange Justification=\"LeftAlign\"><CharacterStyleRange PointSize=\"7\"><Content>a</Content><Br /></CharacterStyleRange></ParagraphStyleRange>",
        "<ParagraphStyleRange Justification=\"CenterAlign\"><CharacterStyleRange PointSize=\"9\"></CharacterStyleRange></ParagraphStyleRange>",
    ));
    let out = patch_story(&xml, &[edit(2, 2, "X")]).unwrap();
    let (old, new) = (import(&xml), import(&out));
    assert_eq!(new.text, "a\nX");
    assert_eq!(new.paras, old.paras);
    assert_ne!(char_formats(&new)[2], char_formats(&old)[0]);
}

#[test]
fn paragraphs_that_differ_only_in_attribute_order_are_joined() {
    let xml = part(concat!(
        "<ParagraphStyleRange AppliedParagraphStyle=\"ParagraphStyle/A\" Justification=\"CenterAlign\"><CharacterStyleRange><Content>a</Content><Br /></CharacterStyleRange></ParagraphStyleRange>",
        "<ParagraphStyleRange Justification=\"CenterAlign\" AppliedParagraphStyle=\"ParagraphStyle/A\"><CharacterStyleRange><Content>b</Content></CharacterStyleRange></ParagraphStyleRange>",
    ));
    let out = patch_story(&xml, &[edit(1, 2, "")]).unwrap();
    assert_eq!(import(&out).text, "ab");
}

#[test]
fn several_edits_use_offsets_of_the_original_text() {
    let xml = sample();
    let (a, b) = (find(&xml, "Tom"), find(&xml, "words"));
    let out = patch_story(&xml, &[edit(a, a + 3, "Thomas"), edit(b, b + 5, "word")]).unwrap();
    assert_eq!(import(&out).text, import(&xml).text.replace("Tom", "Thomas").replace("words", "word"));
    assert_eq!(patch_story(&xml, &[]).unwrap(), xml);
}

#[test]
fn content_that_is_not_plain_text_is_refused() {
    for inner in [
        "<PageReference Self=\"p\" />",
        "<XMLElement Self=\"x\"><Content>x</Content></XMLElement>",
        "<Content>a<!-- c --></Content>",
        "<Content><![CDATA[a]]></Content>",
        "<Content>a<?ACE 4?></Content>",
        "<Content>a<?other thing?></Content>",
        "loose text",
    ] {
        let xml =
            part(&format!("<ParagraphStyleRange><CharacterStyleRange><Content>keep</Content>{inner}</CharacterStyleRange></ParagraphStyleRange>"));
        assert!(matches!(patch_story(&xml, &[edit(0, 1, "K")]), Err(Refusal::Unsupported(_))), "{inner}");
    }
}

/// A story whose one paragraph is `before`, then `element`, then `after`, in one character range.
fn around(before: &str, element: &str, after: &str) -> Vec<u8> {
    part(&format!(
        "<ParagraphStyleRange><CharacterStyleRange PointSize=\"7\"><Content>{before}</Content>{element}<Content>{after}</Content></CharacterStyleRange></ParagraphStyleRange>"
    ))
}

/// Text can be edited on both sides of `element`, which stays byte for byte, and no edit that
/// removes, splits or reaches across it is accepted.
fn passes_through(element: &str) {
    let xml = around("one two", element, "six ten");
    let len = import(&xml).text.chars().count();
    let held = len - 14;
    for (e, like) in [(edit(0, 3, "1"), 0), (edit(7, 7, "!"), 6), (edit(7 + held, 7 + held, "!"), 6), (edit(len - 3, len, "10"), len - 3)] {
        let out = check(&xml, &e, like, &[0]);
        assert!(String::from_utf8(out).unwrap().contains(element), "{element} {e:?}");
    }
    let mut across = vec![edit(6, 8 + held, "")];
    if held > 0 {
        across.extend([edit(7, 7 + held, "x"), edit(6, 7 + held, ""), edit(7, 8 + held, "")]);
    }
    for e in across {
        assert!(matches!(patch_story(&xml, std::slice::from_ref(&e)), Err(Refusal::Edit(_))), "{element} {e:?}");
    }
    for at in 8..7 + held {
        assert!(matches!(patch_story(&xml, &[edit(at, at, "x")]), Err(Refusal::Edit(_))), "{element} {at}");
    }
}

#[test]
fn a_hyperlink_source_is_passed_through() {
    passes_through("<HyperlinkTextSource Self=\"h\"><Properties><Label/></Properties><Content>link</Content></HyperlinkTextSource>");
    // A source that holds whole character ranges inside a paragraph range.
    let xml = part(
        "<ParagraphStyleRange><HyperlinkTextSource Self=\"h\"><CharacterStyleRange PointSize=\"9\"><Content>link</Content><Br /></CharacterStyleRange></HyperlinkTextSource><CharacterStyleRange><Content>after</Content></CharacterStyleRange></ParagraphStyleRange>",
    );
    check(&xml, &edit(5, 6, "A"), 5, &[0, 1]);
    check(&xml, &edit(7, 7, "x\ny"), 6, &[0, 1, 1]);
    assert!(matches!(patch_story(&xml, &[edit(0, 0, "x")]), Err(Refusal::Edit(_))));
    assert!(matches!(patch_story(&xml, &[edit(4, 5, "")]), Err(Refusal::Edit(_))));
}

#[test]
fn anchored_page_items_are_passed_through() {
    for name in ["Rectangle", "Oval", "Polygon", "GraphicLine", "Group", "TextFrame"] {
        passes_through(&format!("<{name} Self=\"i\"><Properties><Label/></Properties></{name}>"));
    }
}

#[test]
fn text_variables_are_passed_through() {
    passes_through("<TextVariableInstance Self=\"v\" ResultText=\"May 5\" />");
    passes_through("<TextVariableInstance Self=\"v\" ResultText=\"\" />");
    // With a variable the document may define, positions after it are not known from the part.
    let xml = around("one two", "<TextVariableInstance ResultText=\"May 5\" AssociatedTextVariable=\"dTextVariablenx\" />", "six ten");
    check(&xml, &edit(7, 7, "!"), 0, &[0]);
    for e in [edit(12, 13, "x"), edit(19, 19, "x")] {
        assert!(matches!(patch_story(&xml, std::slice::from_ref(&e)), Err(Refusal::Edit(_))), "{e:?}");
    }
}

#[test]
fn a_story_link_is_passed_through() {
    let link = "<Link Self=\"l\" LinkResourceURI=\"file:a.icml\" />";
    let xml = part(&format!("{link}<ParagraphStyleRange><CharacterStyleRange><Content>one</Content></CharacterStyleRange></ParagraphStyleRange>"));
    let out = check(&xml, &edit(0, 3, "two"), 0, &[0]);
    assert!(String::from_utf8(out).unwrap().contains(link));
}

#[test]
fn hyperlink_destinations_are_passed_through() {
    let anchor = "<HyperlinkTextDestination Self=\"d\" Name=\"here\" />";
    passes_through(anchor);
    // At the start of a paragraph new text goes before it, inside its character range.
    let xml = part(&format!(
        "<ParagraphStyleRange><CharacterStyleRange PointSize=\"7\">{anchor}<Content>one</Content></CharacterStyleRange></ParagraphStyleRange>"
    ));
    check(&xml, &edit(0, 0, "A "), 0, &[0]);
    // Directly in a paragraph range there is no character range beside it to type into.
    let xml =
        part(&format!("<ParagraphStyleRange><CharacterStyleRange><Content>a</Content><Br /></CharacterStyleRange>{anchor}</ParagraphStyleRange>"));
    assert!(matches!(patch_story(&xml, &[edit(2, 2, "x")]), Err(Refusal::Edit(_))));
}

#[test]
fn a_tracked_paragraph_inside_a_character_range_is_passed_through() {
    passes_through(
        "<Change ChangeType=\"InsertedText\"><ParagraphStyleRange Justification=\"CenterAlign\"><CharacterStyleRange PointSize=\"9\"><Content>new</Content></CharacterStyleRange></ParagraphStyleRange></Change>",
    );
}

#[test]
fn notes_are_passed_through() {
    passes_through(
        "<Note Self=\"n\"><ParagraphStyleRange><CharacterStyleRange><Content>aside</Content><Br /></CharacterStyleRange></ParagraphStyleRange></Note>",
    );
}

#[test]
fn tracked_changes_are_passed_through() {
    passes_through("<Change Self=\"c\" ChangeType=\"DeletedText\"><Content>gone</Content></Change>");
    // Around whole paragraph ranges, directly in the story.
    let change = "<Change ChangeType=\"InsertedText\"><ParagraphStyleRange Justification=\"CenterAlign\"><CharacterStyleRange><Content>new</Content><Br /></CharacterStyleRange></ParagraphStyleRange></Change>";
    let xml = part(&format!(
        "<ParagraphStyleRange><CharacterStyleRange><Content>a</Content><Br /></CharacterStyleRange></ParagraphStyleRange>{change}<ParagraphStyleRange><CharacterStyleRange PointSize=\"7\"><Content>z</Content></CharacterStyleRange></ParagraphStyleRange>"
    ));
    let out = check(&xml, &edit(6, 7, "end"), 6, &[0, 1, 2]);
    assert!(String::from_utf8(out).unwrap().contains(change));
    check(&xml, &edit(0, 1, "b"), 0, &[0, 1, 2]);
    // Removing the break before the change would join paragraphs formatted differently.
    assert!(matches!(patch_story(&xml, &[edit(1, 2, "")]), Err(Refusal::Edit(_))));
    for e in [edit(2, 3, "x"), edit(4, 4, "x"), edit(5, 6, "")] {
        assert!(matches!(patch_story(&xml, std::slice::from_ref(&e)), Err(Refusal::Edit(_) | Refusal::Verify(_))), "{e:?}");
    }
}

const FOOTNOTE: &str = "<Footnote Self=\"f\"><ParagraphStyleRange><CharacterStyleRange Position=\"Superscript\"><Content><?ACE 4?> below</Content></CharacterStyleRange></ParagraphStyleRange></Footnote>";

#[test]
fn footnotes_are_passed_through() {
    passes_through(FOOTNOTE);
}

#[test]
fn tables_are_passed_through() {
    let table = "<Table Self=\"t\" BodyRowCount=\"1\" ColumnCount=\"1\"><Row Self=\"r\" Name=\"0\" /><Column Self=\"c\" Name=\"0\" /><Cell Self=\"x\" Name=\"0:0\"><ParagraphStyleRange><CharacterStyleRange><Content>cell</Content></CharacterStyleRange></ParagraphStyleRange></Cell></Table>";
    let xml = around("one two", table, "six ten");
    // Import gives the table's anchor a paragraph of its own.
    assert_eq!(import(&xml).text, format!("one two\n{}\nsix ten", designcraft_doc::TABLE_ANCHOR));
    for (e, like) in [(edit(0, 3, "1"), 0), (edit(7, 7, "!"), 6), (edit(10, 10, "!"), 10), (edit(10, 13, "6"), 10)] {
        let out = check(&xml, &e, like, &[0, 1, 2]);
        assert!(String::from_utf8(out).unwrap().contains(table), "{e:?}");
    }
    // Neither the anchor, nor a paragraph end import adds, nor all the text on one side of them.
    for e in [edit(7, 8, ""), edit(8, 9, ""), edit(9, 10, ""), edit(8, 8, "x"), edit(9, 9, "x"), edit(0, 7, ""), edit(10, 17, ""), edit(6, 11, "")] {
        assert!(matches!(patch_story(&xml, std::slice::from_ref(&e)), Err(Refusal::Edit(_) | Refusal::Verify(_))), "{e:?}");
    }
    // A paragraph end after a table is written, not added.
    let xml =
        part(&format!("<ParagraphStyleRange><CharacterStyleRange>{table}<Br /><Content>next</Content></CharacterStyleRange></ParagraphStyleRange>"));
    check(&xml, &edit(2, 6, "after"), 2, &[0, 1]);
}

#[test]
fn edits_that_would_change_more_than_text_are_refused() {
    let xml = sample();
    let len = import(&xml).text.chars().count();
    let (from, to) = (3, 2);
    let backwards = edit(from, to, "x");
    for edits in [
        vec![edit(len, len + 1, "x")],
        vec![backwards],
        vec![edit(0, 2, "x"), edit(1, 3, "y")],
        vec![edit(0, 2, "x"), edit(2, 3, "y")],
        vec![edit(0, 0, "a\rb")],
        vec![edit(0, 0, "\u{1}")],
        vec![edit(0, 0, "\u{FEFF}")],
        vec![edit(0, 0, &designcraft_doc::TABLE_ANCHOR.to_string())],
    ] {
        assert!(matches!(patch_story(&xml, &edits), Err(Refusal::Edit(_))), "{edits:?}");
    }
    // New paragraphs in the second range would take its format although they replace the first's.
    let from = find(&xml, " big");
    assert!(matches!(patch_story(&xml, &[edit(from, from + 7, "p\nq")]), Err(Refusal::Verify(_))));
}

#[test]
fn a_page_break_is_removed_whole_or_not_at_all() {
    let xml = part(
        "<ParagraphStyleRange><CharacterStyleRange ParagraphBreakType=\"NextPage\"><Content>a</Content><Br /></CharacterStyleRange></ParagraphStyleRange><ParagraphStyleRange><CharacterStyleRange><Content>b</Content></CharacterStyleRange></ParagraphStyleRange>",
    );
    assert_eq!(import(&xml).text.chars().count(), 4);
    for e in [edit(1, 2, ""), edit(2, 3, ""), edit(2, 2, "x"), edit(0, 0, "x\ny")] {
        assert!(matches!(patch_story(&xml, std::slice::from_ref(&e)), Err(Refusal::Edit(_))), "{e:?}");
    }
    check(&xml, &edit(1, 3, " "), 1, &[0]);
}

#[test]
fn hostile_input_among_passed_through_elements_is_refused_or_patched_consistently() {
    let inner = "<ParagraphStyleRange><CharacterStyleRange><Content>in</Content><Br /></CharacterStyleRange></ParagraphStyleRange>";
    let xml = part(&format!(
        "<Change ChangeType=\"InsertedText\">{inner}</Change><ParagraphStyleRange><CharacterStyleRange><Content>ab</Content><HyperlinkTextDestination Self=\"d\"/><TextVariableInstance ResultText=\"v\" AssociatedTextVariable=\"u\"/><HyperlinkTextSource><Content>s</Content></HyperlinkTextSource><Footnote>{inner}</Footnote><Note>{inner}</Note><Rectangle><Properties/></Rectangle><Table><Row Name=\"0\"/><Column Name=\"0\"/><Cell Name=\"0:0\">{inner}</Cell></Table><Content>cd</Content></CharacterStyleRange></ParagraphStyleRange>"
    ));
    let edits = [edit(3, 4, "x"), edit(14, 14, "y\nz")];
    assert!(patch_story(&xml, &edits).is_ok());
    let try_one = |bytes: &[u8]| {
        if let Ok(out) = patch_story(bytes, &edits) {
            assert_eq!(import(&out).text.chars().count(), import(bytes).text.chars().count() + 3);
        }
    };
    for cut in 0..xml.len() {
        try_one(&xml[..cut]);
        for byte in *b"<>/\" 1" {
            let mut bad = xml.clone();
            bad[cut] = byte;
            try_one(&bad);
        }
    }
}

const IN_FOOTNOTE: (&str, &str) = ("<Footnote><ParagraphStyleRange><CharacterStyleRange>", "</CharacterStyleRange></ParagraphStyleRange></Footnote>");
const IN_TABLE: (&str, &str) =
    ("<Table><Cell Name=\"0:0\"><ParagraphStyleRange><CharacterStyleRange>", "</CharacterStyleRange></ParagraphStyleRange></Cell></Table>");

/// A character range that holds each of `layers` (an element's start and end, and how often it is
/// repeated), one inside the other.
fn nested(layers: &[((&str, &str), usize)]) -> Vec<u8> {
    let mut inside = String::new();
    for ((open, close), times) in layers.iter().rev() {
        inside = format!("{}{inside}{}", open.repeat(*times), close.repeat(*times));
    }
    part(&format!("<ParagraphStyleRange><CharacterStyleRange><Content>a</Content>{inside}</CharacterStyleRange></ParagraphStyleRange>"))
}

#[test]
fn deeply_nested_elements_are_refused_before_import_walks_them() {
    let group = ("<Group>", "</Group>");
    let change = ("<Change>", "</Change>");
    // As deep as is read, in a test thread's stack.
    for xml in [nested(&[(IN_FOOTNOTE, 4), (group, 20)]), nested(&[(IN_TABLE, 4), (change, 16)]), nested(&[(change, 35)]), nested(&[(group, 35)])] {
        patch_story(&xml, &[edit(0, 1, "b")]).unwrap();
    }
    for xml in [nested(&[(IN_FOOTNOTE, 5)]), nested(&[(IN_TABLE, 5)]), nested(&[(change, 60)]), nested(&[(group, 60)])] {
        assert!(matches!(patch_story(&xml, &[]), Err(Refusal::TooLarge(_))));
    }
}

#[test]
fn hostile_input_is_refused_or_patched_consistently() {
    let xml = sample();
    let edits = [edit(0, 1, "x\ny"), edit(8, 14, "")];
    let try_one = |bytes: &[u8]| {
        if let Ok(out) = patch_story(bytes, &edits) {
            assert_eq!(import(&out).text.chars().count() + 4, import(bytes).text.chars().count());
        }
    };
    for cut in 0..xml.len() {
        try_one(&xml[..cut]);
        for byte in [b'<', b'>', b'&', b'/', b'\r', 0xff, b' '] {
            let mut bad = xml.clone();
            bad[cut] = byte;
            try_one(&bad);
        }
    }
    let mut bom = vec![0xef, 0xbb, 0xbf];
    bom.extend_from_slice(&xml);
    let out = patch_story(&bom, &[edit(0, 1, "t")]).unwrap();
    assert!(out.starts_with(&bom[..3]));
    let deep =
        part(&format!("<ParagraphStyleRange><Properties>{}{}</Properties></ParagraphStyleRange>", "<a>".repeat(100_000), "</a>".repeat(100_000)));
    assert!(patch_story(&deep, &[]).is_err());
    assert!(patch_story(b"", &[]).is_err());
}

/// Characters that stand for something in the document model are never written as text.
#[test]
fn markers_are_never_written_as_text() {
    let xml = sample();
    let ace = [PAGE_NUMBER, designcraft_doc::SECTION_MARKER, designcraft_doc::INDENT_HERE, designcraft_doc::RIGHT_INDENT_TAB];
    let markers = ('\u{E000}'..='\u{E012}').chain((0..designcraft_doc::vars::VAR_MAX).filter_map(designcraft_doc::vars::var_char));
    for marker in markers.filter(|c| !ace.contains(c)) {
        let e = edit(1, 1, &format!("a{marker}b"));
        assert!(matches!(patch_story(&xml, std::slice::from_ref(&e)), Err(Refusal::Edit(_))), "U+{:04X}", u32::from(marker));
    }
}
