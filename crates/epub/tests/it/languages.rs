use std::io::{Cursor, Read};

use designcraft_doc::build::NewDocument;
use designcraft_doc::geom::Rect;
use designcraft_doc::story::TABLE_ANCHOR;
use designcraft_doc::vars::{TextVariable, VarKind, var_char};
use designcraft_doc::{
    Article, ChangeMark, CrossRef, Document, ExportTag, ItemId, OBJECT_MARK, ParaFormat, ParagraphStyle, SpreadRef, Story, StoryId, Table,
};
use designcraft_epub::{EpubOptions, FixedPage, FixedText, export_epub, export_fixed_epub};

#[test]
fn text_languages_set_the_root_and_mark_what_differs() {
    let mut doc = Document::new(&NewDocument::default());
    let layer = doc.default_layer();
    let german = "Ein langer deutscher Absatz, der den Text beherrscht. English words";
    let (_, a) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 300.0, 100.0), layer, german, ParaFormat::default()).unwrap();
    let (_, b) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 120.0, 300.0, 200.0), layer, "Court texte", ParaFormat::default()).unwrap();
    let english = german.find("English").unwrap();
    // German through the paragraph style, English and French as local language on top.
    doc.styles_mut().paragraph.iter_mut().for_each(|p| p.chars.language = Some("German: 2006 Reform".into()));
    doc.story_mut(a).unwrap().format_chars(english..german.len(), |f| f.over.language = Some("English: USA".into()));
    doc.story_mut(b).unwrap().format_chars(0..11, |f| f.over.language = Some("French".into()));

    let mut zip = zip::ZipArchive::new(Cursor::new(export_epub(&doc, &EpubOptions::default()).unwrap())).unwrap();
    let mut read = |path: &str| {
        let mut text = String::new();
        zip.by_name(path).unwrap().read_to_string(&mut text).unwrap();
        text
    };
    let content = read("OEBPS/content.xhtml");
    let root = content.split("<body").next().unwrap();
    assert!(root.contains("xml:lang=\"de"), "{root}");
    assert!(read("OEBPS/content.opf").contains(">de"));
    let body = content.split("<body").nth(1).unwrap();
    for (tag, word) in [("en", "English words"), ("fr", "Court texte")] {
        let before = &body[..body.find(word).unwrap()];
        let open = &before[before.rfind('<').unwrap()..];
        assert!(open.contains(&format!(" lang=\"{tag}")) && open.contains(&format!("xml:lang=\"{tag}")), "{open}");
    }
    assert!(!body.contains("lang=\"de"), "text in the root language needs no mark: {body}");
}

const ENGLISH: &str = "A short English introduction.";
const GERMAN: &str = "Ein viel längerer deutscher Text, der die englische Einleitung deutlich übertrifft.";

fn add(doc: &mut Document, y: f64, text: &str, language: &str) -> (ItemId, StoryId) {
    let layer = doc.default_layer();
    let (item, story) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, y, 300.0, y + 60.0), layer, text, ParaFormat::default()).unwrap();
    doc.story_mut(story).unwrap().format_chars(0..text.len(), |f| f.over.language = Some(language.into()));
    (item, story)
}

// These fixtures have one frame per story, with all its text fitting on the first page.
fn fixed_page(doc: &Document) -> FixedPage {
    let mut text = FixedText::default();
    for story in doc.stories.values() {
        if doc.printed_page_of_item(story.frames[0]) == Some(0) {
            text.push_lines(doc, story, std::iter::once(0..story.len()));
        }
    }
    FixedPage { png: Vec::new(), width: 612.0, height: 792.0, text }
}

fn entry(epub: Vec<u8>, path: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(epub)).unwrap();
    let mut text = String::new();
    zip.by_name(path).unwrap().read_to_string(&mut text).unwrap();
    text
}

fn package(epub: Vec<u8>) -> String {
    entry(epub, "OEBPS/content.opf")
}

/// The language `words` are read in: that of the nearest element around them that states one.
fn inherited(xhtml: &str, words: &str) -> String {
    let mut open = Vec::new();
    for tag in xhtml[..xhtml.find(words).unwrap()].split('<').skip(1) {
        let tag = tag.split('>').next().unwrap();
        if tag.starts_with('/') {
            open.pop();
        } else if !tag.starts_with(['!', '?']) && !tag.ends_with('/') {
            open.push(tag.split_once(" xml:lang=\"").and_then(|(_, rest)| rest.split('"').next()));
        }
    }
    open.into_iter().rev().flatten().next().unwrap().to_owned()
}

#[test]
fn a_book_language_override_leaves_the_text_read_in_its_own_language() {
    let mut doc = Document::new(&NewDocument::default());
    add(&mut doc, 36.0, ENGLISH, "English: USA");
    add(&mut doc, 120.0, GERMAN, "German: 2006 Reform");
    let opts = EpubOptions { language: "fr".into(), cover: Some(vec![0x89, b'P', b'N', b'G']), ..Default::default() };
    let page = fixed_page(&doc);

    let reflowable = export_epub(&doc, &opts).unwrap();
    let fixed = export_fixed_epub(&doc, &[page], &opts).unwrap();
    let fixed_copy = fixed.clone();
    for (epub, path) in [(reflowable, "OEBPS/content.xhtml"), (fixed, "OEBPS/page1.xhtml")] {
        let opf = package(epub.clone());
        assert!(opf.contains(">fr<"), "{opf}");
        let content = entry(epub, path);
        assert!(inherited(&content, GERMAN).starts_with("de"), "{content}");
    }
    let epub = export_epub(&doc, &opts).unwrap();
    let content = entry(epub.clone(), "OEBPS/content.xhtml");
    assert!(inherited(&content, ENGLISH).starts_with("en"), "{content}");

    let cover = entry(epub.clone(), "OEBPS/cover.xhtml");
    assert!(inherited(&cover, "<img").starts_with("de"), "{cover}");
    // The entries are in their text's language, the default heading in the one it was picked for.
    // (The long German label is cut short, so only its start is looked up.)
    let nav = entry(epub.clone(), "OEBPS/nav.xhtml");
    for (words, tag) in [(ENGLISH, "en"), ("Ein viel", "de"), ("Table des", "fr")] {
        assert!(inherited(&nav, words).starts_with(tag), "{words}: {nav}");
    }
    assert!(epub[30..].starts_with(b"mimetypeapplication/epub+zip"), "the first entry stays as EPUB wants it");
    let nav = entry(fixed_copy, "OEBPS/nav.xhtml");
    assert!(inherited(&nav, "Pages").starts_with("en"), "{nav}");

    // A typed heading counts as the content's, even when it reads like the default.
    let typed = EpubOptions { toc_title: Some("Table des matières".into()), ..opts.clone() };
    let nav = entry(export_epub(&doc, &typed).unwrap(), "OEBPS/nav.xhtml");
    assert!(inherited(&nav, "Table des").starts_with("de"), "{nav}");

    // There is no contents title in Swahili, so the English one is written.
    let opts = EpubOptions { language: "sw".into(), ..opts };
    let nav = entry(export_epub(&doc, &opts).unwrap(), "OEBPS/nav.xhtml");
    assert!(inherited(&nav, "Contents").starts_with("en"), "{nav}");
}

#[test]
fn each_heading_of_a_story_gets_its_own_language_in_the_contents() {
    let mut doc = Document::new(&NewDocument::default());
    doc.styles_mut().paragraph.push(ParagraphStyle {
        name: "Chapter".into(),
        based_on: None,
        next_style: None,
        para: Default::default(),
        chars: Default::default(),
        shortcut: String::new(),
    });
    doc.styles_mut().export_tags.insert("p:Chapter".into(), ExportTag { tag: "h1".into(), ..Default::default() });
    let headings = [("Erstes Kapitel", "German: 2006 Reform"), ("Second chapter", "English: USA"), ("Troisième", "French")];
    let text = headings.map(|(words, _)| words).join("\n");
    let (_, id) = add(&mut doc, 36.0, &text, "German: 2006 Reform");
    let story = doc.story_mut(id).unwrap();
    story.paras.iter_mut().for_each(|p| p.style = "Chapter".into());
    for (words, language) in headings {
        let at = text.find(words).unwrap();
        story.format_chars(at..at + words.len(), |f| f.over.language = Some(language.into()));
    }
    let nav = entry(export_epub(&doc, &EpubOptions::default()).unwrap(), "OEBPS/nav.xhtml");
    for ((words, _), tag) in headings.into_iter().zip(["de", "en", "fr"]) {
        assert!(inherited(&nav, words).starts_with(tag), "{words}: {nav}");
    }
}

#[test]
fn object_marks_do_not_count_as_text_in_any_language() {
    let mut doc = Document::new(&NewDocument::default());
    let text = format!("Title{}", OBJECT_MARK.to_string().repeat(200));
    let (_, id) = add(&mut doc, 36.0, &text, "German: 2006 Reform");
    doc.story_mut(id).unwrap().format_chars(0..5, |f| f.over.language = Some("English: USA".into()));
    let opf = package(export_epub(&doc, &EpubOptions::default()).unwrap());
    assert!(opf.contains(">en"), "{opf}");
    // With the book mostly German, the entry is still read as English.
    add(&mut doc, 120.0, GERMAN, "German: 2006 Reform");
    let nav = entry(export_epub(&doc, &EpubOptions::default()).unwrap(), "OEBPS/nav.xhtml");
    assert!(inherited(&nav, "Title").starts_with("en"), "{nav}");
}

#[test]
fn a_cross_reference_in_a_heading_counts_in_its_own_language() {
    let mut doc = Document::new(&NewDocument::default());
    let (_, id) = add(&mut doc, 36.0, "Title", "English: USA");
    let story = doc.story_mut(id).unwrap();
    story.insert_xref(5, CrossRef { target: 0, format: String::new(), text: Some("Ein deutscher Verweis".into()), page: None });
    story.format_chars(5..story.len(), |f| f.over.language = Some("German: 2006 Reform".into()));
    // With the book mostly German, the entry shows more German than English words.
    add(&mut doc, 120.0, GERMAN, "German: 2006 Reform");
    let nav = entry(export_epub(&doc, &EpubOptions::default()).unwrap(), "OEBPS/nav.xhtml");
    assert!(nav.contains("Ein deutscher Verweis"), "{nav}");
    assert!(inherited(&nav, "Title").starts_with("de"), "{nav}");
}

#[test]
fn a_paragraph_holding_only_a_table_does_not_count() {
    let mut doc = Document::new(&NewDocument::default());
    let (_, id) = add(&mut doc, 36.0, "", "German: 2006 Reform");
    let mut table = Table::new(1, 1, 1, 0, 0, 200.0);
    table.cells[0].text = Story::with_text(StoryId(0), "English", ParaFormat::default());
    table.cells[0].text.format_chars(0..7, |f| f.over.language = Some("English: USA".into()));
    let story = doc.story_mut(id).unwrap();
    story.insert_table(0, table);
    // More spaces beside the anchor than there are letters in the cell.
    story.insert(TABLE_ANCHOR.len_utf8(), "        ");
    story.format_chars(0..story.len(), |f| f.over.language = Some("German: 2006 Reform".into()));
    let opf = package(export_epub(&doc, &EpubOptions::default()).unwrap());
    assert!(opf.contains(">en"), "{opf}");
}

#[test]
fn table_and_note_text_count_towards_the_book_language() {
    for note in [false, true] {
        let mut doc = Document::new(&NewDocument::default());
        let (_, id) = add(&mut doc, 36.0, ENGLISH, "English: USA");
        doc.styles_mut().paragraph.iter_mut().for_each(|p| p.chars.language = Some("German: 2006 Reform".into()));
        let story = doc.story_mut(id).unwrap();
        if note {
            story.insert_endnote(ENGLISH.len(), GERMAN, ParaFormat::default()).unwrap();
        } else {
            let mut table = Table::new(1, 1, 1, 0, 0, 200.0);
            table.cells[0].text = Story::with_text(StoryId(0), GERMAN, ParaFormat::default());
            story.insert_table(ENGLISH.len(), table);
        }
        let opf = package(export_epub(&doc, &EpubOptions::default()).unwrap());
        assert!(opf.contains(">de"), "note={note}: {opf}");
    }
}

#[test]
fn deleted_text_does_not_count_towards_the_book_language() {
    let mut doc = Document::new(&NewDocument::default());
    add(&mut doc, 36.0, ENGLISH, "English: USA");
    let (_, id) = add(&mut doc, 120.0, GERMAN, "German: 2006 Reform");
    doc.story_mut(id).unwrap().format_chars(0..GERMAN.len(), |f| f.over.change = Some(ChangeMark::Deleted));
    let opf = package(export_epub(&doc, &EpubOptions::default()).unwrap());
    assert!(opf.contains(">en"), "{opf}");
}

#[test]
fn fixed_layout_takes_the_language_from_the_printed_pages_not_the_articles() {
    let mut doc = Document::new(&NewDocument::default());
    let (caption, _) = add(&mut doc, 36.0, "Court texte", "French");
    add(&mut doc, 120.0, ENGLISH, "English: USA");
    let (unprinted, _) = add(&mut doc, 200.0, GERMAN, "German: 2006 Reform");
    doc.item_mut(unprinted).unwrap().nonprinting = true;
    doc.articles.push(Article { name: "A".into(), items: vec![caption], export: true });
    let page = fixed_page(&doc);
    let opf = package(export_fixed_epub(&doc, &[page], &EpubOptions::default()).unwrap());
    assert!(opf.contains(">en"), "{opf}");
}

#[test]
fn a_variable_counts_as_the_text_it_exports() {
    let mut doc = Document::new(&NewDocument::default());
    add(&mut doc, 36.0, ENGLISH, "English: USA");
    doc.text_variables.push(TextVariable {
        name: "v".into(),
        kind: VarKind::Custom { text: GERMAN.into() },
        before: String::new(),
        after: String::new(),
    });
    let marker = var_char(doc.variable("v").unwrap()).unwrap().to_string();
    add(&mut doc, 120.0, &marker, "German: 2006 Reform");
    let opf = package(export_epub(&doc, &EpubOptions::default()).unwrap());
    assert!(opf.contains(">de"), "{opf}");
}

#[test]
fn the_generated_endnote_story_is_not_counted_twice() {
    let mut doc = Document::new(&NewDocument::default());
    let (_, id) = add(&mut doc, 36.0, ENGLISH, "English: USA");
    let note = "Eine deutsche Notiz.";
    doc.story_mut(id).unwrap().insert_endnote(ENGLISH.len(), note, ParaFormat::default()).unwrap();
    doc.styles_mut().paragraph.iter_mut().for_each(|p| p.chars.language = Some("German: 2006 Reform".into()));
    let (_, generated) = add(&mut doc, 120.0, note, "German: 2006 Reform");
    doc.endnote_story = Some(generated);
    let opf = package(export_epub(&doc, &EpubOptions::default()).unwrap());
    assert!(opf.contains(">en"), "{opf}");
}

#[test]
fn fixed_layout_does_not_count_the_generated_endnote_story_twice() {
    let mut doc = Document::new(&NewDocument::default());
    let (_, id) = add(&mut doc, 36.0, ENGLISH, "English: USA");
    let note = "Eine deutsche Notiz.";
    doc.story_mut(id).unwrap().insert_endnote(ENGLISH.len(), note, ParaFormat::default()).unwrap();
    doc.styles_mut().paragraph.iter_mut().for_each(|p| p.chars.language = Some("German: 2006 Reform".into()));
    let (_, generated) = add(&mut doc, 120.0, note, "German: 2006 Reform");
    doc.endnote_story = Some(generated);
    let page = fixed_page(&doc);
    let opf = package(export_fixed_epub(&doc, &[page], &EpubOptions::default()).unwrap());
    assert!(opf.contains(">en"), "{opf}");
}

#[test]
fn variable_values_in_text_without_a_language_use_up_the_export_budget() {
    let mut doc = Document::new(&NewDocument::default());
    for (name, text) in [("big", "x".repeat(40 << 20)), ("de", GERMAN.repeat((25 << 20) / GERMAN.len()))] {
        doc.text_variables.push(TextVariable { name: name.into(), kind: VarKind::Custom { text }, before: String::new(), after: String::new() });
    }
    let marker = |doc: &Document, name: &str| var_char(doc.variable(name).unwrap()).unwrap().to_string();
    let (big, de) = (marker(&doc, "big"), marker(&doc, "de"));
    add(&mut doc, 36.0, &big, "[No Language]");
    add(&mut doc, 120.0, &de, "German: 2006 Reform");
    // The writer runs out of budget at the second value and leaves it out, so nothing is German.
    let opf = package(export_epub(&doc, &EpubOptions::default()).unwrap());
    assert!(opf.contains(">en"), "{opf}");
}

#[test]
fn a_note_uses_up_the_export_budget_where_it_is_referred_to() {
    let mut doc = Document::new(&NewDocument::default());
    for (name, text) in [("big", "x".repeat(40 << 20)), ("de", GERMAN.repeat((25 << 20) / GERMAN.len()))] {
        doc.text_variables.push(TextVariable { name: name.into(), kind: VarKind::Custom { text }, before: String::new(), after: String::new() });
    }
    let marker = |doc: &Document, name: &str| var_char(doc.variable(name).unwrap()).unwrap().to_string();
    let (big, de) = (marker(&doc, "big"), marker(&doc, "de"));
    add(&mut doc, 36.0, ENGLISH, "English: USA");
    let (_, id) = add(&mut doc, 120.0, &de, "German: 2006 Reform");
    let story = doc.story_mut(id).unwrap();
    story.insert_endnote(0, &big, ParaFormat::default()).unwrap();
    std::sync::Arc::make_mut(&mut story.endnotes[0]).text.format_chars(0..big.len(), |f| f.over.language = Some("[No Language]".into()));
    // The note's value is written first, so the German one after it no longer fits.
    let opf = package(export_epub(&doc, &EpubOptions::default()).unwrap());
    assert!(opf.contains(">en"), "{opf}");
}

#[test]
fn omitted_cells_do_not_set_the_book_language() {
    for malformed in [false, true] {
        let mut doc = Document::new(&NewDocument::default());
        add(&mut doc, 36.0, "English", "English: USA");
        let (_, id) = add(&mut doc, 120.0, "", "English: USA");
        let mut table = Table::new(1, 1, 2, 0, 0, 200.0);
        let mut hidden = Story::with_text(StoryId(0), GERMAN, ParaFormat::default());
        hidden.format_chars(0..GERMAN.len(), |f| f.over.language = Some("German: 2006 Reform".into()));
        table.cells[1].text = hidden;
        if malformed {
            table.cells.remove(0);
        } else {
            table.cells[0].col_span = 2;
        }
        doc.story_mut(id).unwrap().insert_table(0, table);
        let epub = export_epub(&doc, &EpubOptions::default()).unwrap();
        assert!(!entry(epub.clone(), "OEBPS/content.xhtml").contains(GERMAN));
        assert!(package(epub).contains(">en"), "malformed={malformed}");
    }
}

#[test]
fn shown_reference_sets_the_book_language() {
    let mut doc = Document::new(&NewDocument::default());
    let (_, id) = add(&mut doc, 36.0, "Title", "English: USA");
    let story = doc.story_mut(id).unwrap();
    story.insert_xref(5, CrossRef { target: 0, format: String::new(), text: Some(GERMAN.into()), page: None });
    story.format_chars(5..story.len(), |f| f.over.language = Some("German: 2006 Reform".into()));
    let epub = export_epub(&doc, &EpubOptions::default()).unwrap();
    assert!(entry(epub.clone(), "OEBPS/content.xhtml").contains(GERMAN));
    assert!(package(epub).contains(">de"));
}

#[test]
fn labels_and_references_spend_the_variable_budget() {
    for numbered in [true, false] {
        let mut doc = Document::new(&NewDocument::default());
        let (_, id) = add(&mut doc, 36.0, "Title", "English: USA");
        let story = doc.story_mut(id).unwrap();
        if numbered {
            story.paras[0].para.list_type = Some(designcraft_doc::ListType::Numbers);
        } else {
            story.insert_xref(5, CrossRef { target: 0, format: String::new(), text: Some("See also".into()), page: None });
        }
        // Even one byte spent before this value makes it too large to emit.
        let text = "x".repeat(designcraft_doc::generated::MAX_GENERATED_BYTES);
        doc.text_variables.push(TextVariable { name: "big".into(), kind: VarKind::Custom { text }, before: String::new(), after: String::new() });
        let marker = var_char(doc.variable("big").unwrap()).unwrap().to_string();
        add(&mut doc, 120.0, &marker, "German: 2006 Reform");
        let epub = export_epub(&doc, &EpubOptions::default()).unwrap();
        let body = entry(epub.clone(), "OEBPS/content.xhtml");
        assert!(body.contains(if numbered { "<ol" } else { "See also" }) && !body.contains("xxxx"));
        assert!(package(epub).contains(">en"), "numbered={numbered}");
    }
}

#[test]
fn cell_list_labels_continue_the_host_list_in_the_variable_budget() {
    let mut doc = Document::new(&NewDocument::default());
    let host = "a\n".repeat(9);
    let (_, id) = add(&mut doc, 36.0, &host, "English: USA");
    let step = |p: &mut ParaFormat| {
        p.para.list_type = Some(designcraft_doc::ListType::Numbers);
        p.para.list_name = Some("Steps".into());
    };
    let mut table = Table::new(1, 1, 1, 0, 0, 200.0);
    table.cells[0].text = Story::with_text(StoryId(0), "b", ParaFormat::default());
    step(&mut table.cells[0].text.paras[0]);
    let story = doc.story_mut(id).unwrap();
    story.insert_table(host.len(), table);
    story.paras.iter_mut().take(9).for_each(step);
    // The labels "1." to "9." and then "10." (each with a tab) take 31 bytes: one too many for the
    // value. A cell numbered from "1." again would take 30 and leave room for it.
    let text = "x".repeat(designcraft_doc::generated::MAX_GENERATED_BYTES - 30);
    doc.text_variables.push(TextVariable { name: "big".into(), kind: VarKind::Custom { text }, before: String::new(), after: String::new() });
    let marker = var_char(doc.variable("big").unwrap()).unwrap().to_string();
    add(&mut doc, 120.0, &marker, "German: 2006 Reform");
    let epub = export_epub(&doc, &EpubOptions::default()).unwrap();
    let body = entry(epub.clone(), "OEBPS/content.xhtml");
    assert!(body.contains("value=\"10\"") || body.contains("start=\"10\""), "the cell continues the list: {}", &body[..body.len().min(2000)]);
    assert!(!body.contains("xxxx"), "the writer left the value out");
    assert!(package(epub).contains(">en"));
}

#[test]
fn underscore_locale_marks_the_translated_heading() {
    let mut doc = Document::new(&NewDocument::default());
    add(&mut doc, 36.0, "English", "English: USA");
    let opts = EpubOptions { language: "de_DE".into(), ..Default::default() };
    let nav = entry(export_epub(&doc, &opts).unwrap(), "OEBPS/nav.xhtml");
    assert_eq!(inherited(&nav, designcraft_epub::contents_title("de-DE")), "de-DE", "{nav}");
}

#[test]
fn fixed_pages_inherit_regional_english() {
    let mut doc = Document::new(&NewDocument::default());
    add(&mut doc, 36.0, "English", "English: USA");
    let page = fixed_page(&doc);
    let nav = entry(export_fixed_epub(&doc, &[page], &EpubOptions::default()).unwrap(), "OEBPS/nav.xhtml");
    assert!(nav.contains("<h1>Pages</h1>") && nav.contains("xml:lang=\"en-US\""), "{nav}");
}

#[test]
fn fixed_pages_without_a_language_use_the_package_language() {
    let mut doc = Document::new(&NewDocument::default());
    add(&mut doc, 36.0, GERMAN, "German");
    let tagged = fixed_page(&doc);
    let mut untagged_doc = Document::new(&NewDocument::default());
    add(&mut untagged_doc, 36.0, ENGLISH, "[No Language]");
    let untagged = fixed_page(&untagged_doc);
    let empty = FixedPage { text: FixedText::default(), ..tagged.clone() };
    let pages = [empty, tagged, untagged];
    for (language, fallback) in [("it", "it"), ("   ", "de")] {
        let opts = EpubOptions { language: language.into(), ..Default::default() };
        let epub = export_fixed_epub(&doc, &pages, &opts).unwrap();
        assert!(package(epub.clone()).contains(&format!(">{fallback}</dc:language>")));
        for (page, tag) in [(1, fallback), (2, "de"), (3, fallback)] {
            let xhtml = entry(epub.clone(), &format!("OEBPS/page{page}.xhtml"));
            assert!(xhtml.contains(&format!("xml:lang=\"{tag}\" lang=\"{tag}\"")), "page {page}: {xhtml}");
        }
    }
}

const LABEL: &str = "Ausführliches deutsches Kapitel";

/// A story reading "Intro" in English, in a German paragraph numbered with a long German label.
fn add_labelled(doc: &mut Document, y: f64) -> StoryId {
    doc.styles_mut().paragraph.iter_mut().for_each(|p| p.chars.language = Some("German: 2006 Reform".into()));
    let (_, id) = add(doc, y, "Intro", "English: USA");
    let para = &mut doc.story_mut(id).unwrap().paras[0].para;
    para.list_type = Some(designcraft_doc::ListType::Numbers);
    para.number_expression = Some(format!("{LABEL} ^#."));
    id
}

#[test]
fn a_list_label_written_as_text_counts_in_the_paragraph_language() {
    let mut doc = Document::new(&NewDocument::default());
    add_labelled(&mut doc, 36.0);
    let epub = export_epub(&doc, &EpubOptions::default()).unwrap();
    let body = entry(epub.clone(), "OEBPS/content.xhtml");
    assert!(body.contains(LABEL), "{body}");
    assert!(package(epub).contains(">de"));
}

#[test]
fn only_a_label_the_browser_does_not_draw_counts() {
    for (tag, language) in [(None, ">en"), (Some("p"), ">de")] {
        let mut doc = Document::new(&NewDocument::default());
        doc.styles_mut().paragraph.iter_mut().for_each(|p| p.chars.language = Some("German: 2006 Reform".into()));
        // The default label "1." and its tab are longer than the text.
        let (_, id) = add(&mut doc, 36.0, "a", "English: USA");
        let para = &mut doc.story_mut(id).unwrap().paras[0];
        para.para.list_type = Some(designcraft_doc::ListType::Numbers);
        let style = para.style.clone();
        if let Some(tag) = tag {
            doc.styles_mut().export_tags.insert(format!("p:{style}"), ExportTag { tag: tag.into(), ..Default::default() });
        }
        let opf = package(export_epub(&doc, &EpubOptions::default()).unwrap());
        assert!(opf.contains(language), "tag={tag:?}: {opf}");
    }
}

#[test]
fn a_label_past_the_export_budget_does_not_count() {
    let mut doc = Document::new(&NewDocument::default());
    let text = "x".repeat(designcraft_doc::generated::MAX_GENERATED_BYTES);
    doc.text_variables.push(TextVariable { name: "big".into(), kind: VarKind::Custom { text }, before: String::new(), after: String::new() });
    let marker = var_char(doc.variable("big").unwrap()).unwrap().to_string();
    add(&mut doc, 36.0, &marker, "[No Language]");
    add_labelled(&mut doc, 120.0);
    let epub = export_epub(&doc, &EpubOptions::default()).unwrap();
    assert!(!entry(epub.clone(), "OEBPS/content.xhtml").contains(LABEL), "the writer left the label out");
    assert!(package(epub).contains(">en"));
}

/// Characters no export writes: a private-use marker, a control character and a noncharacter.
const LEFT_OUT: [char; 3] = ['\u{E150}', '\u{1}', '\u{FFFE}'];

#[test]
fn characters_left_out_of_a_variable_value_do_not_count() {
    for c in LEFT_OUT {
        let mut doc = Document::new(&NewDocument::default());
        add(&mut doc, 36.0, ENGLISH, "English: USA");
        let text = format!("Nein{}", c.to_string().repeat(100));
        doc.text_variables.push(TextVariable { name: "v".into(), kind: VarKind::Custom { text }, before: String::new(), after: String::new() });
        let marker = var_char(doc.variable("v").unwrap()).unwrap().to_string();
        add(&mut doc, 120.0, &marker, "German: 2006 Reform");
        let epub = export_epub(&doc, &EpubOptions::default()).unwrap();
        let body = entry(epub.clone(), "OEBPS/content.xhtml");
        assert!(body.contains("Nein") && !body.contains(c), "{c:?}: {body}");
        assert!(package(epub).contains(">en"), "{c:?}");
    }
}

#[test]
fn characters_left_out_of_a_shown_cross_reference_do_not_count() {
    for c in LEFT_OUT {
        let mut doc = Document::new(&NewDocument::default());
        add(&mut doc, 36.0, ENGLISH, "English: USA");
        let (_, id) = add(&mut doc, 120.0, "", "German: 2006 Reform");
        let text = format!("Nein{}", c.to_string().repeat(100));
        let story = doc.story_mut(id).unwrap();
        story.insert_xref(0, CrossRef { target: 0, format: String::new(), text: Some(text), page: None });
        story.format_chars(0..story.len(), |f| f.over.language = Some("German: 2006 Reform".into()));
        let epub = export_epub(&doc, &EpubOptions::default()).unwrap();
        let body = entry(epub.clone(), "OEBPS/content.xhtml");
        assert!(body.contains("Nein") && !body.contains(c), "{c:?}: {body}");
        assert!(package(epub).contains(">en"), "{c:?}");
    }
}

#[test]
fn a_contents_entry_counts_its_list_label() {
    let mut doc = Document::new(&NewDocument::default());
    // Enough English that the book stays English with the German label counted.
    add(&mut doc, 36.0, &ENGLISH.repeat(4), "English: USA");
    doc.styles_mut().paragraph.push(ParagraphStyle {
        name: "Chapter".into(),
        based_on: None,
        next_style: None,
        para: Default::default(),
        chars: Default::default(),
        shortcut: String::new(),
    });
    doc.styles_mut().export_tags.insert("p:Chapter".into(), ExportTag { tag: "h1".into(), ..Default::default() });
    let id = add_labelled(&mut doc, 120.0);
    doc.story_mut(id).unwrap().paras[0].style = "Chapter".into();
    let epub = export_epub(&doc, &EpubOptions::default()).unwrap();
    assert!(package(epub.clone()).contains(">en"));
    let nav = entry(epub, "OEBPS/nav.xhtml");
    assert!(inherited(&nav, "Ausführliches").starts_with("de"), "{nav}");
}

#[test]
fn characters_left_out_of_a_reference_do_not_set_a_contents_entry_language() {
    let mut doc = Document::new(&NewDocument::default());
    let (_, id) = add(&mut doc, 36.0, "Title", "English: USA");
    let story = doc.story_mut(id).unwrap();
    story.insert_xref(5, CrossRef { target: 0, format: String::new(), text: Some("\u{1}".repeat(100)), page: None });
    story.format_chars(5..story.len(), |f| f.over.language = Some("German: 2006 Reform".into()));
    let nav = entry(export_epub(&doc, &EpubOptions::default()).unwrap(), "OEBPS/nav.xhtml");
    assert!(inherited(&nav, "Title").starts_with("en"), "{nav}");
}
