//! What a story's frames have no room for, and the text that is therefore, or for being hidden,
//! not on any page: no other rule looks at it.

use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;

use designcraft_compose::{Cache, ComposedStory, TableFrag};
use designcraft_doc::{Document, FOOTNOTE_REF, ItemId, Story, StoryId, TABLE_ANCHOR, Table};

use super::hyphenation::StoryText;
use super::white_overprint;

/// A table whose last rows are not set.
struct CutTable {
    id: u64,
    /// The rows on no page (0-based). Header and footer rows a page shows are not among them.
    lost: Range<usize>,
    rows: usize,
}

/// The rows of `table` that none of `placed`, its fragments, shows; empty when it is whole. Its
/// body rows decide: header and footer rows repeat, so a cut table can show its last row.
fn lost_rows(table: &Table, placed: &[&TableFrag]) -> Range<usize> {
    if placed.is_empty() {
        return 0..table.nrows();
    }
    let body = table.body_rows();
    let set = placed.iter().flat_map(|t| &t.rows).map(|(row, ..)| *row).filter(|row| body.contains(row)).max();
    let first = set.map_or(body.start, |row| row + 1);
    if first >= body.end {
        return first..first;
    }
    let footer_shown = placed.iter().flat_map(|t| t.rows.iter().chain(&t.repeated_rows)).any(|(row, ..)| *row >= body.end);
    first..if footer_shown { body.end } else { table.nrows() }
}

/// The tables of `story` that `cs`, its composition, sets without their last rows, in order.
fn cut_tables(d: &Document, story: &Story, cs: &ComposedStory) -> Vec<CutTable> {
    let Some(end) = cs.overset_at else { return Vec::new() };
    if story.tables.is_empty() {
        return Vec::new();
    }
    let ranges = story.para_ranges();
    let deleted = story.deleted_paras(&ranges);
    let mut out = Vec::new();
    for (pi, (range, format)) in ranges.iter().zip(&story.paras).enumerate() {
        let Some((id, table)) = format.table.and_then(|id| Some((id, story.tables.get(&id)?))) else { continue };
        let placed: Vec<_> = cs.frames.iter().flat_map(|f| &f.tables).filter(|t| t.table == id).collect();
        let lost = lost_rows(table, &placed);
        // One with no row on a page is cut when the text ends before it; otherwise it is hidden.
        let hidden = || deleted.get(pi) == Some(&true) || d.hides_run(&d.styles.resolve_para(format).1, story.char_format_of(range.start));
        if !lost.is_empty() && (!placed.is_empty() || range.end >= end) && !hidden() {
            out.push(CutTable { id, lost, rows: table.nrows() });
        }
    }
    out
}

/// The part of a story its frames have no room for.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Overset {
    /// The first table cut short: its first and last row left out and its rows in all, counted
    /// from 1.
    table: Option<(usize, usize, usize)>,
    /// How many more tables are cut short or left out.
    more_tables: usize,
    /// The characters left out, a table being one; when a table is cut, those outside tables.
    pub(super) characters: usize,
}

impl Overset {
    /// `None` when all of `story` fits.
    pub(super) fn of(d: &Document, story: &Story, cs: &ComposedStory) -> Option<Self> {
        let end = cs.overset_at?;
        let rest = story.text.get(end..).unwrap_or_default();
        let tables = cut_tables(d, story, cs);
        let Some(first) = tables.first() else {
            return Some(Overset { table: None, more_tables: 0, characters: rest.chars().count() });
        };
        // A table is one character of the text, with a paragraph of its own.
        let paragraphs = rest.split('\n').filter(|p| p.is_empty() || p.chars().any(|c| c != TABLE_ANCHOR));
        let (characters, paragraphs) = paragraphs.fold((0, 0), |(n, k), p| (n + p.chars().filter(|c| *c != TABLE_ANCHOR).count(), k + 1));
        // Paragraph marks alone are nothing a reader misses.
        let characters = if characters == 0 { 0 } else { characters + usize::saturating_sub(paragraphs, 1) };
        Some(Overset { table: Some((first.lost.start + 1, first.lost.end, first.rows)), more_tables: tables.len() - 1, characters })
    }

    /// Whether anything is left out: a story can end in a line that has no room and no text.
    pub(super) fn loses_text(&self) -> bool {
        self.table.is_some() || self.characters > 0
    }

    /// "Overset text: 12 characters", "Overset table: rows 6 to 7 of 7 do not fit".
    pub(super) fn message(&self) -> String {
        let Some((first, last, rows)) = self.table else { return format!("Overset text: {} characters", self.characters) };
        let mut out = if first == last {
            format!("Overset table: row {first} of {rows} does not fit")
        } else {
            format!("Overset table: rows {first} to {last} of {rows} do not fit")
        };
        match self.more_tables {
            0 => {}
            1 => out.push_str(" and 1 more table"),
            n => out.push_str(&format!(" and {n} more tables")),
        }
        if self.characters > 0 {
            out.push_str(&format!(" and {} characters", self.characters));
        }
        out
    }

    /// What an export says about it: `at` names the pages ("page 3"), `None` when the text has
    /// none, and `item` is the frame the text runs out of.
    pub(super) fn warning(&self, at: Option<&str>, item: Option<ItemId>) -> String {
        let n = self.characters;
        let place = at.map(|at| format!("{at}: ")).unwrap_or_default();
        match (item, at) {
            (Some(item), _) if self.table.is_some() => format!("{place}{} (frame {}): not in the export", self.message(), item.0),
            (None, _) if self.table.is_some() => format!("{place}{}: not in the export", self.message()),
            (Some(item), Some(_)) => format!("{place}{n} character(s) of the story in frame {} do not fit it and are not in the export", item.0),
            (Some(item), None) => format!("the story in frame {}: {n} character(s) do not fit and are not in the export", item.0),
            (None, _) => format!("{place}{n} character(s) of a story do not fit their frame and are not in the export"),
        }
    }
}

/// The stories with a frame on a parent page, and those of the frames anchored in their text, with
/// the parent pages (parent spread, page of it) they are on. Each page that shows a parent page
/// composes them anew, with its own number and section marker.
pub(super) fn on_parents(d: &Document) -> HashMap<StoryId, BTreeSet<(usize, usize)>> {
    let mut pending = Vec::new();
    for (pi, sp) in d.parents.iter().enumerate() {
        for top in &sp.items {
            let page = sp.page_at_x(top.bounds().center().x).unwrap_or(0);
            top.walk(&mut |it| pending.extend(it.text_frame().map(|tf| (tf.story, (pi, page)))));
        }
    }
    let mut out: HashMap<StoryId, BTreeSet<(usize, usize)>> = HashMap::new();
    if pending.is_empty() {
        return out;
    }
    let mut anchored: HashMap<StoryId, Vec<StoryId>> = HashMap::new();
    for (owner, it) in d.anchored_items() {
        if let Some(tf) = it.text_frame() {
            anchored.entry(owner).or_default().push(tf.story);
        }
    }
    while let Some((id, page)) = pending.pop() {
        if out.entry(id).or_default().insert(page) {
            pending.extend(anchored.get(&id).into_iter().flatten().map(|held| (*held, page)));
        }
    }
    out
}

/// Where `story` ends on the one of `pages` that has the most room for it, and the table rows none
/// of them shows, by table. The whole story when there is no page.
fn end_on_pages(d: &Document, cache: &Cache, story: &Story, pages: BTreeSet<usize>) -> (usize, HashMap<u64, Range<usize>>) {
    if pages.is_empty() {
        return (story.text.len(), HashMap::new());
    }
    let mut end = 0;
    let mut lost: Option<HashMap<u64, Range<usize>>> = None;
    for page in pages {
        let cs = cache.get(d, story.id, Some(page));
        end = end.max(cs.overset_at.unwrap_or(story.text.len()));
        let here: HashMap<u64, Range<usize>> = cut_tables(d, story, &cs).into_iter().map(|cut| (cut.id, cut.lost)).collect();
        lost = Some(match lost {
            None => here,
            Some(mut lost) => {
                lost.retain(|id, rows| {
                    let Some(cut) = here.get(id) else { return false };
                    *rows = rows.start.max(cut.start)..rows.end.min(cut.end);
                    rows.start < rows.end
                });
                lost
            }
        });
        if end == story.text.len() && lost.as_ref().is_none_or(HashMap::is_empty) {
            break;
        }
    }
    (end, lost.unwrap_or_default())
}

/// The texts of the table cells and footnotes of `story`.
fn cells_and_notes(story: &Story) -> impl Iterator<Item = &Story> {
    story.tables.values().flat_map(|t| t.cells.iter().map(|c| &c.text)).chain(story.notes.iter().map(|n| &n.text))
}

/// The text of a document that its pages show, but for conditions and tracked deletions inside a
/// story ([`Document::hides_run`]). Overset text, notes whose reference doesn't show, and the
/// tables of deleted paragraphs are out, with everything in them. A story no frame shows is in: it
/// is reported as such, and its text is still to be placed. A story of a parent page is in as far as
/// the page with the most room shows it, and in whole when no page shows it.
pub(super) struct Shown {
    /// Where the text that fits ends, for the stories with more.
    ends: HashMap<*const Story, usize>,
    /// What pages show of the stories of parent pages past their end when composed for no page.
    on_pages: HashMap<*const Story, Range<usize>>,
    out: HashSet<*const Story>,
    parents: HashMap<StoryId, BTreeSet<(usize, usize)>>,
    /// The frames of cells and notes, taken when a finding first asks for one.
    hosts: OnceCell<HashMap<*const Story, Vec<ItemId>>>,
}

impl Shown {
    pub(super) fn new(d: &Document, cache: &Cache) -> Self {
        let mut shown = Shown { ends: HashMap::new(), on_pages: HashMap::new(), out: HashSet::new(), parents: on_parents(d), hosts: OnceCell::new() };
        let mut showing: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
        // The cells of rows left out.
        for story in d.stories.values().map(AsRef::as_ref).filter(|s: &&Story| !s.frames.is_empty()) {
            let cs = cache.get(d, story.id, None);
            let unpaged = cs.overset_at.unwrap_or(story.text.len());
            let (end, lost) = match shown.parents.get(&story.id) {
                // Page numbers and section markers can also leave less room on every page.
                Some(parents) => {
                    let mut pages = BTreeSet::new();
                    for parent in parents {
                        pages.extend(showing.entry(*parent).or_insert_with(|| super::pages_showing(d, *parent)).iter().copied());
                    }
                    end_on_pages(d, cache, story, pages)
                }
                None if cs.overset_at.is_none() => continue,
                None => (unpaged, cut_tables(d, story, &cs).into_iter().map(|cut| (cut.id, cut.lost)).collect()),
            };
            if end > unpaged {
                shown.on_pages.insert(std::ptr::from_ref(story), unpaged..end);
            }
            if end < story.text.len() || !shown.parents.contains_key(&story.id) {
                shown.ends.insert(std::ptr::from_ref(story), end);
            }
            for (id, rows) in lost {
                let Some(table) = story.tables.get(&id) else { continue };
                let cells = table.cells.iter().skip(rows.start.saturating_mul(table.ncols())).take(rows.len().saturating_mul(table.ncols()));
                shown.out.extend(cells.map(|c| std::ptr::from_ref(&c.text)));
            }
        }
        // A story is walked before those it holds.
        crate::cmd::fonts::for_each_story(d, &mut |story| {
            if shown.out.contains(&std::ptr::from_ref(story)) {
                shown.out.extend(cells_and_notes(story).chain(story.endnotes.iter().map(|n| &n.text)).map(std::ptr::from_ref));
                return;
            }
            shown.out.extend(StoryText::new(d, story).unshown_notes().map(std::ptr::from_ref));
            if let Some(end) = shown.ends.get(&std::ptr::from_ref(story)) {
                let anchors = story.text.match_indices(FOOTNOTE_REF).map(|(at, _)| at);
                let late = story.notes.iter().zip(anchors).filter(|(_, at)| at >= end);
                shown.out.extend(late.map(|(n, _)| std::ptr::from_ref(&n.text)));
            }
            // Composition skips paragraphs that tracked changes delete, with their tables.
            let deleted = story.deleted_paras(&story.para_ranges());
            let tables = deleted.iter().enumerate().filter(|(_, gone)| **gone).filter_map(|(pi, _)| story.para_table(pi));
            shown.out.extend(tables.flat_map(|t| t.cells.iter().map(|c| std::ptr::from_ref(&c.text))));
        });
        shown
    }

    /// Where the text of `story` that is shown ends; `None` when none of it is.
    pub(super) fn end(&self, story: &Story) -> Option<usize> {
        let at = std::ptr::from_ref(story);
        (!self.out.contains(&at)).then(|| self.ends.get(&at).copied().unwrap_or(story.text.len()))
    }

    /// The byte ranges the frames of `story` show, for [`white_overprint::frames_showing`]: none for
    /// a story with no frame of its own. What a parent page's frames have room for only on a page
    /// counts for the last of them.
    pub(super) fn frames(&self, d: &Document, cache: &Cache, story: &Story) -> Vec<(ItemId, Range<usize>)> {
        let mut out = white_overprint::frame_ranges(cache, d, story);
        if let Some((range, last)) = self.on_pages.get(&std::ptr::from_ref(story)).zip(story.frames.last()) {
            out.push((*last, range.clone()));
        }
        out
    }

    /// Whether `story` is on a parent page, or in a frame anchored in text there.
    pub(super) fn on_parent(&self, story: &Story) -> bool {
        self.parents.contains_key(&story.id)
    }

    /// The frames that show `story`, the text of a table cell or note; `None` stands for an unplaced
    /// story.
    pub(super) fn hosts(&self, d: &Document, cache: &Cache, story: &Story) -> Vec<Option<ItemId>> {
        let hosts = self.hosts.get_or_init(|| all_hosts(d, cache)).get(&std::ptr::from_ref(story));
        hosts.map_or_else(|| vec![None], |frames| frames.iter().copied().map(Some).collect())
    }
}

/// The frames that show each table cell and note, at any depth, of the stories that have frames:
/// several for a repeated header or footer row. A text no frame has room for has the frame of what
/// it is in, or its story's last.
pub(super) fn all_hosts(d: &Document, cache: &Cache) -> HashMap<*const Story, Vec<ItemId>> {
    let mut hosts: HashMap<*const Story, Vec<ItemId>> = HashMap::new();
    let endnotes = d.endnote_story.and_then(|id| d.story(id)).and_then(|s| s.frames.first()).copied();
    for story in d.stories.values() {
        let story: &Story = story;
        let Some(last) = story.frames.last() else { continue };
        if cells_and_notes(story).next().is_none() && story.endnotes.is_empty() {
            continue;
        }
        let cs = cache.get(d, story.id, None);
        for frame in &cs.frames {
            let mut pending = vec![(story, frame)];
            while let Some((story, text)) = pending.pop() {
                let mut set = Vec::new();
                for placed in &text.tables {
                    let Some(table) = story.tables.get(&placed.table) else { continue };
                    let cell = |row: usize, col: usize| table.cells.get(row.saturating_mul(table.ncols()).saturating_add(col));
                    set.extend(placed.cells.iter().filter_map(|c| Some((&cell(c.row, c.col)?.text, &c.text))));
                }
                set.extend(text.notes.iter().filter_map(|n| Some((&story.notes.get(n.index)?.text, &n.text))));
                for (inner, composed) in set {
                    let frames = hosts.entry(std::ptr::from_ref(inner)).or_default();
                    if !frames.contains(&frame.frame) {
                        frames.push(frame.frame);
                    }
                    pending.extend(composed.frames.first().map(|text| (inner, text)));
                }
            }
        }
        let mut pending = vec![(story, *last)];
        while let Some((story, within)) = pending.pop() {
            let endnotes = story.endnotes.iter().map(|n| (&n.text, endnotes.unwrap_or(within)));
            for (inner, frame) in cells_and_notes(story).map(|inner| (inner, within)).chain(endnotes) {
                let frames = hosts.entry(std::ptr::from_ref(inner)).or_insert_with(|| vec![frame]);
                pending.push((inner, frames.first().copied().unwrap_or(frame)));
            }
        }
    }
    hosts
}
