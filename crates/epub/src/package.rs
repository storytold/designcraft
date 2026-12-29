use std::borrow::Cow;

use super::chapters::{chapter_file, link_across_chapters, split_chapters};
use super::css::{export_element, stylesheet_with};
use super::fonts::font_file;
use super::html::{Body, body_html};
use super::markup::{EpubError, is_written, language_tag, story_markup, xml_attr, xml_text};
use super::nav::tag_languages;
use super::story_writer::{MAX_DEPTH, expand_variables, para_form, visible_table, visit_table_cells};
use super::{BTreeMap, Block, Document, EpubOptions, reading_order};
use designcraft_doc::generated::{ListLabels, MAX_GENERATED_BYTES, StoryXrefs, XrefTargets, within};
use designcraft_doc::numbering::{ListCounters, NumberStarts};
use designcraft_doc::story::TABLE_ANCHOR;
use designcraft_doc::{ENDNOTE_REF, FOOTNOTE_REF, Story, XREF_MARK};

/// The table of contents' title in `language` (a BCP 47 tag or a language name's code), English
/// for languages without one here.
pub fn contents_title(language: &str) -> &'static str {
    craft_epub::contents_title(language)
}

/// The language most of the text of `stories` (their tables and notes included) is in; `None` when
/// none of it names one.
fn text_language<'a>(doc: &Document, stories: impl Iterator<Item = &'a Story>) -> Option<&'static str> {
    let mut chars = BTreeMap::new();
    let mut left = MAX_GENERATED_BYTES;
    let generated = Generated { starts: doc.number_starts(), targets: XrefTargets::new(doc) };
    for story in stories {
        count_languages(doc, story, 0, Place::Story, &generated, &mut chars, &mut left);
    }
    dominant(&chars)
}

fn dominant(counts: &BTreeMap<&'static str, usize>) -> Option<&'static str> {
    counts.iter().max_by_key(|(_, n)| *n).map(|(&tag, _)| tag)
}

struct Generated<'a> {
    starts: NumberStarts,
    targets: XrefTargets<'a>,
}

/// Where the text being counted is written.
#[derive(Clone, Copy)]
enum Place<'a> {
    Story,
    Note,
    /// A table cell, with where its named lists start (they continue the host story's).
    Cell(Option<&'a ListCounters>),
}

/// Spend the writer's shared budget in output order. A note's first paragraph
/// carries its number even when the paragraph otherwise holds only a table.
fn count_languages(
    doc: &Document,
    story: &Story,
    depth: usize,
    place: Place<'_>,
    generated: &Generated<'_>,
    chars: &mut BTreeMap<&'static str, usize>,
    left: &mut usize,
) {
    let ranges = story.para_ranges();
    let mut labels = ListLabels::new(doc, story, &ranges);
    if let Place::Cell(Some(counters)) = place {
        labels = labels.starting_from(counters);
    }
    let note_lead = matches!(place, Place::Note);
    let xrefs = StoryXrefs::new(story);
    let starts = || &generated.starts;
    let runs: Vec<_> = story.runs().collect();
    // The k-th mark of a kind belongs to the k-th note of that kind.
    let marks = |mark| story.text.match_indices(mark).map(|(at, _)| at).collect::<Vec<_>>();
    let (feet, ends) = (marks(FOOTNOTE_REF), marks(ENDNOTE_REF));
    for (pi, (para, format)) in ranges.into_iter().zip(&story.paras).enumerate() {
        let label = labels.next(pi, &para, true, &starts);
        let (props, base) = doc.styles.resolve_para(format);
        let text = story.text.get(para.clone()).unwrap_or_default();
        let table = visible_table(doc, story, format, &base, &para, text);
        // The writer leaves out a paragraph that only holds a table's anchor and spaces.
        let only_table = table.is_some() && text.chars().all(|c| c == TABLE_ANCHOR || c.is_whitespace());
        // Labels use the budget even when the browser draws the number.
        if (!only_table || (note_lead && pi == 0))
            && let Some(label) = label
        {
            let label = within(label, left);
            let tag = export_element(&doc.styles, &format.style, false);
            let shown = Some(label.as_str()).filter(|l| !l.is_empty());
            // A label written as text is in the paragraph's language, outside any run.
            if let (_, _, Some(label), _) = para_form(&doc.styles, &format.style, tag, props.list_type, shown) {
                count_text(label, designcraft_doc::language_tag(&base.language), chars);
            }
        }
        let first = runs.partition_point(|(r, _)| r.end <= para.start);
        for (r, f) in runs.iter().skip(first).take_while(|(r, _)| !only_table && r.start < para.end) {
            if doc.hides_run(&base, f) {
                continue;
            }
            let start = r.start.max(para.start);
            let text = story.text.get(start..r.end.min(para.end)).unwrap_or_default();
            let tag = designcraft_doc::language_tag(&doc.styles.resolve_char(&base, f).language);
            let mut from = 0;
            for (at, mark) in text.match_indices([FOOTNOTE_REF, ENDNOTE_REF, XREF_MARK]) {
                tally(doc, text.get(from..at).unwrap_or_default(), tag, chars, left);
                from = at + mark.len();
                if mark.starts_with(XREF_MARK) {
                    let shown = xrefs.shown(&generated.targets, start + at, &starts, left);
                    count_text(&shown, tag, chars);
                    continue;
                }
                let (positions, notes) = if mark.starts_with(FOOTNOTE_REF) { (&feet, &story.notes) } else { (&ends, &story.endnotes) };
                if depth < MAX_DEPTH
                    && let Some(note) = notes.get(positions.partition_point(|&p| p < start + at))
                {
                    count_languages(doc, &note.text, depth + 1, Place::Note, generated, chars, left);
                }
            }
            tally(doc, text.get(from..).unwrap_or_default(), tag, chars, left);
        }
        if depth < MAX_DEPTH
            && let Some(table) = table
        {
            let starts = labels.cell_starts(table.id);
            visit_table_cells(table, |i, text| {
                let place = Place::Cell(starts.get(i).and_then(|c| c.as_deref()));
                count_languages(doc, text, depth + 1, place, generated, chars, left);
            });
        }
    }
}

/// Count `text` as `tag`. The writer spends the variable budget on all text, whatever its
/// language, so the values are expanded even without a tag.
fn tally(doc: &Document, text: &str, tag: Option<&'static str>, chars: &mut BTreeMap<&'static str, usize>, left: &mut usize) {
    if text.chars().any(|c| designcraft_doc::vars::var_index(c).is_some()) {
        count_text(&expand_variables(doc, text, left), tag, chars);
    } else {
        count_text(text, tag, chars);
    }
}

fn count_text(text: &str, tag: Option<&'static str>, chars: &mut BTreeMap<&'static str, usize>) {
    let n = text.chars().filter(|c| is_written(*c)).count();
    if n > 0
        && let Some(tag) = tag
    {
        *chars.entry(tag).or_default() += n;
    }
}

/// The search text of a rendered page and counts for exactly those characters.
#[derive(Clone, Debug, Default)]
pub struct FixedText {
    text: String,
    counts: BTreeMap<&'static str, usize>,
}

impl FixedText {
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Append the composed lines from printing frames in reading order. References and
    /// other private-use markers have no text here. A generated endnote frame contributes
    /// its own lines like any other frame, without also counting notes at their anchors.
    pub fn push_lines(&mut self, doc: &Document, story: &Story, lines: impl Iterator<Item = std::ops::Range<usize>>) {
        let mut lines = lines.peekable();
        if lines.peek().is_none() {
            return;
        }
        let paras = story.para_ranges();
        let runs: Vec<_> = story.runs().collect();
        let mut pending = Vec::new();
        for line in lines {
            let start = self.text.len();
            let first = paras.partition_point(|p| p.end <= line.start);
            for (i, para) in paras.iter().enumerate().skip(first).take_while(|(_, p)| p.start < line.end) {
                let base = story.paras.get(i).map(|p| doc.styles.resolve_para(p).1).unwrap_or_default();
                let a = para.start.max(line.start);
                let b = para.end.min(line.end);
                let run = runs.partition_point(|(r, _)| r.end <= a);
                for (r, format) in runs.iter().skip(run).take_while(|(r, _)| r.start < b) {
                    let Some(part) = story.text.get(a.max(r.start)..b.min(r.end)) else { continue };
                    if doc.hides_run(&base, format) {
                        continue;
                    }
                    let before = self.text.len();
                    self.text.extend(part.chars().filter(|&c| !('\u{E000}'..='\u{F8FF}').contains(&c) && super::markup::valid_xml_char(c)));
                    if self.text.len() > before {
                        let tag = designcraft_doc::language_tag(&doc.styles.resolve_char(&base, format).language);
                        pending.push((before..self.text.len(), tag));
                    }
                }
            }
            if self.text[start..].trim().is_empty() {
                self.text.truncate(start);
                pending.clear();
            } else {
                for (range, tag) in pending.drain(..) {
                    count_text(&self.text[range], tag, &mut self.counts);
                }
                self.text.push('\n');
            }
        }
    }
}

/// A page of a fixed-layout EPUB: its image (PNG), size in points and text (kept for search,
/// read-aloud and accessibility).
#[derive(Clone, Debug)]
pub struct FixedPage {
    pub png: Vec<u8>,
    pub width: f64,
    pub height: f64,
    pub text: FixedText,
}

fn capped_title(title: String) -> String {
    match title.char_indices().nth(1024) {
        Some((at, _)) => title.get(..at).unwrap_or(&title).to_owned(),
        None => title,
    }
}

fn identifier(doc: &Document, opts: &EpubOptions, title: &str) -> String {
    opts.identifier.clone().filter(|id| !id.trim().is_empty()).unwrap_or_else(|| craft_epub::urn_uuid(&format!("{title}\n{}", doc.created)))
}

fn modified(doc: &Document, opts: &EpubOptions) -> String {
    let timestamp = opts.modified.or((doc.modified > 0).then_some(doc.modified)).or((doc.created > 0).then_some(doc.created));
    timestamp.map_or_else(
        || "2026-01-01T00:00:00Z".to_owned(),
        |time| {
            let (year, date) = designcraft_doc::time::utc_parts(time, 0);
            format!("{year:04}-{}", date.format("%m-%dT%H:%M:%SZ"))
        },
    )
}

fn metadata(doc: &Document, opts: &EpubOptions, title: &str, language: &str) -> craft_epub::Metadata {
    craft_epub::Metadata {
        identifier: identifier(doc, opts, title),
        title: title.to_owned(),
        language: language.to_owned(),
        creators: opts.author.as_deref().or(doc.metadata_author()).into_iter().map(str::to_owned).collect(),
        modified: modified(doc, opts),
        generator: Some("DesignCraft".into()),
        ..Default::default()
    }
}

/// A pre-paginated (fixed-layout) EPUB: one XHTML page per document page. `pages` are those not on
/// hidden spreads, in order; each keeps its number in the document.
pub fn export_fixed_epub(doc: &Document, pages: &[FixedPage], opts: &EpubOptions) -> Result<Vec<u8>, EpubError> {
    let title = capped_title(opts.title.clone().unwrap_or_else(|| doc.metadata_title().to_string()));
    let mut counts = BTreeMap::new();
    for page in pages {
        for (&tag, &n) in &page.text.counts {
            *counts.entry(tag).or_default() += n;
        }
    }
    let text_lang = dominant(&counts);
    let language = if opts.language.trim().is_empty() { text_lang.unwrap_or("en").to_owned() } else { opts.language.clone() };
    let lang = language_tag(&language);
    // The pages state the language their text is in; one passed for the book goes in the metadata.
    let content_lang = text_lang.unwrap_or(lang);
    let mut resources = Vec::with_capacity(pages.len().saturating_mul(2));
    let mut spine = Vec::with_capacity(pages.len());
    let mut navigation = Vec::with_capacity(pages.len());
    let (shown, _) = doc.visible_pages(None);
    for (index, page) in pages.iter().enumerate() {
        let content_lang = dominant(&page.text.counts).unwrap_or(lang);
        let number = shown.get(index).copied().unwrap_or(index) + 1;
        let width = page.width.round().max(1.0) as u32;
        let height = page.height.round().max(1.0) as u32;
        let xhtml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"{content_lang}\" lang=\"{content_lang}\">\n<head><meta charset=\"utf-8\"/><meta name=\"viewport\" content=\"width={width}, height={height}\"/><title>{} — {number}</title>\n<style>body{{margin:0;width:{width}px;height:{height}px;position:relative}} img{{position:absolute;left:0;top:0;width:{width}px;height:{height}px}} .t{{position:absolute;left:0;top:0;width:{width}px;color:transparent;font-size:1px;overflow:hidden}}</style></head>\n<body><img src=\"pages/p{number}.png\" alt=\"\"/><div class=\"t\">{}</div></body>\n</html>\n",
            xml_text(&title),
            story_markup(page.text.as_str()).replace('\n', "<br/>")
        );
        resources.push(craft_epub::Resource::new(
            format!("page{number}"),
            format!("page{number}.xhtml"),
            "application/xhtml+xml",
            xhtml.into_bytes(),
        ));
        let image =
            craft_epub::Resource::new(format!("pimg{number}"), format!("pages/p{number}.png"), "image/png", Cow::Borrowed(page.png.as_slice()));
        resources.push(if index == 0 { image.with_properties("cover-image").stored() } else { image.stored() });
        spine.push(format!("page{number}"));
        navigation.push(craft_epub::NavItem { href: format!("page{number}.xhtml"), label: number.to_string(), level: 0 });
    }
    let (width, height) = pages.first().map_or((612, 792), |page| (page.width.round() as u32, page.height.round() as u32));
    let book = craft_epub::Book {
        metadata: metadata(doc, opts, &title, lang),
        layout: craft_epub::Layout::PrePaginated { width, height },
        resources,
        spine,
        nav: craft_epub::Nav { kind: craft_epub::NavKind::PageList, heading: "Pages".into(), items: navigation },
        ncx: false,
    };
    let epub = craft_epub::write(&book).map_err(|error| EpubError(error.to_string()))?;
    // The "Pages" heading is English; the numbers in the list have no language.
    let heading_lang = if content_lang == "en" || content_lang.starts_with("en-") { content_lang } else { "en" };
    tag_languages(epub, lang, content_lang, heading_lang, &BTreeMap::new())
}

/// Export the document as a reflowable EPUB 3.
pub fn export_epub(doc: &Document, opts: &EpubOptions) -> Result<Vec<u8>, EpubError> {
    let title = capped_title(opts.title.clone().unwrap_or_else(|| doc.metadata_title().to_string()));
    // The endnote frame's text is generated from the endnotes, which are counted with their stories.
    let exported = reading_order(doc).into_iter().filter_map(|block| match block {
        Block::Story(id) if doc.endnote_story != Some(id) => doc.story(id),
        Block::Story(_) => None,
        Block::Image(_) => None,
    });
    let text_lang = text_language(doc, exported);
    let language = if opts.language.trim().is_empty() { text_lang.unwrap_or("en").to_owned() } else { opts.language.clone() };
    let lang = language_tag(&language);
    // The content states the language its text is in, and marks what differs from that; one
    // passed for the book goes in the metadata.
    let content_lang = text_lang.unwrap_or(lang);
    let Body { html: body, images, toc, toc_languages, .. } =
        body_html(doc, true, opts.split.as_ref(), Some(content_lang), &|name, _, _| name.to_string());
    let chapters: Vec<String> = split_chapters(&body)
        .into_iter()
        .map(|part| {
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" xml:lang=\"{content_lang}\" lang=\"{content_lang}\">\n<head><meta charset=\"utf-8\"/><title>{}</title><link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/></head>\n<body>\n{part}</body>\n</html>\n",
                xml_text(&title)
            )
        })
        .collect();
    let mut files = std::collections::BTreeMap::<String, String>::new();
    for (index, chapter) in chapters.iter().enumerate() {
        for rest in chapter.split(" id=\"").skip(1) {
            if let Some(id) = rest.split('"').next() {
                files.entry(id.to_owned()).or_insert_with(|| chapter_file(index));
            }
        }
    }
    let chapters: Vec<String> =
        chapters.iter().enumerate().map(|(index, chapter)| link_across_chapters(chapter, &chapter_file(index), &files)).collect();
    let mut links = BTreeMap::new();
    let nav_items = if toc.is_empty() {
        vec![craft_epub::NavItem { href: "content.xhtml".into(), label: title.clone(), level: 0 }]
    } else {
        toc.iter()
            .map(|(target, label, level)| {
                let file = files.get(target).map_or("content.xhtml", String::as_str);
                let href = format!("{file}#{target}");
                if let Some(tag) = toc_languages.get(target) {
                    links.insert(href.clone(), tag.clone());
                }
                craft_epub::NavItem { href, label: label.clone(), level: *level }
            })
            .collect()
    };
    let typed = opts.toc_title.as_deref().filter(|value| !value.trim().is_empty());
    let heading = typed.unwrap_or(contents_title(&language));
    // A default title is in the book's language, or English where there is none for it; one typed
    // by the user counts as the content's.
    // contents_title also accepts locale separators. Keep the metadata override unchanged.
    let locale;
    let heading_tag = if language.len() <= 63 && language.contains('_') {
        locale = language.replace('_', "-");
        language_tag(&locale)
    } else {
        lang
    };
    let english = heading_tag == "en" || heading_tag.starts_with("en-");
    let heading_lang = if typed.is_some() {
        content_lang
    } else if heading == contents_title("en") && !english {
        "en"
    } else {
        heading_tag
    };
    let mut resources = Vec::new();
    let css = stylesheet_with(doc, &opts.generic_families, &opts.fonts);
    resources.push(craft_epub::Resource::new("css", "style.css", "text/css", css.into_bytes()));
    let mut spine = Vec::new();
    for (index, chapter) in chapters.into_iter().enumerate() {
        let id = if index == 0 { "content".to_owned() } else { format!("content{}", index + 1) };
        resources.push(craft_epub::Resource::new(id.clone(), chapter_file(index), "application/xhtml+xml", chapter.into_bytes()));
        spine.push(id);
    }
    for (index, (path, (mime, data))) in images.iter().enumerate() {
        resources.push(craft_epub::Resource::new(format!("img{index}"), path.clone(), *mime, Cow::Borrowed(*data)).stored());
    }
    for (index, font) in opts.fonts.iter().enumerate() {
        let (path, mime) = font_file(index, font);
        resources.push(craft_epub::Resource::new(format!("font{index}"), path, mime, Cow::Borrowed(font.data.as_slice())));
    }
    if let Some(cover) = &opts.cover {
        let (path, mime) = cover_file(cover);
        resources.push(craft_epub::Resource::new("cover-img", path, mime, Cow::Borrowed(cover.as_slice())).with_properties("cover-image").stored());
        let xhtml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" xml:lang=\"{content_lang}\">\n<head><meta charset=\"utf-8\"/><title>{}</title><style>body{{margin:0;text-align:center}} img{{max-width:100%;max-height:100vh}}</style></head>\n<body epub:type=\"cover\"><img src=\"{}\" alt=\"{}\"/></body>\n</html>\n",
            xml_text(&title),
            path,
            xml_attr(&title)
        );
        resources.push(craft_epub::Resource::new("cover", "cover.xhtml", "application/xhtml+xml", xhtml.into_bytes()));
        spine.insert(0, "cover".into());
    }
    let book = craft_epub::Book {
        metadata: metadata(doc, opts, &title, lang),
        layout: craft_epub::Layout::Reflowable,
        resources,
        spine,
        nav: craft_epub::Nav { kind: craft_epub::NavKind::Toc, heading: heading.to_owned(), items: nav_items },
        ncx: false,
    };
    let epub = craft_epub::write(&book).map_err(|error| EpubError(error.to_string()))?;
    tag_languages(epub, lang, content_lang, heading_lang, &links)
}

fn cover_file(data: &[u8]) -> (&'static str, &'static str) {
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) { ("images/cover.jpg", "image/jpeg") } else { ("images/cover.png", "image/png") }
}
