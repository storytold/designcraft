//! Live preflight (the Preflight panel and the status-bar indicator): overset text, missing
//! fonts and glyphs, missing or low-resolution graphics, RGB content in print documents, empty
//! text frames, white or [Paper] set to overprint; and, when asked for, total ink over a limit.

use designcraft_compose::{Cache, ComposedStory};
use designcraft_doc::{Content, Document, Intent, Item, ItemId, ItemLoc, ItemPath, SpreadRef};
use designcraft_fonts::FaceRef;
use designcraft_geom::Affine;
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::Arc;

use super::{CommandSpec, LinkListChecks, bad, cmd, has_doc};
use crate::{Result, Session};

mod ink_limit;
mod white_overprint;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    /// `error` or `warning`.
    pub severity: &'static str,
    pub kind: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
}

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(query "preflight.run", "Preflight Document", ["Window", "Output", "Preflight"], None,
        "{minPpi?: 150, inkLimit?: percent (total ink; each spread is separated at 72 dpi as ink.separations does)} → issues [{severity, kind, message, item?, page?}]", has_doc, run)]
}

/// Where each item is, found by one walk of the document the first time one is asked about.
/// `Document::find` scans every spread for each question, so a report that asks about each of a
/// book's frames was quadratic in them. The first item with an id wins, as it does in `find`.
struct Locator<'a> {
    d: &'a Document,
    at: std::cell::OnceCell<std::collections::HashMap<ItemId, ItemLoc>>,
    /// The story each anchored item is in, found by one walk of the stories as `at` is.
    owners: std::cell::OnceCell<std::collections::HashMap<ItemId, designcraft_doc::StoryId>>,
}

impl<'a> Locator<'a> {
    fn new(d: &'a Document) -> Self {
        Locator { d, at: std::cell::OnceCell::new(), owners: std::cell::OnceCell::new() }
    }

    fn find(&self, id: ItemId) -> Option<&ItemLoc> {
        fn walk<'i>(
            items: impl Iterator<Item = &'i Arc<Item>>,
            spread: SpreadRef,
            path: &mut ItemPath,
            at: &mut std::collections::HashMap<ItemId, ItemLoc>,
        ) {
            for (i, it) in items.enumerate() {
                path.push(i);
                at.entry(it.id).or_insert_with(|| ItemLoc { spread, path: path.clone() });
                walk(it.children().iter(), spread, path, at);
                path.pop();
            }
        }
        self.at
            .get_or_init(|| {
                let mut at = std::collections::HashMap::new();
                for r in self.d.spread_refs() {
                    if let Some(sp) = self.d.spread(r) {
                        walk(sp.items.iter(), r, &mut Vec::new(), &mut at);
                    }
                }
                at
            })
            .get(&id)
    }

    /// The top-level story `id`, an item anchored in text, is in. The first one wins, as in
    /// [`Document::anchored_items`].
    fn owner(&self, id: ItemId) -> Option<designcraft_doc::StoryId> {
        self.owners
            .get_or_init(|| {
                let mut owners = std::collections::HashMap::new();
                for (owner, it) in self.d.anchored_items() {
                    owners.entry(it.id).or_insert(owner);
                }
                owners
            })
            .get(&id)
            .copied()
    }
}

fn page_of(d: &Document, sr: SpreadRef, it: &Item, parent: Affine) -> Option<usize> {
    let SpreadRef::Doc(si) = sr else { return None };
    let sp = d.spreads.get(si)?;
    // Item bounds include its own transform; ancestors bring the frame into spread space.
    let bounds = parent.transform_rect_bbox(it.bounds());
    Some(d.first_page_of_spread(si) + sp.page_at_x(bounds.center().x).unwrap_or(0))
}

/// Every page of the spread the frame reaches, not just the one its centre is on.
///
/// A sheet draws the items of its spread without testing which page they sit on, so a frame that
/// straddles two pages is drawn, in part, on both. Choosing by the centre alone dropped the
/// warning for a frame whose centre is on a page the export leaves out while the part on an
/// exported page went into the file (noted in review). Empty when the frame is on no document
/// spread, which is the same answer `page_of` gives.
fn pages_of(d: &Document, sr: SpreadRef, it: &Item, parent: Affine) -> Vec<usize> {
    let SpreadRef::Doc(si) = sr else { return vec![] };
    let Some(sp) = d.spreads.get(si) else { return vec![] };
    let bounds = parent.transform_rect_bbox(it.bounds());
    let first = d.first_page_of_spread(si);
    let touched: Vec<usize> =
        sp.pages.iter().enumerate().filter(|(_, pg)| bounds.x1 > pg.x && bounds.x0 < pg.x + pg.width).map(|(i, _)| first + i).collect();
    // A frame wholly on the pasteboard touches no page's span; it still belongs to the page
    // `page_at_x` nominates, so the two functions agree about where it is.
    if touched.is_empty() { page_of(d, sr, it, parent).into_iter().collect() } else { touched }
}

/// Characters a missing-glyph report names before "and N more".
const MISSING_GLYPHS_LISTED: usize = 20;

/// Inspect rendered characters, including zero-length glyphs generated by a source marker.
/// Nested notes and cells report the owning page frame, not their synthetic frame zero.
fn missing_glyphs(
    cs: &ComposedStory,
    owner: Option<designcraft_doc::ItemId>,
    depth: usize,
    out: &mut Vec<(FaceRef, Vec<char>, designcraft_doc::ItemId)>,
) {
    if depth > 16 {
        return;
    }
    for f in &cs.frames {
        let owner = owner.unwrap_or(f.frame);
        for g in f.lines.iter().flat_map(|l| &l.glyphs).filter(|g| g.visible && (g.gid == 0 || g.face.is_placeholder())) {
            let c = g.rendered_char;
            if c.is_control() || c.is_whitespace() || ('\u{E000}'..='\u{E1FF}').contains(&c) {
                continue;
            }
            match out.iter_mut().find(|(face, _, item)| *face == g.face && *item == owner) {
                Some((_, chars, _)) if !chars.contains(&c) => chars.push(c),
                Some(_) => {}
                None => out.push((g.face, vec![c], owner)),
            }
        }
        for c in f.tables.iter().flat_map(|t| &t.cells) {
            missing_glyphs(&c.text, Some(owner), depth + 1, out);
        }
        for n in &f.notes {
            missing_glyphs(&n.text, Some(owner), depth + 1, out);
        }
    }
}

/// `chars` as a missing-glyph report names them: the first [`MISSING_GLYPHS_LISTED`], then
/// "and N more".
fn listed_chars(chars: &[char]) -> String {
    let listed: Vec<String> = chars.iter().take(MISSING_GLYPHS_LISTED).map(char::to_string).collect();
    let more = chars.len().saturating_sub(MISSING_GLYPHS_LISTED);
    let more = if more > 0 { format!(" and {more} more") } else { String::new() };
    format!("{}{more}", listed.join(" "))
}

/// The document pages that draw `item`, an item on a parent page or in a group there: the pages
/// based on its parent page that show parent items and don't override it. `None` for an item that
/// is not on a parent page.
fn parent_item_pages(locs: &Locator, item: ItemId) -> Option<Vec<usize>> {
    let d = locs.d;
    let parent = parent_page_of(locs, item)?;
    let drawn = |page: &usize| {
        d.page_loc(*page).is_some_and(|(si, pi)| {
            d.shown_parent_items(SpreadRef::Doc(si), pi).iter().any(|shown| {
                let mut found = false;
                shown.item.walk(&mut |it| found |= it.id == item);
                found
            })
        })
    };
    Some(pages_showing(d, parent).into_iter().filter(drawn).collect())
}

/// [`parent_item_pages`] for `item`, or for the frame that holds it when it is anchored in text
/// (`Document::find` has no anchored frames): an anchored frame is drawn with the page context of
/// each page that draws its host, so a section marker or page number in it is that page's. `None`
/// for a frame on a document page, or anchored in text there.
fn drawn_parent_pages(locs: &Locator, cache: &Cache, item: ItemId) -> Option<Vec<usize>> {
    match locs.find(item) {
        Some(_) => parent_item_pages(locs, item),
        None => parent_item_pages(locs, overset_location(locs, cache, item)?.0),
    }
}

/// A frame, a font and the characters it lacks, with every page the frame is on.
type Found = Vec<(FaceRef, Vec<char>, ItemId, Vec<usize>)>;

/// The missing-glyph reports of the stories seen so far, before the frames the PDF does not draw
/// are taken out ([`MissingGlyphs::report`]).
#[derive(Default)]
struct MissingGlyphs {
    seen: Found,
}

impl MissingGlyphs {
    /// What `story` composes with missing glyphs, on the pages the export has.
    fn visit(
        &mut self,
        cache: &Cache,
        locs: &Locator,
        story: &designcraft_doc::Story,
        pages: Option<&[usize]>,
        own: &dyn Fn() -> Arc<ComposedStory>,
    ) {
        let d = locs.d;
        let exported = |p: &usize| pages.is_none_or(|sel| sel.contains(p));
        let parents: Vec<_> = story.frames.iter().filter_map(|f| drawn_parent_pages(locs, cache, *f).map(|ps| (*f, ps))).collect();
        if parents.is_empty() {
            let mut missing = Vec::new();
            missing_glyphs(&own(), None, 0, &mut missing);
            for (face, chars, item) in missing {
                // `Document::find` has no anchored frames: they are found through their host, which
                // can itself be on a parent page.
                let on = match overset_location(locs, cache, item) {
                    Some((host, _, ps)) => parent_item_pages(locs, host).unwrap_or(ps),
                    None => vec![],
                };
                let on: Vec<usize> = on.into_iter().filter(exported).collect();
                if !on.is_empty() {
                    self.seen.push((face, chars, item, on));
                }
            }
            return;
        }
        // Each page composes its own copy: a page number or a section marker there is that
        // page's text, which can have characters the font lacks where the parent's has none.
        let mut showing: Vec<usize> = parents.iter().flat_map(|(_, ps)| ps.iter().copied()).filter(exported).collect();
        showing.sort_unstable();
        showing.dedup();
        for page in showing {
            let mut missing = Vec::new();
            missing_glyphs(&cache.get(d, story.id, Some(page)), None, 0, &mut missing);
            for (face, chars, item) in missing {
                if parents.iter().any(|(f, ps)| *f == item && ps.contains(&page)) {
                    self.seen.push((face, chars, item, vec![page]));
                }
            }
        }
    }

    /// One report per frame, font and characters, with every page it is on, for the frames PDF
    /// export draws, anchored ones included. Which frames those are walks every frame's
    /// composition, so it is worked out once at the end, and only when some frame has a missing
    /// glyph: asked per story it made a long book's report quadratic in its frames.
    fn report(self, cache: &Cache, d: &Document) -> Vec<String> {
        if self.seen.is_empty() {
            return vec![];
        }
        let printed = white_overprint::printed(cache, d).1;
        let mut found = Found::new();
        // Each frame's entries in `found`, so a report finds its frame without a scan of them all.
        let mut of_frame: std::collections::HashMap<ItemId, Vec<usize>> = std::collections::HashMap::new();
        for (face, chars, item, on) in self.seen.into_iter().filter(|(_, _, item, _)| printed.contains_key(item)) {
            let entries = of_frame.entry(item).or_default();
            match entries.iter().copied().find(|i| found[*i].0 == face && found[*i].1 == chars) {
                Some(i) => {
                    let ps = &mut found[i].3;
                    ps.extend_from_slice(&on);
                    ps.sort_unstable();
                    ps.dedup();
                }
                None => {
                    entries.push(found.len());
                    found.push((face, chars, item, on));
                }
            }
        }
        found
            .into_iter()
            .map(|(face, chars, item, shown)| {
                format!(
                    "{}: frame {} draws {} character(s) that {} {} lacks as missing-glyph boxes: {} (Preferences › Composition › Draw Missing Glyphs from Fallback Fonts draws them from other fonts)",
                    page_list(&shown),
                    item.0,
                    chars.len(),
                    face.family,
                    face.style,
                    listed_chars(&chars),
                )
            })
            .collect()
    }
}

/// Characters an export draws as the font's missing-glyph box, the ones preflight lists as
/// `missingGlyphs`, said in the export's warnings so a script sees them (#3339). `pages`: the
/// pages the export has (0-based), `None` for all. Only frames the PDF draws are reported: one that
/// is hidden or nonprinting (itself, a group around it or its layer), or on no exported page, puts
/// no box in the file. A frame anchored in text is on the pages of the frame that holds it, and a
/// frame on a parent page is checked on each page that shows it, as that page composes it.
pub fn missing_glyph_warnings(s: &Session, pages: Option<&[usize]>) -> Vec<String> {
    let Some(st) = s.active() else { return vec![] };
    let locs = Locator::new(&st.doc);
    let mut missing = MissingGlyphs::default();
    for story in st.doc.stories.values() {
        missing.visit(&s.cache, &locs, story, pages, &|| s.cache.get(&st.doc, story.id, None));
    }
    missing.report(&s.cache, &st.doc)
}

/// What an export's PDF leaves out or draws wrongly: [`overset_warnings`] then
/// [`missing_glyph_warnings`], in one pass over the stories so each is composed once. Two passes
/// find a story's composition evicted from the cache by the time the second asks, once the
/// document has more stories than the cache holds, and compose it again.
pub fn content_warnings(s: &Session, pages: Option<&[usize]>) -> Vec<String> {
    let Some(st) = s.active() else { return vec![] };
    let locs = Locator::new(&st.doc);
    let (mut out, mut missing) = (Vec::new(), MissingGlyphs::default());
    for story in st.doc.stories.values() {
        // The story's own composition, asked for by whichever check needs it first.
        let composed = std::cell::OnceCell::new();
        let own = || composed.get_or_init(|| s.cache.get(&st.doc, story.id, None)).clone();
        overset_story(&s.cache, &locs, story, pages, &own, &mut out);
        missing.visit(&s.cache, &locs, story, pages, &own);
    }
    out.extend(missing.report(&s.cache, &st.doc));
    out
}

/// Locate an embedded frame at the outer page frame that actually renders it: the frame, the page
/// its centre is on, and every page it reaches (see [`pages_of`]).
type Located = (designcraft_doc::ItemId, Option<usize>, Vec<usize>);

fn overset_location(locs: &Locator, cache: &Cache, target: designcraft_doc::ItemId) -> Option<Located> {
    let d = locs.d;
    let at = |id: designcraft_doc::ItemId, loc: &designcraft_doc::ItemLoc| {
        let it = d.item_at(loc);
        let xf = d.parent_xf(loc);
        (id, it.and_then(|it| page_of(d, loc.spread, it, xf)), it.map(|it| pages_of(d, loc.spread, it, xf)).unwrap_or_default())
    };
    if let Some(loc) = locs.find(target) {
        return Some(at(target, loc));
    }
    fn contains(root: &designcraft_compose::FrameText, target: designcraft_doc::ItemId) -> bool {
        let mut frames = vec![root];
        while let Some(frame) = frames.pop() {
            for object in &frame.objects {
                let mut found = false;
                object.object.item.walk(&mut |it| {
                    found |= it.id == target;
                });
                if found {
                    return true;
                }
            }
            frames.extend(frame.notes.iter().flat_map(|n| n.text.frames.iter()));
            frames.extend(frame.tables.iter().flat_map(|t| t.cells.iter().flat_map(|c| c.text.frames.iter())));
        }
        false
    }
    let mut current = target;
    let mut seen = std::collections::HashSet::new();
    while seen.insert(current) {
        let owner = locs.owner(current)?;
        let cs = cache.get(d, owner, None);
        // Search each host frame separately, including objects in its notes and cells.
        let frame = cs.frames.iter().find(|f| contains(f, current))?;
        current = frame.frame;
        if let Some(loc) = locs.find(current) {
            return Some(at(current, loc));
        }
    }
    None
}

/// Text that is in the document but not in a page-based export (PDF, PowerPoint): the overset
/// part of a story, and a story with no frame at all. The export used to write the file and
/// report nothing, so whole sentences left an imported document without a hint anywhere (#1465).
///
/// One line per story, naming the page and the frame as the preflight issue does. `pages` are the
/// 0-based pages being exported; a story whose overset is on a page that is not being exported is
/// not reported, and one with no page of its own always is. A reflowable export (EPUB, HTML) or a
/// text export carries the whole story, so neither calls this.
/// Pages a single warning names before "and N more".
const MAX_WARNED_PAGES: usize = 10;

/// How the pages one warning covers are named: "page 3", "pages 3, 4", "pages 3, 4 and 6 more".
fn page_list(pages: &[usize]) -> String {
    let shown: Vec<String> = pages.iter().take(MAX_WARNED_PAGES).map(|p| (p + 1).to_string()).collect();
    let rest = pages.len() - shown.len();
    let list = shown.join(", ");
    match (pages.len(), rest) {
        (1, _) => format!("page {list}"),
        (_, 0) => format!("pages {list}"),
        _ => format!("pages {list} and {rest} more"),
    }
}

/// The parent spread and the page of it a frame sits on, or `None` for a frame on a document page.
fn parent_page_of(locs: &Locator, target: designcraft_doc::ItemId) -> Option<(usize, usize)> {
    let (d, loc) = (locs.d, locs.find(target)?);
    let SpreadRef::Parent(pi) = loc.spread else { return None };
    let bounds = d.parent_xf(loc).transform_rect_bbox(d.item_at(loc)?.bounds());
    Some((pi, d.spread(loc.spread)?.page_at_x(bounds.center().x).unwrap_or(0)))
}

/// Document pages that draw parent page `pp` of parent spread `pi`, in document order.
fn pages_showing(d: &Document, (pi, pp): (usize, usize)) -> Vec<usize> {
    (0..d.page_count())
        .filter(|p| d.page_loc(*p).is_some_and(|(si, pgi)| d.shown_parent_pages(SpreadRef::Doc(si), pgi).contains(&(pi, pp))))
        .collect()
}

/// Characters of `story` that `cs` had no room for.
fn overset_chars(story: &designcraft_doc::Story, cs: &ComposedStory) -> usize {
    story.text.get(cs.overset_at.unwrap_or(0)..).unwrap_or("").chars().count()
}

pub fn overset_warnings(s: &Session, pages: Option<&[usize]>) -> Vec<String> {
    let Some(st) = s.active() else { return vec![] };
    let locs = Locator::new(&st.doc);
    let mut out = Vec::new();
    for story in st.doc.stories.values() {
        overset_story(&s.cache, &locs, story, pages, &|| s.cache.get(&st.doc, story.id, None), &mut out);
    }
    out
}

/// [`overset_warnings`] for one story.
fn overset_story(
    cache: &Cache,
    locs: &Locator,
    story: &designcraft_doc::Story,
    pages: Option<&[usize]>,
    own: &dyn Fn() -> Arc<ComposedStory>,
    out: &mut Vec<String>,
) {
    let d = locs.d;
    let last = story.frames.last().copied();
    // A story on a parent page is composed once per page that shows it: its page number
    // markers and variables are that page's, so the same frame can fit on one page and
    // overset on another, and a parent page no exported page uses puts nothing in the file
    // to be missing. Composing it once with no page reported neither (noted in review).
    // Only the pages that draw the frame count: not one that hides its parent's items or
    // overrides the frame, which has none of this text to be missing.
    if let Some(drawn) = last.and_then(|f| parent_item_pages(locs, f)) {
        let mut by_count: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
        for page in drawn {
            if pages.is_some_and(|sel| !sel.contains(&page)) {
                continue;
            }
            let cs = cache.get(d, story.id, Some(page));
            let n = overset_chars(story, &cs);
            if cs.is_overset() && n > 0 {
                by_count.entry(n).or_default().push(page);
            }
        }
        let item = last.map_or(0, |f| f.0);
        out.extend(
            by_count
                .into_iter()
                .map(|(n, ps)| format!("{}: {n} character(s) of the story in frame {item} do not fit it and are not in the export", page_list(&ps))),
        );
        return;
    }
    let cs = own();
    if !cs.is_overset() {
        return;
    }
    let n = overset_chars(story, &cs);
    if n == 0 {
        return;
    }
    if story.frames.is_empty() {
        out.push(format!("a story with no text frame: {n} character(s) of it are not in the export"));
        return;
    }
    let location = last.and_then(|f| overset_location(locs, cache, f));
    let centre = location.as_ref().and_then(|(_, page, _)| *page);
    let touched: &[usize] = location.as_ref().map(|(_, _, ps)| ps.as_slice()).unwrap_or_default();
    // A sheet draws its spread's items without asking which page they are on, so a frame
    // straddling two pages is drawn in part on both. Testing the centre page alone dropped
    // the warning for a frame centred on a page the export leaves out while the part on an
    // exported page went into the file (noted in review).
    //
    // The page named is one the export has: the centre page when that is exported, so an
    // ordinary frame reads as before, otherwise the first exported page the frame reaches.
    let page = match pages {
        None => centre,
        Some(sel) => {
            let exported: Vec<usize> = touched.iter().copied().filter(|p| sel.contains(p)).collect();
            match centre.filter(|p| sel.contains(p)).or_else(|| exported.first().copied()) {
                Some(p) => Some(p),
                // Nothing of this frame is on an exported page.
                None if centre.is_some() || !touched.is_empty() => return,
                None => None,
            }
        }
    };
    let item = location.as_ref().map(|(item, _, _)| *item).or(last);
    out.push(match (page, item) {
        (Some(page), Some(item)) => {
            format!("page {}: {n} character(s) of the story in frame {} do not fit it and are not in the export", page + 1, item.0)
        }
        (None, Some(item)) => format!("the story in frame {}: {n} character(s) do not fit and are not in the export", item.0),
        _ => format!("{n} character(s) of a story do not fit their frame and are not in the export"),
    });
}

/// The active document's issues. Linked files are looked at as `links.list` looks at them, with
/// what it remembers of them.
pub fn check(s: &mut Session, min_ppi: f64) -> Vec<Issue> {
    let mut links = std::mem::take(&mut s.link_checks);
    let issues = match s.active() {
        Some(st) => check_document(&st.doc, &s.cache, st.path.as_deref().map(std::path::Path::new), min_ppi, &mut links),
        None => vec![],
    };
    s.link_checks = links;
    issues
}

/// [`check`] of document `d` saved at `document` (relative links resolve against it), with the
/// compositions in `cache`. It needs no session, so it can run on another thread. `links` is what
/// the caller remembers of linked files between checks: a file is read only when its size is the
/// recorded one and its time is new.
/// A linked file that is not the one placed: exports use the file as it is now.
fn modified_link(d: &Document, it: &Item, page: Option<usize>, document: Option<&std::path::Path>, links: &mut LinkListChecks) -> Option<Issue> {
    let Content::Graphic(g) = &it.content else { return None };
    let a = d.assets.get(&g.asset)?;
    if !a.data.is_linked() || !super::links::link_modified(a, document, links) {
        return None;
    }
    Some(Issue {
        severity: "warning",
        kind: "modifiedLink",
        message: format!("Modified link: {} (exports use the file as it is now)", a.link.as_deref().unwrap_or(&a.name)),
        item: Some(it.id.0),
        page,
    })
}

pub fn check_document(d: &Document, cache: &Cache, document: Option<&std::path::Path>, min_ppi: f64, links: &mut LinkListChecks) -> Vec<Issue> {
    let mut out = Vec::new();
    let locs = Locator::new(d);
    // Stories: overset and fonts.
    let mut missing_fonts: Vec<String> = Vec::new();
    let mut unsupported_typography = std::collections::BTreeSet::new();
    let mut missing: Vec<(FaceRef, Vec<char>, designcraft_doc::ItemId)> = Vec::new();
    // Ruby and kenten set to overprint in white, by the frame that shows them (`None`: a note's,
    // a cell's or an unplaced story, which has no frame of its own).
    let mut white_text: std::collections::BTreeMap<Option<designcraft_doc::ItemId>, Vec<&'static str>> = std::collections::BTreeMap::new();
    for story in d.stories.values() {
        let cs = cache.get(d, story.id, None);
        missing_glyphs(&cs, None, 0, &mut missing);
        if cs.is_overset() {
            let last = story.frames.last().copied();
            let location = last.and_then(|f| overset_location(&locs, cache, f));
            let n = story.text.get(cs.overset_at.unwrap_or(0)..).unwrap_or("").chars().count();
            let unplaced = story.frames.is_empty();
            out.push(Issue {
                severity: if unplaced { "warning" } else { "error" },
                kind: if unplaced { "unplacedStory" } else { "overset" },
                message: if unplaced {
                    format!("Unplaced story {}: {n} characters have no text frame", story.id)
                } else {
                    format!("Overset text: {n} characters")
                },
                item: location.as_ref().map(|(item, _, _)| item.0).or(last.map(|i| i.0)),
                page: location.as_ref().and_then(|(_, page, _)| *page),
            });
        }
    }
    // Nested note and cell text uses paragraph rules too.
    super::fonts::for_each_story(d, &mut |story| {
        let ranges = story.para_ranges();
        // The byte ranges its frames show, asked for at the first white ruby or kenten.
        let mut shown = None;
        for (pi, pf) in story.paras.iter().enumerate() {
            let (para, base) = d.styles.resolve_para(pf);
            let Some(range) = ranges.get(pi) else { continue };
            let has_rtl = story.text.get(range.clone()).is_some_and(|text| text.chars().any(designcraft_fonts::is_rtl));
            if has_rtl {
                if !matches!(para.arabic_justification.as_str(), "" | "DefaultJustification") {
                    unsupported_typography.insert(format!(
                        "Arabic justification policy `{}` is preserved; vendor-specific Naskh/Arabic algorithms are not implemented",
                        para.arabic_justification
                    ));
                }
                if para.paragraph_kashida_width.is_some() && para.arabic_justification != "DefaultJustification" {
                    unsupported_typography
                        .insert("Paragraph Kashida width preset is preserved; automatic elongation uses the engine's bounded allocation".into());
                }
            }
            match designcraft_doc::mojikumi::Rules::resolve(&d.styles, &para.mojikumi) {
                Err(reason) => {
                    unsupported_typography.insert(format!("Mojikumi `{}` is not applied: {reason}", para.mojikumi));
                }
                Ok(Some(rules)) if rules.assumed_base() => {
                    unsupported_typography
                        .insert(format!("Mojikumi `{}` names no base set; its rules apply on the default half-em set", para.mojikumi));
                }
                Ok(_) => {}
            }
            if !matches!(
                para.kinsoku_type.as_str(),
                "" | "KinsokuPushInFirst" | "KinsokuPushOutFirst" | "KinsokuPushOutOnly" | "KinsokuPrioritizeAdjustmentAmount"
            ) {
                unsupported_typography
                    .insert(format!("Kinsoku priority `{}` is preserved, but push-in/push-out priority is not applied", para.kinsoku_type));
            }
            for (run, f) in story.runs().filter(|(run, _)| run.start < range.end && run.end > range.start) {
                let props = d.styles.resolve_char(&base, f);
                let white = white_overprint::adornments(d, &props);
                if !white.is_empty() {
                    let shown = shown.get_or_insert_with(|| white_overprint::frame_ranges(cache, d, story));
                    for frame in white_overprint::frames_showing(story, shown, run.start.max(range.start)..run.end.min(range.end)) {
                        let parts = white_text.entry(frame).or_default();
                        for part in &white {
                            if !parts.contains(part) {
                                parts.push(part);
                            }
                        }
                    }
                }
                if has_rtl
                    && story.text.get(run.start.max(range.start)..run.end.min(range.end)).is_some_and(|t| t.chars().any(designcraft_fonts::is_rtl))
                {
                    use designcraft_doc::arabic::DiacriticPosition as P;
                    if !matches!(props.diacritic_position, P::Default | P::OpenType) {
                        unsupported_typography.insert(format!(
                            "Diacritic preset `{:?}` is preserved; font OpenType anchors and explicit offsets are used",
                            props.diacritic_position
                        ));
                    }
                    if !matches!(props.positional_form.as_str(), "" | "None" | "Calculate" | "Initial" | "Medial" | "Final" | "Isolated") {
                        unsupported_typography.insert(format!("Unknown positional form `{}` is preserved but not applied", props.positional_form));
                    }
                }
            }
        }
    });
    // Use the same effective character-to-font mapping as Find Font, including
    // anonymous note/cell stories. Unused composite entries are not missing text.
    for font in super::fonts::used_fonts(d) {
        if font.style_missing {
            out.push(Issue {
                severity: "error",
                kind: "missingFontStyle",
                message: format!("Missing font style: {} {} (using {} {})", font.family, font.style, font.resolved_family, font.resolved_style),
                item: None,
                page: None,
            });
        }

        if font.missing && !missing_fonts.contains(&font.family) {
            missing_fonts.push(font.family);
        }
    }
    for f in missing_fonts {
        out.push(Issue { severity: "error", kind: "missingFont", message: format!("Missing font: {f}"), item: None, page: None });
    }
    for message in unsupported_typography {
        out.push(Issue { severity: "warning", kind: "unsupportedTypography", message, item: None, page: None });
    }
    let (white_items, printed_frames) = white_overprint::printed(cache, d);
    for (item, parts) in white_text {
        // A frame PDF export leaves out (hidden, nonprinting, on a hidden or nonprintable layer,
        // on a parent page no page shows) prints none of its text.
        let page = match item {
            Some(id) => match printed_frames.get(&id) {
                Some(page) => *page,
                None => continue,
            },
            None => None,
        };
        out.extend(white_overprint::issue(&parts, item.map(|i| i.0), page));
    }
    out.extend(white_items);
    for (face, chars, item) in missing {
        out.push(Issue {
            severity: "error",
            kind: "missingGlyphs",
            message: format!("Missing glyphs in {} {}: {}", face.family, face.style, listed_chars(&chars)),
            item: Some(item.0),
            page: d.find(item).zip(d.item(item)).and_then(|(loc, it)| page_of(d, loc.spread, it, d.parent_xf(&loc))),
        });
    }
    // Carry the ancestor transform in the same order as rendering, retaining pre-order.
    for (si, sp) in d.spreads.iter().enumerate() {
        let mut pending: Vec<_> = sp.items.iter().rev().map(|it| (it.as_ref(), Affine::IDENTITY)).collect();
        while let Some((it, parent)) = pending.pop() {
            let xf = parent * it.xf;
            pending.extend(it.children().iter().rev().map(|child| (child.as_ref(), xf)));
            let page = page_of(d, SpreadRef::Doc(si), it, parent);
            if let Content::Graphic(g) = &it.content
                && g.layer_options.as_ref().is_some_and(designcraft_doc::GraphicLayerOptions::has_visibility_overrides)
            {
                out.push(Issue {
                    severity: "warning",
                    kind: "unsupportedGraphicLayers",
                    message: designcraft_doc::GRAPHIC_LAYER_RENDERING_WARNING.into(),
                    item: Some(it.id.0),
                    page,
                });
            }
            out.extend(modified_link(d, it, page, document, links));
            match &it.content {
                Content::Graphic(g) => match d.assets.get(&g.asset) {
                    None => out.push(Issue { severity: "error", kind: "missingLink", message: "Missing graphic".into(), item: Some(it.id.0), page }),
                    Some(a) if a.data.is_empty() || super::links::link_missing(a, document) => out.push(Issue {
                        severity: "error",
                        kind: "missingLink",
                        message: match a.link.as_deref().and_then(|l| super::links::refused(l, document)) {
                            Some(why) => format!("Missing link: {} ({why})", a.link.as_deref().unwrap_or(&a.name)),
                            None => format!("Missing link: {}", a.link.as_deref().unwrap_or(&a.name)),
                        },
                        item: Some(it.id.0),
                        page,
                    }),
                    Some(a) => {
                        // Placed PDF and SVG pages export as vectors; `pixels` is only the preview's.
                        let vector = a.mime == "application/pdf" || a.mime == "image/svg+xml";
                        if let Some((pw, ph)) = a.pixels.filter(|_| !vector) {
                            // Measure each image axis in points, not its rotated bounding box or
                            // cropped frame. Either axis can fall below the minimum resolution.
                            let [xx, yx, xy, yy, _, _] = (xf * g.xf).as_coeffs();
                            let placed_w = xx.hypot(yx) * g.size.0;
                            let placed_h = xy.hypot(yy) * g.size.1;
                            let ppi_x = pw as f64 / (placed_w / 72.0).max(1e-6);
                            let ppi_y = ph as f64 / (placed_h / 72.0).max(1e-6);
                            let ppi = ppi_x.min(ppi_y);
                            if d.settings.intent == Intent::Print && ppi < min_ppi {
                                out.push(Issue {
                                    severity: "warning",
                                    kind: "lowResolution",
                                    message: format!("{}: effective {ppi:.0} ppi (< {min_ppi:.0})", a.name),
                                    item: Some(it.id.0),
                                    page,
                                });
                            }
                        }
                    }
                },
                Content::Text(tf) if d.story(tf.story).is_some_and(|s| s.is_empty()) => {
                    out.push(Issue { severity: "warning", kind: "emptyText", message: "Empty text frame".into(), item: Some(it.id.0), page });
                }
                _ => {}
            }
        }
    }
    // RGB swatches in use in a print document.
    if d.settings.intent == Intent::Print {
        for sw in &d.swatches {
            if let designcraft_color::SwatchValue::Color { color: designcraft_color::Color::Rgb { .. }, .. } = sw.value {
                out.push(Issue {
                    severity: "warning",
                    kind: "rgbColor",
                    message: format!("RGB swatch in a print document: {}", sw.name),
                    item: None,
                    page: None,
                });
            }
        }
    }
    // Nested graphic cells and anchored/parent items may not have a page frame
    // in the walk above. Keep the warning visible after a native save/reopen.
    if d.has_unwalked_graphic_layer_visibility_overrides() {
        out.push(Issue {
            severity: "warning",
            kind: "unsupportedGraphicLayers",
            message: designcraft_doc::GRAPHIC_LAYER_RENDERING_WARNING.into(),
            item: None,
            page: None,
        });
    }
    out
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let min = p.get("minPpi").and_then(Value::as_f64).unwrap_or(150.0);
    let limit = match p.get("inkLimit") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_f64().filter(|v| v.is_finite() && *v >= 0.0).ok_or_else(|| bad("preflight.run", "`inkLimit`: a percentage"))? as f32),
    };
    let mut issues = check(s, min);
    if let Some(limit) = limit {
        let st = s.doc()?;
        issues.extend(ink_limit::check(&st.doc, &s.cache, limit)?);
    }
    let errors = issues.iter().filter(|i| i.severity == "error").count();
    Ok(json!({"errors": errors, "warnings": issues.len() - errors, "issues": issues}))
}

#[cfg(test)]
mod placed_vector_tests {
    use serde_json::json;

    use crate::Session;
    use crate::cmd::base64_encode;

    /// A placed PDF logo was reported as
    /// "logo.pdf: effective 72 ppi (< 150)", though it exports as vectors.
    #[test]
    fn vector_graphics_have_no_resolution() {
        let mut logo = Session::new();
        logo.execute("file.new", &json!({"width": 100, "height": 50})).unwrap();
        let pdf = logo.execute("file.exportPdf", &json!({})).unwrap();
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.place", &json!({"base64": pdf["base64"], "name": "logo.pdf", "x": 72, "y": 72, "width": 300})).unwrap();
        // Deselect the logo, or the photo would replace it in its frame.
        s.execute("selection.set", &json!({"ids": []})).unwrap();
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
        s.execute("file.place", &json!({"base64": base64_encode(&png), "name": "photo.png", "x": 72, "y": 300, "width": 300})).unwrap();
        let r = s.execute("preflight.run", &json!({})).unwrap();
        let low: Vec<&str> =
            r["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "lowResolution").map(|i| i["message"].as_str().unwrap()).collect();
        assert_eq!(low, ["photo.png: effective 10 ppi (< 150)"]);
    }

    /// An .indd opened without its links shows each graphic's preview: the asset has data, but its
    /// file is still missing.
    #[test]
    fn a_missing_link_shown_by_its_preview_is_still_reported() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
        s.execute("file.place", &json!({"base64": base64_encode(&png), "name": "photo.jpg", "x": 72, "y": 72, "width": 20})).unwrap();
        let doc = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let asset = doc.assets.values_mut().next().unwrap();
        // On Windows, `/x` names no drive, so `document_path` refuses it when the document has no path. `TMPDIR` can be
        // relative on macOS and Linux, so the temporary folder is made absolute.
        let temp = std::path::absolute(std::env::temp_dir()).unwrap();
        let link = temp.join(format!("dc-preflight-missing-{} dir", std::process::id())).join("photo.jpg");
        let link = link.to_string_lossy().into_owned();
        std::sync::Arc::make_mut(asset).link = Some(link.clone());
        let r = s.execute("preflight.run", &json!({})).unwrap();
        let missing: Vec<&str> =
            r["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "missingLink").map(|i| i["message"].as_str().unwrap()).collect();
        assert_eq!(missing, [format!("Missing link: {link}")]);
    }
}

#[cfg(test)]
mod arabic_tests {
    use super::*;

    #[test]
    fn arabic_unsupported_presets_are_reported_without_flagging_supported_offsets() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let text = "بُسْمِ";
        let r = s.execute("frame.create", &json!({"rect": [0, 0, 300, 200], "content": "text", "text": text})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": text.len()})).unwrap();
        s.execute("type.char", &json!({"attrs": {"diacriticPosition": "openType", "diacriticXOffset": 150}})).unwrap();
        assert!(!check(&mut s, 150.0).iter().any(|i| i.kind == "unsupportedTypography"));
        s.execute("type.para", &json!({"attrs": {"arabicJustification": "NaskhJustification", "paragraphKashidaWidth": 2}})).unwrap();
        s.execute("type.char", &json!({"attrs": {"diacriticPosition": "tight"}})).unwrap();
        let issues = check(&mut s, 150.0);
        let typography: Vec<_> = issues.iter().filter(|i| i.kind == "unsupportedTypography").collect();
        assert_eq!(typography.len(), 3, "{typography:?}");
        assert!(typography.iter().all(|i| i.severity == "warning"));
    }
}

#[cfg(test)]
mod missing_glyph_tests {
    use serde_json::json;

    use crate::Session;

    fn missing_glyphs(s: &mut Session) -> Vec<(String, String)> {
        let r = s.execute("preflight.run", &json!({})).unwrap();
        r["issues"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["kind"] == "missingGlyphs")
            .map(|i| (i["severity"].as_str().unwrap().to_string(), i["message"].as_str().unwrap().to_string()))
            .collect()
    }

    #[test]
    fn characters_drawn_as_missing_glyphs_are_listed() {
        // Some font has them, for when fallback fonts are on.
        designcraft_fonts::FontDb::global().add_font(designcraft_fonts::testing::font_with("DC Test Preflight Helper", &['日', '本', '語']).unwrap());
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Hello 日本語 日本 and 語."})).unwrap();
        let family = designcraft_fonts::DEFAULT_FAMILY;
        assert_eq!(missing_glyphs(&mut s), [("error".to_string(), format!("Missing glyphs in {family} Regular: 日 本 語"))]);
        // Drawn from fallback fonts: nothing missing.
        s.execute("document.preferences", &json!({"glyphFallback": true})).unwrap();
        assert!(missing_glyphs(&mut s).is_empty());
    }

    #[test]
    fn a_long_list_of_missing_glyphs_is_cut_short() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        // 30 private-use characters no font has.
        let text: String = (0..30).filter_map(|i| char::from_u32(0xF0B00 + i)).collect();
        s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": text})).unwrap();
        let found = missing_glyphs(&mut s);
        assert_eq!(found.len(), 1);
        assert!(found[0].1.ends_with(" and 10 more"), "{}", found[0].1);
    }
}

#[cfg(test)]
mod generated_glyph_tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn generated_suffix_missing_glyph_is_reported_at_its_page_frame() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let created = s.execute("frame.create", &json!({"rect":[20,20,300,400],"content":"text","text":"Body"})).unwrap();
        let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let sid = *d.stories.keys().next().unwrap();
        d.footnote_options.affix_in = designcraft_doc::notes::AffixIn::Reference;
        d.footnote_options.suffix = "\u{10fffd}".into();
        d.story_mut(sid).unwrap().insert_note(4, "Note", designcraft_doc::ParaFormat::default());
        let report = s.execute("preflight.run", &json!({})).unwrap();
        let issue = report["issues"].as_array().unwrap().iter().find(|i| i["kind"] == "missingGlyphs").unwrap();
        assert!(issue["message"].as_str().unwrap().contains('\u{10fffd}'));
        assert_eq!(issue["item"], created["id"]);
        assert_eq!(issue["page"], 0);
    }
}

#[cfg(test)]
mod mojikumi_nested_tests {
    use super::*;
    use std::sync::Arc;
    #[test]
    fn unknown_table_in_a_note_inside_a_cell_is_reported() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect":[20,20,300,400],"content":"text","text":"Body"})).unwrap();
        let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let sid = *d.stories.keys().next().unwrap();
        let mut table = designcraft_doc::Table::new(1, 1, 1, 0, 0, 100.0);
        let cell = &mut table.cells[0].text;
        let mut pf = designcraft_doc::ParaFormat::default();
        pf.para.mojikumi = Some("MojikumiTable/Unrecognized".into());
        cell.insert_note(0, "Note", pf);
        d.story_mut(sid).unwrap().insert_table(0, table);
        let issues = check(&mut s, 150.0);
        assert_eq!(issues.iter().filter(|i| i.kind == "unsupportedTypography" && i.message.contains("Unrecognized")).count(), 1);
    }
}

#[cfg(test)]
mod overset_page_tests {
    use serde_json::json;

    use crate::Session;

    /// An overset frame inside a group moved onto the right-hand page was reported on the left one.
    #[test]
    fn overset_frame_in_a_moved_group_names_its_displayed_page() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"facingPages": true, "pages": 3, "width": 612, "height": 792})).unwrap();
        let frame = json!({"spread": 1, "rect": [72, 72, 140, 100], "content": "text", "text": "overflowing words ".repeat(100)});
        let a = s.execute("frame.create", &frame).unwrap()["id"].as_u64().unwrap();
        let b = s.execute("frame.create", &json!({"spread": 1, "rect": [300, 300, 350, 350]})).unwrap()["id"].as_u64().unwrap();
        let g = s.execute("object.group", &json!({"ids": [a, b]})).unwrap()["id"].as_u64().unwrap();
        let overset_page = |s: &mut Session| {
            let r = s.execute("preflight.run", &json!({})).unwrap();
            let issue = r["issues"].as_array().unwrap().iter().find(|i| i["kind"] == "overset").unwrap().clone();
            issue["page"].as_u64().unwrap()
        };
        assert_eq!(overset_page(&mut s), 1);
        s.execute("transform.move", &json!({"dx": 612, "dy": 0, "ids": [g]})).unwrap();
        assert_eq!(overset_page(&mut s), 2);
    }
}
