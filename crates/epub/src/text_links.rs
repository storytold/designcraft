//! Text hyperlinks as `<a href>`: which parts of each story a link covers, where it leads in the
//! written content, and the links that can't be written.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use designcraft_doc::story::{TABLE_ANCHOR, floor_char_boundary};
use designcraft_doc::{HyperlinkDest, HyperlinkSource, XREF_MARK, is_safe_link_url, without_markers};

use super::html::{Block, body_html};
use super::markup::xml_attr;
use super::*;

/// Why HTML and EPUB export leave a text hyperlink out, or part of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum UnlinkedReason {
    /// The address is not one [`is_safe_link_url`] allows.
    Address,
    /// Nothing written starts on the page it leads to.
    Page,
    /// The text anchor it leads to isn't in the written text.
    Anchor,
    /// Another hyperlink with a different destination covers its text: links can't nest.
    Overlap,
    /// Its text holds nothing an `<a>` can go around.
    Content,
    /// Its text is in the endnote frame, which the endnotes section stands in for.
    Endnotes,
    /// Its text is in a frame anchored in text, which is left out.
    AnchoredFrame,
}

impl std::fmt::Display for UnlinkedReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            UnlinkedReason::Address => "its address does not start with http://, https:// or mailto:, or has spaces in it",
            UnlinkedReason::Page => "no exported text or graphic starts on the page it leads to",
            UnlinkedReason::Anchor => "the text anchor it leads to is not in the exported text",
            UnlinkedReason::Overlap => "another hyperlink covers its text, or part of it",
            UnlinkedReason::Content => "it covers only a table, a note reference or an object that can't hold a link",
            UnlinkedReason::Endnotes => "its text is in the endnote frame",
            UnlinkedReason::AnchoredFrame => "its text is in an anchored text frame, which is left out",
        })
    }
}

/// A text hyperlink that HTML and EPUB export leave out, or write for part of its text only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnlinkedHyperlink {
    pub name: String,
    pub reason: UnlinkedReason,
}

/// The hyperlinks on exported text that HTML and reflowable EPUB export write as plain text, whole
/// or in part, in the document's order, which an export can report.
pub fn unlinked_hyperlinks(doc: &Document) -> Vec<UnlinkedHyperlink> {
    // Most documents have none, and finding out takes writing the content.
    if doc.hyperlinks.is_empty() {
        return Vec::new();
    }
    body_html(doc, true, None, &|name, _, _| name.to_string()).unlinked
}

/// A link's part of its story's text. Those of one story are sorted and don't overlap.
struct TextLink {
    range: Range<usize>,
    href: String,
    /// Index in [`Document::hyperlinks`].
    index: usize,
}

/// The text hyperlinks of one export.
#[derive(Default)]
pub(crate) struct Links {
    by_story: HashMap<StoryId, Vec<TextLink>>,
    /// The element ids written for the text anchors that links lead to, by story and byte.
    anchors: HashMap<(StoryId, usize), String>,
    /// The blocks (by place in the reading order) that page links lead to.
    blocks: BTreeSet<usize>,
    /// Links with at least one `<a>` written.
    written: BTreeSet<usize>,
    /// Links known to be left out before anything is written.
    lost: Vec<(usize, UnlinkedReason)>,
}

/// The element id of block `k` of the reading order.
pub(crate) fn block_id(k: usize) -> String {
    format!("s{k}")
}

/// Whether `range` of `st` shows anything in `spans` ([`Document::visible_spans`] of the story).
fn shows(st: &Story, spans: &[Range<usize>], range: &Range<usize>) -> bool {
    let text = Document::visible_text(st, spans, range.clone());
    text.contains([FOOTNOTE_REF, ENDNOTE_REF, OBJECT_MARK, XREF_MARK, TABLE_ANCHOR])
        || text.chars().any(|c| designcraft_doc::vars::var_index(c).is_some())
        || without_markers(&text).any(|c| !c.is_whitespace())
}

/// The first block of `order` that starts on each page: a story where its first frame on the page
/// is, a graphic that has data where it is.
fn page_blocks(doc: &Document, order: &[Block]) -> BTreeMap<usize, usize> {
    let mut pages: HashMap<ItemId, usize> = HashMap::new();
    for (si, sp) in doc.spreads.iter().enumerate().filter(|(_, sp)| !sp.hidden) {
        let first = doc.first_page_of_spread(si);
        let on_page = |it: &&std::sync::Arc<Item>| !doc.layers.iter().any(|l| !l.visible && l.id == it.layer);
        let mut stack: Vec<(&Item, Affine)> = sp.items.iter().filter(on_page).map(|it| (&**it, Affine::IDENTITY)).collect();
        while let Some((it, parent)) = stack.pop() {
            if it.hidden {
                continue;
            }
            let xf = parent * it.xf;
            let x = it.path.transformed(xf).bounds().unwrap_or(Rect::ZERO).center().x;
            let data = match &it.content {
                Content::Graphic(g) => doc.assets.get(&g.asset).and_then(|a| a.data.embedded_bytes()).is_some_and(|b| !b.is_empty()),
                _ => true,
            };
            if data {
                pages.insert(it.id, first + sp.page_at_x(x).unwrap_or(0));
            }
            stack.extend(it.children().iter().map(|c| (&**c, xf)));
        }
    }
    let mut out = BTreeMap::new();
    for (k, b) in order.iter().enumerate() {
        let page = match b {
            Block::Story(sid) if doc.endnote_story == Some(*sid) => None,
            Block::Story(sid) => doc.story(*sid).and_then(|st| st.frames.iter().find_map(|f| pages.get(f))),
            Block::Image(id) => pages.get(id),
        };
        if let Some(page) = page {
            out.entry(*page).or_insert(k);
        }
    }
    out
}

impl Links {
    /// The links on the text of the stories in `order`. `blocks`: the blocks get ids
    /// ([`block_id`]), so links to pages can lead to them.
    pub(crate) fn new(doc: &Document, order: &[Block], blocks: bool) -> Self {
        let mut out = Links::default();
        let text_links = || {
            doc.hyperlinks.iter().enumerate().filter_map(|(i, h)| match h.source {
                HyperlinkSource::Text { story, start, end } => Some((i, h, story, start, end)),
                HyperlinkSource::Item { .. } => None,
            })
        };
        if text_links().next().is_none() {
            return out;
        }
        let stories: BTreeSet<StoryId> = order.iter().filter_map(|b| if let Block::Story(sid) = b { Some(*sid) } else { None }).collect();
        let by_page =
            if blocks && text_links().any(|(_, h, ..)| matches!(h.dest, HyperlinkDest::Page(_))) { page_blocks(doc, order) } else { BTreeMap::new() };
        let mut spans: HashMap<StoryId, Vec<Range<usize>>> = HashMap::new();
        for (index, h, sid, start, end) in text_links() {
            let Some(st) = doc.story(sid) else { continue };
            let range = floor_char_boundary(&st.text, start)..floor_char_boundary(&st.text, end);
            if range.is_empty() || !shows(st, spans.entry(sid).or_insert_with(|| doc.visible_spans(st)), &range) {
                continue;
            }
            if doc.endnote_story == Some(sid) {
                out.lost.push((index, UnlinkedReason::Endnotes));
                continue;
            }
            if !stories.contains(&sid) {
                // Text that isn't exported (on a hidden layer, say) has no link to miss; an
                // anchored frame does show on the page.
                if st.frames.iter().any(|f| doc.anchored_item(*f).is_some()) {
                    out.lost.push((index, UnlinkedReason::AnchoredFrame));
                }
                continue;
            }
            let address = |url: String| if is_safe_link_url(&url) { Ok(url) } else { Err(UnlinkedReason::Address) };
            let href = match &h.dest {
                HyperlinkDest::Url(url) => address(url.clone()),
                HyperlinkDest::Email(email) => address(format!("mailto:{email}")),
                HyperlinkDest::Page(page) => by_page.get(page).ok_or(UnlinkedReason::Page).map(|k| {
                    out.blocks.insert(*k);
                    format!("#{}", block_id(*k))
                }),
                HyperlinkDest::Anchor(id) => doc
                    .find_anchor(*id)
                    .filter(|(sid, at)| {
                        let Some(st) = doc.story(*sid).filter(|_| stories.contains(sid) && doc.endnote_story != Some(*sid)) else { return false };
                        let spans = spans.entry(*sid).or_insert_with(|| doc.visible_spans(st));
                        spans.get(spans.partition_point(|s| s.end <= *at)).is_some_and(|s| s.start <= *at)
                    })
                    .ok_or(UnlinkedReason::Anchor)
                    .map(|at| format!("#{}", out.anchors.entry(at).or_insert_with(|| format!("anchor-{id}")))),
            };
            match href {
                Ok(href) => out.by_story.entry(sid).or_default().push(TextLink { range, href, index }),
                Err(reason) => out.lost.push((index, reason)),
            }
        }
        out.part_overlaps();
        out
    }

    /// Cuts links that overlap to parts that don't, as an `<a>` can't hold another: the one that
    /// starts first keeps the text they share.
    fn part_overlaps(&mut self) {
        for links in self.by_story.values_mut() {
            links.sort_by_key(|l| (l.range.start, l.index));
            let mut kept: Vec<TextLink> = Vec::with_capacity(links.len());
            for mut l in links.drain(..) {
                if let Some(last) = kept.last().filter(|last| last.range.end > l.range.start) {
                    if last.href != l.href {
                        self.lost.push((l.index, UnlinkedReason::Overlap));
                    }
                    l.range.start = last.range.end;
                    if l.range.is_empty() || l.range.start > l.range.end {
                        // Said above, or the same link twice.
                        self.written.insert(l.index);
                        continue;
                    }
                }
                kept.push(l);
            }
            *links = kept;
        }
    }

    /// The id of block `k` as an attribute, when a link leads to it.
    pub(crate) fn block_attr(&self, k: usize) -> String {
        if self.blocks.contains(&k) { format!(" id=\"{}\"", block_id(k)) } else { String::new() }
    }

    /// The element a link to the text anchor at byte `at` of story `sid` leads to, if one does.
    pub(crate) fn anchor_target(&self, sid: StoryId, at: usize) -> Option<String> {
        self.anchors.get(&(sid, at)).map(|id| format!("<span id=\"{id}\"></span>"))
    }

    /// The bytes `r` of story `st` as the pieces to write one by one, each with the link it is
    /// in. A note reference is a link of its own, so it is a piece outside any; an object is a
    /// piece of its own because one with controls has to be outside too.
    pub(crate) fn pieces(&self, st: &Story, r: Range<usize>) -> Vec<(Range<usize>, Option<usize>)> {
        let links = self.by_story.get(&st.id).map_or(&[][..], Vec::as_slice);
        let first = links.partition_point(|l| l.range.end <= r.start);
        let mut out = Vec::new();
        let mut push = |piece: Range<usize>, link: Option<usize>| {
            if !piece.is_empty() {
                out.push((piece, link));
            }
        };
        let mut at = r.start;
        for (i, l) in links.iter().enumerate().skip(first).take_while(|(_, l)| l.range.start < r.end) {
            let (start, end) = (l.range.start.max(r.start), l.range.end.min(r.end));
            push(at..start, None);
            at = start;
            for (k, c) in st.text.get(start..end).unwrap_or_default().char_indices() {
                if matches!(c, FOOTNOTE_REF | ENDNOTE_REF | OBJECT_MARK) {
                    let mark = start + k;
                    push(at..mark, Some(i));
                    at = mark + c.len_utf8();
                    push(mark..at, (c == OBJECT_MARK).then_some(i));
                }
            }
            push(at..end, Some(i));
            at = end;
        }
        push(at..r.end, None);
        out
    }

    /// Goes from link `open` to `link`, the one the piece written next as `markup` is in: closes
    /// and opens `<a>` in `out`. A link opens only at something to click, so none is empty.
    pub(crate) fn switch(&mut self, sid: StoryId, open: &mut Option<usize>, link: Option<usize>, markup: &str, out: &mut String) {
        // A player's controls can't be inside a link.
        let link = link.filter(|_| !markup.contains("<video") && !markup.contains("<audio"));
        if *open != link && open.take().is_some() {
            out.push_str("</a>");
        }
        if open.is_none()
            && has_content(markup)
            && let Some(l) = link.and_then(|i| self.by_story.get(&sid)?.get(i))
        {
            let _ = write!(out, "<a href=\"{}\">", xml_attr(&l.href));
            self.written.insert(l.index);
            *open = link;
        }
    }

    /// The links left out of what was written, in the document's order.
    pub(crate) fn unlinked(&self, doc: &Document) -> Vec<UnlinkedHyperlink> {
        let unwritten = self.by_story.values().flatten().filter(|l| !self.written.contains(&l.index));
        let mut all: Vec<(usize, UnlinkedReason)> = self.lost.clone();
        // One that lost part of its text to another link is said already.
        let said: BTreeSet<usize> = self.lost.iter().map(|(i, _)| *i).collect();
        all.extend(unwritten.filter(|l| !said.contains(&l.index)).map(|l| (l.index, UnlinkedReason::Content)));
        all.sort_unstable();
        all.into_iter().filter_map(|(i, reason)| Some(UnlinkedHyperlink { name: doc.hyperlinks.get(i)?.name.clone(), reason })).collect()
    }
}

/// Whether `markup` holds an image or text other than white space.
fn has_content(markup: &str) -> bool {
    let mut parts = markup.split('<');
    let text = |t: &str| !t.trim().is_empty();
    parts.next().is_some_and(text) || parts.any(|p| p.starts_with("img") || p.split_once('>').is_some_and(|(_, t)| text(t)))
}
