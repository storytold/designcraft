//! File › Place of text files (plain text, Word, RTF): into the text insertion point, the
//! selected frame, or a new frame on the page; with autoflow, pages and threaded frames are added
//! until the whole story fits (InDesign's Shift-click with a loaded text cursor).

use std::collections::BTreeMap;

use designcraft_doc::{
    CharacterStyle, Content, Document, PageOwners, ParaFormat, ParagraphStyle, SpreadRef, StartParagraph, Story, StoryId, StyleKind, TextDirection,
    TextFileLink, TextSel,
};
use designcraft_geom::Rect;
use serde_json::{Value, json};

use super::bad;
use crate::{Result, Session};

mod cell;
mod refresh;
mod sheet;

/// Gives the tables of an imported story the document's table style `name`, as a new table takes
/// it. Only for tables whose cell and table options the import left unset.
fn style_tables(d: &Document, story: &mut Story, name: &str) {
    let style = d.styles.resolve_table_style(name);
    for table in story.tables.values_mut() {
        style.apply_to(std::sync::Arc::make_mut(table), &d.styles.cell);
    }
}

/// Add the imported styles the document doesn't have yet (existing styles win, as in InDesign's
/// default style-conflict option).
/// How imported styles that share a name with the document's are handled (Word Import Options).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Conflict {
    /// Use the document's definition.
    UseExisting,
    /// The imported definition replaces the document's.
    Redefine,
    /// Import under a new name (`Name_wrd_1`).
    AutoRename,
}

impl Conflict {
    fn parse(c: &str) -> Result<Self> {
        match c {
            "useExisting" | "" => Ok(Conflict::UseExisting),
            "redefine" => Ok(Conflict::Redefine),
            "autoRename" => Ok(Conflict::AutoRename),
            c => Err(bad("file.place", format!("unknown styleConflicts `{c}` (useExisting, redefine, autoRename)"))),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Conflict::UseExisting => "useExisting",
            Conflict::Redefine => "redefine",
            Conflict::AutoRename => "autoRename",
        }
    }
}

/// Imported style name → document style, per kind: a file's paragraph and character styles can share a name.
#[derive(Clone, Default)]
struct StyleMaps {
    para: BTreeMap<String, String>,
    chars: BTreeMap<String, String>,
}

impl StyleMaps {
    /// The maps with only the targets the document has in their kind: a style mapped to anything else is imported.
    fn new(d: &Document, para: &BTreeMap<String, String>, chars: &BTreeMap<String, String>) -> Self {
        let live = |kind, map| super::style::refs::live_map(&d.styles, kind, map);
        StyleMaps { para: live(StyleKind::Paragraph, para), chars: live(StyleKind::Character, chars) }
    }
}

/// `map` with a new name for each of `imported` that has a style's name in the document (Auto Rename).
fn auto_rename(map: &mut BTreeMap<String, String>, imported: &[designcraft_textimport::ImportedStyle], count: usize, taken: impl Fn(&str) -> bool) {
    for s in imported.iter().filter(|s| taken(&s.name)) {
        if map.contains_key(&s.name) {
            continue;
        }
        if let Some(n) = (1..=count + 1).map(|i| format!("{}_wrd_{i}", s.name)).find(|n| !taken(n)) {
            map.insert(s.name.clone(), n);
        }
    }
}

/// Map imported style names (`styleMap`) and resolve name clashes in the import before it lands.
/// Returns `maps` with the names Auto Rename chose.
fn map_styles(d: &Document, imp: &mut designcraft_textimport::Imported, maps: &StyleMaps, conflict: Conflict) -> StyleMaps {
    let mut rename = maps.clone();
    if conflict == Conflict::AutoRename {
        let st = &d.styles;
        auto_rename(&mut rename.para, &imp.para_styles, st.paragraph.len(), |n| st.para(n).is_some());
        auto_rename(&mut rename.chars, &imp.char_styles, st.character.len(), |n| st.char_style(n).is_some());
    }
    // Mapped styles aren't imported; renamed ones come in under their new name.
    for (styles, mapped, rename) in [(&mut imp.para_styles, &maps.para, &rename.para), (&mut imp.char_styles, &maps.chars, &rename.chars)] {
        styles.retain(|s| !mapped.contains_key(&s.name));
        for name in styles.iter_mut().flat_map(|s| std::iter::once(&mut s.name).chain(&mut s.based_on)) {
            if let Some(n) = rename.get(name) {
                name.clone_from(n);
            }
        }
    }
    if rename.para.is_empty() && rename.chars.is_empty() {
        return rename;
    }
    // The story and every text inside it (table cells, footnotes).
    imp.story.for_each_text_mut(&mut |s| {
        let n = s.len();
        s.format_paras(0..n, |p| {
            if let Some(m) = rename.para.get(&p.style) {
                p.style = m.clone();
            }
        });
        s.format_chars(0..n, |f| {
            if let Some(m) = rename.chars.get(&f.style) {
                f.style = m.clone();
            }
        });
    });
    rename
}

fn add_styles(d: &mut Document, imp: &designcraft_textimport::Imported, conflict: Conflict) {
    let st = d.styles_mut();
    if conflict == Conflict::Redefine {
        for s in &imp.para_styles {
            if let Some(ps) = st.paragraph.iter_mut().find(|p| p.name == s.name) {
                (ps.para, ps.chars) = (s.para.clone(), s.chars.clone());
            }
        }
        for s in &imp.char_styles {
            if let Some(cs) = st.character.iter_mut().find(|c| c.name == s.name) {
                cs.chars = s.chars.clone();
            }
        }
    }
    for s in &imp.para_styles {
        if st.para(&s.name).is_none() {
            st.paragraph.push(ParagraphStyle {
                name: s.name.clone(),
                based_on: s.based_on.clone().or_else(|| Some(designcraft_doc::story::BASIC_PARAGRAPH.into())),
                next_style: None,
                para: s.para.clone(),
                chars: s.chars.clone(),
                shortcut: String::new(),
            });
        }
    }
    for s in &imp.char_styles {
        if !st.character.iter().any(|c| c.name == s.name) {
            st.character.push(CharacterStyle { name: s.name.clone(), based_on: s.based_on.clone(), chars: s.chars.clone(), shortcut: String::new() });
        }
    }
}

/// Does `story` hold a footnote, in its text or in a table cell?
fn holds_notes(story: &Story) -> bool {
    !story.notes.is_empty() || story.tables.values().any(|t| t.cells.iter().any(|c| holds_notes(&c.text)))
}

/// The paragraph styles of `story`'s own text and its table cells' (not its footnotes').
fn body_styles(story: &Story, into: &mut std::collections::HashSet<String>) {
    into.extend(story.paras.iter().map(|p| p.style.clone()));
    for cell in story.tables.values().flat_map(|t| &t.cells) {
        body_styles(&cell.text, into);
    }
}

/// The first footnote paragraph style that is a footnote style, in `story`'s footnotes and then
/// its table cells': not [Basic Paragraph], not one of `body`'s, not the file's default (`skip`),
/// and one the document has.
fn first_note_style(d: &Document, story: &Story, body: &std::collections::HashSet<String>, skip: Option<&str>) -> Option<String> {
    use designcraft_doc::story::BASIC_PARAGRAPH;
    story
        .notes
        .iter()
        .flat_map(|n| &n.text.paras)
        .map(|p| &p.style)
        .find(|s| *s != BASIC_PARAGRAPH && !body.contains(*s) && skip != Some(s.as_str()) && d.styles.para(s).is_some())
        .cloned()
        .or_else(|| story.tables.values().flat_map(|t| &t.cells).find_map(|c| first_note_style(d, &c.text, body, skip)))
}

/// The first footnote paragraph with a footnote style, when the document has no footnote
/// paragraph style set yet (it is [Basic Paragraph]): the Footnote Options use it from then on,
/// so one style controls the book's footnotes. A document that already has one keeps it, and a
/// style the imported body text uses (a footnote without a style of its own takes the default
/// one) is not a footnote style. Nor is the file's default paragraph style (`default_para`, as
/// placed), which a footnote takes when it names none even if no body paragraph is left in it.
/// A footnote that names that style itself is skipped too: the file doesn't tell them apart.
fn adopt_note_style(d: &mut Document, text: &Story, default_para: Option<&str>) {
    use designcraft_doc::story::BASIC_PARAGRAPH;
    if d.footnote_options.para_style != BASIC_PARAGRAPH {
        return;
    }
    let mut body = Default::default();
    body_styles(text, &mut body);
    if let Some(style) = first_note_style(d, text, &body, default_para) {
        d.footnote_options.para_style = style;
    }
}

/// "Remove styles and formatting": every paragraph [Basic Paragraph], no local formatting, in the
/// footnotes and table cells too.
fn strip(story: &mut Story) {
    story.for_each_text_mut(&mut |s| {
        let n = s.len();
        s.format_paras(0..n, |p| *p = ParaFormat { table: p.table, ..Default::default() });
        s.format_chars(0..n, |f| *f = Default::default());
    });
}

/// The story's whole text replaced by the import's (its frames stay).
fn fill(story: &mut Story, from: &Story) {
    let n = story.len();
    story.delete(0..n);
    story.insert_story(0, from);
    if let (Some(first), Some(p0)) = (from.paras.first(), story.paras.first_mut()) {
        *p0 = ParaFormat { table: p0.table, ..first.clone() };
    }
}

/// The link a story placed from `path` keeps (Create Links When Placing Text and Spreadsheet Files).
/// `before`: the file's size and time before `bytes` were read (its time is kept only when the
/// size matches what was read and it can be trusted, see [`super::links::settled`]).
fn text_link(
    path: &str,
    bytes: &[u8],
    before: Option<designcraft_doc::Fingerprint>,
    maps: StyleMaps,
    conflict: Conflict,
    remove: bool,
    story: &Story,
) -> TextFileLink {
    let mut link = TextFileLink {
        path: path.to_string(),
        size: bytes.len() as u64,
        hash: super::links::fnv_hex(bytes),
        mtime: before.filter(|f| f.size == bytes.len() as u64 && super::links::settled(f)).map_or(0, |f| f.mtime),
        style_conflicts: conflict.name().into(),
        remove_styles: remove,
        story_hash: super::links::story_hash(story),
        ..Default::default()
    };
    link.set_mapped(maps.para, maps.chars);
    link
}

/// Update Link of a linked text file: `bytes` (read from `path`) imported again into the story
/// with the import options it was placed with, keeping its frames. Returns the import's warnings,
/// and whether the update replaced what the story held: a spreadsheet placed Formatted on First
/// Import keeps its formatting and has only its table's cell texts replaced, so it replaces only
/// when a text it held changed or a row or column went. A file that no longer has the linked worksheet or range
/// name fails with the import error before anything changes.
pub(crate) fn reimport(
    d: &mut Document,
    sid: StoryId,
    path: &str,
    bytes: &[u8],
    before: Option<designcraft_doc::Fingerprint>,
) -> Result<(Vec<String>, bool)> {
    let link =
        d.story(sid).and_then(|s| s.file_link.clone()).ok_or_else(|| bad("links.update", format!("story {} isn't linked to a file", sid.0)))?;
    let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().to_string());
    let options = link.sheet.as_deref().cloned().unwrap_or_default();
    let mut imp = designcraft_textimport::import_with(&name, bytes, &options).map_err(|e| bad("links.update", format!("{name}: {e}")))?;
    let spreadsheet = designcraft_textimport::is_spreadsheet(&name, bytes);
    if link.remove_styles {
        strip(&mut imp.story);
        imp.para_styles.clear();
        imp.char_styles.clear();
    }
    let conflict = Conflict::parse(&link.style_conflicts)?;
    // A mapping to a style the document no longer has is dropped: that style is imported again.
    let maps = StyleMaps::new(d, link.mapped(false), link.mapped(true));
    let maps = map_styles(d, &mut imp, &maps, conflict);
    add_styles(d, &imp, conflict);
    if spreadsheet {
        sheet::quotes(d, &mut imp.story, &options);
    }
    // A story only on paths holds no tables, on update as on the first placement.
    let on_path = crate::cmd::edit::story_on_path(d, sid);
    let n = crate::cmd::edit::slice_for_story(d, sid, &mut imp.story);
    if n > 0 {
        imp.warnings.push(crate::cmd::edit::tables_as_text_warning(n));
    }
    let once = spreadsheet && !on_path && options.table == designcraft_doc::SheetTable::FormattedOnce;
    // A story without the linked table to refresh is rebuilt.
    let linked = d.story(sid).filter(|_| once).and_then(|story| refresh::linked_table(story, link.table));
    let styles = std::sync::Arc::clone(&d.styles);
    let refreshed = match (d.story_mut(sid), linked) {
        (Some(story), Some(id)) => refresh::refresh(&styles, story, id, &imp.story),
        _ => None,
    };
    let replaced = refreshed.as_ref().is_none_or(|(_, changed)| *changed);
    let kept = refreshed.as_ref().and(linked);
    if let Some((more, _)) = refreshed {
        imp.warnings.extend(more);
    } else {
        if spreadsheet {
            let more = sheet::adopt(d, &mut imp, &options, sheet::MissingStyle::Warn)?;
            imp.warnings.extend(more);
        } else {
            style_tables(d, &mut imp.story, designcraft_doc::BASIC_TABLE);
        }
        let story = d.story_mut(sid).ok_or(designcraft_doc::DocError::NoStory(sid))?;
        fill(story, &imp.story);
    }
    let story = d.story_mut(sid).ok_or(designcraft_doc::DocError::NoStory(sid))?;
    // A rebuilt story holds only the import, so its first table is the spreadsheet's.
    let table = kept.or_else(|| spreadsheet.then(|| refresh::first_table(story)).flatten());
    let sheet = spreadsheet.then(|| Box::new(options));
    story.file_link = Some(TextFileLink { sheet, table, ..text_link(path, bytes, before, maps, conflict, link.remove_styles, story) });
    Ok((imp.warnings, replaced))
}

/// Is the story overset in its frames, how much text do its full frames hold (bytes, frames), and
/// how many frames does the overset text start on its own (breaks, Start Paragraph options)?
/// Last, how many table rows are set: they move on while the story stays cut at their table.
/// A frame a column, frame or page break ends early is left out: it says nothing about how much
/// a frame holds. So is one a Start Paragraph option ends early (#1209).
fn fit(d: &Document, sid: StoryId) -> (Option<usize>, usize, usize, usize, usize) {
    let cs = designcraft_compose::compose_story(d, sid, &Default::default());
    let Some(story) = d.story(sid) else { return (cs.overset_at, 0, 0, 0, 0) };
    let text = story.text.as_str();
    let ranges = story.para_ranges();
    let deleted = designcraft_compose::deleted_paras(story, &ranges);
    let placed = |p: usize| !deleted.get(p).copied().unwrap_or(false);
    let starts = |p: usize| placed(p) && story.paras.get(p).is_some_and(|pf| d.styles.resolve_para(pf).0.start_paragraph != StartParagraph::Anywhere);
    // A frame's range stops before the paragraph's return; composing skips deleted paragraphs.
    let moved_on = |end: usize| {
        let next = if text.as_bytes().get(end) == Some(&b'\n') { end.saturating_add(1) } else { end };
        next.checked_sub(1).is_some_and(|i| text.as_bytes().get(i) == Some(&b'\n'))
            && (story.para_at(next)..story.paras.len()).find(|&p| placed(p)).is_some_and(starts)
    };
    let (mut held, mut full) = (0, 0);
    for f in &cs.frames {
        let Some(shown) = text.get(f.range.clone()) else { continue };
        if !shown.is_empty() && !shown.chars().any(designcraft_doc::is_break_char) && !moved_on(f.range.end) {
            held += shown.len();
            full += 1;
        }
    }
    let forced = cs.overset_at.map_or(0, |at| {
        let first = story.para_at(at);
        // The paragraph the overset text starts with counts when it starts there.
        let from = if at.checked_sub(1).is_none_or(|i| text.as_bytes().get(i) == Some(&b'\n')) { first } else { first.saturating_add(1) };
        // Once per paragraph: after a break, its start option only fixes odd or even page parity.
        let sent = (from..ranges.len())
            .filter(|&p| starts(p) || (placed(p) && designcraft_compose::previous_visible_break(d, story, &ranges, &deleted, p).is_some()))
            .count();
        // A break inside a paragraph moves the rest of it.
        let inside: usize = (first..ranges.len())
            .filter(|&p| placed(p))
            .filter_map(|p| Some((p, ranges.get(p)?.clone())))
            .map(|(p, r)| {
                let Some(t) = text.get(r.clone()) else { return 0 };
                let last = t.char_indices().next_back().map(|(i, _)| i);
                t.char_indices()
                    .filter(|&(i, c)| {
                        designcraft_doc::is_break_char(c)
                            && Some(i) != last
                            && r.start.saturating_add(i) >= at
                            && designcraft_compose::visible_break(d, story, p, r.start.saturating_add(i)).is_some()
                    })
                    .count()
            })
            .sum();
        sent.saturating_add(inside)
    });
    let rows = cs.frames.iter().flat_map(|f| &f.tables).map(|t| t.rows.len()).sum();
    (cs.overset_at, held, full, forced, rows)
}

/// The frames autoflow sets on a page: one per column inside the margins, in the order a story
/// of direction `dir` runs through them. A vertical story gets one frame on the live area.
fn flow_rects(d: &Document, dir: TextDirection, vertical: bool, page: usize) -> Vec<Rect> {
    let Some(p) = d.page(page) else { return Vec::new() };
    if vertical {
        return vec![p.margin_rect()];
    }
    let mut cols = p.column_rects();
    if dir == TextDirection::RightToLeft {
        cols.reverse();
    }
    cols
}

fn same_rect(a: Rect, b: Rect) -> bool {
    [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1].iter().all(|v| v.abs() < 0.01)
}

/// Whether two sets of frame rectangles agree in count and in the width and height of each.
fn same_shape(a: &[Rect], b: &[Rect]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| ((a.x1 - a.x0) - (b.x1 - b.x0)).abs() < 0.01 && ((a.y1 - a.y0) - (b.y1 - b.y0)).abs() < 0.01)
}

/// Thread new frames until the story fits: first into the columns after the last frame's column
/// on its page (when it sits in one), then one frame per column on each page that follows it,
/// whatever else the page holds, and on each page it adds at the end of the document, as InDesign
/// does. With `primary` (Smart Text Reflow of the primary text frame), pages are added right after
/// the last frame's page, each with one frame on the live area with the page's columns instead.
/// Empty frames it made at the end of the thread are removed again; a page it added that holds
/// only such a frame goes with it. Returns pages added.
/// Text no page can hold (a table row or inline graphic taller than the column, or any text when
/// the default text frame style leaves the new frames no column with width) stays overset.
/// A story on a parent spread doesn't autoflow: its frames thread only on that parent. Errors
/// name `cmd`, the command that autoflows.
pub(crate) fn autoflow(d: &mut Document, sid: StoryId, max_pages: usize, cmd: &str, primary: bool) -> Result<usize> {
    thread_until_fit(d, sid, max_pages, cmd, primary, false)
}

/// Write a generated story (index, table of contents) with `fill` and, when it is overset, thread
/// frames for the rest as [`autoflow`] does, but only where nothing else is: past that, pages are
/// added. Pages added before the end move page numbers, so `fill` runs again after adding any.
/// Text that can't be flowed stays overset. Returns what `fill` last returned and the pages added.
pub(super) fn fill_and_flow<T>(d: &mut Document, sid: StoryId, cmd: &str, mut fill: impl FnMut(&mut Document) -> Result<T>) -> Result<(T, usize)> {
    let mut out = fill(d)?;
    let mut pages = 0_usize;
    // Page numbers that grow a digit can ask for one more page; they settle after that.
    for _ in 0..3 {
        let mut flowed = d.clone();
        let Ok(added) = thread_until_fit(&mut flowed, sid, super::thread::AUTOFLOW_MAX_PAGES, cmd, false, true) else { break };
        *d = flowed;
        if added == 0 {
            break;
        }
        pages = pages.saturating_add(added);
        out = fill(d)?;
    }
    Ok((out, pages))
}

/// Whether the part of `page` under `area` holds nothing but frames of story `sid`.
fn clear(d: &Document, sid: StoryId, page: usize, area: Rect) -> bool {
    let own = d.story(sid).map_or(&[][..], |s| s.frames.as_slice());
    let Some((si, _)) = d.page_loc(page) else { return false };
    // Not by intersection area: a rule has none, and is still in the way.
    let over = |b: Rect| b.x0 < area.x1 && area.x0 < b.x1 && b.y0 < area.y1 && area.y0 < b.y1;
    d.spreads[si].items.iter().all(|it| own.contains(&it.id) || !over(it.bounds()))
}

/// The first frame the list already has on each parent, or None if any page it fills
/// hides that parent's items. A continuation on the other side of a spread must not
/// become the reference for the next batch (or for a later update).
type Backgrounds = std::collections::HashMap<designcraft_doc::SpreadId, Option<designcraft_doc::ItemId>>;

fn backgrounds(d: &Document, sid: StoryId) -> Backgrounds {
    let mut backgrounds = Backgrounds::new();
    for &f in d.story(sid).map_or(&[][..], |s| s.frames.as_slice()) {
        let Some(page) = d.page_of_item(f).and_then(|pg| d.page(pg)) else { continue };
        let Some(parent) = page.parent else { continue };
        if page.show_parent_items {
            backgrounds.entry(parent).or_insert(Some(f));
        } else {
            backgrounds.insert(parent, None);
        }
    }
    backgrounds
}

/// Only a background already visible on the list is safe under another frame.
/// Compare in page coordinates: the same parent can supply a different side,
/// and an override can remove an individual item from either page.
fn parent_clear(d: &Document, owners: &PageOwners, backgrounds: &Backgrounds, from: usize, page: usize, live: &[Rect]) -> bool {
    let Some((si, pi)) = d.page_loc(page) else { return false };
    let candidate = &d.spreads[si].pages[pi];
    let Some(parent) = candidate.parent else { return true };
    let source = d
        .page(from)
        .filter(|p| p.parent == Some(parent) && p.show_parent_items)
        .and_then(|_| backgrounds.get(&parent).copied().flatten())
        .and_then(|f| owners.page_of_item(d, f))
        .and_then(|pg| d.page_loc(pg));
    let visible = |it: &designcraft_doc::Item| !it.hidden && d.layer(it.layer).is_some_and(|l| l.visible);
    let mut shared = None;
    d.shown_parent_items(SpreadRef::Doc(si), pi).iter().all(|shown| {
        let it = shown.item;
        let b = it.bounds();
        if !visible(it) || !live.iter().any(|a| b.x0 + shown.dx < a.x1 && a.x0 < b.x1 + shown.dx && b.y0 < a.y1 && a.y0 < b.y1) {
            return true;
        }
        let Some((ss, sp)) = source else { return false };
        let start = &d.spreads[ss].pages[sp];
        // Unfilled decorative outlines may be overridden locally or paired on
        // opposite sides: only ones with the same page-relative bounds and appearance
        // count as shared. Never infer shared text from two similar rectangles.
        let outline = matches!(it.content, Content::Unassigned) && it.fill.is_none();
        if outline && start.overridden.contains(&it.id) {
            return true;
        }
        let items = shared.get_or_insert_with(|| d.shown_parent_items(SpreadRef::Doc(ss), sp));
        items.iter().any(|other| {
            let item = other.item;
            let x = b.x0 + shown.dx - candidate.x;
            let a = item.bounds();
            let ox = a.x0 + other.dx - start.x;
            visible(item)
                && (x - ox).abs() < 0.01
                && (item.id == it.id
                    || (outline
                        && matches!(item.content, Content::Unassigned)
                        && item.fill.is_none()
                        && item.shape == it.shape
                        && item.stroke == it.stroke
                        && item.corners == it.corners
                        && item.opacity == it.opacity
                        && item.blend == it.blend
                        && item.effects == it.effects
                        && (a.x1 + other.dx - start.x - (b.x1 + shown.dx - candidate.x)).abs() < 0.01
                        && (a.y0 - b.y0).abs() < 0.01
                        && (a.y1 - b.y1).abs() < 0.01))
        })
    })
}

/// [`autoflow`]; with `spare`, existing columns and pages that hold anything else get no frame.
fn thread_until_fit(d: &mut Document, sid: StoryId, max_pages: usize, cmd: &str, primary: bool, spare: bool) -> Result<usize> {
    let last = d.story(sid).and_then(|s| s.frames.last().copied()).ok_or_else(|| bad(cmd, "the story has no frame"))?;
    if !matches!(d.find(last).map(|l| l.spread), Some(SpreadRef::Doc(_))) {
        return Err(bad(cmd, "autoflow works only from a frame on a document page"));
    }
    let (dir, story_vertical) = d.story(sid).map(|s| (s.direction, s.vertical)).ok_or_else(|| bad(cmd, "no such story"))?;
    // One frame per page: on the live area, its columns those of the page.
    let vertical = story_vertical || primary;
    let owners = d.page_owners();
    let backgrounds = if spare { backgrounds(d, sid) } else { Backgrounds::new() };
    // Whether following page `to` can take frames of a story that has got as far as page `from`.
    let free = |d: &Document, from: usize, to: usize| {
        !spare
            || d.page(to)
                .is_some_and(|p| clear(d, sid, to, p.bounds()) && parent_clear(d, &owners, &backgrounds, from, to, &flow_rects(d, dir, vertical, to)))
    };
    let flow = Flow { dir, vertical, primary, spare, backgrounds: &backgrounds };
    let mut added = 0;
    let mut made = Vec::new();
    let mut new_pages = Vec::new();
    let mut first = true;
    // The next page of the document autoflow may set frames on; it only moves forward.
    let mut following = 0;
    // Where the text was cut off last time round (and how many table rows were set), and how
    // often it has not moved since.
    let (mut cut, mut idle) = (None, 0);
    // How far the text had got when pages were last added, and how often in a row it got no further.
    let (mut reached, mut stalled) = (None, 0);
    let mut capped = false;
    // The most pages to add at once. It starts small, so text that fits on no page costs only a few,
    // and grows fourfold while the text gets further.
    let mut batch = 3_usize;
    loop {
        let (overset, held, full, forced, rows) = fit(d, sid);
        let Some(at) = overset else { break };
        idle = if cut.replace((at, rows)) == Some((at, rows)) { idle + 1 } else { 0 };
        if spare && idle >= 3 {
            // Pages of one shape that took nothing more won't take it: look on, past them, for an
            // existing page of another shape (a taller one), before giving up.
            // The pages tried and the empty frames on them go first, or they stay as blank pages in
            // the middle of the document.
            let pages = d.page_count();
            trim_tail(d, &owners, sid, &mut made, &new_pages, &mut added, true)?;
            let tried = d.story(sid).and_then(|s| s.frames.last()).and_then(|f| owners.page_of_item(d, *f)).unwrap_or(0);
            if d.page_count() < pages {
                following = following.min(tried + 1);
            }
            let shape = flow_rects(d, dir, vertical, tried);
            let other =
                (following.max(tried + 1)..d.page_count()).find(|&to| free(d, tried, to) && !same_shape(&flow_rects(d, dir, vertical, to), &shape));
            let Some(to) = other else { return Err(bad(cmd, "the rest of the text fits on no page")) };
            following = to;
            // A new shape starts the stall count over: what the pages before it took says nothing
            // of this one, and a stale count would end the trial as a success with those pages.
            (idle, reached, stalled) = (0, None, 0);
        }
        let len = d.story(sid).map_or(0, |s| s.len());
        // Frames still needed at the rate the full ones are filled, plus one per frame the text
        // starts on its own (at least one); with neither to go by yet, one more.
        let rate = held.checked_div(full).map_or(0, |per_frame| len.saturating_sub(at).div_ceil(per_frame.max(1)));
        let want = rate.saturating_add(forced).max(1);
        let last = *d.story(sid).and_then(|s| s.frames.last()).ok_or_else(|| bad(cmd, "the story has no frame"))?;
        let page = owners.page_of_item(d, last).unwrap_or(d.page_count().saturating_sub(1));
        let layer = d.item(last).map_or_else(|| d.default_layer(), |it| it.layer);
        let mut prev = last;
        if std::mem::take(&mut first) {
            let rects = flow_rects(d, dir, vertical, page);
            let next = d.item(last).and_then(|it| rects.iter().position(|r| same_rect(*r, it.bounds()))).map_or(rects.len(), |k| k + 1);
            let rest: Vec<Rect> = rects.iter().skip(next).copied().take_while(|r| !spare || clear(d, sid, page, *r)).collect();
            if let (false, Some((si, _))) = (rest.is_empty(), d.page_loc(page)) {
                // Whole pages: an estimate that stops inside one would leave its later columns out
                // of the thread for good. The cleanup below takes the frames the text doesn't reach.
                for r in rest {
                    prev = add_flow_frame(d, si, r, layer, prev)?;
                    made.push(prev);
                }
                continue;
            }
        }
        following = following.max(page + 1);
        if !primary && following < d.page_count() && free(d, page, following) {
            let mut left = want;
            while left > 0 && following < d.page_count() && free(d, page, following) {
                let Some((si, _)) = d.page_loc(following) else { break };
                for r in flow_rects(d, dir, vertical, following) {
                    prev = add_flow_frame(d, si, r, layer, prev)?;
                    made.push(prev);
                    left = left.saturating_sub(1);
                }
                following += 1;
            }
            continue;
        }
        // The pages added here are all alike: once several take nothing more, none will. More than
        // one try, as a Start Paragraph option can skip a page.
        let before = reached.replace((at, rows));
        stalled = if before == Some((at, rows)) { stalled + 1 } else { 0 };
        if before.is_some() && stalled == 0 {
            batch = batch.saturating_mul(4);
        }
        if stalled >= 3 {
            break;
        }
        if added >= max_pages {
            capped = true;
            break;
        }
        // Past the following pages (or before one `spare` leaves alone), pages go after `page`.
        let per_page = if vertical { 1 } else { d.page(page).map_or(1, |p| p.column_rects().len().max(1)) };
        let pages = if stalled > 0 { 1 } else { want.div_ceil(per_page).clamp(1, batch.min(max_pages - added)) };
        let first_frame = made.len();
        let batch_pages = add_flow_pages(d, &owners, (page, pages), flow, prev, &mut made, cmd)?;
        if !usable_frames(d, sid, at, &made[first_frame..]) {
            // The default text frame style leaves the new frames no room: take them and their
            // pages out again and leave the rest overset.
            for f in made.drain(first_frame..).rev() {
                d.remove_item(f)?;
            }
            d.delete_pages_owned(&owners, &d.page_positions(&batch_pages))?;
            break;
        }
        new_pages.extend(batch_pages);
        added += pages;
    }
    trim_tail(d, &owners, sid, &mut made, &new_pages, &mut added, false)?;
    // Not an error when the text left over fits on no page: one big first estimate can spend every
    // page on such text. Pages cut for parity are gone by now too, so `added` can't tell the two
    // apart: try some more pages, as many as the stall limit above, on a copy. A `spare` trial
    // that ends overset is an error either way: the pages it added are not kept for part of it.
    if capped
        && let (Some(at), _, _, _, rows) = fit(d, sid)
        && (spare || {
            let mut probe = d.clone();
            let prev = *probe.story(sid).and_then(|s| s.frames.last()).ok_or_else(|| bad(cmd, "the story has no frame"))?;
            // Where autoflow itself would add them: pages after the last frame may be of another size.
            let end = probe.page_count().saturating_sub(1);
            let page = if primary { owners.page_of_item(&probe, prev).unwrap_or(end) } else { end };
            add_flow_pages(&mut probe, &owners, (page, 3), flow, prev, &mut Vec::new(), cmd)?;
            let (overset, _, _, _, more_rows) = fit(&probe, sid);
            overset.is_none_or(|a| a > at || more_rows > rows)
        })
    {
        return Err(bad(cmd, format!("autoflow stopped after {max_pages} pages")));
    }
    Ok(added)
}

/// Take the frames at the end of the thread that hold no text off again, and the pages `new_pages`
/// lists that hold only such a frame, counting them off `added`. With `added_only`, frames on pages
/// the document had are left alone.
fn trim_tail(
    d: &mut Document,
    owners: &PageOwners,
    sid: StoryId,
    made: &mut Vec<designcraft_doc::ItemId>,
    new_pages: &[designcraft_doc::PageId],
    added: &mut usize,
    added_only: bool,
) -> Result<()> {
    let cs = designcraft_compose::compose_story(d, sid, &Default::default());
    while let Some(&f) = made.last() {
        let frames = d.story(sid).map_or(&[][..], |s| s.frames.as_slice());
        let [.., before, tail] = frames else { break };
        if *tail != f || cs.frame(f).is_some_and(|ft| !ft.range.is_empty()) {
            break;
        }
        let page = owners.page_of_item(d, f);
        if owners.page_of_item(d, *before) != page {
            // The first frame on its page: the estimate asked for more pages than the text needs.
            // Drop the page too when autoflow added it and the frame is all it holds; a page the
            // document had keeps whatever else is on it.
            match page.filter(|pg| d.page(*pg).is_some_and(|p| new_pages.contains(&p.id))) {
                Some(pg) => {
                    let alone = d
                        .page_loc(pg)
                        .and_then(|(si, pi)| Some((d.spreads.get(si)?, pi)))
                        .is_some_and(|(sp, pi)| sp.items.iter().all(|it| it.id == f || owners.page_on(sp, it) != Some(pi)));
                    if !alone {
                        break;
                    }
                    d.remove_item(f)?;
                    d.delete_pages_owned(owners, &[pg])?;
                    *added = added.saturating_sub(1);
                }
                None if added_only => break,
                None => {
                    d.remove_item(f)?;
                }
            }
        } else if added_only && !page.is_some_and(|pg| d.page(pg).is_some_and(|p| new_pages.contains(&p.id))) {
            break;
        } else {
            d.remove_item(f)?;
        }
        made.pop();
    }
    Ok(())
}

/// Whether text from `at` on can be set in any of `frames`: one has a text area and a column with
/// width. A paragraph that spans columns is set across them and their gutters, and a table takes
/// at least a point of width, so either fits where every column has no width.
fn usable_frames(d: &Document, sid: StoryId, at: usize, frames: &[designcraft_doc::ItemId]) -> bool {
    let spans = |p: &ParaFormat| matches!(d.styles.resolve_para(p).0.span_columns, designcraft_doc::SpanColumns::Span(n) if n != 1);
    let wide = d.story(sid).is_some_and(|st| !st.tables.is_empty() || st.paras.get(st.para_at(at)..).unwrap_or_default().iter().any(spans));
    let positive = |r: &Rect| r.width() > 0.0 && r.height() > 0.0;
    designcraft_compose::frame_specs(d, sid)
        .iter()
        .filter(|f| frames.contains(&f.id))
        .any(|f| positive(&f.area) && (wide || f.columns().iter().any(positive)))
}

/// How autoflow sets the frames of a page.
#[derive(Clone, Copy)]
struct Flow<'a> {
    dir: TextDirection,
    /// One frame on the live area, not one per column.
    vertical: bool,
    /// The frames take the page's columns.
    primary: bool,
    /// Generated text uses only pages clear of other content.
    spare: bool,
    backgrounds: &'a Backgrounds,
}

/// Insert `pages` pages after `page` (after its spread, when that can't hold them), each with the frames
/// autoflow sets on a page, threaded after `prev` and listed in `made`. Returns the new pages. On generated
/// pages hide parent items only when they would put a new obstacle under a frame.
fn add_flow_pages(
    d: &mut Document,
    owners: &PageOwners,
    (page, pages): (usize, usize),
    flow: Flow<'_>,
    mut prev: designcraft_doc::ItemId,
    made: &mut Vec<designcraft_doc::ItemId>,
    cmd: &str,
) -> Result<Vec<designcraft_doc::PageId>> {
    let Flow { dir, vertical, primary, spare, backgrounds } = flow;
    let layer = d.item(prev).map_or_else(|| d.default_layer(), |it| it.layer);
    let parent = d.page(page).and_then(|p| p.parent);
    let new = d.insert_pages_owned(owners, Some(page), pages, parent)?;
    for pg in d.page_positions(&new) {
        let (si, pi) = d.page_loc(pg).ok_or_else(|| bad(cmd, "page insert failed"))?;
        let columns = d.spreads[si].pages[pi].columns.clone();
        let rects = flow_rects(d, dir, vertical, pg);
        if spare && !parent_clear(d, owners, backgrounds, page, pg, &rects) {
            std::sync::Arc::make_mut(&mut d.spreads[si]).pages[pi].show_parent_items = false;
        }
        for r in rects {
            prev = add_flow_frame(d, si, r, layer, prev)?;
            made.push(prev);
            if primary && let Some(tf) = d.item_mut(prev).and_then(|it| it.text_frame_mut()) {
                tf.options.columns = columns.count.max(1);
                tf.options.gutter = columns.gutter;
            }
        }
    }
    Ok(new)
}

fn add_flow_frame(
    d: &mut Document,
    si: usize,
    r: Rect,
    layer: designcraft_doc::LayerId,
    prev: designcraft_doc::ItemId,
) -> Result<designcraft_doc::ItemId> {
    let (fid, _) = d.add_text_frame(SpreadRef::Doc(si), r, layer, "", ParaFormat::default())?;
    d.thread(prev, fid)?;
    Ok(fid)
}

/// `file.place`'s Spreadsheet Import Options for a file: the `sheet` param for a spreadsheet, the
/// defaults for any other file. A caret or selection in a table cell (or a footnote) takes the
/// text, and a cell can't hold a table, so a spreadsheet comes in as tabbed text whatever `table`
/// says; the second value is the warning that says so when `table` asked for a table. Refuses a
/// caret in a graphic cell, and options the document can't honour.
fn sheet_options(s: &Session, p: &Value, spreadsheet: bool) -> Result<(designcraft_doc::SheetImport, Option<&'static str>)> {
    let mut options = if spreadsheet { sheet::param(p, "file.place")? } else { designcraft_doc::SheetImport::default() };
    let mut forced = None;
    if let Some(t) = s.doc()?.selection.text.filter(|t| t.cell.is_some()) {
        if super::table::is_graphic_cell(&s.doc()?.doc, t.story, t.cell) {
            return Err(bad("file.place", super::table::GRAPHIC_CELL_HOLDS_NO_TEXT));
        }
        if spreadsheet && options.table != designcraft_doc::SheetTable::TabbedText {
            forced = Some(cell::TABBED);
        }
        options.table = designcraft_doc::SheetTable::TabbedText;
        options.table_style = None;
    }
    if spreadsheet {
        sheet::check(&s.doc()?.doc, &options, "file.place")?;
    }
    Ok((options, forced))
}

pub(super) fn place_text(
    s: &mut Session,
    p: &Value,
    name: &str,
    bytes: &[u8],
    path: Option<String>,
    before: Option<designcraft_doc::Fingerprint>,
) -> Result<Value> {
    let spreadsheet = designcraft_textimport::is_spreadsheet(name, bytes);
    let (options, forced) = sheet_options(s, p, spreadsheet)?;
    let mut imp = designcraft_textimport::import_with(name, bytes, &options).map_err(|e| bad("file.place", e.to_string()))?;
    let remove = p.get("removeStyles").and_then(Value::as_bool).unwrap_or(false);
    if remove {
        strip(&mut imp.story);
        imp.para_styles.clear();
        imp.char_styles.clear();
    }
    let conflict = Conflict::parse(p.get("styleConflicts").and_then(Value::as_str).unwrap_or("useExisting"))?;
    let map: BTreeMap<String, String> = p
        .get("styleMap")
        .and_then(Value::as_object)
        .map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())
        .unwrap_or_default();
    let maps = StyleMaps::new(&s.doc()?.doc, &map, &map);
    let maps = map_styles(&s.doc()?.doc, &mut imp, &maps, conflict);
    // Create Links When Placing Text and Spreadsheet Files (only a file on disk can be linked).
    let link = path.filter(|_| p.get("link").and_then(Value::as_bool).unwrap_or(s.prefs.link_text_files));
    // A file too large for the Links panel to check isn't linked.
    let (link, too_large) = match link {
        Some(_) if !super::links::checkable_size(bytes.len()) => (None, true),
        l => (l, false),
    };
    let autoflow_on = p.get("autoflow").and_then(Value::as_bool).unwrap_or(false);
    let st = s.doc()?;
    let caret = st.selection.text;
    let frame = super::id_param(p, "frame").or_else(|| {
        st.selection.items.iter().copied().find(|i| st.doc.item(*i).is_some_and(|it| matches!(it.content, Content::Unassigned | Content::Text(_))))
    });
    let page = p.get("page").and_then(Value::as_u64).map(|v| (v as usize).saturating_sub(1));
    let rect = super::rect_param(p, "rect");
    let mut warnings = imp.warnings.clone();
    warnings.extend(forced.map(String::from));
    if too_large {
        warnings.push("not linked: the file is too large to keep linked".into());
    }
    // Placed at a caret in a story only on paths, or into one of its frames, the file's tables come
    // in as their text: no frame of the story can hold one.
    let into = match caret {
        Some(t) => Some(t.story),
        None => frame.and_then(|f| match st.doc.item(f).map(|it| &it.content) {
            Some(Content::Text(t)) => Some(t.story),
            _ => None,
        }),
    };
    if let Some(sid) = into {
        let n = crate::cmd::edit::slice_for_story(&st.doc, sid, &mut imp.story);
        if n > 0 {
            warnings.push(crate::cmd::edit::tables_as_text_warning(n));
        }
    }
    s.edit(|d, sel| {
        let had_notes = d.stories.values().any(|st| holds_notes(st));
        // The tables a caret's story has already; a story that is filled keeps none.
        let had_tables = caret.and_then(|t| d.story(t.story)).map(crate::cmd::edit::anchored_table_ids).unwrap_or_default();
        add_styles(d, &imp, conflict);
        if spreadsheet {
            warnings.extend(sheet::adopt(d, &mut imp, &options, sheet::MissingStyle::Fail)?);
            sheet::quotes(d, &mut imp.story, &options);
        } else {
            style_tables(d, &mut imp.story, designcraft_doc::BASIC_TABLE);
        }
        if !had_notes {
            adopt_note_style(d, &imp.story, imp.default_para.as_ref().map(|n| maps.para.get(n).unwrap_or(n).as_str()));
        }
        let sid = if let Some(t) = caret {
            // Into the text at the insertion point (replacing the selection); in a cell or a
            // footnote, without the tables and objects such text can't hold.
            let fitted;
            let body = if t.cell.is_some() {
                let (b, more) = cell::for_cell(&imp.story);
                warnings.extend(more);
                fitted = b;
                &fitted
            } else {
                &imp.story
            };
            let story = d.text_story_mut(t.story, t.cell).ok_or(designcraft_doc::DocError::NoStory(t.story))?;
            let r = t.range();
            let r = r.start.min(story.len())..r.end.min(story.len());
            story.delete(r.clone());
            // An insertion point in an empty paragraph takes the first imported paragraph's style
            // (insert_story would keep the empty paragraph's own, losing the styleMap result).
            let p0 = story.para_at(r.start);
            let blank = story.para_ranges().get(p0).is_some_and(|x| x.is_empty());
            let end = story.insert_story(r.start, body);
            if blank && let (Some(first), Some(p)) = (body.paras.first(), story.paras.get_mut(p0)) {
                *p = ParaFormat { table: p.table, ..first.clone() };
            }
            let ins_len = end.saturating_sub(r.start);
            // Hyperlink and placeholder ranges index the story, not a cell's text.
            if t.cell.is_none() {
                d.adjust_text_ranges(t.story, r, ins_len);
            }
            sel.text = Some(TextSel { anchor: end, focus: end, ..t });
            // A cell left selected would make the next keystroke replace the text just placed.
            sel.cells = None;
            if link.is_some() {
                warnings.push("not linked: a linked text file fills a whole story, not an insertion point".into());
            }
            t.story
        } else {
            let fid = match frame {
                Some(f) => f,
                None => {
                    let pg = page.unwrap_or(0).min(d.page_count().saturating_sub(1));
                    let (si, pi) = d.page_loc(pg).ok_or_else(|| bad("file.place", "no such page"))?;
                    // An autoflowed story starts in the first column; a placed one on the live area.
                    let first_column = autoflow_on.then(|| flow_rects(d, d.new_story_direction(), false, pg).first().copied()).flatten();
                    let r: Rect = rect.or(first_column).unwrap_or_else(|| d.spreads[si].pages[pi].margin_rect());
                    let layer = d.default_layer();
                    d.add_text_frame(SpreadRef::Doc(si), r, layer, "", ParaFormat::default())?.0
                }
            };
            // Empty frames become text frames.
            let sid = match d.item(fid).map(|i| i.content.clone()) {
                Some(Content::Text(t)) => t.story,
                Some(_) => {
                    let sid = StoryId(d.alloc());
                    let mut ns = Story::new(sid);
                    ns.direction = d.new_story_direction();
                    ns.frames = vec![fid];
                    d.stories.insert(sid, std::sync::Arc::new(ns));
                    if let Some(it) = d.item_mut(fid) {
                        it.content = Content::Text(designcraft_doc::TextFrame { story: sid, options: Default::default() });
                    }
                    sid
                }
                None => return Err(bad("file.place", "no such frame")),
            };
            d.prune_story_text_ranges(sid);
            let story = d.story_mut(sid).ok_or(designcraft_doc::DocError::NoStory(sid))?;
            fill(story, &imp.story);
            story.file_link = link.as_deref().map(|path| TextFileLink {
                // A linked spreadsheet keeps its import options for Update Link.
                sheet: spreadsheet.then(|| Box::new(options.clone())),
                // The story holds only the import, so its first table is the spreadsheet's.
                table: spreadsheet.then(|| refresh::first_table(story)).flatten(),
                ..text_link(path, bytes, before, maps.clone(), conflict, remove, story)
            });
            *sel = designcraft_doc::Selection::items(vec![fid]);
            sid
        };
        let pages = if autoflow_on { autoflow(d, sid, 2000, "file.place", false)? } else { 0 };
        // Text placed into a cell oversets the cell, not the story around its table.
        let cell = caret.and_then(|t| t.cell);
        if cell.is_none() {
            let new = d.story(sid).map(|st| &crate::cmd::edit::anchored_table_ids(st) - &had_tables).unwrap_or_default();
            warnings.extend(crate::cmd::edit::tables_past_paths_warning(d, sid, new));
        }
        let cell_overset = cell.is_some_and(|c| {
            let cs = designcraft_compose::compose_story(d, sid, &Default::default());
            d.story(sid).and_then(|st| st.find_table(c.table)).is_some_and(|t| crate::cmd::table::overset_owners(&cs, t).contains(&(c.row, c.col)))
        });
        let overset = cell_overset || fit(d, sid).0.is_some();
        let mut out = json!({"story": sid.0, "pagesAdded": pages, "overset": overset, "warnings": warnings});
        if let Some(c) = cell.filter(|c| c.footnote_id().is_none()) {
            out["cell"] = json!({"table": c.table, "row": c.row, "col": c.col});
        }
        Ok(out)
    })
}

/// A minimal Word package for tests: the document and its styles, with the content types and
/// relationships that tell a reader where those parts are.
#[cfg(test)]
pub(crate) fn word_package(document: &str, styles: &str) -> Vec<u8> {
    word_package_with_footnotes(document, styles, "")
}

/// [`word_package`] with a footnotes part, when `footnotes` isn't empty.
#[cfg(test)]
pub(crate) fn word_package_with_footnotes(document: &str, styles: &str, footnotes: &str) -> Vec<u8> {
    use std::io::Write;
    const CONTENT_TYPES: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#;
    const ROOT_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    const DOCUMENT_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
    // The footnotes part, and what points to it, only when there are footnotes.
    let (types, rels) = if footnotes.is_empty() {
        (CONTENT_TYPES.to_owned(), DOCUMENT_RELS.to_owned())
    } else {
        (
            CONTENT_TYPES.replace("</Types>", r#"<Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/></Types>"#),
            DOCUMENT_RELS.replace("</Relationships>", r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/></Relationships>"#),
        )
    };
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    for (n, c) in [
        ("[Content_Types].xml", types.as_str()),
        ("_rels/.rels", ROOT_RELS),
        ("word/_rels/document.xml.rels", rels.as_str()),
        ("word/document.xml", document),
        ("word/styles.xml", styles),
        ("word/footnotes.xml", footnotes),
    ] {
        if c.is_empty() {
            continue;
        }
        w.start_file(n, o).unwrap();
        w.write_all(c.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod place_pdf_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn place_pdf_renders_and_exports_as_vector() {
        let dir = std::env::temp_dir().join(format!("dc-place-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("ad.pdf");
        // A PDF made by our own exporter: a black square on a page.
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 200, "height": 100})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [0, 0, 100, 100]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.fill", &json!({"ids": [id], "swatch": "[Black]"})).unwrap();
        s.execute("file.exportPdf", &json!({"path": src.to_string_lossy()})).unwrap();
        // Place it in a new document.
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("file.place", &json!({"path": src.to_string_lossy(), "x": 100, "y": 100})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let it = d.spreads[0].items.last().unwrap();
        let b = it.bounds();
        assert!((b.width() - 200.0).abs() < 1.0 && (b.height() - 100.0).abs() < 1.0, "sized by the PDF page: {b:?} {r}");
        let asset = d.assets.values().next().unwrap();
        assert_eq!(asset.mime, "application/pdf");
        // On screen: the square is black, the rest of the placed page white.
        let mut rr = designcraft_render::Renderer::new();
        let img = rr.render_page(&d, &s.cache, 0, 1.0, false, &Default::default()).unwrap();
        assert!(img.pixel(150, 150)[0] < 90, "{:?}", img.pixel(150, 150));
        assert!(img.pixel(250, 150)[0] > 200, "{:?}", img.pixel(250, 150));
        // Exported: still a valid PDF, larger than a page without the placed PDF would be.
        let out = dir.join("out.pdf");
        s.execute("file.exportPdf", &json!({"path": out.to_string_lossy()})).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        let pdf = hayro_syntax::Pdf::new(std::sync::Arc::new(bytes.clone())).expect("valid pdf");
        assert_eq!(pdf.pages().len(), 1);
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/Subtype /Form") || text.contains("/Subtype/Form"), "embedded as a form XObject");
        assert!(!text.contains("/Subtype /Image") && !text.contains("/Subtype/Image"), "not rasterized");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn place_svg_on_screen_and_as_vectors_in_pdf() {
        let dir = std::env::temp_dir().join(format!("dc-place-svg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("logo.svg");
        std::fs::write(
            &src,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="80"><rect width="80" height="80" fill="#0000ff"/></svg>"##,
        )
        .unwrap();
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.place", &json!({"path": src.to_string_lossy(), "x": 100, "y": 100})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let b = d.spreads[0].items.last().unwrap().bounds();
        assert!((b.width() - 120.0).abs() < 1.0 && (b.height() - 60.0).abs() < 1.0, "160×80 px = 120×60 pt: {b:?}");
        assert_eq!(d.assets.values().next().unwrap().mime, "image/svg+xml");
        let mut rr = designcraft_render::Renderer::new();
        let img = rr.render_page(&d, &s.cache, 0, 1.0, false, &Default::default()).unwrap();
        let p = img.pixel(130, 130);
        assert!(p[2] > 200 && p[0] < 60, "blue square on screen: {p:?}");
        let out = dir.join("out.pdf");
        s.execute("file.exportPdf", &json!({"path": out.to_string_lossy()})).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        hayro_syntax::Pdf::new(std::sync::Arc::new(bytes.clone())).expect("valid pdf");
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("/Subtype /Image") && !text.contains("/Subtype/Image"), "not rasterized");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod reflow_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn smart_text_reflow_adds_and_removes_pages() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "primaryTextFrame": true})).unwrap();
        let sid = s.doc().unwrap().doc.settings.primary_story.expect("primary story").0;
        assert_eq!(s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().frames.len(), 1);
        s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
        let long = "Words keep coming and the page fills up quickly with them. ".repeat(250);
        s.execute("text.insert", &json!({"text": long})).unwrap();
        let pages = s.doc().unwrap().doc.page_count();
        assert!(pages >= 3, "pages added: {pages}");
        let d = s.doc().unwrap().doc.clone();
        assert_eq!(d.story(designcraft_doc::StoryId(sid)).unwrap().frames.len(), pages);
        // One undo takes the typing and its pages back.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.page_count(), 1);
        s.execute("edit.redo", &json!({})).unwrap();
        // Delete the text: the empty pages at the end go.
        let n = s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().len();
        s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": n})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.page_count(), 1);
        s.doc().unwrap().doc.check().unwrap();
        // Off: no pages added.
        s.execute("prefs.set", &json!({"smartTextReflow": false})).unwrap();
        s.execute("text.insert", &json!({"text": long})).unwrap();
        assert_eq!(s.doc().unwrap().doc.page_count(), 1);
    }

    #[test]
    fn smart_text_reflow_adds_primary_frames_with_the_page_columns() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1, "columns": 2, "gutter": 18, "primaryTextFrame": true})).unwrap();
        let sid = s.doc().unwrap().doc.settings.primary_story.expect("primary story");
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("text.insert", &json!({"text": "Words keep coming and the page fills up quickly with them. ".repeat(250)})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let frames = &d.story(sid).unwrap().frames;
        assert!(d.page_count() >= 2);
        assert_eq!(frames.len(), d.page_count());
        for f in frames {
            let it = d.item(*f).unwrap();
            assert_eq!(it.bounds(), d.page(d.page_of_item(*f).unwrap()).unwrap().margin_rect());
            let tf = it.text_frame().unwrap();
            assert_eq!((tf.options.columns, tf.options.gutter), (2, 18.0));
        }
        let n = d.story(sid).unwrap().len();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": n})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.page_count(), 1);
    }

    /// A primary story whose rows are `rows`, as a table, with Smart Text Reflow off until it is one.
    fn primary_table(rows: &str) -> (Session, designcraft_doc::StoryId) {
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "A4", "pages": 1, "primaryTextFrame": true})).unwrap();
        let sid = s.doc().unwrap().doc.settings.primary_story.expect("primary story");
        s.execute("prefs.set", &json!({"smartTextReflow": false})).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("text.insert", &json!({"text": rows})).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": rows.len()})).unwrap();
        s.execute("table.convertFromText", &json!({})).unwrap();
        s.execute("prefs.set", &json!({"smartTextReflow": true})).unwrap();
        (s, sid)
    }

    /// Edits that leave the story as it is: each one runs Smart Text Reflow again.
    fn pages_after_edits(s: &mut Session) -> [usize; 3] {
        [(); 3].map(|()| {
            s.execute("frame.create", &json!({"rect": [0, 0, 20, 20], "content": "unassigned"})).unwrap();
            s.doc().unwrap().doc.page_count()
        })
    }

    #[test]
    fn smart_text_reflow_adds_no_pages_for_a_row_no_page_can_hold() {
        let tall = "word ".repeat(1500);
        for header in [false, true] {
            let (mut s, sid) = primary_table(&format!("Head\tB\n{tall}\tshort\nAfter\trow"));
            if header {
                let table = *s.doc().unwrap().doc.story(sid).unwrap().tables.keys().next().unwrap();
                s.execute("table.convertRowsToHeader", &json!({"story": sid.0, "table": table, "row": 0})).unwrap();
            }
            assert_eq!(pages_after_edits(&mut s), [1; 3], "header: {header}");
            let d = &s.doc().unwrap().doc;
            assert_eq!(d.story(sid).unwrap().frames.len(), 1, "header: {header}");
            d.check().unwrap();
        }
    }

    #[test]
    fn smart_text_reflow_adds_no_pages_for_a_graphic_no_page_can_hold() {
        // A long tail makes the first estimate ask for every page autoflow may add.
        for tail in ["After".to_owned(), "word ".repeat(1000)] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 1, "primaryTextFrame": true})).unwrap();
            let sid = s.doc().unwrap().doc.settings.primary_story.expect("primary story");
            s.execute("prefs.set", &json!({"smartTextReflow": false})).unwrap();
            s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
            s.execute("text.insert", &json!({"text": format!("Before\n{tail}")})).unwrap();
            let g = s.execute("frame.create", &json!({"rect": [0, 0, 100, 2000], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
            s.execute("anchored.insert", &json!({"ids": [g], "story": sid.0, "pos": 7, "position": "inline"})).unwrap();
            s.execute("prefs.set", &json!({"smartTextReflow": true})).unwrap();
            assert_eq!(pages_after_edits(&mut s), [1; 3], "tail: {} bytes", tail.len());
            // Each edit runs autoflow on a copy: the pages it tries and removes again must be few.
            // Every page and frame it adds takes an id.
            let mut d = s.doc().unwrap().doc.as_ref().clone();
            let before = d.next_id;
            super::autoflow(&mut d, sid, 500, "test", true).unwrap();
            assert!(d.next_id - before < 40, "ids used by one edit: {}", d.next_id - before);
            s.doc().unwrap().doc.check().unwrap();
        }
    }

    /// Pages skipped for odd or even breaks are removed again, which leaves the count under the
    /// limit: text that more pages would take is still an error.
    #[test]
    fn autoflow_at_its_page_limit_errs_while_more_pages_would_take_text() {
        for (brk, max) in [(designcraft_doc::story::EVEN_PAGE_BREAK, 2), (designcraft_doc::story::ODD_PAGE_BREAK, 1)] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"pages": 1})).unwrap();
            let f = s.execute("frame.create", &json!({"rect": [72, 72, 300, 400], "content": "text"})).unwrap();
            let sid = designcraft_doc::StoryId(f["story"].as_u64().unwrap());
            let text = ["one", "two", "three", "four"].join(&format!("{brk}\n"));
            s.execute("text.insert", &json!({"text": text})).unwrap();
            let mut d = s.doc().unwrap().doc.as_ref().clone();
            let got = super::autoflow(&mut d, sid, max, "test", false);
            assert!(got.is_err(), "{brk:?}, limit {max}: {got:?}");
        }
    }

    /// A generated story whose pages run out while its last entry fits on none of them adds
    /// nothing: the entries before it must not keep the pages they flowed onto. Plain autoflow
    /// keeps them and leaves the entry overset.
    #[test]
    fn spare_flow_at_its_page_limit_with_an_unplaceable_entry_errs() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [72, 72, 300, 400], "content": "text"})).unwrap();
        let sid = designcraft_doc::StoryId(f["story"].as_u64().unwrap());
        let words = "word ".repeat(400);
        s.execute("text.insert", &json!({"text": format!("{words}\nEnd")})).unwrap();
        let g = s.execute("frame.create", &json!({"rect": [0, 0, 100, 2000], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        s.execute("anchored.insert", &json!({"ids": [g], "story": sid.0, "pos": words.len() + 1, "position": "inline"})).unwrap();
        let d = s.doc().unwrap().doc.as_ref().clone();
        let mut plain = d.clone();
        assert!(super::thread_until_fit(&mut plain, sid, 3, "test", false, false).is_ok());
        assert!(plain.page_count() > 1, "the entries before it flow onto added pages");
        let mut spare = d;
        let got = super::thread_until_fit(&mut spare, sid, 3, "test", false, true);
        assert!(got.is_err(), "{got:?}, {} pages", spare.page_count());
    }

    /// A table's rows move on while the story stays cut at the table itself: that is progress.
    #[test]
    fn smart_text_reflow_flows_a_long_table_to_its_end() {
        let rows: Vec<String> = (0..400).map(|i| format!("Row {i}\tvalue")).collect();
        let (mut s, sid) = primary_table(&rows.join("\n"));
        // One edit takes the table to its end.
        s.execute("frame.create", &json!({"rect": [0, 0, 20, 20], "content": "unassigned"})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert!(d.page_count() > 5, "{}", d.page_count());
        assert!(designcraft_compose::compose_story(d, sid, &Default::default()).overset_at.is_none());
    }

    /// Placing text into the primary frame adds only the pages the text needs, also when a wrap
    /// leaves page 1 little room or the text ends at a page boundary (#1165).
    #[test]
    fn smart_text_reflow_place_adds_no_empty_pages() {
        let dir = std::env::temp_dir().join(format!("dc-reflow-place-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (n, wrap, want) in [(280, true, 5), (250, false, 3)] {
            let mut s = Session::new();
            s.execute("file.new", &json!({"preset": "Letter", "pages": 1, "primaryTextFrame": true})).unwrap();
            if wrap {
                let id = s.execute("frame.create", &json!({"rect": [36, 36, 576, 600]})).unwrap()["id"].as_u64().unwrap();
                s.execute("object.textWrap", &json!({"ids": [id], "mode": "boundingBox"})).unwrap();
            }
            let sid = s.doc().unwrap().doc.settings.primary_story.expect("primary story");
            s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
            let path = dir.join(format!("words-{n}.txt"));
            std::fs::write(&path, "Words keep coming and the page fills up quickly with them. ".repeat(n)).unwrap();
            s.execute("file.place", &json!({"path": path.to_string_lossy()})).unwrap();
            let d = s.doc().unwrap().doc.clone();
            assert_eq!(d.page_count(), want, "{n} lines");
            let frames = &d.story(sid).unwrap().frames;
            assert_eq!(frames.len(), d.page_count(), "{n} lines");
            let cs = designcraft_compose::compose_story(&d, sid, &Default::default());
            assert!(cs.overset_at.is_none(), "{n} lines");
            for f in frames {
                assert!(cs.frame(*f).is_some_and(|ft| !ft.range.is_empty()), "{n} lines: empty frame {f:?}");
            }
            d.check().unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod pdf_page_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn place_a_chosen_pdf_page() {
        let dir = std::env::temp_dir().join(format!("dc-pdf-page-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("two.pdf");
        // Page 1 white, page 2 a different size with a black square.
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false, "width": 200, "height": 100})).unwrap();
        s.execute("layout.pageSize", &json!({"pages": [2], "width": 300, "height": 150})).unwrap();
        let id = s.execute("frame.create", &json!({"spread": 1, "rect": [0, 0, 300, 150]})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.fill", &json!({"ids": [id], "swatch": "[Black]"})).unwrap();
        s.execute("file.exportPdf", &json!({"path": src.to_string_lossy()})).unwrap();
        s.execute("file.new", &json!({})).unwrap();
        assert!(s.execute("file.place", &json!({"path": src.to_string_lossy(), "pdfPage": 3})).is_err());
        s.execute("file.place", &json!({"path": src.to_string_lossy(), "pdfPage": 2, "x": 100, "y": 100})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let it = d.spreads[0].items.last().unwrap();
        let b = it.bounds();
        assert!((b.width() - 300.0).abs() < 1.0 && (b.height() - 150.0).abs() < 1.0, "page 2's size: {b:?}");
        assert_eq!(d.assets.values().next().unwrap().page, 1);
        let mut rr = designcraft_render::Renderer::new();
        rr.threads = 0;
        let img = rr.render_page(&d, &s.cache, 0, 1.0, false, &Default::default()).unwrap();
        assert!(img.pixel(250, 170)[0] < 60, "page 2 (black) shows: {:?}", img.pixel(250, 170));
        let pdf = designcraft_pdf::export_pdf(&d, &s.cache, &Default::default()).unwrap();
        assert!(String::from_utf8_lossy(&pdf).contains("/Subtype /Form") || String::from_utf8_lossy(&pdf).contains("/Subtype/Form"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn word_file() -> Vec<u8> {
        const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
        let styles = format!(
            r#"<w:styles {W}><w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
            <w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:rPr><w:sz w:val="56"/></w:rPr></w:style>
            <w:style w:type="paragraph" w:styleId="Body"><w:name w:val="Body"/><w:rPr><w:sz w:val="20"/></w:rPr></w:style></w:styles>"#
        );
        let doc = format!(
            r#"<w:document {W}><w:body><w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>Head</w:t></w:r></w:p>
            <w:p><w:pPr><w:pStyle w:val="Body"/></w:pPr><w:r><w:t>Text</w:t></w:r></w:p></w:body></w:document>"#
        );
        super::word_package(&doc, &styles)
    }

    #[test]
    fn word_import_options_map_and_rename_styles() {
        let b64 = crate::cmd::base64_encode(&word_file());
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Body", "chars": {"size": 9}})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Headline", "chars": {"size": 30}})).unwrap();
        let info = s.execute("place.styles", &json!({"base64": b64, "name": "a.docx"})).unwrap();
        assert_eq!(info["conflicts"], json!(["Body"]));
        // Title → the document's Headline; Body clashes → imported as Body_wrd_1.
        let r = s
            .execute("file.place", &json!({"base64": b64, "name": "a.docx", "styleMap": {"Title": "Headline"}, "styleConflicts": "autoRename"}))
            .unwrap();
        let d = &s.doc().unwrap().doc;
        let st = d.story(designcraft_doc::StoryId(r["story"].as_u64().unwrap())).unwrap();
        assert_eq!(st.paras.iter().map(|p| p.style.as_str()).collect::<Vec<_>>(), ["Headline", "Body_wrd_1"]);
        assert!(d.styles.para("Title").is_none(), "mapped styles aren't imported");
        assert_eq!(d.styles.para("Body").unwrap().chars.size, Some(9.0), "the document's Body is untouched");
        // Redefine: the imported definition replaces the document's.
        s.execute("file.place", &json!({"base64": b64, "name": "a.docx", "styleConflicts": "redefine", "rect": [72, 400, 300, 500]})).unwrap();
        assert_eq!(s.doc().unwrap().doc.styles.para("Body").unwrap().chars.size, Some(10.0));
    }

    #[test]
    fn word_first_paragraph_into_empty_caret_keeps_mapped_style() {
        // Regression (#1208): placing into a new text frame (which leaves its caret selected) left the first paragraph unstyled.
        let b64 = crate::cmd::base64_encode(&word_file());
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Headline"})).unwrap();
        let fr = s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "text"})).unwrap();
        let sid = fr["story"].as_u64().unwrap();
        s.execute("file.place", &json!({"base64": b64, "name": "a.docx", "frame": fr["id"], "styleMap": {"Title": "Headline"}})).unwrap();
        let st = s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().clone();
        assert_eq!(st.paras.iter().map(|p| p.style.as_str()).collect::<Vec<_>>(), ["Headline", "Body"]);
    }

    #[test]
    fn word_normal_comes_in_as_its_own_style() {
        // Regression (#722): Normal's formatting (over Word's document defaults) was dropped.
        const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
        let styles = format!(
            r#"<w:styles {W}><w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults>
            <w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/><w:rPr><w:rFonts w:ascii="Georgia"/><w:sz w:val="26"/></w:rPr></w:style></w:styles>"#
        );
        let doc = format!(r#"<w:document {W}><w:body><w:p><w:r><w:t>Plain</w:t></w:r></w:p></w:body></w:document>"#);
        let b64 = crate::cmd::base64_encode(&super::word_package(&doc, &styles));
        let basic = designcraft_doc::story::BASIC_PARAGRAPH;
        let placed = |s: &Session, story: &serde_json::Value| {
            let d = &s.doc().unwrap().doc;
            let st = d.story(designcraft_doc::StoryId(story["story"].as_u64().unwrap())).unwrap();
            let (_, para_chars) = d.styles.resolve_para(&st.paras[0]);
            let c = d.styles.resolve_char(&para_chars, st.format_after(0));
            (st.paras[0].style.clone(), c.size, c.font_family)
        };
        let georgia = |style: &str| (style.to_string(), 13.0, "Georgia".to_string());
        // Default options: the document gains Normal and the text looks as it did in Word.
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let info = s.execute("place.styles", &json!({"base64": b64, "name": "a.docx"})).unwrap();
        assert_eq!(info["paragraph"], json!(["Normal"]));
        assert_eq!(info["conflicts"], json!([]));
        let r = s.execute("file.place", &json!({"base64": b64, "name": "a.docx"})).unwrap();
        assert_eq!(placed(&s, &r), georgia("Normal"));
        assert!(s.doc().unwrap().doc.styles.para(basic).unwrap().chars.is_empty(), "[Basic Paragraph] untouched");
        // Normal mapped to [Basic Paragraph]: no new style, and the document's definition is used
        // (mapped styles aren't imported, whatever the conflict option).
        s.execute("file.new", &json!({})).unwrap();
        let r =
            s.execute("file.place", &json!({"base64": b64, "name": "a.docx", "styleMap": {"Normal": basic}, "styleConflicts": "redefine"})).unwrap();
        assert!(s.doc().unwrap().doc.styles.para("Normal").is_none());
        assert!(s.doc().unwrap().doc.styles.para(basic).unwrap().chars.is_empty());
        let (style, size, _) = placed(&s, &r);
        assert_eq!((style.as_str(), size), (basic, 12.0));
        // A document with its own Normal: the usual conflict rules.
        s.execute("style.paragraph.create", &json!({"name": "Normal", "chars": {"size": 9}})).unwrap();
        let r = s.execute("file.place", &json!({"base64": b64, "name": "a.docx", "rect": [72, 400, 300, 500]})).unwrap();
        assert_eq!(placed(&s, &r).1, 9.0, "use existing");
        let r =
            s.execute("file.place", &json!({"base64": b64, "name": "a.docx", "styleConflicts": "autoRename", "rect": [72, 520, 300, 600]})).unwrap();
        assert_eq!(placed(&s, &r), georgia("Normal_wrd_1"));
    }

    fn ods_package(files: &[(&str, &str)]) -> Vec<u8> {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            z.start_file("mimetype", stored).unwrap();
            z.write_all(b"application/vnd.oasis.opendocument.spreadsheet").unwrap();
            let o = zip::write::SimpleFileOptions::default();
            for (name, body) in files {
                z.start_file(*name, o).unwrap();
                z.write_all(body.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn place_ods_creates_table_with_repeats_and_merges_and_rejects_bad_files() {
        const NS: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0""#;
        let content = format!(
            r#"<office:document-content {NS}><office:body><office:spreadsheet>
              <table:table table:name="Sheet1">
                <table:table-row>
                  <table:table-cell table:number-columns-spanned="2" office:value-type="string"><text:p>Q1</text:p></table:table-cell>
                  <table:covered-table-cell/>
                </table:table-row>
                <table:table-row>
                  <table:table-cell table:number-columns-repeated="2" office:value-type="float" office:value="42"/>
                </table:table-row>
              </table:table>
            </office:spreadsheet></office:body></office:document-content>"#
        );
        let bytes = ods_package(&[("content.xml", &content)]);
        let b64 = crate::cmd::base64_encode(&bytes);
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("file.place", &json!({"base64": b64, "name": "budget.ods"})).unwrap();
        let d = &s.doc().unwrap().doc;
        let st = d.story(designcraft_doc::StoryId(r["story"].as_u64().unwrap())).unwrap();
        let t = st.tables.values().next().expect("placed table");
        t.check().unwrap();
        assert_eq!((t.nrows(), t.ncols()), (2, 2));
        assert_eq!(t.cell(0, 0).unwrap().text.text, "Q1");
        assert_eq!(t.cell(0, 0).unwrap().col_span, 2);
        assert_eq!(t.cell(1, 0).unwrap().text.text, "42");
        assert_eq!(t.cell(1, 1).unwrap().text.text, "42");

        // Malformed `.ods` returns an unreadable-file error rather than falling back to plain text.
        let bad = crate::cmd::base64_encode(b"not a zip");
        let bad_err = s.execute("file.place", &json!({"base64": bad, "name": "broken.ods"})).unwrap_err().to_string();
        assert!(bad_err.contains("can't read the file"), "{bad_err}");
        assert!(!bad_err.contains("too large"), "{bad_err}");

        // A valid sheet over the reader's cell cap returns a distinct size-limit error, not corrupt.
        let oversized_content = format!(
            r#"<office:document-content {NS}><office:body><office:spreadsheet>
              <table:table table:name="Large">
                <table:table-row table:number-rows-repeated="401">
                  <table:table-cell table:number-columns-repeated="1000" office:value-type="float" office:value="1"/>
                </table:table-row>
              </table:table>
            </office:spreadsheet></office:body></office:document-content>"#
        );
        let oversized = crate::cmd::base64_encode(&ods_package(&[("content.xml", &oversized_content)]));
        let limit_err = s.execute("file.place", &json!({"base64": oversized, "name": "large.ods"})).unwrap_err().to_string();
        assert!(limit_err.contains("too large"), "{limit_err}");
        assert!(limit_err.contains("smaller sheet"), "{limit_err}");
        assert!(!limit_err.contains("can't read the file"), "{limit_err}");

        // Password-protected `.ods` returns a clear error.
        let manifest = r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3">
          <manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/>
          <manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml">
            <manifest:encryption-data manifest:checksum-type="SHA1/1K" manifest:checksum="AAAA">
              <manifest:algorithm manifest:algorithm-name="http://www.w3.org/2001/04/xmlenc#aes256-cbc" manifest:initialisation-vector="AAAA"/>
              <manifest:key-derivation manifest:key-derivation-name="PBKDF2" manifest:iteration-count="100000" manifest:salt="AAAA"/>
            </manifest:encryption-data>
          </manifest:file-entry>
        </manifest:manifest>"#;
        let encrypted = crate::cmd::base64_encode(&ods_package(&[("META-INF/manifest.xml", manifest), ("content.xml", "cipher")]));
        let err = s.execute("file.place", &json!({"base64": encrypted, "name": "secret.ods"})).unwrap_err().to_string();
        assert!(err.contains("password-protected"), "{err}");
    }

    #[test]
    fn place_xls_workbook_as_table_and_reject_malformed() {
        let book = craft_xls::testing::workbook(&[("Prices", vec![vec!["Item".into(), "Price".into()], vec!["Tea".into(), "3.5".into()]])]).unwrap();
        let b64 = crate::cmd::base64_encode(&book);
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("file.place", &json!({"base64": b64, "name": "prices.xls"})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        let st = s.doc().unwrap().doc.story(sid).unwrap();
        let table = st.tables.values().next().expect("placed table");
        assert_eq!((table.nrows(), table.ncols()), (2, 2));
        assert_eq!(table.cell(0, 0).unwrap().text.text, "Item");
        assert_eq!(table.cell(1, 1).unwrap().text.text, "3.5");

        let stories_before = s.doc().unwrap().doc.stories.len();
        let err =
            s.execute("file.place", &json!({"base64": crate::cmd::base64_encode(b"not an xls"), "name": "broken.xls"})).unwrap_err().to_string();
        assert!(err.contains("can't read"), "unexpected error: {err}");
        assert_eq!(s.doc().unwrap().doc.stories.len(), stories_before, "failed place leaves document unchanged");
    }
}
