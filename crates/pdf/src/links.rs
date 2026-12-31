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

/// The output sheet that shows each page, found once for a whole export: a table of contents has a
/// link for each of its lines, and looking the sheet of a link's page up among the pages and the
/// sheets would go through them all for every link.
pub(crate) struct PageSheets(Vec<Option<usize>>);

impl PageSheets {
    pub(crate) fn new(doc: &Document, sheets: &[Sheet]) -> Self {
        let mut by_spread: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, sh) in sheets.iter().enumerate() {
            by_spread.entry(sh.spread).or_default().push(i);
        }
        let mut pages = Vec::new();
        for (si, spread) in doc.spreads.iter().enumerate() {
            let here = by_spread.get(&si).map_or(&[][..], Vec::as_slice);
            for page in &spread.pages {
                let center = page.bounds().center();
                // The first sheet of the spread that holds the page.
                pages.push(here.iter().copied().find(|&i| sheets[i].trim.x0 <= center.x && center.x <= sheets[i].trim.x1));
            }
        }
        Self(pages)
    }

    /// Index of the output sheet showing absolute page `abs`; `None` for a page that isn't exported.
    pub(crate) fn sheet_of_page(&self, abs: usize) -> Option<usize> {
        self.0.get(abs).copied().flatten()
    }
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

struct SheetFrame {
    transform: Affine,
    composed: std::sync::Arc<designcraft_compose::ComposedStory>,
    index: usize,
    on_path: bool,
    /// The frame's own bounds, in spread space.
    bounds: Rect,
    /// Where the frames around it cut it off ([`heading::enclosing_clip`]).
    clip: heading::Clip,
}

/// A story's lines as one sheet draws them.
struct SheetLines {
    frames: Vec<SheetFrame>,
    /// `(index into frames, index of the line in its frame)`.
    lines: Vec<(usize, usize)>,
    /// The text each of `lines` covers.
    spans: Spans,
}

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

/// The frames of other stories that hold the frame `fid`, anchored in their text. `items` is
/// [`Document::anchored_items`].
fn anchored_hosts(
    doc: &Document,
    cache: &designcraft_compose::Cache,
    items: &[(designcraft_doc::StoryId, &designcraft_doc::Item)],
    fid: designcraft_doc::ItemId,
) -> Vec<designcraft_doc::ItemId> {
    let Some((owner, _)) = items.iter().find(|(_, it)| it.id == fid) else { return Vec::new() };
    cache.get(doc, *owner, None).frames.iter().filter(|ft| holds(ft, fid, 0)).map(|ft| ft.frame).collect()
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
    depth <= MAX_HOSTS
        && anchored_hosts(doc, cache, items, fid).into_iter().any(|host| match doc.find(host) {
            Some(loc) => shown_with(doc, &loc, true),
            None => anchored_shown(doc, cache, items, host, depth + 1),
        })
}

/// Whether a frame with pasted-in items is around the frame `fid`, anchored in the text of another
/// story, or around a frame that holds it: how much of an anchored object it cuts off is not measured.
fn anchored_clipped(
    doc: &Document,
    cache: &designcraft_compose::Cache,
    items: &[(designcraft_doc::StoryId, &designcraft_doc::Item)],
    fid: designcraft_doc::ItemId,
    depth: usize,
) -> bool {
    items.iter().any(|(_, it)| it.has_nested_items() && it.children().iter().any(|child| drawn_in(child, fid)))
        || (depth <= MAX_HOSTS
            && anchored_hosts(doc, cache, items, fid).into_iter().any(|host| match doc.find(host) {
                Some(loc) => !matches!(heading::enclosing_clip(doc, &loc), heading::Clip::Open),
                None => anchored_clipped(doc, cache, items, host, depth + 1),
            }))
}

/// Whether the item at `loc`, or an item it is in, is the source of one of `sources`: a hyperlink
/// on it covers the item's whole bounds.
fn loc_under_link(doc: &Document, loc: &ItemLoc, sources: &HashSet<designcraft_doc::ItemId>) -> bool {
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

/// [`loc_under_link`] for the frame `fid`, anchored in the text of another story: a link on a
/// frame that holds it, or on a group around that frame, covers it.
fn anchored_under_link(
    doc: &Document,
    cache: &designcraft_compose::Cache,
    items: &[(designcraft_doc::StoryId, &designcraft_doc::Item)],
    fid: designcraft_doc::ItemId,
    sources: &HashSet<designcraft_doc::ItemId>,
    depth: usize,
) -> bool {
    depth <= MAX_HOSTS
        && anchored_hosts(doc, cache, items, fid).into_iter().any(|host| match doc.find(host) {
            Some(loc) => loc_under_link(doc, &loc, sources),
            None => anchored_under_link(doc, cache, items, host, sources, depth + 1),
        })
}

/// Where each of `wanted` is among the items of the spreads and the parent pages, in one pass: a
/// lookup by [`Document::find`] goes through the items from the first for each of them.
fn locate(doc: &Document, wanted: &HashSet<designcraft_doc::ItemId>) -> HashMap<designcraft_doc::ItemId, ItemLoc> {
    fn walk<'a>(
        items: impl Iterator<Item = &'a std::sync::Arc<designcraft_doc::Item>>,
        wanted: &HashSet<designcraft_doc::ItemId>,
        spread: SpreadRef,
        path: &mut Vec<usize>,
        out: &mut HashMap<designcraft_doc::ItemId, ItemLoc>,
    ) {
        for (i, it) in items.enumerate() {
            path.push(i);
            if wanted.contains(&it.id) {
                out.entry(it.id).or_insert_with(|| ItemLoc { spread, path: path.clone() });
            }
            walk(it.children().iter(), wanted, spread, path, out);
            path.pop();
        }
    }
    let mut out = HashMap::new();
    for r in doc.spread_refs() {
        if let Some(sp) = doc.spread(r) {
            walk(sp.items.iter(), wanted, r, &mut Vec::new(), &mut out);
        }
    }
    out
}

/// Where a frame of a [`PlacedFrames`] story is.
enum FramePlace {
    /// Among the items of a document spread.
    Item(ItemLoc),
    /// Anchored in other text, where that text's composition placed it.
    Anchored(designcraft_compose::Placement),
}

/// The frames of a story that sit on document spreads or are anchored in text there, with where
/// each one is, found once for the whole export: a story threaded across many pages would
/// otherwise look for its frames among all the items again on each page.
struct PlacedFrames {
    composed: std::sync::Arc<designcraft_compose::ComposedStory>,
    /// By spread: each frame of the story on it as its index in `composed.frames`, its place, and
    /// whether the PDF draws it there (an anchored frame is drawn with its host).
    by_spread: HashMap<usize, Vec<(usize, FramePlace, bool)>>,
    /// The text of the frames that the PDF does not draw: hidden, on a layer that is not exported,
    /// in a hidden group, anchored where nothing is drawn, or anchored on a parent page. Also of
    /// those cut off in a way their geometry does not tell: they get no generated link either.
    undrawn: Spans,
    /// The text of the frames that a hyperlink of the document's has as its source, or a group or
    /// frame around them does: the link covers them.
    covered: Spans,
    /// The text of the frames the PDF prints, and of those on a spread that are nonprinting: these
    /// keep their links, but their text is not on the page.
    printed: Spans,
    nonprinting: Spans,
    /// A frame of the story's own is on a parent page: those are looked for page by page.
    on_parent: bool,
    /// An anchored frame on a spread is not drawn there.
    anchored_undrawn: bool,
}

impl PlacedFrames {
    /// `sources`: the items that hyperlinks of the document have as their source.
    fn new(doc: &Document, cache: &designcraft_compose::Cache, story: designcraft_doc::StoryId, sources: &HashSet<designcraft_doc::ItemId>) -> Self {
        let composed = cache.get(doc, story, None);
        let mut locs = locate(doc, &composed.frames.iter().map(|ft| ft.frame).collect());
        let mut by_spread: HashMap<usize, Vec<(usize, FramePlace, bool)>> = HashMap::new();
        let (mut undrawn, mut covered) = (Vec::new(), Vec::new());
        let (mut printed, mut nonprinting) = (Vec::new(), Vec::new());
        let (mut on_parent, mut anchored_undrawn) = (false, false);
        // The anchored items, looked for when the first anchored frame is met.
        let mut anchored: Option<Vec<(designcraft_doc::StoryId, &designcraft_doc::Item)>> = None;
        for (index, ft) in composed.frames.iter().enumerate() {
            let range = ft.range.clone();
            let Some(loc) = locs.remove(&ft.frame) else {
                let items = anchored.get_or_insert_with(|| doc.anchored_items());
                match designcraft_compose::frame_placement_with(doc, story, ft.frame, &mut |host| cache.get(doc, host, None)) {
                    // An anchored frame on a parent page is not drawn on a document spread.
                    Some(p) if matches!(p.spread, SpreadRef::Doc(_)) => {
                        let SpreadRef::Doc(si) = p.spread else { continue };
                        let drawn = anchored_shown(doc, cache, items, ft.frame, 0);
                        anchored_undrawn |= !drawn;
                        if drawn && !anchored_clipped(doc, cache, items, ft.frame, 0) {
                            printed.push(range.clone());
                        } else {
                            undrawn.push(range.clone());
                        }
                        if !sources.is_empty() && anchored_under_link(doc, cache, items, ft.frame, sources, 0) {
                            covered.push(range);
                        }
                        by_spread.entry(si).or_default().push((index, FramePlace::Anchored(p), drawn));
                    }
                    // Not placed, or on a parent page: it has no lines to link.
                    _ => undrawn.push(range),
                }
                continue;
            };
            // A parent page's frames are not placed page by page here, so no clip of theirs is measured.
            let unclear = match heading::enclosing_clip(doc, &loc) {
                heading::Clip::Open => false,
                heading::Clip::Rect(_) => matches!(loc.spread, SpreadRef::Parent(_)),
                heading::Clip::Unresolved => true,
            };
            if unclear || !shown(doc, &loc) {
                undrawn.push(range.clone());
            } else if shown_with(doc, &loc, true) {
                printed.push(range.clone());
            } else {
                nonprinting.push(range.clone());
            }
            if !sources.is_empty() && loc_under_link(doc, &loc, sources) {
                covered.push(range);
            }
            match loc.spread {
                SpreadRef::Doc(si) => by_spread.entry(si).or_default().push((index, FramePlace::Item(loc), true)),
                // A frame of the story's own there is shown on several spreads.
                SpreadRef::Parent(_) => on_parent = true,
            }
        }
        // A frame that holds no text says nothing about a row around it.
        let held = |ranges: Vec<std::ops::Range<usize>>| Spans::new(ranges.into_iter().filter(|r| !r.is_empty()));
        Self {
            composed,
            by_spread,
            undrawn: held(undrawn),
            covered: Spans::new(covered.into_iter()),
            printed: held(printed),
            nonprinting: held(nonprinting),
            on_parent,
            anchored_undrawn,
        }
    }
}

/// `placed`: the story's frames, when they are known already (see [`PlacedFrames`]). With
/// `drawn_only`, the anchored frames the PDF does not draw are left out.
fn sheet_lines(
    doc: &Document,
    cache: &designcraft_compose::Cache,
    story: designcraft_doc::StoryId,
    si: usize,
    placed: Option<&PlacedFrames>,
    drawn_only: bool,
) -> SheetLines {
    let mut frames = Vec::new();
    let mut lines = Vec::new();
    let mut ranges = Vec::new();
    let mut add =
        |xf: Affine, cs: &std::sync::Arc<designcraft_compose::ComposedStory>, index: usize, item: &designcraft_doc::Item, clip: heading::Clip| {
            for (l, line) in cs.frames[index].lines.iter().enumerate() {
                lines.push((frames.len(), l));
                ranges.push(line.range.clone());
            }
            frames.push(SheetFrame {
                transform: xf * doc.text_xf(item),
                bounds: xf.transform_rect_bbox(item.bounds()),
                clip,
                composed: cs.clone(),
                index,
                on_path: item.text_frame().is_some_and(|frame| frame.options.path.is_some()),
            });
        };
    if let Some(placed) = placed {
        for (index, place, _) in placed.by_spread.get(&si).into_iter().flatten().filter(|(_, _, drawn)| *drawn || !drawn_only) {
            match place {
                FramePlace::Item(loc) => {
                    let Some(it) = doc.item_at(loc) else { continue };
                    let Some(xf) = placed_on(doc, loc, si, None) else { continue };
                    add(xf, &placed.composed, *index, it, heading::enclosing_clip(doc, loc));
                }
                FramePlace::Anchored(p) => {
                    let Some(it) = doc.anchored_item(placed.composed.frames[*index].frame) else { continue };
                    add(p.xf, &placed.composed, *index, it, heading::Clip::Open);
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
                    xf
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
                    placement.xf
                }
            };
            add(m, &cs, index, it, heading::Clip::Open);
        }
    }
    let spans = Spans::new(ranges.into_iter());
    SheetLines { frames, lines, spans }
}

/// Whether the rectangle `row`, drawn through `xf`, and `target` share some area. The boxes are
/// compared both ways round: a turned or sheared row's box alone reaches further than the row.
fn overlaps(xf: Affine, row: Rect, target: Rect) -> bool {
    let shared = |a: Rect, b: Rect| {
        let both = a.intersect(b);
        both.width() > 0. && both.height() > 0.
    };
    let det = xf.determinant();
    det.is_finite() && det.abs() > 1e-12 && shared(xf.transform_rect_bbox(row), target) && shared(row, xf.inverse().transform_rect_bbox(target))
}

/// The text of a table's lines on document spreads that no exported page shows: the page is left
/// out of the export, or the line is off the pages or cut off by a frame around its own.
/// `areas`: what each exported spread's sheets show (the bleed, or the slug area when included).
fn unexported(
    doc: &Document,
    cache: &designcraft_compose::Cache,
    story: designcraft_doc::StoryId,
    placed: &PlacedFrames,
    areas: &HashMap<usize, Vec<Rect>>,
) -> Spans {
    let mut out = Vec::new();
    for &si in placed.by_spread.keys() {
        let sheet = sheet_lines(doc, cache, story, si, Some(placed), true);
        let areas = areas.get(&si).map_or(&[][..], Vec::as_slice);
        for &(f, l) in &sheet.lines {
            let Some(frame) = sheet.frames.get(f) else { continue };
            let Some(line) = frame.composed.frames.get(frame.index).and_then(|ft| ft.lines.get(l)) else { continue };
            let clip = match frame.clip {
                heading::Clip::Rect(clip) => Some(clip),
                _ => None,
            };
            // A path's lines are not where their baselines say: its frame stands for them.
            let (xf, row) = if frame.on_path {
                (Affine::IDENTITY, frame.bounds)
            } else {
                (frame.transform, Rect::new(line.x0, line.baseline - line.ascent, line.x1, line.baseline + line.descent).abs())
            };
            let seen = areas.iter().any(|area| overlaps(xf, row, clip.map_or(*area, |c| c.intersect(*area))));
            // A stroke cut to outside the letters may show nothing of a row the clip crosses.
            let cut_through = !frame.on_path
                && clip.is_some_and(|c| {
                    let b = xf.transform_rect_bbox(row);
                    (b.x0 < c.x0 || b.y0 < c.y0 || b.x1 > c.x1 || b.y1 > c.y1)
                        && heading::outside_stroke_only_line(&frame.composed, line, &line.range)
                });
            if !line.range.is_empty() && (!seen || cut_through) {
                out.push(line.range.clone());
            }
        }
    }
    Spans::new(out.into_iter())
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
fn source_rects(
    doc: &Document,
    cache: &designcraft_compose::Cache,
    src: &HyperlinkSource,
    si: usize,
    text: &mut SheetText,
    synthesized: bool,
) -> Vec<Rect> {
    match src {
        HyperlinkSource::Item { id } => {
            let (Some(loc), Some(it)) = (doc.find(*id), doc.item(*id)) else { return vec![] };
            page_slots(doc, si).filter_map(|pi| placed_on(doc, &loc, si, pi)).map(|xf| xf.transform_rect_bbox(it.bounds())).collect()
        }
        HyperlinkSource::Text { story, start, end } => {
            let sheet = text.lines.entry(*story).or_insert_with(|| sheet_lines(doc, cache, *story, si, None, false));
            let mut out = Vec::new();
            for at in sheet.spans.overlapping(*start, *end) {
                let Some((f, l)) = sheet.lines.get(at) else { continue };
                let Some(frame) = sheet.frames.get(*f) else { continue };
                // The path painter places glyph outlines along the path. The horizontal
                // advances below would put a generated link away from the painted row.
                if synthesized && frame.on_path {
                    continue;
                }
                let cs = &frame.composed;
                let Some(l) = cs.frames.get(frame.index).and_then(|ft| ft.lines.get(*l)) else { continue };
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
                    out.push(frame.transform.transform_rect_bbox(r));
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

mod heading;

/// A TOC row gets a generated link only if its full text (including any displayed page
/// number) identifies exactly one heading. Row order and the number of copies are irrelevant.
pub(crate) fn toc_links(ex: &crate::export::Exporter, sheets: &[Sheet], index: &PageSheets) -> Vec<TocLinks> {
    // PDF/X allows no link annotations on the page.
    if ex.opts.standard.is_pdfx() {
        return Vec::new();
    }
    let doc = ex.doc;
    let toc_stories: HashSet<_> = doc.tocs.iter().map(|toc| toc.story).collect();
    let frame_pages = std::cell::OnceCell::new();
    let mut clips = heading::AncestorClips::default();
    let mut areas: HashMap<usize, Vec<Rect>> = HashMap::new();
    for sheet in sheets {
        areas.entry(sheet.spread).or_default().push(sheet.shown());
    }
    doc.tocs
        .iter()
        .map(|toc| {
            links_for_toc(doc, ex.cache, toc, &toc_stories, &areas, &mut clips, || {
                frame_pages.get_or_init(|| heading::Headings::new(ex, sheets, index))
            })
        })
        .collect()
}

fn links_for_toc<'a>(
    doc: &Document,
    cache: &designcraft_compose::Cache,
    toc: &designcraft_doc::Toc,
    toc_stories: &HashSet<designcraft_doc::StoryId>,
    areas: &HashMap<usize, Vec<Rect>>,
    clips: &mut heading::AncestorClips<'a>,
    headings: impl Fn() -> &'a heading::Headings<'a>,
) -> TocLinks {
    let mut out = TocLinks::default();
    // A heading unique here can also occur in another chapter with the same page label.
    if !toc.scope.is_current_document() {
        return out;
    }
    let Some(story) = doc.story(toc.story) else { return out };
    let mut entries = HashMap::new();
    for e in &toc.entries {
        entries.entry(e.style.as_str()).or_insert(e);
    }
    // A second heading makes the key ambiguous, even if it is on the same page.
    let mut lines: HashMap<String, Option<usize>> = HashMap::new();
    // The page each text frame on a spread is on, found once when the first heading asks: looking
    // each heading's frame up among the items would go through all of them for every heading.
    for (sid, st) in &doc.stories {
        if toc_stories.contains(sid) || !st.paras.iter().any(|p| entries.contains_key(p.style.as_str())) {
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
            if deleted {
                continue;
            }
            // Apply the same length limit as for rows, after normalization. A long
            // heading that formats as a short row still counts as a match.
            let Some(text) = st.text.get(range.clone()).map(designcraft_doc::toc_heading_text).filter(|t| !t.is_empty() && t.len() <= MAX_TOC_LINE)
            else {
                continue;
            };
            let Some(frame) = frame_spans.overlapping(range.start, range.start + 1).first().and_then(|&at| composed.frames.get(at)) else { continue };
            let frame_pages = headings();
            let Some(placement) = frame_pages.pages.get(&frame.frame) else { continue };
            let abs = placement.local;
            let separator = e.separator.as_deref().unwrap_or("\t");
            let line = match e.page_number {
                TocPageNumber::After if toc.page_numbers => format!("{text}{separator}{}", doc.page_name(abs)),
                TocPageNumber::Before if toc.page_numbers => format!("{}{separator}{text}", doc.page_name(abs)),
                _ => text,
            };
            lines
                .entry(line)
                .and_modify(|page| *page = None)
                .or_insert_with(|| frame_pages.destination(doc, clips, placement, &composed, &frame_spans, range));
        }
    }
    // A hyperlink the document already has on a line wins.
    let linked = Spans::new(doc.hyperlinks.iter().filter_map(|h| match h.source {
        HyperlinkSource::Text { story, start, end } if story == toc.story => Some(start..end),
        _ => None,
    }));
    // Where the table's frames are, which of them the PDF draws, and which an explicit link covers.
    let sources: HashSet<_> = doc
        .hyperlinks
        .iter()
        .filter_map(|h| match h.source {
            HyperlinkSource::Item { id } => Some(id),
            HyperlinkSource::Text { .. } => None,
        })
        .collect();
    let placed = PlacedFrames::new(doc, cache, toc.story, &sources);
    let unexported = unexported(doc, cache, toc.story, &placed, areas);
    // What the PDF draws of the table's text: not what is track-deleted or hidden by its conditions.
    let shown_text = doc.visible_spans(story);
    let title = story.toc_title_range(&toc.title);
    for range in story.para_ranges() {
        // Paragraph ranges omit the break, which may be all that remains of the title marker.
        let paragraph_end = range.end + usize::from(range.end < story.len());
        if range.len() > MAX_TOC_LINE || (!title.is_empty() && range.start < title.end && title.start < paragraph_end) {
            continue;
        }
        let Some(written) = story.text.get(range.clone()) else { continue };
        let Some(&Some(page)) = lines.get(written) else { continue };
        // A line with text the PDF leaves out is drawn as something else than the table wrote, or
        // not at all: it is no more linked than an edited line, and takes no heading.
        let first = shown_text.partition_point(|d| d.end <= range.start);
        if !shown_text.get(first).is_some_and(|d| d.start <= range.start && d.end >= range.end) {
            continue;
        }
        // The whole line must be drawn: none of it overset, in a frame the PDF does not draw or on a
        // page it does not have. Nor partly in a nonprinting frame and partly printed.
        let touches = |spans: &Spans| !spans.overlapping(range.start, range.end).is_empty();
        if placed.composed.overset_at.is_some_and(|at| at < range.end)
            || touches(&placed.undrawn)
            || touches(&unexported)
            || (touches(&placed.nonprinting) && touches(&placed.printed))
        {
            continue;
        }
        // A document hyperlink already covers this row.
        if !linked.overlapping(range.start, range.end).is_empty() || !placed.covered.overlapping(range.start, range.end).is_empty() {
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
    out.story = Some(toc.story);
    out.breaks = story.text.match_indices('\n').map(|(i, _)| i).collect();
    out.everywhere = placed.on_parent;
    out.spreads = placed.by_spread.keys().copied().collect();
    out.placed = Some(placed);
    out
}

/// Link annotations for the sheet at `idx`; those on text come apart, with their paragraph.
/// `buttons_as_fields`: buttons are written as fields with their actions, so they get no link.
pub(crate) fn annotations(
    doc: &Document,
    cache: &designcraft_compose::Cache,
    sheets: &[Sheet],
    idx: usize,
    toc: &[TocLinks],
    pages: &PageSheets,
    buttons_as_fields: bool,
) -> (Vec<Annotation>, Vec<StoryLink>) {
    let sh = &sheets[idx];
    let mut out = Vec::new();
    let mut tagged = Vec::new();
    let mut text = SheetText::default();
    let mut toc_links = Vec::new();
    let mut toc_text = SheetText::default();
    for toc in toc.iter().filter(|toc| toc.everywhere || toc.spreads.contains(&sh.spread)) {
        let Some(story) = toc.story else { continue };
        // The text on this spread bounds the link search in each table's story.
        let placed = toc.placed.as_ref().filter(|p| !p.on_parent);
        let sheet = sheet_lines(doc, cache, story, sh.spread, placed, false);
        if let Some((start, end)) = sheet.spans.extent() {
            toc_links.extend(toc.between(start, end));
        }
        // Explicit links and cross-references keep using the normal story lines.
        // Generated links omit anchored frames whose host the PDF does not draw.
        if placed.is_some_and(|p| p.anchored_undrawn) {
            toc_text.lines.insert(story, sheet_lines(doc, cache, story, sh.spread, placed, true));
            toc_text.breaks.insert(story, toc.breaks.clone());
        }
        text.lines.insert(story, sheet);
        text.breaks.insert(story, toc.breaks.clone());
    }
    for (synthesized, h) in doc.hyperlinks.iter().map(|h| (false, h)).chain(toc_links.into_iter().map(|h| (true, h))) {
        let lines = match h.source {
            HyperlinkSource::Text { story, .. } if synthesized && toc_text.lines.contains_key(&story) => &mut toc_text,
            _ => &mut text,
        };
        let rects = source_rects(doc, cache, &h.source, sh.spread, lines, synthesized);
        if rects.is_empty() {
            continue;
        }
        let para = match &h.source {
            HyperlinkSource::Text { story, start, .. } => doc.story(*story).map(|st| (*story, text.para_at(st, (*start).min(st.len())))),
            HyperlinkSource::Item { .. } => None,
        };
        for r in rects {
            let r = r.intersect(sh.shown());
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
                HyperlinkDest::Page(p) => match pages.sheet_of_page(*p) {
                    Some(i) => Target::Destination(XyzDestination::new(i, krilla::geom::Point::from_xy(0.0, 0.0)).into()),
                    None => continue,
                },
                // The page the anchor's text has landed on, as a cross-reference resolves it.
                HyperlinkDest::Anchor(a) => match cache.xref_index(doc).page_index(*a).and_then(|p| pages.sheet_of_page(p)) {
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
    // Buttons: their bounds act on release, with the first page or URL action that resolves.
    let mut reported = None;
    for (xf, it) in crate::export::exported_items(doc, sh.spread) {
        let Some(b) = it.button.as_ref().filter(|_| !buttons_as_fields && it.form_field.is_none()) else { continue };
        let reported = reported.get_or_insert_with(|| crate::forms::actions::reported(doc));
        let Some((action, page)) = crate::forms::actions::link_action(doc, sheets, idx, it.id, b, reported) else { continue };
        let r = xf.transform_rect_bbox(it.bounds()).intersect(sh.shown());
        let rect = krilla::geom::Rect::from_ltrb(
            (r.x0 - sh.media.x0) as f32,
            (r.y0 - sh.media.y0) as f32,
            (r.x1 - sh.media.x0) as f32,
            (r.y1 - sh.media.y0) as f32,
        );
        let Some(rect) = rect.filter(|_| r.width() > 0.0 && r.height() > 0.0) else { continue };
        let target = match (action, page) {
            (designcraft_doc::ButtonAction::GoToUrl { url }, _) => Target::Action(Action::Link(LinkAction::new(url.to_string()))),
            (_, Some(i)) => Target::Destination(XyzDestination::new(i, krilla::geom::Point::from_xy(0.0, 0.0)).into()),
            (_, None) => continue,
        };
        out.push(Annotation::new_link(LinkAnnotation::new(rect, target), Some(it.name.clone())));
    }
    // Cross-references link to their destination's page.
    if doc.stories.values().any(|st| !st.xrefs.is_empty()) {
        let index = cache.xref_index(doc);
        for st in doc.stories.values().filter(|st| !st.xrefs.is_empty()) {
            for ((pos, _), x) in st.text.match_indices(designcraft_doc::XREF_MARK).zip(&st.xrefs) {
                let Some(i) = index.page_index(x.target).and_then(|p| pages.sheet_of_page(p)) else { continue };
                let src = HyperlinkSource::Text { story: st.id, start: pos, end: pos + designcraft_doc::XREF_MARK.len_utf8() };
                for r in source_rects(doc, cache, &src, sh.spread, &mut text, false) {
                    let r = r.intersect(sh.shown());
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
    fn node(pages: &PageSheets, b: &Bookmark) -> Option<OutlineNode> {
        let i = pages.sheet_of_page(b.page)?;
        let mut n = OutlineNode::new(b.name.clone(), XyzDestination::new(i, krilla::geom::Point::from_xy(0.0, 0.0)));
        for c in &b.children {
            if let Some(cn) = node(pages, c) {
                n.push_child(cn);
            }
        }
        Some(n)
    }
    if doc.bookmarks.is_empty() {
        return None;
    }
    let pages = PageSheets::new(doc, sheets);
    let mut o = Outline::new();
    for b in &doc.bookmarks {
        if let Some(n) = node(&pages, b) {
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
