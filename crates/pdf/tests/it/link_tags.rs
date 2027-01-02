//! Tagged PDF: each part of a text link is in the structure element of the paragraph it covers
//! (#3669), read back from the written file.
use std::collections::HashMap;

use craft_pdf::syntax::Pdf;
use craft_pdf::syntax::object::{Array, Dict, Name, ObjRef, Object, ObjectIdentifier};
use designcraft_compose::Cache;
use designcraft_doc::build::NewDocument;
use designcraft_doc::{
    CrossRef, Document, Hyperlink, HyperlinkDest, HyperlinkSource, ParaAttrs, ParaFormat, SpreadRef, StoryId, Table, TextDirection,
};
use designcraft_geom::Rect;
use designcraft_pdf::{PdfOptions, export_pdf};
use hayro_interpret::font::Glyph;
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, interpret_page,
};

/// The glyphs of a page: marked-content id, text and origin in page space.
#[derive(Default)]
struct PageText {
    open: Vec<Option<i32>>,
    glyphs: Vec<(Option<i32>, String, kurbo::Point)>,
}

impl PageText {
    fn of(&self, mut keep: impl FnMut(Option<i32>, kurbo::Point) -> bool) -> String {
        self.glyphs.iter().filter(|(id, _, at)| keep(*id, *at)).map(|(_, t, _)| t.as_str()).collect()
    }
}

impl Device<'_> for PageText {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &kurbo::BezPath, _: kurbo::Affine, _: &Paint<'_>, _: &PathDrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
    fn draw_glyph(&mut self, g: &Glyph<'_>, xf: kurbo::Affine, glyph_xf: kurbo::Affine, _: &Paint<'_>, _: &GlyphDrawMode) {
        let text = match g.as_unicode() {
            Some(hayro_cmap::BfString::Char(c)) => c.to_string(),
            Some(hayro_cmap::BfString::String(s)) => s,
            None => '\u{FFFD}'.to_string(),
        };
        let id = self.open.iter().rev().find_map(|m| *m);
        self.glyphs.push((id, text, xf * glyph_xf * kurbo::Point::ORIGIN));
    }
    fn draw_image(&mut self, _: Image<'_, '_>, _: kurbo::Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
    fn begin_marked_content(&mut self, _: &[u8], mcid: Option<i32>) {
        self.open.push(mcid);
    }
    fn end_marked_content(&mut self) {
        self.open.pop();
    }
}

/// What the structure tree is read against: each page's text, and each link annotation's page,
/// area and how many elements refer to it.
struct Reader {
    pages: Vec<(ObjectIdentifier, PageText)>,
    links: HashMap<ObjectIdentifier, (usize, kurbo::Rect, usize)>,
}

impl Reader {
    /// `o` as text: each element as `Tag(…)`, marked content as the text it shows, and an object
    /// reference as the text its annotation covers, in braces. `page` is the one content is on.
    fn walk(&mut self, o: Object<'_>, mut page: Option<usize>, out: &mut String) {
        match o {
            Object::Number(n) => self.content(n.as_i64() as i32, page, out),
            Object::Array(a) => a.iter::<Object<'_>>().for_each(|k| self.walk(k, page, out)),
            Object::Dict(d) => {
                if let Some(pg) = d.get_ref(b"Pg") {
                    page = self.pages.iter().position(|(id, _)| *id == ObjectIdentifier::from(pg));
                }
                if let Some(id) = d.get::<i32>(b"MCID") {
                    self.content(id, page, out);
                } else if let Some(obj) = d.get_ref(b"Obj") {
                    self.annotation(obj, out);
                } else if let Some(s) = d.get::<Name<'_>>(b"S") {
                    out.push_str(s.as_str());
                    out.push('(');
                    if let Some(k) = d.get::<Object<'_>>(b"K") {
                        self.walk(k, page, out);
                    }
                    out.push(')');
                }
            }
            _ => {}
        }
    }

    fn content(&self, id: i32, page: Option<usize>, out: &mut String) {
        let (_, text) = &self.pages[page.expect("marked content is on a page")];
        out.push_str(&text.of(|at, _| at == Some(id)));
    }

    fn annotation(&mut self, obj: ObjRef, out: &mut String) {
        let (page, area, used) = self.links.get_mut(&obj.into()).expect("the object reference names a page's annotation");
        *used += 1;
        let covered = self.pages[*page].1.of(|_, at| area.contains(at));
        out.push('{');
        out.push_str(covered.trim());
        out.push('}');
    }
}

/// The structure tree of `d` exported tagged.
fn tree(d: &Document) -> String {
    d.check().expect("valid document");
    read(&export_pdf(d, &Cache::new(), &PdfOptions { tagged: true, ..PdfOptions::default() }).expect("export"))
}

/// The structure tree of a PDF as [`Reader::walk`] writes it, after checking that exactly one
/// element refers to each link annotation.
fn read(bytes: &[u8]) -> String {
    let pdf = Pdf::new(bytes.to_vec()).expect("parse");
    let cache = InterpreterCache::new();
    let mut r = Reader { pages: Vec::new(), links: HashMap::new() };
    for (i, page) in pdf.pages().iter().enumerate() {
        let mut text = PageText::default();
        let view = kurbo::Rect::new(0.0, 0.0, 1.0, 1.0);
        interpret_page(page, &mut Context::new(kurbo::Affine::IDENTITY, view, &cache, pdf.xref(), InterpreterSettings::default()), &mut text);
        r.pages.push((page.raw().obj_id().expect("page object"), text));
        let Some(annots) = page.raw().get::<Array<'_>>(b"Annots") else { continue };
        for a in annots.iter::<Dict<'_>>() {
            let at: Vec<f64> = a.get::<Array<'_>>(b"Rect").expect("rect").iter::<f64>().collect();
            let [x0, y0, x1, y1] = at[..] else { panic!("four numbers: {at:?}") };
            // A hair wider, for rounding in the file: a glyph's origin is on its left edge.
            let area = kurbo::Rect::new(x0 - 0.01, y0 - 0.01, x1 - 0.01, y1 + 0.01);
            r.links.insert(a.obj_id().expect("annotation object"), (i, area, 0));
        }
    }
    let catalog = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id()).expect("catalog");
    let root = catalog.get::<Dict<'_>>(b"StructTreeRoot").expect("structure tree");
    let mut out = String::new();
    r.walk(root.get::<Object<'_>>(b"K").expect("elements"), None, &mut out);
    assert!(r.links.values().all(|(_, _, used)| *used == 1), "one element refers to each annotation: {out} {:?}", r.links);
    out
}

/// A document of `pages` single pages with `text` in a frame `size` large on the first one.
fn document(pages: usize, text: &str, size: (f64, f64), para: ParaAttrs) -> (Document, StoryId) {
    let mut d = Document::new(&NewDocument { pages, facing_pages: false, ..NewDocument::default() });
    let lid = d.default_layer();
    let frame = Rect::new(50.0, 50.0, 50.0 + size.0, 50.0 + size.1);
    let (_, story) = d.add_text_frame(SpreadRef::Doc(0), frame, lid, text, ParaFormat { para, ..ParaFormat::default() }).expect("frame");
    (d, story)
}

/// Link `linked`, which the text of `story` has once.
fn link(d: &mut Document, story: StoryId, linked: &str) {
    let start = d.story(story).expect("story").text.find(linked).expect("linked text");
    d.hyperlinks.push(Hyperlink {
        id: 1,
        name: "example".into(),
        source: HyperlinkSource::Text { story, start, end: start + linked.len() },
        dest: HyperlinkDest::Url("https://example.com".into()),
        visible: false,
    });
}

const WIDE: (f64, f64) = (400.0, 300.0);

fn linked_tree(text: &str, linked: &str) -> String {
    let (mut d, story) = document(1, text, WIDE, ParaAttrs::default());
    link(&mut d, story, linked);
    tree(&d)
}

#[test]
fn each_part_of_a_link_is_under_the_paragraph_it_covers() {
    assert_eq!(linked_tree("See one here\nThen two", "one"), "Document(P(See one hereLink({one}))P(Then two))");
    assert_eq!(linked_tree("See one\ntwo then", "one\ntwo"), "Document(P(See oneLink({one}))P(two thenLink({two})))");
    assert_eq!(
        linked_tree("See one\nall of two\nthree then", "one\nall of two\nthree"),
        "Document(P(See oneLink({one}))P(all of twoLink({all of two}))P(three thenLink({three})))"
    );
}

/// Nothing is drawn for an empty paragraph or the end of a paragraph, so neither gets a link.
#[test]
fn a_link_adds_nothing_where_it_covers_no_text() {
    assert_eq!(linked_tree("See one\n\ntwo then", "one\n\ntwo"), "Document(P(See oneLink({one}))P(two thenLink({two})))");
    assert_eq!(linked_tree("See one\ntwo then", "\ntwo"), "Document(P(See one)P(two thenLink({two})))");
}

/// A table between two linked paragraphs is not text of the link's story.
#[test]
fn a_link_around_a_table_skips_it() {
    let (mut d, story) = document(1, "See one\ntwo then", WIDE, ParaAttrs::default());
    d.story_mut(story).unwrap().insert_table("See one".len(), Table::new(7, 1, 1, 0, 0, 200.0));
    let text = d.story(story).unwrap().text.clone();
    link(&mut d, story, &text[text.find("one").unwrap()..text.find(" then").unwrap()]);
    let tree = tree(&d);
    assert_eq!(tree.matches("Link(").count(), 2, "{tree}");
    assert!(tree.contains("P(See oneLink({one}))") && tree.contains("P(two thenLink({two}))"), "{tree}");
}

/// A link over several lines, and frames on two pages, stays in its one paragraph; where it goes
/// on into the next paragraph there, that part is in the next.
#[test]
fn a_link_over_lines_and_pages_follows_its_paragraphs() {
    let words = "alpha bravo charlie delta echo foxtrot golf hotel india juliet";
    for (text, paragraphs) in [(words.to_string(), 1), (words.replace("golf ", "golf\n"), 2)] {
        // Two lines fit in the first frame; the rest is in the second, on the next page.
        let (mut d, story) = document(2, &text, (110.0, 32.0), ParaAttrs::default());
        let lid = d.default_layer();
        let (next, _) = d.add_text_frame(SpreadRef::Doc(1), Rect::new(50.0, 50.0, 160.0, 300.0), lid, "", ParaFormat::default()).unwrap();
        let first = d.spreads[0].items[0].id;
        d.thread(first, next).unwrap();
        link(&mut d, story, &text[text.find("bravo").unwrap()..]);
        let composed = Cache::new().get(&d, story, None);
        assert!(composed.frames.iter().all(|f| !f.lines.is_empty()) && composed.frames[0].lines.len() > 1, "lines in both frames");
        let tree = tree(&d);
        let elements: Vec<&str> = tree.split("P(").skip(1).collect();
        assert_eq!(elements.len(), paragraphs, "{tree}");
        assert!(tree.matches("Link(").count() > composed.frames.len(), "a link for each line: {tree}");
        for (element, para) in elements.iter().zip(text.split('\n')) {
            let (content, links) = element.split_once("Link(").unwrap();
            let squeeze = |s: &str| s.chars().filter(|c| c.is_alphabetic()).collect::<String>();
            assert_eq!(squeeze(content), squeeze(para), "{tree}");
            // The links of a paragraph cover its linked words, in reading order.
            assert_eq!(squeeze(&links.replace("Link", "")), squeeze(para.trim_start_matches("alpha")), "{tree}");
        }
    }
}

#[test]
fn vertical_and_right_to_left_links_follow_their_paragraphs() {
    let (mut d, story) = document(1, "See one\ntwo then", WIDE, ParaAttrs::default());
    d.story_mut(story).unwrap().vertical = true;
    link(&mut d, story, "one\ntwo");
    assert_eq!(tree(&d), "Document(P(See oneLink({one}))P(two thenLink({two})))");

    // Hebrew laid out right to left: the 2 the link leaves out is between the two parts of its
    // second line, so that paragraph has a link for each.
    let family = "DC Test PDF Link Hebrew";
    let glyphs = [('א', 'A'), ('ב', 'B'), ('ג', 'C'), ('ד', 'D'), ('1', '1'), ('2', '2'), (' ', ' ')];
    designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_mapping(family, &glyphs).expect("font"));
    let rtl = ParaAttrs { direction: Some(TextDirection::RightToLeft), ..ParaAttrs::default() };
    let text = "אא בב\nגג 12 דד";
    let (mut d, story) = document(1, text, WIDE, rtl);
    d.story_mut(story).unwrap().format_chars(0..text.len(), |f| f.over.font_family = Some(family.into()));
    link(&mut d, story, "בב\nגג 1");
    let tree = tree(&d);
    let (first, second) = tree.split_once(")P(").expect("two paragraphs");
    assert!(first.ends_with("Link({בב})"), "{tree}");
    assert!(second.matches("Link(").count() == 2 && second.contains("Link({1})") && second.contains("Link({גג})"), "{tree}");
}

/// A cross-reference is written by the same code, as one link in the paragraph that shows it.
#[test]
fn a_cross_reference_is_linked_in_its_own_paragraph() {
    let (mut d, story) = document(1, "Target\nSee ", WIDE, ParaAttrs::default());
    let st = d.story_mut(story).unwrap();
    let target = st.insert_anchor(0, "here");
    st.insert_xref(st.len(), CrossRef { target, text: Some("there".into()), ..CrossRef::default() });
    let tree = tree(&d);
    assert!(tree.matches("Link(").count() == 1 && tree.ends_with("P(See thereLink({there})))"), "{tree}");
}
