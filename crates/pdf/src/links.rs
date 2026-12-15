//! Interactive PDF: hyperlink annotations (frames and text ranges → URLs, e-mail, pages) and the
//! bookmark outline.

use std::collections::{HashMap, HashSet};

use craft_pdf::write::backend as krilla;
use designcraft_doc::{Bookmark, Document, Hyperlink, HyperlinkDest, HyperlinkSource, ItemLoc, SpreadRef, TocPageNumber};
use designcraft_geom::{Affine, Rect};
use krilla::action::{Action, LinkAction};
use krilla::annotation::{Annotation, LinkAnnotation, Target};
use krilla::destination::XyzDestination;
use krilla::outline::{Outline, OutlineNode};

use crate::export::Sheet;

/// A link annotation on text with the story and paragraph it starts in, which tag it.
pub(crate) type StoryLink = (Annotation, (designcraft_doc::StoryId, usize));

/// A URL a PDF link annotation may carry. Only ordinary web and mail schemes are written; a
/// `javascript:`, `data:`, `file:` or custom scheme is left out rather than embedded in the PDF
/// (audit: DesignCraft #4).
fn allowed_link(url: &str) -> Option<&str> {
    designcraft_doc::is_safe_link_url(url).then_some(url)
}

/// Index of the output sheet showing absolute page `abs`.
pub(crate) fn sheet_of_page(doc: &Document, sheets: &[Sheet], abs: usize) -> Option<usize> {
    let (si, pi) = doc.page_loc(abs)?;
    let page = doc.spreads.get(si)?.pages.get(pi)?.bounds();
    sheets.iter().position(|s| s.spread == si && s.trim.x0 <= page.center().x && page.center().x <= s.trim.x1)
}

/// Where the item at `loc` is drawn on page `pi` of spread `si`, as the transform of its parent:
/// an item of the spread itself (on any of its pages: `pi` is `None`), or an item of a parent page
/// that page shows (#2910), moved onto it as the PDF draws it.
fn placed_on(doc: &Document, loc: &ItemLoc, si: usize, pi: Option<usize>) -> Option<Affine> {
    if !shown(doc, loc) {
        return None;
    }
    match (loc.spread, pi) {
        (SpreadRef::Doc(s), None) => (s == si).then(|| doc.parent_xf(loc)),
        (SpreadRef::Parent(_), Some(pi)) => {
            let top = doc.spread(loc.spread)?.items.get(*loc.path.first()?)?.id;
            let (xf, _) = crate::export::shown_parent_items(doc, si, pi).into_iter().find(|(_, it)| it.id == top)?;
            Some(xf * doc.parent_xf(loc))
        }
        _ => None,
    }
}

/// Whether the item at `loc` shows in the PDF: it is on an exported layer, neither it nor a
/// group around it is hidden, and it is not an inactive state of a multi-state object (a frame
/// draws all the states pasted into it). A link on a hidden item would cover nothing. A nonprinting item
/// on a document spread keeps its link: an object rasterized for its soft effects leaves a
/// nonprinting stand-in that carries the object's links (`link_stand_in` in the engine's PDF
/// flattening). Flattening leaves no stand-in on a parent spread, so a nonprinting parent item is
/// one the PDF does not draw, and it has no link.
fn shown(doc: &Document, loc: &ItemLoc) -> bool {
    shown_with(doc, loc, false)
}

/// [`shown`], and with `drawn` also false for an item the PDF does not draw because it, or a group
/// around it, is nonprinting, on a document spread as well: the frames an anchored table of contents
/// is anchored in must be drawn for it to be linked.
fn shown_with(doc: &Document, loc: &ItemLoc, drawn: bool) -> bool {
    let Some(sp) = doc.spread(loc.spread) else { return false };
    let mut children: Option<&[std::sync::Arc<designcraft_doc::Item>]> = None;
    let mut only: Option<usize> = None;
    for (depth, &i) in loc.path.iter().enumerate() {
        let item = match children {
            None => sp.items.get(i),
            Some(items) => items.get(i),
        };
        let Some(it) = item.filter(|_| only.is_none_or(|a| a == i)) else { return false };
        if it.hidden
            || (it.nonprinting && (drawn || matches!(loc.spread, SpreadRef::Parent(_))))
            || (depth == 0 && !doc.layer(it.layer).is_some_and(crate::export::layer_exported))
        {
            return false;
        }
        only = (!it.states.is_empty() && !it.has_nested_items()).then_some(it.active_state);
        children = Some(it.children());
    }
    true
}

/// The pages a link's rectangles are looked for on: the spread's own items (`None`), then each
/// page's parent items.
fn page_slots(doc: &Document, si: usize) -> impl Iterator<Item = Option<usize>> {
    let pages = doc.spreads.get(si).map_or(0, |sp| sp.pages.len());
    std::iter::once(None).chain((0..pages).map(Some))
}

/// Ranges of text, looked up by the range they overlap without going through all of them: a
/// threaded table of contents asks once for each of its lines, on each of its pages.
struct Spans {
    /// `(start, end, ordinal)`, by start.
    by_start: Vec<(usize, usize, usize)>,
    /// The furthest end among `by_start` up to and including each entry.
    reach: Vec<usize>,
}

impl Spans {
    fn new(ranges: impl Iterator<Item = std::ops::Range<usize>>) -> Self {
        let mut by_start: Vec<_> = ranges.enumerate().map(|(i, r)| (r.start, r.end, i)).collect();
        by_start.sort_unstable();
        let reach = by_start
            .iter()
            .scan(0, |far, r| {
                *far = r.1.max(*far);
                Some(*far)
            })
            .collect();
        Self { by_start, reach }
    }

    /// The first start and the last end among the ranges, if there are any.
    fn extent(&self) -> Option<(usize, usize)> {
        Some((self.by_start.first()?.0, *self.reach.last()?))
    }

    /// The ordinals of the ranges that end after `start` and start before `end`, in their order.
    fn overlapping(&self, start: usize, end: usize) -> Vec<usize> {
        let before = self.by_start.partition_point(|r| r.0 < end);
        let mut found: Vec<usize> = self
            .by_start
            .iter()
            .zip(&self.reach)
            .take(before)
            .rev()
            .take_while(|(_, far)| **far > start)
            .filter(|(r, _)| r.1 > start)
            .map(|(r, _)| r.2)
            .collect();
        found.sort_unstable();
        found
    }
}

/// A story's lines as one sheet draws them.
struct SheetLines {
    /// Each frame shown: its transform to the spread, its composition and its index there.
    frames: Vec<(Affine, std::sync::Arc<designcraft_compose::ComposedStory>, usize)>,
    /// `(index into frames, index of the line in its frame)`.
    lines: Vec<(usize, usize)>,
    /// The text each of `lines` covers.
    spans: Spans,
}

/// Whether the frame `fid`, anchored in the text of another story, is in the PDF: neither it nor a
/// group around it is hidden or nonprinting (its layer does not matter, the PDF draws an anchored
/// object with its host), and a frame that holds it is drawn, or is itself anchored and drawn.
/// `items` is [`Document::anchored_items`]. A link on a frame the PDF does not draw would cover
/// nothing.
fn anchored_shown(
    doc: &Document,
    cache: &designcraft_compose::Cache,
    items: &[(designcraft_doc::StoryId, &designcraft_doc::Item)],
    fid: designcraft_doc::ItemId,
    depth: usize,
) -> bool {
    /// How far hosts are followed, as the composer does.
    const MAX_HOSTS: usize = 8;
    /// Whether `fid` is `it` or inside it, and drawn with it.
    fn drawn_in(it: &designcraft_doc::Item, fid: designcraft_doc::ItemId) -> bool {
        crate::export::item_exported(it) && (it.id == fid || crate::export::drawn_children(it).any(|c| drawn_in(c, fid)))
    }
    fn holds(ft: &designcraft_compose::FrameText, fid: designcraft_doc::ItemId, depth: usize) -> bool {
        depth <= MAX_HOSTS
            && (ft.objects.iter().any(|o| drawn_in(&o.object.item, fid))
                || ft.notes.iter().any(|n| n.text.frames.first().is_some_and(|f| holds(f, fid, depth + 1)))
                || ft.tables.iter().flat_map(|t| &t.cells).any(|c| c.text.frames.first().is_some_and(|f| holds(f, fid, depth + 1))))
    }
    if depth > MAX_HOSTS {
        return false;
    }
    let Some((owner, _)) = items.iter().find(|(_, it)| it.id == fid) else { return false };
    cache.get(doc, *owner, None).frames.iter().filter(|ft| holds(ft, fid, 0)).any(|ft| match doc.find(ft.frame) {
        Some(loc) => shown_with(doc, &loc, true),
        None => anchored_shown(doc, cache, items, ft.frame, depth + 1),
    })
}

/// Where a frame of a [`PlacedFrames`] story is.
enum FramePlace {
    /// Among the items of a document spread.
    Item(ItemLoc),
    /// Anchored in other text, where that text's composition placed it.
    Anchored(designcraft_compose::Placement),
}

/// The frames of a story that all sit on document spreads or are anchored in text there, with
/// where each one is, found once for the whole export: a story threaded across many pages would
/// otherwise look for its frames among all the items again on each page.
struct PlacedFrames {
    composed: std::sync::Arc<designcraft_compose::ComposedStory>,
    /// By spread: each frame of the story on it as its index in `composed.frames` and its place.
    by_spread: HashMap<usize, Vec<(usize, FramePlace)>>,
}

impl PlacedFrames {
    /// `None` when the story has a frame on a parent page: those are looked for page by page.
    fn new(doc: &Document, cache: &designcraft_compose::Cache, story: designcraft_doc::StoryId) -> Option<Self> {
        let composed = cache.get(doc, story, None);
        let mut by_spread: HashMap<usize, Vec<(usize, FramePlace)>> = HashMap::new();
        let mut anchored = None;
        for (index, ft) in composed.frames.iter().enumerate() {
            let (spread, place) = match doc.find(ft.frame) {
                Some(loc) => (loc.spread, FramePlace::Item(loc)),
                None => match designcraft_compose::frame_placement_with(doc, story, ft.frame, &mut |host| cache.get(doc, host, None)) {
                    Some(p) if anchored_shown(doc, cache, anchored.get_or_insert_with(|| doc.anchored_items()), ft.frame, 0) => {
                        (p.spread, FramePlace::Anchored(p))
                    }
                    // Not placed, or not drawn: it has no lines to link.
                    _ => continue,
                },
            };
            let SpreadRef::Doc(si) = spread else {
                // An anchored frame on a parent page is not drawn on a document spread; a frame
                // of the story's own there is shown on several.
                if matches!(place, FramePlace::Item(_)) {
                    return None;
                }
                continue;
            };
            by_spread.entry(si).or_default().push((index, place));
        }
        Some(Self { composed, by_spread })
    }
}

/// `placed`: the story's frames, when they are known already (see [`PlacedFrames`]).
fn sheet_lines(
    doc: &Document,
    cache: &designcraft_compose::Cache,
    story: designcraft_doc::StoryId,
    si: usize,
    placed: Option<&PlacedFrames>,
) -> SheetLines {
    let mut frames = Vec::new();
    let mut lines = Vec::new();
    let mut ranges = Vec::new();
    let mut add = |m: Affine, cs: &std::sync::Arc<designcraft_compose::ComposedStory>, index: usize| {
        for (l, line) in cs.frames[index].lines.iter().enumerate() {
            lines.push((frames.len(), l));
            ranges.push(line.range.clone());
        }
        frames.push((m, cs.clone(), index));
    };
    if let Some(placed) = placed {
        for (index, place) in placed.by_spread.get(&si).into_iter().flatten() {
            match place {
                FramePlace::Item(loc) => {
                    let Some(it) = doc.item_at(loc) else { continue };
                    let Some(xf) = placed_on(doc, loc, si, None) else { continue };
                    add(xf * doc.text_xf(it), &placed.composed, *index);
                }
                FramePlace::Anchored(p) => {
                    let Some(it) = doc.anchored_item(placed.composed.frames[*index].frame) else { continue };
                    add(p.xf * doc.text_xf(it), &placed.composed, *index);
                }
            }
        }
        let spans = Spans::new(ranges.into_iter());
        return SheetLines { frames, lines, spans };
    }
    let first = doc.first_page_of_spread(si);
    let own = cache.get(doc, story, None);
    let on_parent = own.frames.iter().any(|ft| doc.find(ft.frame).is_some_and(|l| matches!(l.spread, SpreadRef::Parent(_))));
    for pi in page_slots(doc, si) {
        // Text on a parent page is composed for each page that shows it (its page numbers).
        let cs = match pi {
            None => own.clone(),
            Some(pi) if on_parent => cache.get(doc, story, Some(first + pi)),
            Some(_) => continue,
        };
        for (index, ft) in cs.frames.iter().enumerate() {
            let Some(it) = doc.item(ft.frame).or_else(|| doc.anchored_item(ft.frame)) else { continue };
            let m: Affine = match doc.find(ft.frame) {
                Some(loc) => {
                    let Some(xf) = placed_on(doc, &loc, si, pi) else { continue };
                    xf * doc.text_xf(it)
                }
                None => {
                    if pi.is_some() {
                        continue;
                    }
                    let Some(placement) = designcraft_compose::frame_placement_with(doc, story, ft.frame, &mut |host| cache.get(doc, host, None))
                    else {
                        continue;
                    };
                    if placement.spread != SpreadRef::Doc(si) {
                        continue;
                    }
                    placement.xf * doc.text_xf(it)
                }
            };
            add(m, &cs, index);
        }
    }
    let spans = Spans::new(ranges.into_iter());
    SheetLines { frames, lines, spans }
}

/// What one sheet's links look up in each story, gathered once rather than for every link.
#[derive(Default)]
struct SheetText {
    lines: HashMap<designcraft_doc::StoryId, SheetLines>,
    /// Where each story's paragraphs end.
    breaks: HashMap<designcraft_doc::StoryId, std::sync::Arc<[usize]>>,
}

impl SheetText {
    /// [`designcraft_doc::Story::para_at`], without reading the text again for every link.
    fn para_at(&mut self, st: &designcraft_doc::Story, pos: usize) -> usize {
        let breaks = self.breaks.entry(st.id).or_insert_with(|| st.text.match_indices('\n').map(|(i, _)| i).collect());
        breaks.partition_point(|b| *b < pos)
    }
}

/// Spread-space rectangles covered by a hyperlink source on spread `si`.
fn source_rects(doc: &Document, cache: &designcraft_compose::Cache, src: &HyperlinkSource, si: usize, text: &mut SheetText) -> Vec<Rect> {
    match src {
        HyperlinkSource::Item { id } => {
            let (Some(loc), Some(it)) = (doc.find(*id), doc.item(*id)) else { return vec![] };
            page_slots(doc, si).filter_map(|pi| placed_on(doc, &loc, si, pi)).map(|xf| xf.transform_rect_bbox(it.bounds())).collect()
        }
        HyperlinkSource::Text { story, start, end } => {
            let sheet = text.lines.entry(*story).or_insert_with(|| sheet_lines(doc, cache, *story, si, None));
            let mut out = Vec::new();
            for at in sheet.spans.overlapping(*start, *end) {
                let Some((f, l)) = sheet.lines.get(at) else { continue };
                let Some((m, cs, i)) = sheet.frames.get(*f) else { continue };
                let Some(l) = cs.frames.get(*i).and_then(|ft| ft.lines.get(*l)) else { continue };
                // Every glyph the source's characters produced, not only the ones that own
                // their bytes: the glyphs of generated text — a cross-reference's — all point
                // at the one marker character, and only the first of them owns it, so asking
                // for owned bytes measured the first letter and nothing else (#1446).
                //
                // The bullet or number a paragraph's list adds is not the paragraph's text,
                // but the composer gives it the first character's offset and no length, so a
                // link starting at that character took the label in and the rectangle
                // covered text outside the link. So `list_label` glyphs are left out, and so are the zero-length glyphs that are not
                // generated text (kenten marks, ruby, kashidas, tab leaders, a cluster's later glyphs): they
                // sit over or inside text that is counted already (noted in review).
                for (x0, x1) in visual_link_spans(l.glyphs.iter().filter_map(|g| {
                    // Decorative marks do not partition a text row. Generated cross-reference
                    // glyphs do count even when only their first glyph owns the source byte.
                    if g.list_label || (g.len == 0 && g.generated_text.is_none()) {
                        return None;
                    }
                    let stacked = cs.styles.get(g.style as usize).is_some_and(|style| style.warichu);
                    Some((link_row(stacked, g.y), g.x, g.x + g.adv, g.byte >= *start && g.byte < *end))
                })) {
                    let r = Rect::new(x0, l.baseline - l.ascent, x1, l.baseline + l.descent);
                    out.push(m.transform_rect_bbox(r));
                }
            }
            out
        }
    }
}

/// Selected horizontal spans, split by intervening unselected text, not by empty
/// letter spacing. The composer retains logical glyph order after bidi positioning;
/// sort the positioned text by row and x instead. Separate rows (warichu, for example)
/// must not act as separators for one another. Non-finite or zero-width glyphs cannot
/// define clickable coverage or a visible separator.
fn link_row(stacked: bool, y: f64) -> f64 {
    if stacked { y } else { 0.0 }
}

fn visual_link_spans(glyphs: impl Iterator<Item = (f64, f64, f64, bool)>) -> Vec<(f64, f64)> {
    let mut glyphs: Vec<_> = glyphs.filter(|(y, x0, x1, _)| y.is_finite() && x0.is_finite() && x1.is_finite() && x1 > x0).collect();
    glyphs.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut out = Vec::new();
    let mut first = 0;
    while first < glyphs.len() {
        let row = glyphs[first].0;
        let end = first + glyphs[first..].iter().take_while(|g| g.0 == row).count();
        let items = &glyphs[first..end];
        let selected = items.iter().filter(|g| g.3);
        let left = selected.clone().map(|g| g.1).fold(f64::INFINITY, f64::min);
        let right = selected.map(|g| g.2).fold(f64::NEG_INFINITY, f64::max);
        let mut cursor = left;
        // Subtract unselected advances even when they overlap selected glyphs. Prefer
        // a smaller clickable region over assigning another text cluster this link.
        for (_, x0, x1, _) in items.iter().filter(|g| !g.3) {
            if *x1 <= cursor || *x0 >= right {
                continue;
            }
            if *x0 > cursor {
                out.push((cursor, *x0));
            }
            cursor = cursor.max(*x1);
        }
        if cursor < right {
            out.push((cursor, right));
        }
        first = end;
    }
    out
}

#[cfg(test)]
mod visual_link_tests {
    use super::{link_row, visual_link_spans};

    #[test]
    fn bidi_selection_does_not_cover_intervening_unselected_text() {
        // Logical order differs from visual order: selected Hebrew at the right,
        // then a selected digit at the left, with unselected digits between them.
        let glyphs = [(0.0, 30.0, 40.0, true), (0.0, 0.0, 10.0, true), (0.0, 10.0, 20.0, false), (0.0, 20.0, 30.0, false)];
        assert_eq!(visual_link_spans(glyphs.into_iter()), [(0.0, 10.0), (30.0, 40.0)]);
    }

    #[test]
    fn letter_spacing_and_zero_width_marks_do_not_split_selected_text() {
        let glyphs = [(0.0, 0.0, 10.0, true), (0.0, 12.0, 22.0, true), (0.0, 11.0, 11.0, false)];
        assert_eq!(visual_link_spans(glyphs.into_iter()), [(0.0, 22.0)]);
    }

    #[test]
    fn baseline_shifted_unselected_text_is_still_a_separator() {
        let glyphs = [(link_row(false, 0.0), 0.0, 10.0, true), (link_row(false, -5.0), 10.0, 20.0, false), (link_row(false, 0.0), 20.0, 30.0, true)];
        assert_eq!(visual_link_spans(glyphs.into_iter()), [(0.0, 10.0), (20.0, 30.0)]);
    }

    #[test]
    fn overlapping_unselected_advance_is_not_clickable() {
        let glyphs = [(0.0, 0.0, 20.0, true), (0.0, 10.0, 15.0, false), (0.0, 15.0, 25.0, true)];
        assert_eq!(visual_link_spans(glyphs.into_iter()), [(0.0, 10.0), (15.0, 25.0)]);
    }

    #[test]
    fn another_text_row_is_not_a_separator() {
        let glyphs = [(0.0, 0.0, 10.0, true), (0.0, 20.0, 30.0, true), (link_row(true, 5.0), 10.0, 20.0, false)];
        assert_eq!(visual_link_spans(glyphs.into_iter()), [(0.0, 30.0)]);
    }
}

#[cfg(test)]
mod span_tests {
    use super::Spans;

    #[test]
    fn a_long_range_is_found_past_later_short_ones() {
        let spans = Spans::new([12..14, 0..100, 20..22, 30..32].into_iter());
        assert_eq!(spans.overlapping(31, 40), [1, 3]);
        assert_eq!(spans.overlapping(13, 21), [0, 1, 2]);
        assert!(spans.overlapping(100, 110).is_empty());
    }
}

/// Longest heading or table of contents line that is matched, in bytes: a longer one gets no link.
/// A real heading is nowhere near it; this stops a document from making the export copy and
/// compare a line as long as itself for each of its lines. The number of lines has no limit: the
/// work and what is held are proportional to the text the document already holds.
const MAX_TOC_LINE: usize = 4096;

/// The links from a table of contents' lines to their headings' pages. Not stored in the
/// document: derived at export, so a table made before this has them too.
#[derive(Default)]
pub(crate) struct TocLinks {
    /// In the order of the table of contents' text.
    links: Vec<Hyperlink>,
    /// The table of contents' story.
    story: Option<designcraft_doc::StoryId>,
    /// The spreads with a frame of the table of contents, when `placed`.
    spreads: HashSet<usize>,
    /// A frame of the table of contents is on a parent page, so any spread may show it.
    everywhere: bool,
    /// The table of contents' story, if none of its frames is on a parent page.
    placed: Option<PlacedFrames>,
    /// Where the table of contents' paragraphs end.
    breaks: std::sync::Arc<[usize]>,
}

impl TocLinks {
    /// The links on the text from `start` to `end`: those on the lines of one spread.
    fn between(&self, start: usize, end: usize) -> &[Hyperlink] {
        let text = |h: &Hyperlink| match h.source {
            HyperlinkSource::Text { start, end, .. } => (start, end),
            HyperlinkSource::Item { .. } => (0, 0),
        };
        let from = self.links.partition_point(|h| text(h).1 <= start);
        let to = self.links.partition_point(|h| text(h).0 < end);
        self.links.get(from..to.max(from)).unwrap_or_default()
    }
}

/// The page each text frame on a document spread is on, by the frame's id.
fn text_frame_pages(doc: &Document) -> HashMap<designcraft_doc::ItemId, usize> {
    fn walk<'a>(
        spread: &designcraft_doc::Spread,
        first: usize,
        items: impl Iterator<Item = &'a std::sync::Arc<designcraft_doc::Item>>,
        out: &mut HashMap<designcraft_doc::ItemId, usize>,
    ) {
        for it in items {
            if it.is_text_frame() {
                out.entry(it.id).or_insert_with(|| first + spread.page_at_x(it.bounds().center().x).unwrap_or(0));
            }
            walk(spread, first, it.children().iter(), out);
        }
    }
    let mut out = HashMap::new();
    let mut first = 0;
    for spread in &doc.spreads {
        walk(spread, first, spread.items.iter(), &mut out);
        first += spread.pages.len();
    }
    out
}

/// Whether the frame `frame`, or an item it is in, is the source of one of `sources`.
fn under_link(doc: &Document, frame: designcraft_doc::ItemId, sources: &HashSet<designcraft_doc::ItemId>) -> bool {
    let Some(loc) = doc.find(frame) else { return false };
    let Some(sp) = doc.spread(loc.spread) else { return false };
    let mut children: Option<&[std::sync::Arc<designcraft_doc::Item>]> = None;
    for &i in &loc.path {
        let Some(it) = children.map_or_else(|| sp.items.get(i), |items| items.get(i)) else { return false };
        if sources.contains(&it.id) {
            return true;
        }
        children = Some(it.children());
    }
    false
}

/// The text of the frames of `story` that a hyperlink with an item as its source covers: the
/// annotation of the link is the whole frame, so a line of the table in it can't be linked as well.
fn covered_by_item_links(doc: &Document, cache: &designcraft_compose::Cache, story: designcraft_doc::StoryId) -> Spans {
    let sources: HashSet<_> = doc
        .hyperlinks
        .iter()
        .filter_map(|h| match h.source {
            HyperlinkSource::Item { id } => Some(id),
            HyperlinkSource::Text { .. } => None,
        })
        .collect();
    if sources.is_empty() {
        return Spans::new(std::iter::empty());
    }
    let composed = cache.get(doc, story, None);
    Spans::new(composed.frames.iter().filter(|ft| under_link(doc, ft.frame, &sources)).map(|ft| ft.range.clone()))
}

/// A line is linked when it reads as the table of contents would write it for a heading now,
/// page number included: an edited or out-of-date line gets no link.
pub(crate) fn toc_links(doc: &Document, cache: &designcraft_compose::Cache) -> TocLinks {
    let mut out = TocLinks::default();
    let Some((toc, story)) = doc.toc.as_ref().and_then(|t| Some((t, doc.story(t.story)?))) else { return out };
    let mut entries = HashMap::new();
    for e in &toc.entries {
        entries.entry(e.style.as_str()).or_insert(e);
    }
    // Line as written → the pages of the headings that read so.
    let mut lines: HashMap<String, Vec<usize>> = HashMap::new();
    // The page each text frame on a spread is on, found once when the first heading asks: looking
    // each heading's frame up among the items would go through all of them for every heading.
    let mut frame_pages: Option<HashMap<designcraft_doc::ItemId, usize>> = None;
    for (sid, st) in &doc.stories {
        if *sid == toc.story || !st.paras.iter().any(|p| entries.contains_key(p.style.as_str())) {
            continue;
        }
        let composed = cache.get(doc, *sid, None);
        // The frames by the text they hold: a heading looks its frame up without going through the others.
        let frame_spans = Spans::new(composed.frames.iter().map(|f| f.range.clone()));
        let ranges = st.para_ranges();
        // A track-deleted heading still has its text but no place in the table of contents.
        let deleted = st.deleted_paras(&ranges);
        for ((range, para), deleted) in ranges.into_iter().zip(&st.paras).zip(deleted) {
            let Some(e) = entries.get(para.style.as_str()) else { continue };
            if deleted || range.len() > MAX_TOC_LINE {
                continue;
            }
            let Some(text) = st.text.get(range.clone()).map(designcraft_doc::toc_heading_text).filter(|t| !t.is_empty()) else { continue };
            let Some(frame) = frame_spans.overlapping(range.start, range.start + 1).first().and_then(|&at| composed.frames.get(at)) else { continue };
            let Some(&abs) = frame_pages.get_or_insert_with(|| text_frame_pages(doc)).get(&frame.frame) else { continue };
            let separator = e.separator.as_deref().unwrap_or("\t");
            let line = match e.page_number {
                TocPageNumber::After if toc.page_numbers => format!("{text}{separator}{}", doc.page_name(abs)),
                TocPageNumber::Before if toc.page_numbers => format!("{}{separator}{text}", doc.page_name(abs)),
                _ => text,
            };
            lines.entry(line).or_default().push(abs);
        }
    }
    for pages in lines.values_mut() {
        pages.sort_unstable_by(|a, b| b.cmp(a));
    }
    // A hyperlink the document already has on a line wins.
    let linked = Spans::new(doc.hyperlinks.iter().filter_map(|h| match h.source {
        HyperlinkSource::Text { story, start, end } if story == toc.story => Some(start..end),
        _ => None,
    }));
    // The text of the table's frames that a link of the document's own on the frame, or on a group
    // around it, covers.
    let covered = covered_by_item_links(doc, cache, toc.story);
    // What the PDF draws of the table's text: not what is track-deleted or hidden by its conditions.
    let drawn = doc.visible_spans(story);
    let title = usize::from(!toc.title.is_empty());
    for range in story.para_ranges().into_iter().skip(title) {
        if range.len() > MAX_TOC_LINE {
            continue;
        }
        // A line with text the PDF leaves out is drawn as something else than the table wrote, or
        // not at all: it is no more linked than an edited line, and takes no heading.
        let first = drawn.partition_point(|d| d.end <= range.start);
        if !drawn.get(first).is_some_and(|d| d.start <= range.start && d.end >= range.end) {
            continue;
        }
        let Some(written) = story.text.get(range.clone()) else { continue };
        let Some(pages) = lines.get_mut(written) else { continue };
        // Lines that read the same take their headings in page order, one each: a line beyond
        // the headings that read so is a copy, or a stale one, and has no link.
        let Some(page) = pages.pop() else { continue };
        // The document's own link replaces ours, but the line still stands for its heading.
        if !linked.overlapping(range.start, range.end).is_empty() || !covered.overlapping(range.start, range.end).is_empty() {
            continue;
        }
        out.links.push(Hyperlink {
            id: 0,
            name: written.trim().replace('\t', " "),
            source: HyperlinkSource::Text { story: toc.story, start: range.start, end: range.start + written.trim_end_matches('\n').len() },
            dest: HyperlinkDest::Page(page),
            visible: false,
        });
    }
    out.placed = PlacedFrames::new(doc, cache, toc.story);
    out.story = Some(toc.story);
    out.breaks = story.text.match_indices('\n').map(|(i, _)| i).collect();
    match &out.placed {
        Some(placed) => out.spreads = placed.by_spread.keys().copied().collect(),
        // A frame on a parent page is shown on any spread that uses the page.
        None => out.everywhere = true,
    }
    out
}

/// Link annotations for the sheet at `idx`; those on text come apart, with their paragraph.
pub(crate) fn annotations(
    doc: &Document,
    cache: &designcraft_compose::Cache,
    sheets: &[Sheet],
    idx: usize,
    toc: &TocLinks,
) -> (Vec<Annotation>, Vec<StoryLink>) {
    let sh = &sheets[idx];
    let mut out = Vec::new();
    let mut tagged = Vec::new();
    let mut text = SheetText::default();
    let mut toc_links: &[Hyperlink] = &[];
    if let Some(story) = toc.story.filter(|_| toc.everywhere || toc.spreads.contains(&sh.spread)) {
        // The table of contents' lines on this sheet, and the links on them, without going through
        // the table's other pages: a long table has hundreds of them.
        let sheet = sheet_lines(doc, cache, story, sh.spread, toc.placed.as_ref());
        toc_links = sheet.spans.extent().map_or(&[], |(start, end)| toc.between(start, end));
        text.lines.insert(story, sheet);
        text.breaks.insert(story, toc.breaks.clone());
    }
    for h in doc.hyperlinks.iter().chain(toc_links) {
        let rects = source_rects(doc, cache, &h.source, sh.spread, &mut text);
        if rects.is_empty() {
            continue;
        }
        let para = match &h.source {
            HyperlinkSource::Text { story, start, .. } => doc.story(*story).map(|st| (*story, text.para_at(st, (*start).min(st.len())))),
            HyperlinkSource::Item { .. } => None,
        };
        for r in rects {
            let r = r.intersect(sh.bleed);
            if r.width() <= 0.0 || r.height() <= 0.0 {
                continue;
            }
            let rect = krilla::geom::Rect::from_ltrb(
                (r.x0 - sh.media.x0) as f32,
                (r.y0 - sh.media.y0) as f32,
                (r.x1 - sh.media.x0) as f32,
                (r.y1 - sh.media.y0) as f32,
            );
            let Some(rect) = rect else { continue };
            let target = match &h.dest {
                HyperlinkDest::Url(u) => match allowed_link(u) {
                    Some(u) => Target::Action(Action::Link(LinkAction::new(u.to_string()))),
                    None => continue,
                },
                HyperlinkDest::Email(e) => Target::Action(Action::Link(LinkAction::new(format!("mailto:{e}")))),
                HyperlinkDest::Page(p) => match sheet_of_page(doc, sheets, *p) {
                    Some(i) => Target::Destination(XyzDestination::new(i, krilla::geom::Point::from_xy(0.0, 0.0)).into()),
                    None => continue,
                },
                // The page the anchor's text has landed on, as a cross-reference resolves it.
                HyperlinkDest::Anchor(a) => match cache.xref_index(doc).page_index(*a).and_then(|p| sheet_of_page(doc, sheets, p)) {
                    Some(i) => Target::Destination(XyzDestination::new(i, krilla::geom::Point::from_xy(0.0, 0.0)).into()),
                    None => continue,
                },
            };
            let a = Annotation::new_link(LinkAnnotation::new(rect, target), Some(h.name.clone()));
            match para {
                Some(key) => tagged.push((a, key)),
                None => out.push(a),
            }
        }
    }
    // Buttons: their bounds act on release.
    let here = doc.spreads.get(sh.spread).and_then(|sp| {
        let first = doc.spreads[..sh.spread].iter().map(|s| s.pages.len()).sum::<usize>();
        sp.pages.iter().position(|p| p.bounds().intersect(sh.trim).area() > 0.0).map(|i| first + i)
    });
    for (xf, it) in crate::export::exported_items(doc, sh.spread) {
        let Some(action) = &it.button else { continue };
        let r = xf.transform_rect_bbox(it.bounds()).intersect(sh.bleed);
        let rect = krilla::geom::Rect::from_ltrb(
            (r.x0 - sh.media.x0) as f32,
            (r.y0 - sh.media.y0) as f32,
            (r.x1 - sh.media.x0) as f32,
            (r.y1 - sh.media.y0) as f32,
        );
        let Some(rect) = rect.filter(|_| r.width() > 0.0 && r.height() > 0.0) else { continue };
        use designcraft_doc::ButtonAction as B;
        let total = doc.page_count();
        let page = match action {
            B::GoToUrl { url } => {
                let Some(url) = allowed_link(url) else { continue };
                out.push(Annotation::new_link(
                    LinkAnnotation::new(rect, Target::Action(Action::Link(LinkAction::new(url.to_string())))),
                    Some(it.name.clone()),
                ));
                continue;
            }
            B::GoToPage { page } => Some(page.to_owned()),
            B::GoToFirstPage => Some(0),
            B::GoToLastPage => total.checked_sub(1),
            B::GoToNextPage => here.map(|h| h + 1).filter(|p| *p < total),
            B::GoToPreviousPage => here.and_then(|h| h.checked_sub(1)),
        };
        let Some(i) = page.and_then(|p| sheet_of_page(doc, sheets, p)) else { continue };
        let target = Target::Destination(XyzDestination::new(i, krilla::geom::Point::from_xy(0.0, 0.0)).into());
        out.push(Annotation::new_link(LinkAnnotation::new(rect, target), Some(it.name.clone())));
    }
    // Cross-references link to their destination's page.
    if doc.stories.values().any(|st| !st.xrefs.is_empty()) {
        let index = cache.xref_index(doc);
        for st in doc.stories.values().filter(|st| !st.xrefs.is_empty()) {
            for ((pos, _), x) in st.text.match_indices(designcraft_doc::XREF_MARK).zip(&st.xrefs) {
                let Some(i) = index.page_index(x.target).and_then(|p| sheet_of_page(doc, sheets, p)) else { continue };
                let src = HyperlinkSource::Text { story: st.id, start: pos, end: pos + designcraft_doc::XREF_MARK.len_utf8() };
                for r in source_rects(doc, cache, &src, sh.spread, &mut text) {
                    let r = r.intersect(sh.bleed);
                    let rect = krilla::geom::Rect::from_ltrb(
                        (r.x0 - sh.media.x0) as f32,
                        (r.y0 - sh.media.y0) as f32,
                        (r.x1 - sh.media.x0) as f32,
                        (r.y1 - sh.media.y0) as f32,
                    );
                    let Some(rect) = rect.filter(|_| r.width() > 0.0 && r.height() > 0.0) else { continue };
                    let target = Target::Destination(XyzDestination::new(i, krilla::geom::Point::from_xy(0.0, 0.0)).into());
                    tagged.push((
                        Annotation::new_link(LinkAnnotation::new(rect, target), Some(format!("Cross-reference: {}", x.format))),
                        (st.id, text.para_at(st, pos)),
                    ));
                }
            }
        }
    }
    (out, tagged)
}

/// The document outline from the bookmarks (bookmarks to pages that weren't exported are skipped).
pub(crate) fn outline(doc: &Document, sheets: &[Sheet]) -> Option<Outline> {
    fn node(doc: &Document, sheets: &[Sheet], b: &Bookmark) -> Option<OutlineNode> {
        let i = sheet_of_page(doc, sheets, b.page)?;
        let mut n = OutlineNode::new(b.name.clone(), XyzDestination::new(i, krilla::geom::Point::from_xy(0.0, 0.0)));
        for c in &b.children {
            if let Some(cn) = node(doc, sheets, c) {
                n.push_child(cn);
            }
        }
        Some(n)
    }
    if doc.bookmarks.is_empty() {
        return None;
    }
    let mut o = Outline::new();
    for b in &doc.bookmarks {
        if let Some(n) = node(doc, sheets, b) {
            o.push_child(n);
        }
    }
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::allowed_link;

    #[test]
    fn only_web_and_mail_schemes_become_link_annotations() {
        for ok in ["https://example.com", "HTTP://example.com", "mailto:a@b.example"] {
            assert_eq!(allowed_link(ok), Some(ok));
        }
        for bad in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "data:text/html,x",
            "file:///etc/passwd",
            "ftp://example.com",
            "vbscript:x",
            "example.com",
            "",
        ] {
            assert_eq!(allowed_link(bad), None, "{bad}");
        }
    }
}
