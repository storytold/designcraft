//! Live preflight (the Preflight panel and the status-bar indicator): overset text, missing
//! fonts and glyphs, missing or low-resolution graphics, RGB content in print documents, empty
//! text frames, white or [Paper] set to overprint, hyphenation asked for in a language with no
//! patterns, ruby and kenten that some exports leave out; and, when asked for, total ink over a limit.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::path::Path;

use designcraft_compose::{Cache, ComposedStory};
use designcraft_doc::{
    ChangeMark, CharFormat, CharProps, Content, Document, Graphic, Intent, Item, ItemId, ParaFormat, ParaProps, Spread, SpreadRef, Story,
};
use designcraft_fonts::FaceRef;
use designcraft_geom::{Affine, Rect};
use serde::Serialize;
use serde_json::{Value, json};

use super::{CommandSpec, LinkListChecks, always, bad, cmd, has_doc};
use crate::preflight_profile::{PreflightProfile, Rule, Severity, UNPLACED_STORY};
use crate::{Result, Session};

use objects::Object;
use overset::{Overset, Shown};

mod drawn;
mod gate;
mod hyphenation;
pub mod info;
mod ink_limit;
mod objects;
mod overset;
pub mod pages;
mod registration;
pub mod report;
mod rules;
mod save_report;
mod scope;
mod state;
mod white_overprint;

pub use gate::Gate;
pub(crate) use gate::gate;
pub use objects::holders;
pub use scope::{Layers, Scope};
pub use state::{DEFAULT_ROW_LIMIT, DocPreflight, OnOpen, PreflightPrefs, ROW_LIMITS, Resolved, embedded, readable, resolved, working_name};
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use state::{Kept, Profiles, in_window, profile_json, scope_params};
pub(crate) use state::{embed_working, moved, row_limit_param};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    /// `error` or `warning`.
    pub severity: &'static str,
    /// The category and id of the profile rule that reports it (`preflight.rules`).
    pub category: &'static str,
    pub rule: &'static str,
    pub kind: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
}

impl Issue {
    /// An issue of `rule`, of one of its kinds, with the rule's default severity: the profile of
    /// the check sets the severity when the check ends.
    pub(crate) fn new(rule: Rule, kind: &'static str, message: String, item: Option<ItemId>, page: Option<usize>) -> Self {
        let def = rule.def();
        let severity = severity_of(kind, def.severity);
        Issue { severity, category: def.category.id(), rule: def.id, kind, message, item: item.map(|i| i.0), page }
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error.id()
    }
}

/// The severity of an issue of `kind` whose rule has severity `rule`.
fn severity_of(kind: &str, rule: Severity) -> &'static str {
    if kind == UNPLACED_STORY { Severity::Warning.id() } else { rule.id() }
}

pub fn specs() -> Vec<CommandSpec> {
    let mut v = vec![
        cmd!(query "preflight.run", "Preflight Document", ["Window", "Output", "Preflight"], None,
        "{profile?: name (default: the document's), layers?: all|visible|visibleAndPrintable, includeNonPrinting?: bool, pasteboard?: bool (default: the Preflight Options), pages?: \"1-8, 3\" (list only the issues of objects that touch these pages, and those that belong to no page; the whole document is checked. `errors` and `warnings` count the ones listed), pageNumbering?: absolute|section (how `pages` names pages, as in file.exportPdf), rowLimit?: whole number (list at most this many issues of each kind; the counts stay), minPpi?: number (reports images below it, whatever the profile says), inkLimit?: percent (reports total ink over it, whatever the profile says; each spread is separated at 72 dpi as ink.separations does)} → {errors, warnings, profile: {name, source: builtIn|user|document, missing? (the name chosen for the document, when no profile has it), unreadable? (the document's own profile, when this version can't read it)}, outOfRange? (with `pages`: how many issues are on other pages), capped?: [{kind, total, shown}] (with `rowLimit`: the kinds with issues left out), issues: [{severity, category, rule, kind, message, item?, page?}]}. `minPpi` and `inkLimit` apply as given, also beyond the range a profile takes. An object on a parent page is reported once, without a page; one anchored in text is on the page of the frame that shows it. It runs whether or not live preflight is on", has_doc, run),
        cmd!(query "preflight.info", "Preflight Info", [], None,
            "{kind?: an issue's kind} → {kind, label, why, fix: [string], fromStyle: bool}, or the list of them for every kind without `kind`: what the issue means, why it is reported and how to fix it. `fromStyle`: its cause is usually a style or swatch, and `fix` ends with where to change it (the book's style source too, for a document of the open book)",
            always, info_query),
    ];
    v.push(save_report::spec());
    v.extend(state::specs());
    v
}

/// The errors and the warnings among `issues`.
pub fn counts(issues: &[Issue]) -> (usize, usize) {
    let errors = issues.iter().filter(|i| i.is_error()).count();
    (errors, issues.len() - errors)
}

/// "1 error, 2 warnings", as results and reports word the counts.
pub(crate) fn counts_text(errors: usize, warnings: usize) -> String {
    format!("{}, {}", counted(errors, "error"), counted(warnings, "warning"))
}

/// "1 error", "2 errors": `n` of `noun`, given in the singular.
pub(crate) fn counted(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// Where the issues of a document are, as a list of issues says it.
pub struct Places<'a> {
    doc: &'a Document,
    /// The spread of each object, looked up once for all issues; empty when every issue has a page.
    spreads: HashMap<ItemId, SpreadRef>,
}

impl<'a> Places<'a> {
    pub fn new(doc: &'a Document, issues: &[Issue]) -> Self {
        let mut spreads = HashMap::new();
        if issues.iter().any(|i| i.page.is_none() && i.item.is_some()) {
            for at in doc.spread_refs() {
                for item in doc.spread(at).into_iter().flat_map(|s| &s.items) {
                    item.walk(&mut |it| {
                        spreads.entry(it.id).or_insert(at);
                    });
                }
            }
        }
        Places { doc, spreads }
    }

    /// The page of `issue` (`page_name` names pages), or the parent page of an object there ("parent A-Parent").
    /// `None` for an issue that has no place.
    pub fn name(&self, issue: &Issue, page_name: impl Fn(usize) -> String) -> Option<String> {
        if let Some(page) = issue.page {
            return Some(page_name(page));
        }
        let SpreadRef::Parent(at) = *self.spreads.get(&ItemId(issue.item?))? else { return None };
        self.doc.parents.get(at)?.parent.as_ref().map(|p| format!("parent {}", p.label()))
    }
}

/// Whether the active document belongs to the open book.
pub fn in_open_book(s: &Session) -> bool {
    super::book::lists_active(s)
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
fn missing_glyphs(cs: &ComposedStory, owner: Option<ItemId>, depth: usize, out: &mut Vec<(FaceRef, Vec<char>, ItemId)>) {
    if depth > 16 {
        return;
    }
    for f in &cs.frames {
        let owner = owner.unwrap_or(f.frame);
        for g in f.lines.iter().flat_map(|l| &l.glyphs).filter(|g| g.visible && (g.gid == 0 || g.face.is_placeholder())) {
            let c = g.rendered_char;
            if c.is_control() || c.is_whitespace() || designcraft_doc::is_story_marker(c) {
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

/// How far beside a page text counts as printed when the document's bleed and slug are smaller: an export can have larger ones
/// of its own.
const BESIDE_THE_PAGE: f64 = 72.0;

/// A document page that shows an item of a parent page.
#[derive(Clone)]
struct ParentPlace {
    /// The page, which the item's text is composed for.
    page: usize,
    /// The page the item's centre is on, as [`page_of`] has it.
    centre: Option<usize>,
    /// Every page it reaches, as [`pages_of`] has them.
    touched: Vec<usize>,
    /// Whether it counts as on a sheet: see [`OnParents::places`].
    drawn: bool,
}

/// The items of the parent pages and where the document pages show them.
struct OnParents<'a> {
    d: &'a Document,
    /// The object on the parent page that each item is or is in, with the parent page it belongs to (parent spread, page of it).
    /// A page shows, hides and overrides it as a whole.
    top: HashMap<ItemId, (ItemId, (usize, usize))>,
    /// The pages that show each of those objects, with how far it is moved there.
    shown: HashMap<ItemId, Vec<(usize, f64)>>,
}

impl<'a> OnParents<'a> {
    fn new(d: &'a Document) -> Self {
        let mut top = HashMap::new();
        for (pi, parent) in d.parents.iter().enumerate() {
            for object in &parent.items {
                let page = parent.page_at_x(object.bounds().center().x).unwrap_or(0);
                object.walk(&mut |it| {
                    top.insert(it.id, (object.id, (pi, page)));
                });
            }
        }
        let mut shown: HashMap<ItemId, Vec<(usize, f64)>> = HashMap::new();
        for page in (0..d.page_count()).filter(|_| !top.is_empty()) {
            let Some((si, pi)) = d.page_loc(page) else { continue };
            for on in d.shown_parent_items(SpreadRef::Doc(si), pi) {
                shown.entry(on.item.id).or_default().push((page, on.dx));
            }
        }
        Self { d, top, shown }
    }

    /// Where `item` is drawn, or `None` when it is on no parent page. It counts as an item of the document page would at that
    /// place, also beside the page. The exception is what stands on a page of the parent but far from every page of the spread,
    /// such as the left half of a group across the spine on a first page that is a right page: that is on no sheet.
    fn places(&self, item: ItemId) -> Option<Vec<ParentPlace>> {
        Some(self.all_places(item)?.into_iter().filter(|place| place.drawn).collect())
    }

    /// Where the text of a thread ends that runs out of `last`, a frame of it: on each page that shows the thread, the place of
    /// the last of its frames that is on a sheet there. A page is left out when the thread goes on beside it: in a later frame on
    /// another page of its spread, of a parent page that it doesn't show itself.
    fn places_of_thread(&self, last: ItemId) -> Option<Vec<ParentPlace>> {
        let d = self.d;
        let of_last = self.all_places(last)?;
        let parent = d.find(last)?.spread;
        let story = d.item(last).and_then(|it| d.story(it.text_frame()?.story));
        let before = story.into_iter().flat_map(|story| story.frames.iter().take_while(|frame| **frame != last));
        let before: Vec<ItemId> = before.copied().collect();
        // The place on each page, with how far along the thread its frame is.
        let mut ends: BTreeMap<usize, (usize, ParentPlace)> = BTreeMap::new();
        for (along, frame) in before.iter().enumerate() {
            // A frame on another parent page counts only beside `last`: elsewhere its text goes on with that parent page.
            let same = d.find(*frame).is_some_and(|loc| loc.spread == parent);
            for place in self.places(*frame).unwrap_or_default() {
                if same || of_last.iter().any(|other| other.page == place.page) {
                    ends.insert(place.page, (along, place));
                }
            }
        }
        ends.extend(of_last.into_iter().filter(|place| place.drawn).map(|place| (place.page, (before.len(), place))));
        // The frames the thread ends in on the pages of each spread, as far along as they are.
        let mut beside: HashMap<usize, BTreeSet<usize>> = HashMap::new();
        for (page, (along, _)) in &ends {
            beside.entry(d.page_loc(*page)?.0).or_default().insert(*along);
        }
        let goes_on = |page: usize, along: usize| {
            d.page_loc(page).is_some_and(|(si, pgi)| {
                let shown = d.shown_parent_pages(SpreadRef::Doc(si), pgi);
                let of_frame = |later: usize| self.top.get(before.get(later).unwrap_or(&last)).map(|(_, page)| *page);
                beside[&si].range(along + 1..).any(|later| of_frame(*later).is_some_and(|page| !shown.contains(&page)))
            })
        };
        Some(ends.iter().filter(|(page, (along, _))| !goes_on(**page, *along)).map(|(_, (_, place))| place.clone()).collect())
    }

    /// The places of `item` on every page that shows it, on a sheet or not.
    fn all_places(&self, item: ItemId) -> Option<Vec<ParentPlace>> {
        let d = self.d;
        let (top, _) = self.top.get(&item)?;
        let loc = d.find(item)?;
        let (it, parent) = (d.item(item)?, d.parent_xf(&loc));
        let reaches = |spread: &Spread, bounds: Rect, beside: f64| {
            spread.pages.iter().any(|page| bounds.x1 > page.x - beside && bounds.x0 < page.x + page.width + beside)
        };
        let bounds = parent.transform_rect_bbox(it.bounds());
        let on_parent = reaches(d.spread(loc.spread)?, bounds, 0.0);
        let beside = d.settings.bleed.iter().chain(&d.settings.slug).copied().fold(BESIDE_THE_PAGE, f64::max);
        let place = |&(page, dx): &(usize, f64)| {
            let (si, _) = d.page_loc(page)?;
            let (sr, xf) = (SpreadRef::Doc(si), Affine::translate((dx, 0.0)) * parent);
            let drawn = !on_parent || reaches(d.spreads.get(si)?, Affine::translate((dx, 0.0)).transform_rect_bbox(bounds), beside);
            Some(ParentPlace { page, centre: page_of(d, sr, it, xf), touched: pages_of(d, sr, it, xf), drawn })
        };
        Some(self.shown.get(top).into_iter().flatten().filter_map(place).collect())
    }
}

/// Characters an export draws as the font's missing-glyph box, the ones preflight lists as
/// `missingGlyphs`, said in the export's warnings so a script sees them (#3339). `pages`: the
/// pages the export has (0-based), `None` for all. Only frames the PDF draws are reported: one that
/// is hidden or nonprinting (itself, a group around it or its layer), or on no exported page, puts
/// no box in the file. A frame anchored in text is on the pages of the frame that holds it, and a
/// frame on a parent page is checked on each page that shows it, as that page composes it.
pub fn missing_glyph_warnings(s: &Session, pages: Option<&[usize]>) -> Vec<String> {
    s.active().map(|st| missing_glyph_warnings_in(&st.doc, &s.cache, pages)).unwrap_or_default()
}

/// [`missing_glyph_warnings`] for a document that need not be open.
pub(crate) fn missing_glyph_warnings_in(d: &Document, cache: &Cache, pages: Option<&[usize]>) -> Vec<String> {
    type Found = Vec<(FaceRef, Vec<char>, ItemId, Vec<usize>)>;
    // One report per frame, font and characters, with every page it is on.
    fn add(found: &mut Found, face: FaceRef, chars: Vec<char>, item: ItemId, on: &[usize]) {
        if on.is_empty() {
            return;
        }
        match found.iter_mut().find(|(f, c, i, _)| *f == face && *c == chars && *i == item) {
            Some((_, _, _, ps)) => {
                ps.extend_from_slice(on);
                ps.sort_unstable();
                ps.dedup();
            }
            None => found.push((face, chars, item, on.to_vec())),
        }
    }
    let exported = |p: &usize| pages.is_none_or(|sel| sel.contains(p));
    // The text frames PDF export draws, anchored ones included.
    let (_, printed) = white_overprint::printed(cache, d);
    let on_parents = OnParents::new(d);
    let mut found = Found::new();
    for story in d.stories.values() {
        let parents: Vec<_> = story.frames.iter().filter_map(|f| on_parents.places(*f).map(|places| (*f, places))).collect();
        if parents.is_empty() {
            let mut missing = Vec::new();
            missing_glyphs(&cache.get(d, story.id, None), None, 0, &mut missing);
            for (face, chars, item) in missing.into_iter().filter(|(_, _, item)| printed.contains_key(item)) {
                // `Document::find` has no anchored frames: they are found through their host, which
                // can itself be on a parent page.
                let on = match overset_location(d, cache, item) {
                    Some((host, _, ps)) => on_parents.places(host).map_or(ps, |places| places.into_iter().flat_map(|place| place.touched).collect()),
                    None => vec![],
                };
                let on: Vec<usize> = on.into_iter().filter(exported).collect();
                add(&mut found, face, chars, item, &on);
            }
            continue;
        }
        // Each page composes its own copy: a page number or a section marker there is that
        // page's text, which can have characters the font lacks where the parent's has none.
        let all = parents.iter().flat_map(|(_, places)| places);
        let mut showing: Vec<usize> = all.filter(|place| place.touched.iter().any(exported)).map(|place| place.page).collect();
        showing.sort_unstable();
        showing.dedup();
        for page in showing {
            let mut missing = Vec::new();
            missing_glyphs(&cache.get(d, story.id, Some(page)), None, 0, &mut missing);
            for (face, chars, item) in missing {
                let of_item = parents.iter().filter(|(f, _)| *f == item).flat_map(|(_, places)| places);
                let on: Vec<usize> =
                    of_item.filter(|place| place.page == page).flat_map(|place| place.touched.iter().copied()).filter(exported).collect();
                if printed.contains_key(&item) {
                    add(&mut found, face, chars, item, &on);
                }
            }
        }
    }
    let mut out = Vec::new();
    for (face, chars, item, shown) in found {
        out.push(format!(
            "{}: frame {} draws {} character(s) that {} {} lacks as missing-glyph boxes: {} (Preferences › Composition › Draw Missing Glyphs from Fallback Fonts draws them from other fonts)",
            page_list(&shown),
            item.0,
            chars.len(),
            face.family,
            face.style,
            listed_chars(&chars),
        ));
    }
    out
}

/// Locate an embedded frame at the outer page frame that actually renders it: the frame, the page
/// its centre is on, and every page it reaches (see [`pages_of`]).
type Located = (ItemId, Option<usize>, Vec<usize>);

fn overset_location(d: &Document, cache: &Cache, target: ItemId) -> Option<Located> {
    let at = |id: ItemId, loc: &designcraft_doc::ItemLoc| {
        let it = d.item(id);
        let xf = d.parent_xf(loc);
        (id, it.and_then(|it| page_of(d, loc.spread, it, xf)), it.map(|it| pages_of(d, loc.spread, it, xf)).unwrap_or_default())
    };
    if let Some(loc) = d.find(target) {
        return Some(at(target, &loc));
    }
    fn contains(root: &designcraft_compose::FrameText, target: ItemId) -> bool {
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
    let embedded = d.anchored_items();
    while seen.insert(current) {
        let owner = embedded.iter().find_map(|(owner, it)| (it.id == current).then_some(*owner))?;
        let cs = cache.get(d, owner, None);
        // Search each host frame separately, including objects in its notes and cells.
        let frame = cs.frames.iter().find(|f| contains(f, current))?;
        current = frame.frame;
        if let Some(loc) = d.find(current) {
            return Some(at(current, &loc));
        }
    }
    None
}

/// A frame on a page that holds the text of another.
struct Holder {
    at: Located,
    /// Whether the text can run out of the thread this frame is the last of. Otherwise it is shown in the frame.
    ends: bool,
}

/// The frames on pages that hold the frame `target`: itself, or the one that shows it, and for one anchored in text that has no
/// room, those that text runs out of: the ones that show the cell or note it is in (several for a repeated header row), or its
/// story's last.
fn holding_frames<'d>(d: &'d Document, cache: &Cache, hosts: &OnceCell<Hosts<'d>>, target: ItemId) -> Vec<Holder> {
    let (mut pending, mut seen, mut out) = (vec![(target, true)], HashSet::new(), Vec::new());
    while let Some((item, ends)) = pending.pop() {
        if !seen.insert(item) {
            continue;
        }
        if let Some(at) = overset_location(d, cache, item) {
            let ends = ends && at.0 == item;
            out.push(Holder { at, ends });
            continue;
        }
        let hosts = hosts.get_or_init(|| Hosts { anchored_in: anchored_in(d), of_inner: overset::all_hosts(d, cache) });
        let Some(text) = hosts.anchored_in.get(&item).copied() else { continue };
        match hosts.of_inner.get(&std::ptr::from_ref(text)) {
            // The last frame stands for a cell or note that no frame shows, too.
            Some(frames) => {
                let is_last = |frame: &ItemId| d.stories.values().any(|story| story.frames.last() == Some(frame));
                pending.extend(frames.iter().rev().map(|frame| (*frame, is_last(frame))));
            }
            None => pending.extend(text.frames.last().map(|frame| (*frame, true))),
        }
    }
    out
}

/// What [`holding_frames`] looks up for text that no frame shows.
struct Hosts<'d> {
    anchored_in: HashMap<ItemId, &'d Story>,
    of_inner: HashMap<*const Story, Vec<ItemId>>,
}

/// The text each anchored item is in: a story, or a cell or note in one.
fn anchored_in(d: &Document) -> HashMap<ItemId, &Story> {
    let mut out = HashMap::new();
    let mut texts: Vec<&Story> = d.stories.values().map(AsRef::as_ref).collect();
    while let Some(text) = texts.pop() {
        for object in &text.objects {
            object.item.walk(&mut |it| {
                out.insert(it.id, text);
            });
        }
        texts.extend(text.notes.iter().chain(&text.endnotes).map(|note| &note.text));
        texts.extend(text.tables.values().flat_map(|table| table.cells.iter().map(|cell| &cell.text)));
    }
    out
}

/// The page of `item`: for one in text, that of the frame that shows it.
fn shown_page(d: &Document, cache: &Cache, item: ItemId) -> Option<usize> {
    overset_location(d, cache, item)?.1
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

/// Document pages that draw parent page `pp` of parent spread `pi`, in document order.
fn pages_showing(d: &Document, (pi, pp): (usize, usize)) -> Vec<usize> {
    (0..d.page_count())
        .filter(|p| d.page_loc(*p).is_some_and(|(si, pgi)| d.shown_parent_pages(SpreadRef::Doc(si), pgi).contains(&(pi, pp))))
        .collect()
}

pub fn overset_warnings(s: &Session, pages: Option<&[usize]>) -> Vec<String> {
    s.active().map(|st| overset_warnings_in(&st.doc, &s.cache, pages)).unwrap_or_default()
}

/// [`overset_warnings`] for a document that need not be open.
pub(crate) fn overset_warnings_in(d: &Document, cache: &Cache, pages: Option<&[usize]>) -> Vec<String> {
    overset_warnings_of(d, cache, pages, |_| true)
}

/// The text frames PDF export draws, anchored ones included.
pub(crate) fn drawn_text_frames(d: &Document, cache: &Cache) -> std::collections::BTreeSet<ItemId> {
    white_overprint::printed(cache, d).1.into_keys().collect()
}

/// [`overset_warnings_in`] for the stories that `of` takes.
pub(crate) fn overset_warnings_of(d: &Document, cache: &Cache, pages: Option<&[usize]>, of: impl Fn(&Story) -> bool) -> Vec<String> {
    let mut out = Vec::new();
    let (on_parents, of_parents) = (OnParents::new(d), overset::on_parents(d));
    let hosts = OnceCell::new();
    for story in d.stories.values().filter(|story| of(story)) {
        let last = story.frames.last().copied();
        // A sheet draws its spread's items without asking which page they are on, so a frame
        // straddling two pages is drawn in part on both. Testing the centre page alone dropped
        // the warning for a frame centred on a page the export leaves out while the part on an
        // exported page went into the file (noted in review).
        //
        // The page named is one the export has: the centre page when that is exported, so an
        // ordinary frame reads as before, otherwise the first exported page the frame reaches.
        let named = |centre: Option<usize>, touched: &[usize]| match pages {
            None => centre,
            Some(sel) => centre.into_iter().chain(touched.iter().copied()).find(|p| sel.contains(p)),
        };
        // A story on a parent page is composed once per page that shows it: its page number
        // markers and variables are that page's, so the same frame can fit on one page and
        // overset on another, and a parent page no exported page uses puts nothing in the file
        // to be missing. Composing it once with no page reported neither (noted in review). A page
        // that overrides the frame draws a copy with a story of its own. Text in a frame that is
        // anchored in a parent page's text is where the frame around it is.
        let held = last.filter(|_| of_parents.contains_key(&story.id)).map(|f| holding_frames(d, cache, &hosts, f)).unwrap_or_default();
        let places = |holder: &Holder| if holder.ends { on_parents.places_of_thread(holder.at.0) } else { on_parents.places(holder.at.0) };
        let places: Vec<_> = held.iter().filter_map(places).collect();
        if !places.is_empty() {
            let host = held.first().map(|holder| holder.at.0);
            let mut by_loss: BTreeMap<Overset, BTreeSet<usize>> = BTreeMap::new();
            for ParentPlace { page, centre, touched, .. } in places.into_iter().flatten() {
                let Some(on) = named(centre, &touched) else { continue };
                if let Some(lost) = Overset::of(d, story, &cache.get(d, story.id, Some(page))).filter(Overset::loses_text) {
                    by_loss.entry(lost).or_default().insert(on);
                }
            }
            let list = |on: BTreeSet<usize>| page_list(&on.into_iter().collect::<Vec<_>>());
            out.extend(by_loss.into_iter().map(|(lost, on)| lost.warning(Some(&list(on)), host)));
            continue;
        }
        let Some(lost) = Overset::of(d, story, &cache.get(d, story.id, None)).filter(Overset::loses_text) else { continue };
        if story.frames.is_empty() {
            let n = story.text.chars().count();
            out.push(format!("a story with no text frame: {n} character(s) of it are not in the export"));
            continue;
        }
        let held = last.map(|f| holding_frames(d, cache, &hosts, f)).unwrap_or_default();
        let on = held.iter().find_map(|Holder { at: (item, centre, touched), .. }| named(*centre, touched).map(|page| (*item, page)));
        // Nothing of these frames is on an exported page.
        if on.is_none() && held.iter().any(|Holder { at: (_, centre, touched), .. }| centre.is_some() || !touched.is_empty()) {
            continue;
        }
        let (item, page) = (on.map(|(item, _)| item).or(held.first().map(|holder| holder.at.0)).or(last), on.map(|(_, page)| page));
        out.push(lost.warning(page.map(|p| format!("page {}", p + 1)).as_deref(), item));
    }
    out
}

/// The active document's issues under `profile` in `scope`. Linked files are looked at as
/// `links.list` looks at them, with what it remembers of them.
fn check(s: &mut Session, profile: &PreflightProfile, scope: Scope) -> Vec<Issue> {
    let mut links = std::mem::take(&mut s.link_checks);
    let issues = match s.active() {
        Some(st) => check_document_with(&st.doc, &s.cache, st.path.as_deref().map(Path::new), profile, scope, &mut links),
        None => vec![],
    };
    s.link_checks = links;
    issues
}

/// The active document's issues under its profile and the scope of the Preflight Options, the rules
/// that run only in an explicit check included.
pub fn check_active(s: &mut Session) -> Result<Vec<Issue>> {
    s.doc()?;
    let profile = resolved(s).profile;
    let scope = s.prefs.preflight.scope();
    full_check(s, &profile, scope)
}

/// [`check`], with the rules that run only in an explicit check (`RuleDef::live`) when `profile`
/// has them on.
fn full_check(s: &mut Session, profile: &PreflightProfile, scope: Scope) -> Result<Vec<Issue>> {
    let mut issues = check(s, profile, scope);
    let st = s.doc()?;
    issues.extend(explicit_rules(&st.doc, &s.cache, profile)?);
    Ok(issues)
}

/// [`check_document_with`], with the rules that run only in an explicit check too.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn full_check_with(
    d: &Document,
    cache: &Cache,
    document: Option<&Path>,
    profile: &PreflightProfile,
    scope: Scope,
    links: &mut LinkListChecks,
) -> Result<Vec<Issue>> {
    let mut issues = check_document_with(d, cache, document, profile, scope, links);
    issues.extend(explicit_rules(d, cache, profile)?);
    Ok(issues)
}

/// The issues of the rules that run only in an explicit check, those that `profile` has on.
fn explicit_rules(d: &Document, cache: &Cache, profile: &PreflightProfile) -> Result<Vec<Issue>> {
    if !profile.on(Rule::InkLimit) {
        return Ok(Vec::new());
    }
    let mut over = ink_limit::check(d, cache, profile.number(Rule::InkLimit, "percent") as f32)?;
    settle(profile, &mut over);
    Ok(over)
}

/// The issues of document `d`, saved at `document` (relative links resolve against it), under
/// `profile`, for the objects in `scope`. A rule that is off is not worked out. Rules that run
/// only in an explicit check (`RuleDef::live`) are left to `preflight.run`.
///
/// It uses the compositions in `cache` and no session, so it can run on another thread. `links` is
/// what the caller remembers of linked files between checks: a file is read only when its size is
/// the recorded one and its time is new.
pub fn check_document_with(
    d: &Document,
    cache: &Cache,
    document: Option<&Path>,
    profile: &PreflightProfile,
    scope: Scope,
    links: &mut LinkListChecks,
) -> Vec<Issue> {
    let mut out = Vec::new();
    let mut text = TextFound::default();
    composed_stories(d, cache, profile, &mut text, &mut out);
    let shown = Shown::new(d, cache);
    if [Rule::Typography, Rule::Hyphenation, Rule::WhiteOverprint, Rule::MissingFonts].into_iter().any(|r| profile.on(r)) {
        story_text(d, cache, &shown, (profile, scope), &mut text);
    }
    if profile.on(Rule::Typography) {
        out.extend(ruby_kenten_issue(text.has_ruby, text.has_kenten));
    }
    if profile.on(Rule::MissingFonts) {
        missing_fonts(d, std::mem::take(&mut text.fonts), &mut out);
    }
    for message in std::mem::take(&mut text.unsupported_typography) {
        out.push(Issue::new(Rule::Typography, "unsupportedTypography", message, None, None));
    }
    let stays = |issues: &mut Vec<Issue>| {
        scope::retain(d, cache, scope, issues);
        pages::retain_shown_parent_items(d, cache, scope, issues);
    };
    hyphenation::report(d, cache, std::mem::take(&mut text.unhyphenated), &stays, &mut out);
    if profile.on(Rule::WhiteOverprint) {
        white_overprints(d, cache, text.white, &mut out);
    }
    for (face, chars, item) in text.missing_glyphs {
        let message = format!("Missing glyphs in {} {}: {}", face.family, face.style, listed_chars(&chars));
        let page = shown_page(d, cache, item);
        out.push(Issue::new(Rule::MissingGlyphs, "missingGlyphs", message, Some(item), page));
    }
    page_items(d, cache, document, profile, links, &mut out);
    if profile.on(Rule::RgbSwatches) && d.settings.intent == Intent::Print {
        rgb_swatches(d, &mut out);
    }
    // The graphics of table cells are no items: one warning stands for them all.
    if profile.on(Rule::LayerOverrides) && d.cell_graphics().into_iter().any(has_layer_changes) {
        out.push(Issue::new(Rule::LayerOverrides, "unsupportedGraphicLayers", designcraft_doc::GRAPHIC_LAYER_RENDERING_WARNING.into(), None, None));
    }
    rules::check(d, cache, &shown, profile, &stays, &mut out);
    if profile.on(Rule::Registration) {
        registration::check(d, cache, profile, &mut out);
    }
    settle(profile, &mut out);
    stays(&mut out);
    out
}

/// Gives the issues the severities `profile` sets and drops those of rules that are off.
fn settle(profile: &PreflightProfile, issues: &mut Vec<Issue>) {
    issues.retain_mut(|i| {
        let Some(rule) = Rule::from_ids(i.category, i.rule) else { return true };
        i.severity = severity_of(i.kind, profile.severity(rule));
        profile.on(rule)
    });
}

/// What the walks over the document's text find.
#[derive(Default)]
struct TextFound {
    missing_glyphs: Vec<(FaceRef, Vec<char>, ItemId)>,
    unsupported_typography: BTreeSet<String>,
    unhyphenated: hyphenation::Found,
    /// Ruby and kenten set to overprint in white, by the frame that shows them (`None`: a note's,
    /// a cell's or an unplaced story, which has no frame of its own).
    white: BTreeMap<Option<ItemId>, Vec<&'static str>>,
    /// Ruby and kenten in any text: the reflowable EPUB, HTML, RTF and text exports write neither, and PowerPoint may lose or alter them.
    has_ruby: bool,
    has_kenten: bool,
    fonts: super::fonts::FontTally,
}

/// Overset text and missing glyphs, from the composed stories.
fn composed_stories(d: &Document, cache: &Cache, profile: &PreflightProfile, found: &mut TextFound, out: &mut Vec<Issue>) {
    let (overset, glyphs) = (profile.on(Rule::Overset), profile.on(Rule::MissingGlyphs));
    if !overset && !glyphs {
        return;
    }
    for story in d.stories.values() {
        let cs = cache.get(d, story.id, None);
        if glyphs {
            missing_glyphs(&cs, None, 0, &mut found.missing_glyphs);
        }
        if let Some(lost) = Overset::of(d, story, &cs).filter(|_| overset) {
            let last = story.frames.last().copied();
            let location = last.and_then(|f| overset_location(d, cache, f));
            let (kind, message) = if story.frames.is_empty() {
                (UNPLACED_STORY, format!("Unplaced story {}: {} characters have no text frame", story.id, story.text.chars().count()))
            } else {
                ("overset", lost.message())
            };
            let item = location.as_ref().map(|(item, _, _)| *item).or(last);
            out.push(Issue::new(Rule::Overset, kind, message, item, location.and_then(|(_, page, _)| page)));
        }
    }
}

/// Paragraph and character settings of the text that shows, nested note and cell text included:
/// its fonts, typography that is not applied, ruby and kenten, languages without hyphenation and
/// white overprint.
fn story_text(d: &Document, cache: &Cache, shown: &Shown, (profile, scope): (&PreflightProfile, Scope), found: &mut TextFound) {
    super::fonts::for_each_story(d, &mut |story| {
        let Some(end) = shown.end(story) else { return };
        let ranges = story.para_ranges();
        let deleted = story.deleted_paras(&ranges);
        let mut walk = StoryWalk {
            d,
            cache,
            texts: shown,
            profile,
            story,
            text: hyphenation::StoryText::new(d, story),
            runs: story.runs().collect(),
            end,
            shown: None,
            certain: scope == Scope::ALL && !story.frames.is_empty() && !shown.on_parent(story),
        };
        for (pi, pf) in story.paras.iter().enumerate() {
            let Some(range) = ranges.get(pi) else { continue };
            // Overset from its start on.
            if range.start >= end && end < story.text.len() {
                break;
            }
            if deleted.get(pi) != Some(&true) {
                walk.paragraph(pf, range, found);
            }
        }
    });
}

/// [`story_text`] in one story.
struct StoryWalk<'a> {
    d: &'a Document,
    cache: &'a Cache,
    texts: &'a Shown,
    profile: &'a PreflightProfile,
    story: &'a Story,
    text: hyphenation::StoryText<'a>,
    runs: Vec<(Range<usize>, &'a CharFormat)>,
    /// Where the text that is looked at ends ([`Shown::end`]).
    end: usize,
    /// The byte ranges its frames show, asked for at the first finding that names a frame.
    shown: Option<Vec<(ItemId, Range<usize>)>>,
    /// No later step drops an issue about its frames.
    certain: bool,
}

impl StoryWalk<'_> {
    fn paragraph(&mut self, pf: &ParaFormat, range: &Range<usize>, found: &mut TextFound) {
        let d = self.d;
        let (para, base) = d.styles.resolve_para(pf);
        let has_rtl = |at: Range<usize>| self.story.text.get(at).is_some_and(|text| text.chars().any(designcraft_fonts::is_rtl));
        let typography = self.profile.on(Rule::Typography);
        let rtl = typography && has_rtl(range.clone());
        let hyphenate = self.profile.on(Rule::Hyphenation) && para.hyphenate;
        let mut hyphenated = hyphenate.then(|| hyphenation::Paragraph::new(range, &para, &base));
        // The runs this paragraph touches, found from the story's run list rather than by walking it again.
        let first_run = self.runs.partition_point(|(run, _)| run.end <= range.start);
        let last_run = first_run + self.runs.get(first_run..).unwrap_or_default().partition_point(|(run, _)| run.start < range.end);
        // An empty paragraph shows, in the font of its mark.
        let mut any_shown = range.is_empty();
        if range.is_empty()
            && let Some((run, f)) = self.runs.get(first_run)
            && run.contains(&range.start)
            && !d.hides_run(&base, f)
        {
            super::fonts::tally_run(d, &d.styles.resolve_char(&base, f), "", &mut found.fonts);
        }
        for k in first_run..last_run {
            let Some((run, f)) = self.runs.get(k) else { break };
            let at = run.start.max(range.start)..run.end.min(range.end).min(self.end);
            let props = d.styles.resolve_char(&base, f);
            if at.is_empty() || props.change == ChangeMark::Deleted || d.conditions_hide(&props.conditions) {
                continue;
            }
            any_shown = true;
            let text = self.story.text.get(at.clone()).unwrap_or_default();
            super::fonts::tally_run(d, &props, text, &mut found.fonts);
            found.has_ruby |= !props.ruby.is_empty();
            found.has_kenten |= props.kenten;
            if rtl && text.chars().any(designcraft_fonts::is_rtl) {
                arabic_run_typography(&props, &mut found.unsupported_typography);
            }
            if let Some(p) = &mut hyphenated {
                let (cache, texts, story, shown) = (self.cache, self.texts, self.story, &mut self.shown);
                let mut frames = |at| {
                    if story.frames.is_empty() {
                        return texts.hosts(d, cache, story);
                    }
                    let shown = shown.get_or_insert_with(|| texts.frames(d, cache, story));
                    white_overprint::frames_showing(story, shown, at)
                };
                p.check(&mut found.unhyphenated, self.certain, &self.text, &props, at.clone(), &mut frames);
            }
            let white = if self.profile.on(Rule::WhiteOverprint) { white_overprint::adornments(d, &props) } else { Vec::new() };
            if !white.is_empty() {
                let shown = self.shown.get_or_insert_with(|| self.texts.frames(d, self.cache, self.story));
                for frame in white_overprint::frames_showing(self.story, shown, at) {
                    let parts = found.white.entry(frame).or_default();
                    let new: Vec<_> = white.iter().filter(|part| !parts.contains(part)).copied().collect();
                    parts.extend(new);
                }
            }
        }
        if typography && any_shown {
            paragraph_typography(d, &para, rtl, &mut found.unsupported_typography);
        }
    }
}

/// Paragraph settings that are kept but not applied.
fn paragraph_typography(d: &Document, para: &ParaProps, has_rtl: bool, found: &mut BTreeSet<String>) {
    if has_rtl {
        if !matches!(para.arabic_justification.as_str(), "" | "DefaultJustification") {
            found.insert(format!(
                "Arabic justification policy `{}` is preserved; vendor-specific Naskh/Arabic algorithms are not implemented",
                para.arabic_justification
            ));
        }
        if para.paragraph_kashida_width.is_some() && para.arabic_justification != "DefaultJustification" {
            found.insert("Paragraph Kashida width preset is preserved; automatic elongation uses the engine's bounded allocation".into());
        }
    }
    match designcraft_doc::mojikumi::Rules::resolve(&d.styles, &para.mojikumi) {
        Err(reason) => {
            found.insert(format!("Mojikumi `{}` is not applied: {reason}", para.mojikumi));
        }
        Ok(Some(rules)) if rules.assumed_base() => {
            found.insert(format!("Mojikumi `{}` names no base set; its rules apply on the default half-em set", para.mojikumi));
        }
        Ok(_) => {}
    }
    if !matches!(
        para.kinsoku_type.as_str(),
        "" | "KinsokuPushInFirst" | "KinsokuPushOutFirst" | "KinsokuPushOutOnly" | "KinsokuPrioritizeAdjustmentAmount"
    ) {
        found.insert(format!("Kinsoku priority `{}` is preserved, but push-in/push-out priority is not applied", para.kinsoku_type));
    }
}

/// Arabic character settings of a run that are kept but not applied.
fn arabic_run_typography(props: &CharProps, found: &mut BTreeSet<String>) {
    use designcraft_doc::arabic::DiacriticPosition as P;
    if !matches!(props.diacritic_position, P::Default | P::OpenType) {
        found.insert(format!("Diacritic preset `{:?}` is preserved; font OpenType anchors and explicit offsets are used", props.diacritic_position));
    }
    if !matches!(props.positional_form.as_str(), "" | "None" | "Calculate" | "Initial" | "Medial" | "Final" | "Isolated") {
        found.insert(format!("Unknown positional form `{}` is preserved but not applied", props.positional_form));
    }
}

/// The fonts of the text that shows (`used`) that are not installed. The text is counted as Find
/// Font counts it, so unused entries of a composite font are not missing.
fn missing_fonts(d: &Document, used: super::fonts::FontTally, out: &mut Vec<Issue>) {
    let mut missing: Vec<String> = Vec::new();
    for font in super::fonts::describe_fonts(d, used) {
        if font.style_missing {
            let message = format!("Missing font style: {} {} (using {} {})", font.family, font.style, font.resolved_family, font.resolved_style);
            out.push(Issue::new(Rule::MissingFonts, "missingFontStyle", message, None, None));
        }
        if font.missing && !missing.contains(&font.family) {
            missing.push(font.family);
        }
    }
    out.extend(missing.into_iter().map(|f| Issue::new(Rule::MissingFonts, "missingFont", format!("Missing font: {f}"), None, None)));
}

/// White overprint of ruby and kenten (`text`, by frame), then of page items.
fn white_overprints(d: &Document, cache: &Cache, text: BTreeMap<Option<ItemId>, Vec<&'static str>>, out: &mut Vec<Issue>) {
    let (items, printed_frames) = white_overprint::printed(cache, d);
    for (item, parts) in text {
        // A frame PDF export leaves out (hidden, nonprinting, on a hidden or nonprintable layer,
        // on a parent page no page shows) prints none of its text.
        let page = match item {
            Some(id) => match printed_frames.get(&id) {
                Some(page) => *page,
                None => continue,
            },
            None => None,
        };
        out.extend(white_overprint::issue(&parts, item, page));
    }
    out.extend(items);
}

/// The items of the spreads, then of the parent spreads, in drawing order, groups and frames
/// before what they hold: each with its spread and the transform of what it is in.
fn walk_items(d: &Document, f: &mut dyn FnMut(SpreadRef, &Item, Affine)) {
    let document = d.spreads.iter().enumerate().map(|(i, sp)| (SpreadRef::Doc(i), sp));
    for (at, sp) in document.chain(d.parents.iter().enumerate().map(|(i, sp)| (SpreadRef::Parent(i), sp))) {
        // Carry the ancestor transform in the same order as rendering, retaining pre-order.
        let mut pending: Vec<_> = sp.items.iter().rev().map(|it| (it.as_ref(), Affine::IDENTITY)).collect();
        while let Some((it, parent)) = pending.pop() {
            let xf = parent * it.xf;
            pending.extend(it.children().iter().rev().map(|child| (child.as_ref(), xf)));
            f(at, it, parent);
        }
    }
}

/// The rules about objects, in the order [`objects::walk_objects`] comes by them: strokes, placed
/// graphics (a table cell's too) and empty text frames.
fn page_items(d: &Document, cache: &Cache, document: Option<&Path>, profile: &PreflightProfile, links: &mut LinkListChecks, out: &mut Vec<Issue>) {
    objects::walk_objects(d, cache, &mut |placed| {
        let page = placed.page;
        let it = match placed.object {
            Object::Item(it) => it,
            Object::Cell { frame, graphic } => {
                placed_graphic(d, &PlacedGraphic { graphic, item: frame, xf: placed.parent, page }, document, profile, links, out);
                return;
            }
        };
        let xf = placed.parent * it.xf;
        if profile.on(Rule::StrokeWeight) && drawn::paints_itself(it) {
            out.extend(rules::thin_stroke(it, xf, page, profile));
        }
        match &it.content {
            Content::Graphic(graphic) => {
                if has_layer_changes(graphic) {
                    let message = designcraft_doc::GRAPHIC_LAYER_RENDERING_WARNING.into();
                    out.push(Issue::new(Rule::LayerOverrides, "unsupportedGraphicLayers", message, Some(it.id), page));
                }
                placed_graphic(d, &PlacedGraphic { graphic, item: it.id, xf, page }, document, profile, links, out);
            }
            // An empty frame of a parent page waits for the text of the pages.
            Content::Text(tf) if matches!(placed.spread, SpreadRef::Doc(_)) && d.story(tf.story).is_some_and(|s| s.is_empty()) => {
                out.push(Issue::new(Rule::EmptyFrames, "emptyText", "Empty text frame".into(), Some(it.id), page));
            }
            _ => {}
        }
    });
}

fn has_layer_changes(g: &Graphic) -> bool {
    g.layer_options.as_deref().is_some_and(designcraft_doc::GraphicLayerOptions::has_visibility_overrides)
}

/// A graphic on a page.
struct PlacedGraphic<'a> {
    graphic: &'a Graphic,
    /// The item to show for it: its frame, or the text frame with the table it is in.
    item: ItemId,
    /// From the space `graphic` is placed in to the spread's.
    xf: Affine,
    page: Option<usize>,
}

/// The file and the resolution of a placed graphic.
fn placed_graphic(
    d: &Document,
    g: &PlacedGraphic,
    document: Option<&Path>,
    profile: &PreflightProfile,
    links: &mut LinkListChecks,
    out: &mut Vec<Issue>,
) {
    if profile.on(Rule::ModifiedLinks) {
        out.extend(modified_link(d, g, document, links));
    }
    if profile.on(Rule::MissingLinks) {
        out.extend(missing_link(d, g, document));
    }
    resolution(d, g, profile, out);
}

/// A linked file that is not the one placed: exports use the file as it is now.
fn modified_link(d: &Document, g: &PlacedGraphic, document: Option<&Path>, links: &mut LinkListChecks) -> Option<Issue> {
    let a = d.assets.get(&g.graphic.asset)?;
    if !a.data.is_linked() || !super::links::link_modified(a, document, links) {
        return None;
    }
    let message = format!("Modified link: {} (exports use the file as it is now)", a.link.as_deref().unwrap_or(&a.name));
    Some(Issue::new(Rule::ModifiedLinks, "modifiedLink", message, Some(g.item), g.page))
}

/// A placed graphic whose asset or linked file is not there.
fn missing_link(d: &Document, g: &PlacedGraphic, document: Option<&Path>) -> Option<Issue> {
    let message = match d.assets.get(&g.graphic.asset) {
        None => "Missing graphic".into(),
        Some(a) if link_gone(a, document) => {
            let name = a.link.as_deref().unwrap_or(&a.name);
            match a.link.as_deref().and_then(|l| super::links::refused(l, document)) {
                Some(why) => format!("Missing link: {name} ({why})"),
                None => format!("Missing link: {name}"),
            }
        }
        Some(_) => return None,
    };
    Some(Issue::new(Rule::MissingLinks, "missingLink", message, Some(g.item), g.page))
}

/// An auto-embedded graphic outputs its copy whether or not its file is there.
fn link_gone(a: &designcraft_doc::Asset, document: Option<&Path>) -> bool {
    a.data.is_empty() || (!a.auto_embedded && super::links::link_missing(a, document))
}

/// The effective resolution of a placed image in a print document.
fn resolution(d: &Document, g: &PlacedGraphic, profile: &PreflightProfile, out: &mut Vec<Issue>) {
    let Some(a) = d.assets.get(&g.graphic.asset).filter(|_| d.settings.intent == Intent::Print) else { return };
    // Placed PDF and SVG pages export as vectors; `pixels` is only the preview's.
    let vector = a.mime == "application/pdf" || a.mime == "image/svg+xml";
    let Some((pw, ph)) = a.pixels.filter(|_| !vector) else { return };
    // Measure each image axis in points, not its rotated bounding box or
    // cropped frame. Either axis can fall below the minimum resolution.
    let [xx, yx, xy, yy, _, _] = (g.xf * g.graphic.xf).as_coeffs();
    let ppi = |pixels: u32, points: f64| f64::from(pixels) / (points / 72.0).max(1e-6);
    let size = g.graphic.size;
    let ppi = ppi(pw, xx.hypot(yx) * size.0).min(ppi(ph, xy.hypot(yy) * size.1));
    let (lowest, highest) = (profile.number(Rule::LowResolution, "minPpi"), profile.number(Rule::HighResolution, "maxPpi"));
    // Each on its own: a limit given for one check can lie beyond the profile's other one.
    if ppi < lowest {
        let message = format!("{}: effective {ppi:.0} ppi (< {lowest:.0})", a.name);
        out.push(Issue::new(Rule::LowResolution, "lowResolution", message, Some(g.item), g.page));
    }
    if ppi > highest {
        let message = format!("{}: effective {ppi:.0} ppi (> {highest:.0})", a.name);
        out.push(Issue::new(Rule::HighResolution, "highResolution", message, Some(g.item), g.page));
    }
}

fn rgb_swatches(d: &Document, out: &mut Vec<Issue>) {
    for sw in &d.swatches {
        if let designcraft_color::SwatchValue::Color { color: designcraft_color::Color::Rgb { .. }, .. } = sw.value {
            out.push(Issue::new(Rule::RgbSwatches, "rgbColor", format!("RGB swatch in a print document: {}", sw.name), None, None));
        }
    }
}

/// The warning that the exports without ruby or kenten leave out the ones the document uses.
fn ruby_kenten_issue(ruby: bool, kenten: bool) -> Option<Issue> {
    let (what, it) = match (ruby, kenten) {
        (true, true) => ("Ruby and kenten are", "them"),
        (true, false) => ("Ruby is", "it"),
        (false, true) => ("Kenten is", "it"),
        (false, false) => return None,
    };
    let message =
        format!("{what} left out of EPUB (reflowable), HTML, RTF and text exports; PowerPoint export may lose or alter {it}; PDF export draws {it}");
    Some(Issue::new(Rule::Typography, "rubyKentenExport", message, None, None))
}

/// The profile, the scope and the page range that `p`, the parameters of command `cmd`, asks for.
fn request(s: &Session, cmd: &str, p: &Value) -> Result<(Resolved, Scope, Option<Vec<usize>>)> {
    let used = match state::name_param(cmd, p, "profile")? {
        Some(name) => state::named(s, cmd, name)?,
        None => resolved(s),
    };
    let scope = state::scope_params(cmd, p, s.prefs.preflight.scope())?;
    let pages = match p.get("pages") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => {
            pages::read_range(&s.doc()?.doc, text, super::export::numbering(cmd, p)?).map_err(|why| bad(cmd, format!("`pages`: {why}")))?
        }
        Some(_) => return Err(bad(cmd, "`pages` is a page range, such as \"1-8, 3\"")),
    };
    Ok((used, scope, pages))
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "preflight.run";
    let (mut used, scope, pages) = request(s, CMD, p)?;
    let limit = |key: &str, what: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|v| v.is_finite() && *v >= 0.0).map(Some).ok_or_else(|| bad(CMD, format!("`{key}`: {what}"))),
    };
    for (rule, id, given) in [
        (Rule::LowResolution, "minPpi", limit("minPpi", "a resolution in ppi, 0 or more")?),
        (Rule::InkLimit, "percent", limit("inkLimit", "a percentage, 0 or more")?),
    ] {
        if let Some(given) = given {
            used.profile.set_on(rule, true);
            used.profile.override_number(rule, id, given);
        }
    }
    let row_limit = match p.get("rowLimit") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| bad(CMD, "`rowLimit`: a whole number, 0 or more"))?),
    };
    let mut issues = full_check(s, &used.profile, scope)?;
    let found = issues.len();
    if let Some(pages) = &pages {
        issues = on_pages(&s.doc()?.doc, &s.cache, issues, pages);
    }
    let (errors, warnings) = counts(&issues);
    let mut out = json!({"errors": errors, "warnings": warnings, "profile": state::profile_json(&used)});
    if pages.is_some() {
        out["outOfRange"] = json!(found - issues.len());
    }
    if let Some(limit) = row_limit {
        let (kept, capped) = pages::limited(issues, usize::try_from(limit).unwrap_or(usize::MAX));
        issues = kept;
        out["capped"] = json!(capped);
    }
    out["issues"] = json!(issues);
    Ok(out)
}

/// The `issues` of `d` that a list limited to `pages` has ([`pages::listed`]).
fn on_pages(d: &Document, cache: &Cache, issues: Vec<Issue>, pages: &[usize]) -> Vec<Issue> {
    let listed = pages::listed(d, cache, &issues, pages);
    issues.into_iter().zip(listed).filter(|(_, listed)| *listed).map(|(issue, _)| issue).collect()
}

/// `preflight.info`.
fn info_query(s: &mut Session, p: &Value) -> Result<Value> {
    let in_book = in_open_book(s);
    match p.get("kind") {
        None | Some(Value::Null) => Ok(info::INFO.iter().map(|i| i.json(in_book)).collect::<Vec<_>>().into()),
        Some(v) => {
            let found = v.as_str().and_then(info::info_of);
            found.map(|i| i.json(in_book)).ok_or_else(|| bad("preflight.info", format!("no issue kind {v}")))
        }
    }
}

#[cfg(test)]
fn basic(s: &mut Session) -> Vec<Issue> {
    check(s, &PreflightProfile::default(), Scope::ALL)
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
        assert!(!basic(&mut s).iter().any(|i| i.kind == "unsupportedTypography"));
        s.execute("type.para", &json!({"attrs": {"arabicJustification": "NaskhJustification", "paragraphKashidaWidth": 2}})).unwrap();
        s.execute("type.char", &json!({"attrs": {"diacriticPosition": "tight"}})).unwrap();
        let issues = basic(&mut s);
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
        let issues = basic(&mut s);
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

#[cfg(test)]
mod ruby_kenten_export_tests {
    use super::*;

    fn kinds(s: &mut Session) -> Vec<String> {
        basic(s).into_iter().filter(|i| i.kind == "rubyKentenExport").map(|i| i.message).collect()
    }

    fn doc_with(text: &str, attrs: Value) -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [0, 0, 300, 200], "content": "text", "text": text})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": text.len()})).unwrap();
        s.execute("type.char", &json!({"attrs": attrs})).unwrap();
        s
    }

    /// The HTML, reflowable EPUB, RTF and text exports write no ruby or kenten, and PowerPoint writes their characters as text
    /// where it can (a mark in mid-line, out of place); preflight said nothing.
    #[test]
    fn ruby_and_kenten_the_other_exports_drop_are_reported() {
        let mut s = doc_with("漢字です", json!({}));
        assert!(kinds(&mut s).is_empty());
        let mut s = doc_with("漢字です", json!({"ruby": "かんじ"}));
        assert_eq!(
            kinds(&mut s),
            ["Ruby is left out of EPUB (reflowable), HTML, RTF and text exports; PowerPoint export may lose or alter it; PDF export draws it"]
        );
        let mut s = doc_with("漢字です", json!({"kenten": true}));
        assert_eq!(
            kinds(&mut s),
            ["Kenten is left out of EPUB (reflowable), HTML, RTF and text exports; PowerPoint export may lose or alter it; PDF export draws it"]
        );
        let mut s = doc_with("漢字です", json!({"ruby": "かんじ", "kenten": true}));
        assert_eq!(
            kinds(&mut s),
            [
                "Ruby and kenten are left out of EPUB (reflowable), HTML, RTF and text exports; PowerPoint export may lose or alter them; PDF export draws them"
            ]
        );
    }

    /// Ruby on paragraphs is one finding, and the check grows with the text, not with its square.
    #[test]
    fn many_paragraphs_with_ruby_give_one_finding() {
        let text = "漢字\n".repeat(2000);
        let mut s = doc_with(&text, json!({"ruby": "かんじ"}));
        assert_eq!(kinds(&mut s).len(), 1);
    }
}
