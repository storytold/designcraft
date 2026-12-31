//! Live preflight (the Preflight panel and the status-bar indicator): overset text, missing
//! fonts and glyphs, missing or low-resolution graphics, RGB content in print documents, empty
//! text frames, white or [Paper] set to overprint, hyphenation asked for in a language with no
//! patterns, ruby and kenten that some exports leave out; and, when asked for, total ink over a limit.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use designcraft_compose::{Cache, ComposedStory};
use designcraft_doc::{
    ChangeMark, CharFormat, CharProps, Content, Document, Graphic, Intent, Item, ItemId, ItemLoc, ItemPath, ParaFormat, ParaProps, SpreadRef, Story,
};
use designcraft_fonts::FaceRef;
use designcraft_geom::{Affine, BezPath, Line, ParamCurve, Point, Rect, Shape};
use designcraft_pdf::{drawn_children, item_exported, layer_exported};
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

/// Entries the host indexes of one pass keep at most, across all of them: a frame placed on each of
/// many pages is a host composition per page, and each is indexed for as long as it is asked about.
const MAX_INDEXED_PLACEMENTS: usize = 1 << 21;

/// Where a frame on a parent page is drawn, as (page that shows it, page it shows on) pairs in
/// order, shared by everything that asks. The first is the page whose text it is (its page number,
/// its section), the second the page of the spread whose sheet it falls on: a frame on the left
/// of a right-hand parent page lands on the left-hand page of the spread, so the PDF has it there
/// and the page that shows the parent does not.
type Pages = Rc<[(usize, usize)]>;

/// The pairs of `pages` for the page `host` shows the frame on.
fn on_host(pages: &[(usize, usize)], host: usize) -> &[(usize, usize)] {
    let from = pages.partition_point(|(h, _)| *h < host);
    let len = pages[from..].partition_point(|(h, _)| *h == host);
    &pages[from..from + len]
}

// Use the real item key in production and count key comparisons in the regression.
#[cfg(not(test))]
use designcraft_doc::ItemId as ShownChild;

#[cfg(test)]
#[derive(Eq)]
struct ShownChild(u64);

#[cfg(test)]
impl std::hash::Hash for ShownChild {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

#[cfg(test)]
impl PartialEq for ShownChild {
    fn eq(&self, other: &Self) -> bool {
        ANCHORED_CHILD_COMPARISONS.with(|n| n.set(n.get() + 1));
        self.0 == other.0
    }
}

/// Where each item is, found by one walk of the document the first time one is asked about.
/// `Document::find` scans every spread for each question, so a report that asks about each of a
/// book's frames was quadratic in them. The first item with an id wins, as it does in `find`.
struct Locator<'a> {
    d: &'a Document,
    at: std::cell::OnceCell<HashMap<ItemId, ItemLoc>>,
    /// First absolute page in each spread, with a sentinel for the end of the document.
    spread_starts: std::cell::OnceCell<Vec<usize>>,
    /// The anchored items and their containing stories, indexed in one walk.
    anchored: std::cell::OnceCell<HashMap<ItemId, (designcraft_doc::StoryId, &'a Item)>>,
    /// The anchored items the PDF does not draw inside their own anchored object: hidden or
    /// nonprinting, in a group that is, or in an inactive state, found by one walk as `anchored` is.
    undrawn: std::cell::OnceCell<std::collections::HashSet<ItemId>>,
    /// The pages that draw each parent-page frame asked about ([`parent_item_pages`]).
    drawn: RefCell<HashMap<ItemId, Pages>>,
    /// Entries in `drawn` (a list's length and one for the item), kept within the budget of `hosts`.
    drawn_held: std::cell::Cell<usize>,
    /// The pages that could draw the frames of each story ([`story_pages`]).
    story_pages: RefCell<HashMap<designcraft_doc::StoryId, Option<Pages>>>,
    /// The frame that holds each anchored item, per host composition ([`Locator::host_in`]).
    hosts: RefCell<HostIndexes>,
    /// What the sheet that carries each page draws, bleed included ([`designcraft_pdf::page_reach`]),
    /// for the pages an export has; any other page reaches as far as its own trim.
    reach: HashMap<usize, designcraft_geom::Rect>,
    /// Frames whose text the PDF replaced with a widget.
    widget_frames: std::collections::HashSet<ItemId>,
}

#[derive(Clone, Copy)]
struct HostPlacement {
    host: ItemId,
    /// Items below the host through this item, including enclosing groups.
    depth: usize,
    /// Anchored frame text coordinates into the host's text coordinates.
    text_xf: Affine,
}

/// Which frame of a composed story holds each item placed in it, one sorted table per story and
/// page it was composed for, built the first time that composition is asked about.
struct HostIndexes {
    tables: HashMap<(designcraft_doc::StoryId, Option<usize>), Rc<[(ItemId, HostPlacement)]>>,
    /// Entries in `tables` (a key and a row for each): never more than `budget`; the tables are
    /// dropped together to make room.
    held: usize,
    budget: usize,
}

impl<'a> Locator<'a> {
    fn new(d: &'a Document) -> Self {
        Self::with_budget(d, MAX_INDEXED_PLACEMENTS)
    }

    fn with_budget(d: &'a Document, budget: usize) -> Self {
        Locator {
            d,
            at: std::cell::OnceCell::new(),
            spread_starts: std::cell::OnceCell::new(),
            anchored: std::cell::OnceCell::new(),
            undrawn: std::cell::OnceCell::new(),
            drawn: RefCell::default(),
            drawn_held: std::cell::Cell::new(0),
            story_pages: RefCell::default(),
            hosts: RefCell::new(HostIndexes { tables: HashMap::new(), held: 0, budget }),
            reach: HashMap::new(),
            widget_frames: Default::default(),
        }
    }

    fn spread_starts(&self) -> &[usize] {
        self.spread_starts.get_or_init(|| {
            let counts = self.d.spreads.iter().scan(0, |total, spread| {
                *total += spread.pages.len();
                Some(*total)
            });
            std::iter::once(0).chain(counts).collect()
        })
    }

    fn page_loc(&self, page: usize) -> Option<(usize, usize)> {
        let starts = self.spread_starts();
        let si = starts.partition_point(|&start| start <= page) - 1;
        (si < self.d.spreads.len()).then(|| (si, page - starts[si]))
    }

    /// The pages' reach as the export being checked has it (see [`designcraft_pdf::page_reach`]).
    fn with_reach(mut self, reach: Vec<(usize, designcraft_geom::Rect)>) -> Self {
        self.reach = reach.into_iter().collect();
        self
    }

    /// Whether the sheet that carries `page` (whose own trim is `trim`) draws part of `bounds`
    /// (spread coordinates): they overlap on both axes, its bleed included when the export has one.
    fn reaches(&self, page: usize, trim: designcraft_geom::Rect, bounds: designcraft_geom::Rect) -> bool {
        let r = self.reach.get(&page).copied().unwrap_or(trim);
        bounds.x1 > r.x0 && bounds.x0 < r.x1 && bounds.y1 > r.y0 && bounds.y0 < r.y1
    }

    /// Whether a list of `cost` entries can be remembered: the lists asked for ([`parent_item_pages`],
    /// [`story_pages`]) share a budget with the host tables, so what a pass holds is bounded.
    ///
    /// One budget covers both: the entries of the host tables and those of the lists together never
    /// pass it. The tables can be rebuilt, so they are dropped to make room for a list.
    fn keep(&self, cost: usize) -> bool {
        let held = self.drawn_held.get();
        let mut hosts = self.hosts.borrow_mut();
        if held + cost > hosts.budget {
            return false;
        }
        if hosts.held + held + cost > hosts.budget {
            hosts.tables.clear();
            hosts.held = 0;
        }
        self.drawn_held.set(held + cost);
        true
    }

    /// The frame of `owner`'s composition for `page` that holds the anchored item `id` among its
    /// objects (or those of its notes and cells), the first one in frame order; `None` when that
    /// composition does not place it. The composition is walked once, not once per question.
    fn host_in(&self, cache: &Cache, owner: designcraft_doc::StoryId, page: Option<usize>, id: ItemId) -> Option<ItemId> {
        self.host_placement(cache, owner, page, id).map(|p| p.host)
    }

    fn host_placement(&self, cache: &Cache, owner: designcraft_doc::StoryId, page: Option<usize>, id: ItemId) -> Option<HostPlacement> {
        let table = self.hosts.borrow().tables.get(&(owner, page)).cloned();
        let table = table.unwrap_or_else(|| {
            let table = host_table(self.d, &cache.get(self.d, owner, page));
            let mut hosts = self.hosts.borrow_mut();
            // A table costs one entry for its key and one for each row, as a list does: one that
            // places nothing is still a map entry. A table that would not fit the budget (with the
            // lists already kept) by itself is used for this question and not kept.
            let cost = table.len() + 1;
            if cost + self.drawn_held.get() <= hosts.budget {
                if hosts.held + cost + self.drawn_held.get() > hosts.budget {
                    hosts.tables.clear();
                    hosts.held = 0;
                }
                hosts.held += cost;
                hosts.tables.insert((owner, page), table.clone());
            }
            table
        });
        table.binary_search_by_key(&id, |(item, _)| *item).ok().map(|i| table[i].1)
    }

    fn find(&self, id: ItemId) -> Option<&ItemLoc> {
        fn walk<'i>(items: impl Iterator<Item = &'i Arc<Item>>, spread: SpreadRef, path: &mut ItemPath, at: &mut HashMap<ItemId, ItemLoc>) {
            for (i, it) in items.enumerate() {
                path.push(i);
                at.entry(it.id).or_insert_with(|| ItemLoc { spread, path: path.clone() });
                walk(it.children().iter(), spread, path, at);
                path.pop();
            }
        }
        self.at
            .get_or_init(|| {
                let mut at = HashMap::new();
                for r in self.d.spread_refs() {
                    if let Some(sp) = self.d.spread(r) {
                        walk(sp.items.iter(), r, &mut Vec::new(), &mut at);
                    }
                }
                at
            })
            .get(&id)
    }

    /// The item and its top-level story. The first match wins, as in [`Document::anchored_items`].
    fn anchored_item(&self, id: ItemId) -> Option<(designcraft_doc::StoryId, &'a Item)> {
        self.anchored
            .get_or_init(|| {
                let mut anchored = HashMap::new();
                for (owner, it) in self.d.anchored_items() {
                    anchored.entry(it.id).or_insert((owner, it));
                }
                anchored
            })
            .get(&id)
            .copied()
    }

    fn owner(&self, id: ItemId) -> Option<designcraft_doc::StoryId> {
        self.anchored_item(id).map(|(owner, _)| owner)
    }

    fn text_item(&self, id: ItemId) -> Option<&'a Item> {
        self.find(id).and_then(|loc| self.d.item_at(loc)).or_else(|| self.anchored_item(id).map(|(_, it)| it))
    }

    /// Whether the PDF skips `id`, an item anchored in text, because it or an object around it in
    /// the anchored tree is hidden, nonprinting or in an inactive state. The host it sits in and
    /// that host's own anchors are asked about apart ([`frame_drawn`]).
    fn anchored_undrawn(&self, id: ItemId) -> bool {
        fn walk(it: &Item, drawn: bool, out: &mut std::collections::HashSet<ItemId>) {
            let drawn = drawn && item_exported(it);
            if !drawn {
                out.insert(it.id);
            }
            let shown: std::collections::HashSet<ShownChild> =
                if drawn { drawn_children(it).map(|c| ShownChild(c.id.0)).collect() } else { Default::default() };
            for c in it.children() {
                walk(c, shown.contains(&ShownChild(c.id.0)), out);
            }
        }
        self.undrawn
            .get_or_init(|| {
                let mut out = std::collections::HashSet::new();
                let mut stories: Vec<&designcraft_doc::Story> = self.d.stories.values().map(|st| st.as_ref()).collect();
                while let Some(story) = stories.pop() {
                    stories.extend(story.notes.iter().chain(&story.endnotes).map(|n| &n.text));
                    stories.extend(story.tables.values().flat_map(|t| t.cells.iter().map(|c| &c.text)));
                    for o in &story.objects {
                        walk(&o.item, true, &mut out);
                    }
                }
                out
            })
            .contains(&id)
    }
}

/// The items `cs` places as anchored objects, each with the frame that holds it: the objects of
/// the frame itself, of its footnotes and of its table cells, and everything inside them.
/// Sorted by item; an item two frames hold goes with the first.
fn host_table(d: &Document, cs: &ComposedStory) -> Rc<[(ItemId, HostPlacement)]> {
    fn record(d: &Document, it: &Item, parent: Affine, host: ItemId, depth: usize, table: &mut Vec<(ItemId, HostPlacement)>) {
        let xf = parent * it.xf;
        table.push((it.id, HostPlacement { host, depth, text_xf: xf * d.text_local(it) }));
        for child in it.children() {
            record(d, child, xf, host, depth + 1, table);
        }
    }

    let mut table = Vec::new();
    for top in &cs.frames {
        let mut pending = vec![(top, Affine::IDENTITY)];
        while let Some((frame, xf)) = pending.pop() {
            for object in &frame.objects {
                #[cfg(test)]
                HOST_OBJECTS_VISITED.with(|n| n.set(n.get() + 1));
                record(d, &object.object.item, xf * Affine::translate(object.origin.to_vec2()), top.frame, 1, &mut table);
            }
            pending.extend(frame.notes.iter().flat_map(|n| n.text.frames.iter().map(|f| (f, xf * Affine::translate(n.origin.to_vec2())))));
            pending.extend(frame.tables.iter().flat_map(|t| &t.cells).flat_map(|c| c.text.frames.iter().map(|f| (f, xf * c.text_xf()))));
        }
    }
    // Stable: of equal ids the first pushed, the first frame's, stays.
    table.sort_by_key(|(item, _)| *item);
    table.dedup_by_key(|(item, _)| *item);
    table.into()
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
fn pages_of(locs: &Locator, sr: SpreadRef, it: &Item, parent: Affine) -> (Option<usize>, Vec<usize>) {
    let SpreadRef::Doc(si) = sr else { return (None, vec![]) };
    let Some(sp) = locs.d.spreads.get(si) else { return (None, vec![]) };
    let bounds = parent.transform_rect_bbox(it.bounds());
    // Use the same prefix table as document_text_pages. Counting all earlier
    // spreads per overset story is quadratic for one thread per spread.
    let first = locs.spread_starts()[si];
    let centre = first + sp.page_at_x(bounds.center().x).unwrap_or(0);
    let touched: Vec<usize> =
        sp.pages.iter().enumerate().filter(|(_, pg)| bounds.x1 > pg.x && bounds.x0 < pg.x + pg.width).map(|(i, _)| first + i).collect();
    // A frame wholly on the pasteboard touches no page's span; it still belongs to the page
    // `page_at_x` nominates, so the two functions agree about where it is.
    (Some(centre), if touched.is_empty() { vec![centre] } else { touched })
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

/// Follow the known child indexes instead of searching each sibling subtree.
fn draws(mut it: &Item, path: &[usize]) -> bool {
    for &index in path {
        if !item_exported(it) || (!it.has_nested_items() && !it.states.is_empty() && it.active_state != index) {
            return false;
        }
        let Some(child) = it.children().get(index) else { return false };
        it = child;
    }
    item_exported(it)
}

/// Whether the PDF draws `target`, a frame on a document page (or in a group there): its layer is
/// shown and printed, and neither it nor a group around it is hidden or nonprinting, or in an
/// inactive state. A frame on a parent page, or none the document has, is not asked about here.
fn doc_frame_drawn(locs: &Locator, target: ItemId) -> bool {
    let d = locs.d;
    let Some(loc) = locs.find(target).filter(|loc| matches!(loc.spread, SpreadRef::Doc(_))) else { return true };
    let Some(top) = d.spread(loc.spread).and_then(|sp| sp.items.get(loc.top())) else { return true };
    d.layer(top.layer).is_some_and(layer_exported) && draws(top, &loc.path[1..])
}

/// Locate an anchored frame in the text coordinates of its outer document or parent frame.
fn text_host(locs: &Locator, cache: &Cache, frame: ItemId, page: Option<usize>) -> Option<(ItemId, Affine)> {
    let mut current = frame;
    let mut xf = Affine::IDENTITY;
    // Count the PDF item stack from the inside out. The spread path
    // includes the outer frame and any groups above it.
    let mut depth = 0;
    while designcraft_pdf::item_depth_allowed(depth + 1) {
        if let Some(loc) = locs.find(current) {
            return designcraft_pdf::item_depth_allowed(depth + loc.path.len()).then_some((current, xf));
        }
        if locs.anchored_undrawn(current) {
            return None;
        }
        let placement = locs.host_placement(cache, locs.owner(current)?, page, current)?;
        depth += placement.depth;
        xf = placement.text_xf * xf;
        current = placement.host;
    }
    None
}

/// A curve can cross a sheet corner without either endpoint entering the sheet.
/// Split at the four edges and sample each open interval. A sheet enclosed by a
/// filled path has no crossing, so also check its winding at the centre.
fn path_reaches(path: &BezPath, xf: Affine, sheet: Rect, filled: bool) -> bool {
    let inside = |p: Point| sheet.x0 < p.x && p.x < sheet.x1 && sheet.y0 < p.y && p.y < sheet.y1;
    let a = sheet.origin();
    let b = Point::new(sheet.x1, sheet.y0);
    let c = Point::new(sheet.x1, sheet.y1);
    let d = Point::new(sheet.x0, sheet.y1);
    for seg in path.segments() {
        let seg = xf * seg;
        if inside(seg.start()) || inside(seg.end()) {
            return true;
        }
        let bounds = seg.bounding_box();
        if bounds.x1 <= sheet.x0 || bounds.x0 >= sheet.x1 || bounds.y1 <= sheet.y0 || bounds.y0 >= sheet.y1 {
            continue;
        }
        // A cubic has at most three intersections per edge.
        let mut cuts = [0.0; 14];
        cuts[1] = 1.0;
        let mut n = 2;
        for edge in [Line::new(a, b), Line::new(b, c), Line::new(c, d), Line::new(d, a)] {
            for hit in seg.intersect_line(edge) {
                cuts[n] = hit.segment_t.clamp(0.0, 1.0);
                n += 1;
            }
        }
        cuts[..n].sort_unstable_by(f64::total_cmp);
        if cuts[..n].windows(2).any(|ts| ts[0] < ts[1] && inside(seg.eval((ts[0] + ts[1]) * 0.5))) {
            return true;
        }
    }
    filled && xf.determinant() != 0.0 && path.contains(xf.inverse() * sheet.center())
}

/// Test the placed glyph ink bounds. Even a sliver of a glyph can be on the sheet
/// while its centre is past the trim or bleed edge.
fn text_reaches(cs: &ComposedStory, frame: &designcraft_compose::FrameText, xf: Affine, sheet: designcraft_geom::Rect) -> bool {
    let fonts = designcraft_fonts::FontDb::global();
    frame.lines.iter().any(|line| {
        line.glyphs.iter().filter(|g| g.visible && g.sx > 0.0 && g.sy > 0.0).any(|g| {
            let outline = fonts.outline(&g.face, g.gid);
            // An empty .notdef still needs a warning where its fallback box would be.
            if outline.elements().is_empty() {
                return false;
            }
            let style = &cs.styles[g.style as usize];
            let skew = Affine::new([1.0, 0.0, -style.skew.to_radians().tan(), 1.0, 0.0, 0.0]);
            let slant = style.shatai_xf(g, line.baseline).unwrap_or(Affine::IDENTITY);
            let turn = if frame.vertical { g.vertical_xf(line.baseline).unwrap_or(Affine::IDENTITY) } else { Affine::IDENTITY };
            let pos = Affine::translate((g.x, line.baseline + g.y));
            let ink = outline.bounding_box();
            let stroke = if style.stroke != designcraft_color::swatch::NONE {
                style.stroke_weight * if style.stroke_behind_fill { 1.0 } else { 0.5 }
            } else {
                0.0
            };
            let ink = (skew * Affine::scale_non_uniform(g.sx, g.sy)).transform_rect_bbox(ink).inflate(stroke, stroke);
            let placed = xf * turn * slant * pos;
            if placed.transform_rect_bbox(ink).intersect(sheet).area() <= 0.0 {
                return false;
            }
            let local = skew * Affine::scale_non_uniform(g.sx, g.sy);
            if path_reaches(&outline, placed * local, sheet, true) {
                return true;
            }
            if stroke <= 0.0 {
                return false;
            }
            use designcraft_geom::kurbo::{Stroke, StrokeOpts, stroke as expand};
            let edge = expand(local * outline.as_ref(), &Stroke::new(stroke * 2.0), &StrokeOpts::default(), 0.01);
            path_reaches(&edge, placed, sheet, true)
        })
    }) || frame
        .notes
        .iter()
        .any(|note| note.text.frames.iter().any(|f| text_reaches(&note.text, f, xf * Affine::translate(note.origin.to_vec2()), sheet)))
        || frame
            .tables
            .iter()
            .flat_map(|t| &t.cells)
            .any(|cell| cell.text.frames.iter().any(|f| text_reaches(&cell.text, f, xf * cell.text_xf(), sheet)))
}

struct SheetText<'a> {
    story: &'a ComposedStory,
    frame: &'a designcraft_compose::FrameText,
    item: Option<&'a Item>,
    overset: bool,
}

impl SheetText<'_> {
    fn reaches(&self, doc: &Document, xf: Affine, sheet: Rect) -> bool {
        if let Some(item) = self.item {
            let on_path = item.text_frame().and_then(|t| t.options.path.as_ref());
            if self.overset || on_path.is_some() {
                let path = if item.corners.is_none() { item.path.to_bezpath() } else { designcraft_geom::corners::apply(&item.path, &item.corners) };
                // The caller already composed all ancestor and anchor transforms.
                // Undo only the text-space quarter turn for the frame itself.
                let placed = xf * doc.text_local(item).inverse();
                if self.overset && path_reaches(&path, placed, sheet, on_path.is_none()) {
                    return true;
                }
                if let Some(options) = on_path {
                    return designcraft_compose::path_glyphs(self.story, self.frame, &path, options)
                        .iter()
                        .any(|(_, ink)| path_reaches(ink, placed, sheet, true));
                }
            }
        }
        text_reaches(self.story, self.frame, xf, sheet)
    }
}

/// Selected pages of a document spread that carry this text or its overset frame.
fn document_text_pages(locs: &Locator, host: ItemId, relative: Affine, text: &SheetText<'_>) -> Vec<usize> {
    let d = locs.d;
    let Some(loc) = locs.find(host) else { return vec![] };
    let SpreadRef::Doc(si) = loc.spread else { return vec![] };
    let Some(it) = d.item_at(loc) else { return vec![] };
    let parent = d.parent_xf(loc);
    let xf = parent * d.text_xf(it) * relative;
    // A custom anchor can place the text on a different sheet from its host.
    let bounds =
        (host == text.frame.frame).then(|| parent.transform_rect_bbox(it.bounds()).inflate(2.0 + it.stroke.extent(), 2.0 + it.stroke.extent()));
    let starts = locs.spread_starts();
    (starts[si]..starts[si + 1])
        .filter(|page| {
            locs.reach.get(page).is_some_and(|sheet| bounds.is_none_or(|b| b.intersect(*sheet).area() > 0.0) && text.reaches(locs.d, xf, *sheet))
        })
        .collect()
}

/// Where the PDF draws `item`, an item on a parent page or in a group there: for each page based
/// on its parent page that shows parent items, doesn't override it and draws it as the PDF does
/// (on a layer that is shown and printed, and neither it nor a group around it hidden or
/// nonprinting, or in an inactive state), the pages of the spread the frame falls on once moved
/// onto that page. `None` for an item that is not on a parent page.
fn parent_item_pages(locs: &Locator, item: ItemId) -> Option<Pages> {
    let parent = parent_page_of(locs, item)?;
    if let Some(known) = locs.drawn.borrow().get(&item) {
        return Some(known.clone());
    }
    let d = locs.d;
    let loc = locs.find(item)?;
    let bounds = d.parent_xf(loc).transform_rect_bbox(d.item_at(loc)?.bounds());
    let top = d.spread(loc.spread)?.items.get(loc.top())?;
    let mut pages = Vec::new();
    let hosts = if draws(top, &loc.path[1..]) && d.layer(top.layer).is_some_and(layer_exported) { pages_showing(d, parent) } else { vec![] };
    for host in hosts {
        let Some((si, pi)) = locs.page_loc(host) else { continue };
        let Some(sp) = d.spreads.get(si) else { continue };
        if !sp.pages[pi].show_parent_items || d.overridden_parent_items(SpreadRef::Doc(si), pi).contains(&top.id) {
            continue;
        }
        let dx = sp.pages[pi].x - d.parents[parent.0].pages[parent.1].x;
        // The spread's sheet draws every page's parent items without asking which page they are
        // on, and keeps what falls inside it, bleed included, on both axes: a frame is in the
        // PDF's page when it reaches the sheet's part of that page, wherever the page that shows
        // it is.
        let first = host - pi;
        let shifted = designcraft_geom::Rect::new(bounds.x0 + dx, bounds.y0, bounds.x1 + dx, bounds.y1);
        pages.extend((0..sp.pages.len()).filter(|i| locs.reaches(first + i, sp.pages[*i].bounds(), shifted)).map(|i| (host, first + i)));
    }
    let pages = Pages::from(pages);
    // Remembered up to the same budget as the host tables; past it they are asked for again.
    if locs.keep(pages.len() + 1) {
        locs.drawn.borrow_mut().insert(item, pages.clone());
    }
    Some(pages)
}

/// The pages that could draw `item`, a frame of a story: [`parent_item_pages`] for a frame on a
/// parent page, those of the story that holds it for a frame anchored in text, `None` for a frame
/// on a document page. For an anchored frame this says where its host is drawn, not whether the
/// host places it there ([`shown_at`] does); it is found without looking into the host's
/// composition.
fn item_pages(locs: &Locator, item: ItemId) -> Option<Pages> {
    match locs.find(item) {
        Some(_) => parent_item_pages(locs, item),
        None => story_pages(locs, locs.owner(item)?),
    }
}

/// The pages that could draw a frame anchored in `story`: where each of its frames is drawn, when
/// any is on a parent page.
fn story_pages(locs: &Locator, story: designcraft_doc::StoryId) -> Option<Pages> {
    if let Some(known) = locs.story_pages.borrow().get(&story) {
        return known.clone();
    }
    // Asked again while it is worked out (stories anchored in each other), it has none.
    locs.story_pages.borrow_mut().insert(story, None);
    let frames = locs.d.stories.get(&story).map_or(&[][..], |st| &st.frames[..]);
    let all: Vec<Pages> = frames.iter().filter_map(|f| item_pages(locs, *f)).collect();
    let pages = match all.as_slice() {
        [] => None,
        // The usual host has one frame (or one parent frame per story): its list is shared.
        [one] => Some(one.clone()),
        many => {
            let mut ps: Vec<(usize, usize)> = many.iter().flat_map(|ps| ps.iter().copied()).collect();
            ps.sort_unstable();
            ps.dedup();
            Some(Pages::from(ps))
        }
    };
    // Remembered within the same budget as the lists it is made of; past it, asked again.
    if locs.keep(pages.as_ref().map_or(0, |p| p.len()) + 1) {
        locs.story_pages.borrow_mut().insert(story, pages.clone());
    } else {
        locs.story_pages.borrow_mut().remove(&story);
    }
    pages
}

/// Whether `story` can compose differently on different pages: it holds a page number or section
/// marker, or a text variable, in its own text or in a footnote or table cell of it.
fn page_dependent(story: &designcraft_doc::Story) -> bool {
    use designcraft_doc::story::{NEXT_PAGE_NUMBER, PAGE_NUMBER, PREV_PAGE_NUMBER, SECTION_MARKER};
    fn marked(st: &designcraft_doc::Story, depth: usize) -> bool {
        st.text.contains([PAGE_NUMBER, NEXT_PAGE_NUMBER, PREV_PAGE_NUMBER, SECTION_MARKER])
            // A story nested deeper than composition follows has nothing more to show.
            || (depth < 32
                && (st.tables.values().flat_map(|t| &t.cells).any(|c| marked(&c.text, depth + 1))
                    || st.notes.iter().chain(&st.endnotes).any(|n| marked(&n.text, depth + 1))))
    }
    marked(story, 0) || designcraft_compose::vars::has_vars(story)
}

/// Text transform for a parent item in its copy on the document page.
fn parent_copy_xf(locs: &Locator, item: ItemId, page: usize) -> Option<Affine> {
    let d = locs.d;
    let (parent, pp) = parent_page_of(locs, item)?;
    let (si, pi) = locs.page_loc(page)?;
    let dx = d.spreads[si].pages[pi].x - d.parents[parent].pages[pp].x;
    let loc = locs.find(item)?;
    Some(Affine::translate((dx, 0.0)) * d.parent_xf(loc) * d.text_xf(d.item_at(loc)?))
}

fn shown_at(locs: &Locator, cache: &Cache, text: &SheetText<'_>, page: usize) -> Vec<usize> {
    let Some((host, relative)) = text_host(locs, cache, text.frame.frame, Some(page)) else { return vec![] };
    let Some(ps) = parent_item_pages(locs, host) else { return vec![] };
    let Some(xf) = parent_copy_xf(locs, host, page) else { return vec![] };
    on_host(&ps, page)
        .iter()
        .map(|(_, on)| *on)
        .filter(|on| locs.reach.is_empty() || locs.reach.get(on).is_some_and(|sheet| text.reaches(locs.d, xf * relative, *sheet)))
        .collect()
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
        pages: Option<&std::collections::HashSet<usize>>,
        own: &dyn Fn() -> Arc<ComposedStory>,
    ) {
        let d = locs.d;
        let exported = |p: &usize| pages.is_none_or(|sel| sel.contains(p));
        // Each page composes its own copy of a story on a parent page, or anchored in one: a page
        // number or a section marker there is that page's text, which can have characters the
        // font lacks where the parent's has none.
        let mut showing = Vec::new();
        let mut on_document = false;
        for &item in &story.frames {
            let Some(ps) = item_pages(locs, item) else {
                on_document = true;
                continue;
            };
            showing.extend(ps.iter().filter(|(_, on)| exported(on)).map(|(host, _)| *host));
        }
        if on_document {
            let mut missing = Vec::new();
            let cs = own();
            missing_glyphs(&cs, None, 0, &mut missing);
            let frames: HashMap<_, _> = cs.frames.iter().map(|frame| (frame.frame, frame)).collect();
            for (face, chars, item) in missing {
                if locs.widget_frames.contains(&item) || item_pages(locs, item).is_some() {
                    continue;
                }
                let on = match text_host(locs, cache, item, None) {
                    Some((host, relative)) if !locs.reach.is_empty() && doc_frame_drawn(locs, host) => {
                        frames.get(&item).map_or_else(Vec::new, |frame| {
                            document_text_pages(locs, host, relative, &SheetText { story: &cs, frame, item: locs.text_item(item), overset: false })
                        })
                    }
                    Some(_) if locs.reach.is_empty() => overset_location(locs, cache, item).map_or_else(Vec::new, |(_, _, ps)| ps),
                    _ => vec![],
                };
                let on: Vec<usize> = on.into_iter().filter(exported).collect();
                if !on.is_empty() {
                    self.seen.push((face, chars, item, on));
                }
            }
        }
        if showing.is_empty() {
            return;
        }
        showing.sort_unstable();
        showing.dedup();
        // Text with no page number, section marker or variable is the same on every page: one
        // composition tells what is missing, and only the pages that draw the frame are left to ask.
        let mut visit_copies = |cs: &ComposedStory, copies: &[usize]| {
            let mut missing = Vec::new();
            missing_glyphs(cs, None, 0, &mut missing);
            if missing.is_empty() {
                return;
            }
            let frames: HashMap<_, _> = cs.frames.iter().map(|f| (f.frame, f)).collect();
            for (face, chars, item) in missing {
                if on_document && item_pages(locs, item).is_none() {
                    continue;
                }
                let Some(frame) = frames.get(&item) else { continue };
                let text = SheetText { story: cs, frame, item: locs.text_item(item), overset: false };
                let mut on: Vec<usize> = copies.iter().flat_map(|page| shown_at(locs, cache, &text, *page)).filter(exported).collect();
                on.sort_unstable();
                on.dedup();
                if !on.is_empty() {
                    self.seen.push((face, chars, item, on));
                }
            }
        };
        if page_dependent(story) {
            for page in showing {
                visit_copies(&cache.get(d, story.id, Some(page)), &[page]);
            }
        } else {
            visit_copies(&own(), &showing);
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
                }
                None => {
                    entries.push(found.len());
                    found.push((face, chars, item, on));
                }
            }
        }
        found
            .into_iter()
            .map(|(face, chars, item, mut shown)| {
                shown.sort_unstable();
                shown.dedup();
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
    let pages = pages.map(|ps| ps.iter().copied().collect());
    let mut missing = MissingGlyphs::default();
    for story in st.doc.stories.values() {
        missing.visit(&s.cache, &locs, story, pages.as_ref(), &|| s.cache.get(&st.doc, story.id, None));
    }
    missing.report(&s.cache, &st.doc)
}

/// What an export's PDF leaves out or draws wrongly: [`overset_warnings`] then
/// [`missing_glyph_warnings`], in one pass, sharing each story's default composition. Parent copies can need
/// page-specific compositions. `reach` is
/// what each exported page's sheet draws, as [`designcraft_pdf::page_reach`] says. Two passes
/// find a story's composition evicted from the cache by the time the second asks, once the
/// document has more stories than the cache holds, and compose it again.
pub(crate) fn content_warnings(
    d: &Document,
    cache: &Cache,
    pages: Option<&[usize]>,
    reach: Vec<(usize, designcraft_geom::Rect)>,
    widget_frames: std::collections::HashSet<ItemId>,
) -> Vec<String> {
    let mut locs = Locator::new(d).with_reach(reach);
    locs.widget_frames = widget_frames;
    warnings_with_locator(cache, &locs, pages)
}

fn warnings_with_locator(cache: &Cache, locs: &Locator, pages: Option<&[usize]>) -> Vec<String> {
    let pages = pages.map(|ps| ps.iter().copied().collect());
    let (mut out, mut missing) = (Vec::new(), MissingGlyphs::default());
    for story in locs.d.stories.values() {
        // The story's own composition, asked for by whichever check needs it first.
        let composed = std::cell::OnceCell::new();
        let own = || composed.get_or_init(|| cache.get(locs.d, story.id, None)).clone();
        overset_story(cache, locs, story, pages.as_ref(), &own, &mut out);
        missing.visit(cache, locs, story, pages.as_ref(), &own);
    }
    out.extend(missing.report(cache, locs.d));
    out
}

/// Locate an embedded frame at the outer page frame that actually renders it: the frame, the page
/// its centre is on, and every page it reaches (see [`pages_of`]).
type Located = (designcraft_doc::ItemId, Option<usize>, Vec<usize>);

fn overset_location(locs: &Locator, cache: &Cache, target: designcraft_doc::ItemId) -> Option<Located> {
    let d = locs.d;
    let at = |id: designcraft_doc::ItemId, loc: &designcraft_doc::ItemLoc| {
        let (centre, pages) = d.item_at(loc).map(|it| pages_of(locs, loc.spread, it, d.parent_xf(loc))).unwrap_or_default();
        (id, centre, pages)
    };
    if let Some(loc) = locs.find(target) {
        return Some(at(target, loc));
    }
    let mut current = target;
    let mut seen = std::collections::HashSet::new();
    while seen.insert(current) {
        let owner = locs.owner(current)?;
        // The frame that holds it, among the objects of each host frame, its notes and its cells.
        current = locs.host_in(cache, owner, None, current)?;
        if let Some(loc) = locs.find(current) {
            return Some(at(current, loc));
        }
    }
    None
}

#[cfg(test)]
thread_local! {
    static PARENT_COMPOSITIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Comparisons of drawn child keys during the anchored visibility walk.
    static ANCHORED_CHILD_COMPARISONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Objects of host compositions looked at to find which frame holds an anchored one, for the
    /// tests that check this stays linear in the objects.
    pub(crate) static HOST_OBJECTS_VISITED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The page of `item`: for one in text, that of the frame that shows it.
fn shown_page(locs: &Locator, cache: &Cache, item: ItemId) -> Option<usize> {
    overset_location(locs, cache, item)?.1
}

/// Text that is in the document but not in a page-based export (PDF, PowerPoint): the overset
/// part of a story, and a story with no frame at all. The export used to write the file and
/// report nothing, so whole sentences left an imported document without a hint anywhere (#1465).
///
/// One line per story, naming the page and the frame as the preflight issue does. `pages` are the
/// 0-based pages being exported. For document threads, count the last drawn frame with a
/// composed line and any following frames. If no line fits, count every drawn frame.
/// A story with no frame always warns. A reflowable export (EPUB, HTML) or a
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
/// The renderer takes an item to the page its top-level item's centre is on, so a frame in a group
/// is on the page the group's centre is, not the one its own centre is on.
fn parent_page_of(locs: &Locator, target: designcraft_doc::ItemId) -> Option<(usize, usize)> {
    let (d, loc) = (locs.d, locs.find(target)?);
    let SpreadRef::Parent(pi) = loc.spread else { return None };
    let sp = d.spread(loc.spread)?;
    let bounds = sp.items.get(loc.top())?.bounds();
    Some((pi, sp.page_at_x(bounds.center().x).unwrap_or(0)))
}

/// Document pages that draw parent page `pp` of parent spread `pi`, in document order.
fn pages_showing(d: &Document, (pi, pp): (usize, usize)) -> Vec<usize> {
    d.spreads
        .iter()
        .enumerate()
        .flat_map(|(si, spread)| (0..spread.pages.len()).map(move |pgi| (si, pgi)))
        .enumerate()
        .filter_map(|(page, (si, pgi))| d.shown_parent_pages(SpreadRef::Doc(si), pgi).contains(&(pi, pp)).then_some(page))
        .collect()
}

pub fn overset_warnings(s: &Session, pages: Option<&[usize]>) -> Vec<String> {
    overset_warnings_with_reach(s, pages, Vec::new(), Default::default())
}

pub(crate) fn overset_warnings_with_reach(
    s: &Session,
    pages: Option<&[usize]>,
    reach: Vec<(usize, designcraft_geom::Rect)>,
    widget_frames: std::collections::HashSet<ItemId>,
) -> Vec<String> {
    let Some(st) = s.active() else { return vec![] };
    let mut locs = Locator::new(&st.doc).with_reach(reach);
    locs.widget_frames = widget_frames;
    let pages = pages.map(|ps| ps.iter().copied().collect());
    let mut out = Vec::new();
    for story in st.doc.stories.values() {
        overset_story(&s.cache, &locs, story, pages.as_ref(), &|| s.cache.get(&st.doc, story.id, None), &mut out);
    }
    out
}

/// Check each parent copy with its own composition and only name sheets carrying its frame or text.
fn parent_overset(
    cache: &Cache,
    locs: &Locator,
    story: &designcraft_doc::Story,
    pages: Option<&std::collections::HashSet<usize>>,
    last: ItemId,
    out: &mut Vec<String>,
) {
    let frame_pages: HashMap<_, _> = story.frames.iter().filter_map(|&f| item_pages(locs, f).map(|ps| (f, ps))).collect();
    // A neighbouring page's parent can reach a selected sheet. Filter by where
    // the copy draws, then compose it on the page whose text it uses.
    let mut hosts: Vec<_> =
        frame_pages.values().flat_map(|ps| ps.iter()).filter(|(_, on)| pages.is_none_or(|sel| sel.contains(on))).map(|(host, _)| *host).collect();
    hosts.sort_unstable();
    hosts.dedup();
    let mut by_loss: BTreeMap<Overset, Vec<usize>> = BTreeMap::new();
    for host in hosts {
        #[cfg(test)]
        PARENT_COMPOSITIONS.with(|n| n.set(n.get() + 1));
        let cs = cache.get(locs.d, story.id, Some(host));
        let Some(lost) = Overset::of(locs.d, story, &cs).filter(Overset::loses_text) else { continue };
        for frame in &cs.frames {
            if !frame_pages.contains_key(&frame.frame) {
                continue;
            }
            let text = SheetText { story: &cs, frame, item: locs.text_item(frame.frame), overset: true };
            by_loss
                .entry(lost.clone())
                .or_default()
                .extend(shown_at(locs, cache, &text, host).into_iter().filter(|on| pages.is_none_or(|sel| sel.contains(on))));
        }
    }
    by_loss.retain(|_, ps| !ps.is_empty());
    for ps in by_loss.values_mut() {
        ps.sort_unstable();
        ps.dedup();
    }
    out.extend(by_loss.into_iter().map(|(lost, ps)| lost.warning(Some(&page_list(&ps)), Some(last))));
}

/// [`overset_warnings`] for one story.
fn overset_story(
    cache: &Cache,
    locs: &Locator,
    story: &designcraft_doc::Story,
    pages: Option<&std::collections::HashSet<usize>>,
    own: &dyn Fn() -> Arc<ComposedStory>,
    out: &mut Vec<String>,
) {
    let last = story.frames.last().copied();
    if last.is_some_and(|f| locs.find(f).is_none()) && !page_dependent(story) && !own().is_overset() {
        return;
    }
    let parent_last = last.filter(|f| item_pages(locs, *f).is_some());
    if let Some(last) = parent_last {
        let before = out.len();
        parent_overset(cache, locs, story, pages, last, out);
        // A hidden parent can leave a mixed thread with only its document frames drawn.
        if out.len() != before || story.frames.iter().all(|&f| item_pages(locs, f).is_some()) {
            return;
        }
    }
    let cs = own();
    let Some(lost) = Overset::of(locs.d, story, &cs).filter(Overset::loses_text) else { return };
    if story.frames.is_empty() {
        let n = story.text.chars().count();
        out.push(format!("a story with no text frame: {n} character(s) of it are not in the export"));
        return;
    }
    // A parent host that drew no copy is not the document thread's location.
    let location = last.filter(|_| parent_last.is_none()).and_then(|f| overset_location(locs, cache, f));
    let centre = location.as_ref().and_then(|(_, page, _)| *page);
    let mut page = None;
    let mut eligible = false;
    for frame in cs.frames.iter().rev() {
        if locs.widget_frames.contains(&frame.frame) {
            continue;
        }
        let Some((host, relative)) = text_host(locs, cache, frame.frame, None) else {
            // Unplaced anchored frames carry none of the story onto a sheet.
            continue;
        };
        if !doc_frame_drawn(locs, host) || locs.find(host).is_some_and(|loc| matches!(loc.spread, SpreadRef::Parent(_))) {
            continue;
        }
        let on = if !locs.reach.is_empty() {
            let text = SheetText { story: &cs, frame, item: locs.text_item(frame.frame), overset: true };
            document_text_pages(locs, host, relative, &text)
        } else {
            let Some((_, _, on)) = overset_location(locs, cache, frame.frame) else {
                eligible = true;
                continue;
            };
            on.into_iter().filter(|p| pages.is_none_or(|sel| sel.contains(p))).collect()
        };
        for candidate in on {
            eligible = true;
            if page.is_none_or(|current| Some(candidate) == centre || (Some(current) != centre && candidate < current)) {
                page = Some(candidate);
            }
        }
        // Earlier frames only hold text that fitted before the overflow, even
        // when the page containing this line was left out of the selection.
        if !frame.lines.is_empty() {
            break;
        }
    }
    if !eligible {
        return;
    }
    let item = location.as_ref().map(|(item, _, _)| *item).or(last);
    out.push(lost.warning(page.map(|p| format!("page {}", p + 1)).as_deref(), item));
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
    let locs = Locator::new(d);
    composed_stories(&locs, cache, profile, &mut text, &mut out);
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
    hyphenation::report(&locs, cache, std::mem::take(&mut text.unhyphenated), &stays, &mut out);
    if profile.on(Rule::WhiteOverprint) {
        white_overprints(d, cache, text.white, &mut out);
    }
    for (face, chars, item) in text.missing_glyphs {
        let message = format!("Missing glyphs in {} {}: {}", face.family, face.style, listed_chars(&chars));
        let page = shown_page(&locs, cache, item);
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
    rules::check(&locs, cache, &shown, profile, &stays, &mut out);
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
fn composed_stories(locs: &Locator, cache: &Cache, profile: &PreflightProfile, found: &mut TextFound, out: &mut Vec<Issue>) {
    let d = locs.d;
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
            let location = last.and_then(|f| overset_location(locs, cache, f));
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
mod host_index_tests {
    use super::*;

    #[test]
    fn deep_anchor_warnings_follow_the_pdf_item_stack() {
        // With the root included, 63 placements fit. Each group consumes
        // another slot, whether on the spread or inside an anchored object.
        for (depth, group_at, drawn) in [
            (15, None, true),
            (16, None, true),
            (17, None, true),
            (63, None, true),
            (62, Some(0), true),
            (63, Some(0), false),
            (62, Some(31), true),
            (63, Some(31), false),
        ] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"width":2370,"height":2370,"margins":0})).unwrap();
            let leaf = format!("ZEBRA\u{10fffd}END {}", "overflow ".repeat(400));
            let mut story = Value::Null;
            for level in 0..=depth {
                let w = 2300 - 34 * level;
                let (h, text) = if level == depth { (48, leaf.as_str()) } else { (w, "xy") };
                let frame = s.execute("frame.create", &json!({"rect":[0,0,w,h],"content":"text","text":text})).unwrap();
                let mut id = frame["id"].clone();
                if group_at == Some(level) {
                    let mark = s.execute("frame.create", &json!({"rect":[0,0,5,5]})).unwrap();
                    id = s.execute("object.group", &json!({"ids":[id,mark["id"]]})).unwrap()["id"].clone();
                }
                if level > 0 {
                    s.execute("anchored.insert", &json!({"ids":[id],"story":story,"pos":1,"position":"inline"})).unwrap();
                }
                story = frame["story"].clone();
            }
            s.doc().unwrap().doc.check().unwrap();
            let pdf = s.execute("file.exportPdf", &json!({})).unwrap();
            let warnings = pdf["warnings"].as_array().unwrap();
            let has = |message: &str| warnings.iter().any(|w| w.as_str().unwrap().contains(message));
            assert_eq!(has("was not rendered"), !drawn, "{depth} {group_at:?}: {warnings:?}");
            assert_eq!(has("missing-glyph"), drawn, "{depth} {group_at:?}: {warnings:?}");
            assert_eq!(has("do not fit"), drawn, "{depth} {group_at:?}: {warnings:?}");
        }
    }

    #[test]
    fn selected_parent_copies_include_a_neighbour_that_reaches_the_sheet() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width":300,"height":200,"pages":9,"facingPages":true,"margins":0})).unwrap();
        // The right parent crosses the spine onto the selected left page.
        s.execute("frame.create", &json!({"spread":{"kind":"parent","index":0},"rect":[250,20,450,24],"content":"text","text":"Cannot fit."}))
            .unwrap();
        PARENT_COMPOSITIONS.set(0);
        let selected = overset_warnings(&s, Some(&[1]));
        assert_eq!(selected.len(), 1);
        assert!(selected[0].starts_with("page 2:"), "{selected:?}");
        assert_eq!(PARENT_COMPOSITIONS.get(), 1);
        let all = overset_warnings(&s, None);
        assert_eq!(all.len(), 1);
        assert!(all[0].starts_with("pages 1, 2, 3, 4, 5, 6, 7, 8, 9:"), "{all:?}");
    }

    #[test]
    fn spread_gap_warns_on_the_page_to_its_left() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width":300,"height":200,"pages":3,"facingPages":true,"margins":0,"bleed":10})).unwrap();
        s.execute("frame.create", &json!({"spread":1,"rect":[320,20,380,60],"content":"text","text":"overflowing words ".repeat(50)})).unwrap();
        let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let spread = designcraft_pdf::PdfOptions { pages: Some(vec![1, 2]), spreads: true, ..Default::default() };
        let contiguous = designcraft_pdf::page_reach(d, &spread);
        assert_eq!((contiguous[0].1.x1, contiguous[1].1.x0), (300.0, 300.0));
        Arc::make_mut(&mut d.spreads[1]).pages[1].x += 100.0;
        let mut opts = designcraft_pdf::PdfOptions { pages: Some(vec![1, 2]), bleed: true, ..Default::default() };
        let single = designcraft_pdf::page_reach(d, &opts);
        assert_eq!((single[0].1.x1, single[1].1.x0), (310.0, 390.0));
        opts.spreads = true;
        let reach = designcraft_pdf::page_reach(d, &opts);
        Arc::make_mut(&mut d.spreads[1]).pages.reverse();
        let reversed = designcraft_pdf::page_reach(d, &opts);
        assert_eq!(reversed, [(1, reach[1].1), (2, reach[0].1)]);
        Arc::make_mut(&mut d.spreads[1]).pages.reverse();
        let warnings = overset_warnings_with_reach(&s, Some(&[1, 2]), reach, Default::default());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].starts_with("page 2:"), "{warnings:?}");
    }

    #[test]
    fn small_budget_preserves_the_complete_warning_output() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 6, "facingPages": false, "margins": 0})).unwrap();
        let host = s
            .execute(
                "frame.create",
                &json!({
                    "spread": {"kind": "parent", "index": 0}, "rect": [20, 20, 280, 100], "content": "text", "text": "Before after."
                }),
            )
            .unwrap();
        let inner = s
            .execute(
                "frame.create",
                &json!({
                    "rect": [0, 0, 60, 35], "content": "text", "text": "A न word that runs past the frame. ".repeat(20)
                }),
            )
            .unwrap();
        s.execute("anchored.insert", &json!({"ids": [inner["id"]], "story": host["story"], "pos": 7})).unwrap();
        let d = &s.doc().unwrap().doc;
        let reach = designcraft_pdf::page_reach(d, &designcraft_pdf::PdfOptions::default());
        let generous = Locator::with_budget(d, usize::MAX).with_reach(reach.clone());
        let expected = warnings_with_locator(&s.cache, &generous, None);
        assert!(!expected.is_empty());
        for budget in [0, 1, 3] {
            let small = Locator::with_budget(d, budget).with_reach(reach.clone());
            assert_eq!(warnings_with_locator(&s.cache, &small, None), expected, "budget {budget}");
            assert!(small.hosts.borrow().held + small.drawn_held.get() <= budget);
        }
    }

    #[test]
    fn a_wide_anchored_group_keeps_only_its_drawn_children_eligible() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let host = s.execute("frame.create", &json!({"rect": [0, 0, 150, 100], "content": "text", "text": "Before after."})).unwrap();
        let first = s.execute("frame.create", &json!({"rect": [0, 0, 10, 10]})).unwrap();
        let second = s.execute("frame.create", &json!({"rect": [10, 0, 20, 10]})).unwrap();
        let group = s.execute("object.group", &json!({"ids": [first["id"], second["id"]]})).unwrap();
        s.execute("anchored.insert", &json!({"ids": [group["id"]], "story": host["story"], "pos": 7})).unwrap();
        let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let story = d.story_mut(designcraft_doc::StoryId(host["story"].as_u64().unwrap())).unwrap();
        let item = &mut Arc::make_mut(&mut story.objects[0]).item;
        let children = item.children_mut().unwrap();
        let template = children[0].clone();
        for n in 0..4096 {
            let mut child = (*template).clone();
            child.id = ItemId(1_000_000 + n);
            child.nonprinting = n % 2 == 0;
            children.push(Arc::new(child));
        }
        ANCHORED_CHILD_COMPARISONS.with(|n| n.set(0));
        let locs = Locator::new(d);
        for n in 0..4096 {
            assert_eq!(locs.anchored_undrawn(ItemId(1_000_000 + n)), n % 2 == 0);
        }
        let comparisons = ANCHORED_CHILD_COMPARISONS.with(|n| n.get());
        assert!((4098..12_294).contains(&comparisons), "{comparisons} child key comparisons for 4098 children");
    }

    /// The host indexes of one pass hold at most their budget (a host composed for each of many
    /// pages is one table per page), and what they answer does not depend on it.
    #[test]
    fn host_indexes_stay_within_their_budget_and_answer_the_same() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 12, "facingPages": false, "margins": 0})).unwrap();
        let text = format!("{} end", designcraft_doc::story::SECTION_MARKER);
        let host = s
            .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [20, 20, 280, 180], "content": "text", "text": text}))
            .unwrap();
        let (host_frame, host_story) = (ItemId(host["id"].as_u64().unwrap()), designcraft_doc::StoryId(host["story"].as_u64().unwrap()));
        let mut inner = vec![];
        for _ in 0..3 {
            let id = s.execute("frame.create", &json!({"rect": [0, 0, 20, 20], "content": "text", "text": "a"})).unwrap()["id"].as_u64().unwrap();
            s.execute("anchored.insert", &json!({"ids": [id], "story": host_story.0, "pos": 4})).unwrap();
            inner.push(ItemId(id));
        }
        let d = &s.doc().unwrap().doc;
        let (unbounded, small) = (Locator::new(d), Locator::with_budget(d, 4));
        for page in (0..12).map(Some).chain([None]) {
            for id in inner.iter().copied().chain([host_frame]) {
                let want = unbounded.host_in(&s.cache, host_story, page, id);
                assert_eq!(want, (id != host_frame).then_some(host_frame), "page {page:?}, item {id:?}");
                assert_eq!(small.host_in(&s.cache, host_story, page, id), want);
                assert!(small.hosts.borrow().tables.len() <= 1, "kept {} tables for a budget of 4 entries", small.hosts.borrow().tables.len());
            }
        }
        assert_eq!(unbounded.hosts.borrow().tables.len(), 13);
        // A table bigger than the whole budget is not kept at all, and the answers do not change.
        let tiny = Locator::with_budget(d, 2);
        for page in (0..12).map(Some).chain([None]) {
            for id in inner.iter().copied() {
                assert_eq!(tiny.host_in(&s.cache, host_story, page, id), Some(host_frame));
            }
        }
        assert_eq!((tiny.hosts.borrow().tables.len(), tiny.hosts.borrow().held), (0, 0));
        // The lists of pages that draw a frame are kept within it too, and asked again past it.
        let pages = parent_item_pages(&unbounded, host_frame).unwrap();
        assert_eq!(pages.len(), 12);
        assert_eq!(parent_item_pages(&tiny, host_frame).unwrap(), pages);
        assert_eq!(story_pages(&tiny, host_story).unwrap(), pages);
        assert_eq!((tiny.drawn.borrow().len(), tiny.story_pages.borrow().len(), tiny.drawn_held.get()), (0, 0, 0));
        // The lists of the stories' frames count against it too: room for one list, not two.
        let roomy = Locator::with_budget(d, 13);
        assert_eq!(parent_item_pages(&roomy, host_frame).unwrap(), pages);
        assert_eq!(story_pages(&roomy, host_story).unwrap(), pages);
        assert_eq!((roomy.drawn.borrow().len(), roomy.story_pages.borrow().len(), roomy.drawn_held.get()), (1, 0, 13));
        let both = Locator::with_budget(d, 26);
        assert_eq!(story_pages(&both, host_story).unwrap(), pages);
        assert_eq!((both.drawn.borrow().len(), both.story_pages.borrow().len(), both.drawn_held.get()), (1, 1, 26));
    }

    /// Host tables and page lists share one budget: whatever the order they are asked in, the
    /// entries held, counted from what is really in the maps, are what the counters say and never
    /// more than the budget.
    #[test]
    fn host_tables_and_page_lists_never_hold_more_than_one_budget() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 12, "facingPages": false, "margins": 0})).unwrap();
        let text = format!("{} end", designcraft_doc::story::SECTION_MARKER);
        let host = s
            .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [20, 20, 280, 180], "content": "text", "text": text}))
            .unwrap();
        let (host_frame, host_story) = (ItemId(host["id"].as_u64().unwrap()), designcraft_doc::StoryId(host["story"].as_u64().unwrap()));
        let mut inner = vec![];
        for _ in 0..3 {
            let id = s.execute("frame.create", &json!({"rect": [0, 0, 20, 20], "content": "text", "text": "a"})).unwrap()["id"].as_u64().unwrap();
            s.execute("anchored.insert", &json!({"ids": [id], "story": host_story.0, "pos": 4})).unwrap();
            inner.push(ItemId(id));
        }
        let d = &s.doc().unwrap().doc;
        let pages = parent_item_pages(&Locator::new(d), host_frame).unwrap();
        // Tables and lists share the one budget: whatever the order, the entries held, counted from
        // what is really in the maps, are what the counters say and never more than the budget.
        let held = |l: &Locator| {
            l.hosts.borrow().tables.values().map(|t| t.len() + 1).sum::<usize>()
                + l.drawn.borrow().values().map(|p| p.len() + 1).sum::<usize>()
                + l.story_pages.borrow().values().map(|p| p.as_ref().map_or(0, |p| p.len()) + 1).sum::<usize>()
        };
        for budget in [1, 5, 12, 13, 14, 20, 26, 40] {
            let l = Locator::with_budget(d, budget);
            for round in 0..2 {
                for page in (0..12).map(Some).chain([None]) {
                    let id = inner[round % inner.len()];
                    assert_eq!(l.host_in(&s.cache, host_story, page, id), Some(host_frame));
                    assert_eq!(held(&l), l.hosts.borrow().held + l.drawn_held.get(), "budget {budget}");
                    assert!(held(&l) <= budget, "budget {budget}: {} entries", held(&l));
                    if page.is_none() || page == Some(5) {
                        assert_eq!(parent_item_pages(&l, host_frame).unwrap(), pages);
                        assert_eq!(story_pages(&l, host_story).unwrap(), pages);
                        assert_eq!(held(&l), l.hosts.borrow().held + l.drawn_held.get(), "budget {budget}");
                        assert!(held(&l) <= budget, "budget {budget}: {} entries", held(&l));
                    }
                }
            }
        }
    }

    /// A host composition that places nothing is a table of no rows, and still a map entry: it
    /// counts against the budget too, or asking about page after page would grow the map for free
    /// (review of the print warnings).
    #[test]
    fn host_tables_with_no_rows_count_against_the_budget() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 12, "facingPages": false, "margins": 0})).unwrap();
        let frame = s
            .execute(
                "frame.create",
                &json!({"spread": {"kind": "parent", "index": 0}, "rect": [20, 20, 280, 180], "content": "text", "text": "No anchored frame here."}),
            )
            .unwrap();
        let story = designcraft_doc::StoryId(frame["story"].as_u64().unwrap());
        let d = &s.doc().unwrap().doc;
        for budget in [0, 1, 3, 8] {
            let l = Locator::with_budget(d, budget);
            for page in (0..12).map(Some).chain([None]) {
                assert_eq!(l.host_in(&s.cache, story, page, ItemId(u64::MAX)), None);
                let kept = l.hosts.borrow().tables.len();
                assert!(kept <= budget, "budget {budget}: {kept} empty tables kept at {page:?}");
                assert_eq!(l.hosts.borrow().held, kept, "each empty table is one entry");
            }
        }
        // Room for them all keeps them all: the answers are asked once per composition.
        let l = Locator::with_budget(d, 13);
        for page in (0..12).map(Some).chain([None]) {
            l.host_in(&s.cache, story, page, ItemId(u64::MAX));
        }
        assert_eq!(l.hosts.borrow().tables.len(), 13);
    }

    /// A story that `page_dependent` calls the same on every page is composed once and checked per
    /// page. Show that it is: composed for each page it is the same as composed for none, with a
    /// footnote, an endnote, a table cell or an anchored frame in it. One with a page number, a
    /// section marker or a variable in any of those is called page dependent (and composes
    /// differently).
    #[test]
    fn a_story_called_the_same_on_every_page_composes_the_same_on_each() {
        use designcraft_doc::story::{PAGE_NUMBER, SECTION_MARKER};
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 4, "facingPages": true, "margins": 0})).unwrap();
        let parent = json!({"kind": "parent", "index": 0});
        let frame = s
            .execute("frame.create", &json!({"spread": parent, "rect": [20, 20, 280, 180], "content": "text", "text": "Body text with a note here."}))
            .unwrap();
        let sid = designcraft_doc::StoryId(frame["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid.0, "anchor": 16, "focus": 16})).unwrap();
        let note = s.execute("footnote.insert", &json!({})).unwrap()["id"].as_u64().unwrap();
        s.execute("text.insert", &json!({"text": "A source."})).unwrap();
        let inner = s.execute("frame.create", &json!({"rect": [0, 0, 40, 20], "content": "text", "text": "inner"})).unwrap()["id"].as_u64().unwrap();
        s.execute("anchored.insert", &json!({"ids": [inner], "story": sid.0, "pos": 2})).unwrap();
        let composed = |s: &Session, page: Option<usize>| format!("{:?}", s.cache.get(&s.doc().unwrap().doc, sid, page));
        let all_pages_alike = |s: &Session| {
            let own = composed(s, None);
            (0..4).all(|p| composed(s, Some(p)) == own)
        };
        let dependent = |s: &Session| page_dependent(s.doc().unwrap().doc.story(sid).unwrap());
        assert!(!dependent(&s));
        assert!(all_pages_alike(&s), "a story with a note and an anchored frame composes the same on each page");
        // A page number in the footnote makes it page dependent, and it does compose differently.
        s.execute("footnote.setText", &json!({"story": sid.0, "id": note, "text": format!("Page {PAGE_NUMBER}")})).unwrap();
        assert!(dependent(&s));
        assert!(!all_pages_alike(&s), "the footnote's page number differs from page to page");
        // So does a section marker in the body.
        s.execute("footnote.setText", &json!({"story": sid.0, "id": note, "text": "A source."})).unwrap();
        assert!(!dependent(&s) && all_pages_alike(&s));
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("text.insert", &json!({"text": SECTION_MARKER.to_string()})).unwrap();
        assert!(dependent(&s));
        // And a variable (any of them is taken as page dependent: a running header or the last page).
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(!dependent(&s));
        s.execute("text.insert", &json!({"text": designcraft_doc::vars::var_char(0).unwrap().to_string()})).unwrap();
        assert!(dependent(&s));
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
