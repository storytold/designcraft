//! Hyperlinks on text are `<a>` elements in HTML and reflowable EPUB (#5269).
use std::io::{Cursor, Read};
use std::sync::Arc;

use designcraft_doc::build::NewDocument;
use designcraft_doc::geom::{Rect, shapes};
use designcraft_doc::{
    AnchorPosition, AnchoredObject, Asset, AssetData, AssetId, ChangeMark, Content, Document, EpubSplit, Graphic, Hyperlink, HyperlinkDest,
    HyperlinkSource, Item, ItemId, ParaFormat, Shape, SpreadRef, StoryId, TextFrame,
};
use designcraft_epub::{EpubOptions, HtmlOptions, UnlinkedReason, export_epub, export_html, story_html, unlinked_hyperlinks};

fn text(doc: &mut Document, page: usize, y: f64, value: &str) -> StoryId {
    let (spread, _) = doc.page_loc(page).unwrap();
    doc.add_text_frame(SpreadRef::Doc(spread), Rect::new(36.0, y, 300.0, y + 40.0), doc.default_layer(), value, ParaFormat::default()).unwrap().1
}

fn pages(pages: usize) -> Document {
    Document::new(&NewDocument { pages, facing_pages: false, ..Default::default() })
}

/// Links bytes `range` of `story`.
fn link(doc: &mut Document, story: StoryId, range: std::ops::Range<usize>, name: &str, dest: HyperlinkDest) {
    let id = doc.alloc();
    let source = HyperlinkSource::Text { story, start: range.start, end: range.end };
    doc.hyperlinks.push(Hyperlink { id, name: name.into(), source, dest, visible: false });
}

fn url(s: &str) -> HyperlinkDest {
    HyperlinkDest::Url(s.into())
}

/// Every content file of `doc` as EPUB.
fn chapters(doc: &Document, split: EpubSplit) -> Vec<(String, String)> {
    let opts = EpubOptions { split: Some(split), ..Default::default() };
    let mut zip = zip::ZipArchive::new(Cursor::new(export_epub(doc, &opts).unwrap())).unwrap();
    let names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).filter(|n| n.contains("/content") && n.ends_with(".xhtml")).collect();
    names
        .into_iter()
        .map(|n| {
            let mut s = String::new();
            zip.by_name(&n).unwrap().read_to_string(&mut s).unwrap();
            (n.trim_start_matches("OEBPS/").to_string(), s)
        })
        .collect()
}

/// The (href, text) of each `<a>` in the body of `page`, whose elements must all be closed in
/// order, with no `<a>` in another and none without content.
fn links(page: &str) -> Vec<(String, String)> {
    let body = page.split_once("<body>").unwrap().1.split_once("</body>").unwrap().0;
    let (mut open, mut out) = (Vec::new(), Vec::<(String, String)>::new());
    for part in body.split('<').skip(1) {
        let (tag, text) = part.split_once('>').unwrap_or_else(|| panic!("unclosed tag {part}"));
        if let Some(name) = tag.strip_prefix('/') {
            assert_eq!(open.pop(), Some(name), "{page}");
            assert!(name != "a" || !out.last().unwrap().1.trim().is_empty(), "an empty link: {page}");
        } else if !tag.ends_with('/') {
            let name = tag.split(' ').next().unwrap();
            if name == "a" {
                assert!(!open.contains(&"a"), "a link in a link: {page}");
                out.push((tag.split_once("href=\"").unwrap().1.split('"').next().unwrap().to_string(), String::new()));
            }
            open.push(name);
        } else if open.contains(&"a") && tag.starts_with("img") {
            out.last_mut().unwrap().1.push_str("[img]");
        }
        if open.contains(&"a") {
            out.last_mut().unwrap().1.push_str(text);
        }
    }
    assert!(open.is_empty(), "{open:?} left open: {page}");
    out
}

/// The links of `doc`, the same in HTML and in a one-file EPUB; those of notes left out.
fn written(doc: &Document) -> Vec<(String, String)> {
    let html = links(&export_html(doc, &HtmlOptions::default()));
    let [(_, xhtml)] = &chapters(doc, EpubSplit::Off)[..] else { panic!("one content file") };
    assert_eq!(links(xhtml), html);
    html.into_iter().filter(|(href, _)| !href.starts_with("#fn") && !href.starts_with("#en")).collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

fn unlinked(doc: &Document) -> Vec<(String, UnlinkedReason)> {
    unlinked_hyperlinks(doc).into_iter().map(|u| (u.name, u.reason)).collect()
}

#[test]
fn addresses_link_exactly_their_text_across_runs_and_paragraphs() {
    let mut doc = pages(1);
    let sid = text(&mut doc, 0, 36.0, "See the site now\nor write to us\nor not");
    // The formatting changes inside the link.
    doc.story_mut(sid).unwrap().format_chars(6..10, |f| f.over.underline = Some(true));
    link(&mut doc, sid, 4..12, "site", url("https://example.com/?a=1&b=\"2\""));
    // From inside the second paragraph into the third.
    link(&mut doc, sid, 20..37, "mail", HyperlinkDest::Email("us@example.com".into()));
    let site = "https://example.com/?a=1&amp;b=&quot;2&quot;";
    assert_eq!(
        written(&doc),
        pairs(&[(site, "the site"), ("mailto:us@example.com", "write to us"), ("mailto:us@example.com", "or no")]),
        "one link in each paragraph"
    );
    assert!(export_html(&doc, &HtmlOptions::default()).contains("write to us</a></p>"), "a link ends with its paragraph");
    assert!(story_html(&doc, sid).contains("<a href=\"mailto:us@example.com\">"));
    assert!(unlinked(&doc).is_empty());
}

#[test]
fn only_web_and_mail_addresses_are_links() {
    let bad = [
        "javascript:alert(1)",
        "JavaScript:alert(1)",
        " javascript:alert(1)",
        "java\nscript:alert(1)",
        "\u{1}javascript:alert(1)",
        "java\u{E001}script:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "vbscript:x",
        "file:///etc/passwd",
        "//example.com/x",
        "\\\\host\\share",
        "#s0",
        "",
    ];
    let mut doc = pages(1);
    let sid = text(&mut doc, 0, 36.0, &"word ".repeat(bad.len() + 1));
    for (i, b) in bad.iter().enumerate() {
        link(&mut doc, sid, i * 5..i * 5 + 4, &format!("bad {i}"), url(b));
    }
    link(&mut doc, sid, bad.len() * 5..bad.len() * 5 + 4, "mail", HyperlinkDest::Email("a@example.com\n\"><script>".into()));
    assert_eq!(written(&doc), []);
    let html = export_html(&doc, &HtmlOptions::default());
    assert_eq!(html.matches("word").count(), bad.len() + 1, "the text stays: {html}");
    assert!(!html.contains("script"), "{html}");
    let names = unlinked(&doc);
    assert_eq!(names.len(), bad.len() + 1);
    assert!(names.iter().all(|(_, r)| *r == UnlinkedReason::Address), "{names:?}");
    // A refused link doesn't keep the text from a good one, and markup in an address is escaped.
    link(&mut doc, sid, 0..4, "good", url("HTTPS://example.com/\"><script>"));
    assert_eq!(written(&doc), pairs(&[("HTTPS://example.com/&quot;&gt;&lt;script&gt;", "word")]));
}

#[test]
fn notes_and_players_in_a_link_are_not_inside_its_element() {
    let mut doc = pages(1);
    let sid = text(&mut doc, 0, 36.0, "before after player end");
    let layer = doc.default_layer();
    let mut object = |mime: &str| {
        let aid = AssetId(doc.alloc());
        let asset = Asset { id: aid, name: mime.into(), mime: mime.into(), data: AssetData::embedded(vec![7]), ..Default::default() };
        doc.assets.insert(aid, Arc::new(asset));
        let mut item = Item::new(ItemId(doc.alloc()), layer, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)));
        item.content = Content::Graphic(Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: aid,
            size: (1.0, 1.0),
            xf: Default::default(),
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            clip: None,
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        });
        AnchoredObject::new(item, AnchorPosition::Inline { y_offset: 0.0 })
    };
    let (video, image) = (object("video/mp4"), object("image/png"));
    let st = doc.story_mut(sid).unwrap();
    st.insert_object(19, video);
    st.insert_object(12, image);
    st.insert_endnote(6, "end", ParaFormat::default());
    st.insert_note(6, "foot", ParaFormat::default());
    let len = st.len();
    link(&mut doc, sid, 0..len, "all", url("https://example.com"));
    let at = |t| ("https://example.com", t);
    assert_eq!(written(&doc), pairs(&[at("before"), at(" after[img] player"), at(" end")]));
    let html = export_html(&doc, &HtmlOptions::default());
    assert!(html.contains("href=\"#fn-1\"") && html.contains("href=\"#en-1\"") && html.contains("</a><video"), "{html}");
    assert!(unlinked(&doc).is_empty());
}

#[test]
fn text_that_does_not_show_leaves_the_link_on_the_text_that_does() {
    let mut doc = pages(1);
    let sid = text(&mut doc, 0, 36.0, "aa deleted bb and gone");
    let st = doc.story_mut(sid).unwrap();
    st.format_chars(3..11, |f| f.over.change = Some(ChangeMark::Deleted));
    st.format_chars(18..22, |f| f.over.change = Some(ChangeMark::Deleted));
    // A marker in front shifts the bytes, not the link.
    st.insert_anchor(0, "unused");
    let mark = st.len() - 22;
    link(&mut doc, sid, mark..mark + 13, "shown", url("https://example.com/a"));
    link(&mut doc, sid, mark + 18..mark + 22, "gone", url("https://example.com/b"));
    assert_eq!(written(&doc), pairs(&[("https://example.com/a", "aa bb")]));
    assert!(unlinked(&doc).is_empty(), "text that isn't exported has no link to miss");
}

#[test]
fn links_to_pages_and_anchors_lead_to_their_element_across_chapters() {
    let mut doc = pages(3);
    let from = text(&mut doc, 0, 36.0, "to page to anchor");
    let second = text(&mut doc, 1, 36.0, "Page two");
    text(&mut doc, 1, 200.0, "Lower on page two");
    let far = text(&mut doc, 2, 36.0, "Intro\nTarget here");
    doc.styles_mut().paragraph.push(designcraft_doc::ParagraphStyle {
        name: "Chapter".into(),
        based_on: None,
        next_style: None,
        para: Default::default(),
        chars: Default::default(),
        shortcut: String::new(),
    });
    for sid in [second, far] {
        doc.story_mut(sid).unwrap().paras.last_mut().unwrap().style = "Chapter".into();
    }
    let anchor = doc.story_mut(far).unwrap().insert_anchor(6, "Target");
    link(&mut doc, from, 0..7, "page", HyperlinkDest::Page(1));
    link(&mut doc, from, 8..17, "anchor", HyperlinkDest::Anchor(anchor));
    assert!(unlinked(&doc).is_empty());

    // What follows the element with the id each link names, in the file it names.
    let follows = |files: &[(String, String)], own: &str, href: &str| {
        let (file, id) = href.split_once('#').unwrap();
        let file = if file.is_empty() { own } else { file };
        let page = &files.iter().find(|(n, _)| n == file).unwrap_or_else(|| panic!("no file {file}")).1;
        let id = format!(" id=\"{id}\"");
        assert_eq!(page.matches(&id).count(), 1, "{id}: {page}");
        let text: String = page.split_once(&id).unwrap().1.split('<').filter_map(|p| p.split_once('>')).map(|(_, t)| t.trim()).collect();
        text
    };
    let html = export_html(&doc, &HtmlOptions::default());
    for (files, split) in [(vec![("page.html".to_string(), html)], false), (chapters(&doc, EpubSplit::Style("Chapter".into())), true)] {
        let (own, page) = &files[0];
        let found = links(page);
        let [(to_page, a), (to_anchor, b)] = &found[..] else { panic!("{found:?}") };
        assert_eq!((a.as_str(), b.as_str()), ("to page", "to anchor"));
        assert!(follows(&files, own, to_page).starts_with("Page two"), "the first story on the page");
        assert!(follows(&files, own, to_anchor).starts_with("Target here"), "the anchor's place, not its story");
        assert_eq!(!to_anchor.starts_with('#'), split, "{to_anchor}");
    }
}

#[test]
fn a_link_to_a_page_with_only_a_graphic_leads_to_it() {
    let mut doc = pages(2);
    let sid = text(&mut doc, 0, 36.0, "plate");
    let aid = AssetId(doc.alloc());
    let asset = Asset { id: aid, name: "p.png".into(), mime: "image/png".into(), data: AssetData::embedded(vec![7]), ..Default::default() };
    doc.assets.insert(aid, Arc::new(asset));
    let mut item = Item::new(ItemId(doc.alloc()), doc.default_layer(), Shape::Rectangle, shapes::rectangle(Rect::new(9.0, 9.0, 90.0, 90.0)));
    item.content = Content::Graphic(Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset: aid,
        size: (1.0, 1.0),
        xf: Default::default(),
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        clip: None,
        wrap: Default::default(),
        fill: Default::default(),
        color: None,
    });
    doc.insert_item(SpreadRef::Doc(1), item, None).unwrap();
    link(&mut doc, sid, 0..5, "plate", HyperlinkDest::Page(1));
    let [(href, _)] = &written(&doc)[..] else { panic!("one link") };
    let html = export_html(&doc, &HtmlOptions::default());
    assert!(html.contains(&format!("<figure id=\"{}\"><img", href.trim_start_matches('#'))), "{html}");
}

#[test]
fn links_that_cannot_be_written_are_named() {
    let mut doc = pages(3);
    let sid = text(&mut doc, 0, 36.0, "one two three four five");
    let hidden = text(&mut doc, 1, 36.0, "secret");
    let gone = doc.story_mut(hidden).unwrap().insert_anchor(0, "Secret");
    doc.story_mut(hidden).unwrap().format_chars(0..3, |f| f.over.change = Some(ChangeMark::Deleted));
    link(&mut doc, sid, 0..3, "empty page", HyperlinkDest::Page(2));
    link(&mut doc, sid, 4..7, "no page", HyperlinkDest::Page(99));
    link(&mut doc, sid, 8..13, "no anchor", HyperlinkDest::Anchor(12345));
    link(&mut doc, sid, 14..18, "hidden anchor", HyperlinkDest::Anchor(gone));
    // A link on nothing but a note reference.
    doc.story_mut(sid).unwrap().insert_note(23, "note", ParaFormat::default());
    link(&mut doc, sid, 23..26, "note", url("https://example.com"));
    // Damaged ranges cover no text.
    link(&mut doc, sid, 2..9, "backwards", url("https://example.com"));
    if let HyperlinkSource::Text { start, end, .. } = &mut doc.hyperlinks.last_mut().unwrap().source {
        std::mem::swap(start, end);
    }
    link(&mut doc, sid, 900..901, "past the end", url("https://example.com"));
    // Text in a frame anchored in text.
    let frame = StoryId(doc.alloc());
    let id = ItemId(doc.alloc());
    let mut story = designcraft_doc::Story::with_text(frame, "sidebar", ParaFormat::default());
    story.frames.push(id);
    doc.stories.insert(frame, Arc::new(story));
    let mut item = Item::new(id, doc.default_layer(), Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 50.0, 20.0)));
    item.content = Content::Text(TextFrame { story: frame, options: Default::default() });
    doc.story_mut(sid).unwrap().insert_object(0, AnchoredObject::new(item, AnchorPosition::Inline { y_offset: 0.0 }));
    link(&mut doc, frame, 0..7, "sidebar", url("https://example.com"));
    // The text of the endnote frame, which the endnotes section stands in for.
    let endnotes = text(&mut doc, 0, 200.0, "1 see there");
    doc.endnote_story = Some(endnotes);
    link(&mut doc, endnotes, 2..5, "endnote", url("https://example.com"));
    for h in &mut doc.hyperlinks {
        if let HyperlinkSource::Text { story, start, end } = &mut h.source
            && *story == sid
        {
            *start += 3;
            *end += 3;
        }
    }
    assert_eq!(written(&doc), []);
    let want = [
        ("empty page", UnlinkedReason::Page),
        ("no page", UnlinkedReason::Page),
        ("no anchor", UnlinkedReason::Anchor),
        ("hidden anchor", UnlinkedReason::Anchor),
        ("note", UnlinkedReason::Content),
        ("sidebar", UnlinkedReason::AnchoredFrame),
        ("endnote", UnlinkedReason::Endnotes),
    ];
    assert_eq!(unlinked(&doc), want.map(|(n, r)| (n.to_string(), r)));
}

#[test]
fn overlapping_links_share_the_text_without_nesting() {
    let mut doc = pages(1);
    let sid = text(&mut doc, 0, 36.0, "abcdefghij");
    link(&mut doc, sid, 4..9, "late", url("https://example.com/late"));
    link(&mut doc, sid, 0..6, "early", url("https://example.com/early"));
    link(&mut doc, sid, 1..3, "inner", url("https://example.com/inner"));
    link(&mut doc, sid, 1..3, "same", url("https://example.com/early"));
    assert_eq!(written(&doc), pairs(&[("https://example.com/early", "abcdef"), ("https://example.com/late", "ghi")]));
    assert_eq!(unlinked(&doc), [("late".to_string(), UnlinkedReason::Overlap), ("inner".to_string(), UnlinkedReason::Overlap)]);
}
