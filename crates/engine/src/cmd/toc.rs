//! Layout → Table of Contents: list the paragraphs of chosen styles with their page names, as a
//! story with "TOC Title" / "TOC Level n" styles (right tab with dot leader) or the entry styles
//! chosen per style. Update Table of Contents regenerates the same story after edits.

use designcraft_compose::{CaretScan, ComposeOptions, caret_ascending, compose_story};
use designcraft_doc::generated::ListLabels;
use designcraft_doc::{
    Align, Document, ListType, NO_CHAR_STYLE, ParaAttrs, ParaFormat, ParagraphStyle, SpreadRef, StoryId, TabAlign, TabStop, Toc, TocEntry,
    TocPageNumber, TocScope, TocStyle,
};
use designcraft_geom::Rect;
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, str_param};
use crate::{Result, Session};

/// Register TOC generation and refresh commands.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "toc.generate",
            "Table of Contents…",
            ["Layout"],
            None,
            "{style?: saved TOC style to start from (the other params override its settings; `entries`/`styles` may then be left out), entries: [{style, level?: 1 (1-9), entryStyle?: paragraph style of its entries (default \"TOC Level n\"), pageNumber?: \"after\"|\"before\"|\"none\", separator?: text between entry and number (default a tab), pageNumberStyle?: character style of the page number, separatorStyle?: character style of the separator, sort?: bool (Sort Entries in Alphabetical Order: among their siblings, each with the entries under it)}] | styles: [names] (levels 1, 2, …), title?: \"Contents\", titleStyle?: paragraph style of the title (default \"TOC Title\"), pageNumbers?: true, scope?: \"currentDocument\"|\"entireBook\" (Book order; bounded stabilization for Generate/Update; one Entire Book table per book), createBookmarks?: bool (generate PDF bookmarks, Current Document only: Entire Book destinations span documents; keeps the setting of the style, else of the table it regenerates, when omitted, which is off for a new table), allowOutside?: bool (Entire Book: may rewrite chapters outside the book's folder, see book.outsideFolder), replace?: true (regenerate in place the table of contents of the same scope made from the same TOC style, or without `style` from no style: the one the selection is in, else the first; false, or no such table, makes a new frame), page?: 1-based page for a new frame (its margins; a new Entire Book table with no `rect` takes that page's empty primary text frame instead), rect?: [x0,y0,x1,y1] (spread coords)} → {story, entries}; an Entire Book table also returns tocs: [{story, entries}], passes, fresh, pendingSave (the TOC document must be saved) and history, and is refused, as book.refreshToc is, when the book file is missing, was changed by another session or can't be compared; warnings: [text] when headings and numbered table lines keep changing each other's numbers",
            has_doc,
            generate
        ),
        cmd!(
            "toc.update",
            "Update Table of Contents",
            ["Layout"],
            None,
            "{allowOutside?: bool (Entire Book: may rewrite chapters outside the book's folder, see book.outsideFolder)} — regenerate the table of contents the selection is in, else every table of contents (an Entire Book one through bounded Book stabilization, which also returns passes, fresh, pendingSave and history, and is refused, as book.refreshToc is, when the book file is missing, was changed by another session or can't be compared) → {story, entries (of the first), tocs: [{story, entries}], warnings?: [text], as toc.generate}",
            has_toc,
            update
        ),
        cmd!(query "toc.entries", "Table of Contents Entries", [], None, "{entries | styles, scope?: \"currentDocument\"|\"entireBook\"} → [{level, text, page, document?}] without changing the document", has_doc, |s, p| {
            let entries = entries_param(p, "toc.entries")?;
            let d = &s.doc()?.doc;
            let scope = scope_param(p)?.unwrap_or_default();
            let found = book_found(s, scope, &entries)?.unwrap_or_else(|| sort_entries(collect(d, &entries, &toc_stories(d)), &entries));
            Ok(json!(found.into_iter().map(|e| {
                let mut value = json!({"level": e.level, "text": e.text, "page": e.page});
                if let Some(document) = e.document { value["document"] = json!(document); }
                value
            }).collect::<Vec<_>>()))
        }),
        cmd!(query "toc.sourceStyles", "Table of Contents Source Styles", [], None,
        "{scope?: \"currentDocument\"|\"entireBook\"} → {styles, bookAvailable, bookError?} the paragraph styles a table of contents can list: those of this document, with bookAvailable and bookError saying whether it is a chapter of the open book; with scope entireBook, those of every chapter in the book instead, or an error (no result) when the document is not a chapter of the open book or a chapter can't be read", has_doc, |s, p| {
            let context = super::book::active_member(s);
            let mut styles = std::collections::BTreeSet::new();
            let mut add = |d: &Document| {
                styles.extend(d.styles.paragraph.iter().filter(|p| p.name != designcraft_doc::NO_PARA_STYLE).map(|p| p.name.clone()));
            };
            if scope_param(p)? == Some(TocScope::EntireBook) {
                super::book::visit_toc(s, |_, d| { add(d); Ok(()) })?;
            } else {
                add(&s.doc()?.doc);
            }
            Ok(json!({"styles": styles, "bookAvailable": context.is_ok(), "bookError": context.err().map(|e| e.to_string())}))
        }),
        cmd!(
            "toc.style.save",
            "Save TOC Style",
            [],
            None,
            "{name: 1-256 characters (replaces a saved style of that name), entries | styles, title?: \"Contents\", titleStyle?, pageNumbers?: true, scope?: \"currentDocument\"|\"entireBook\", createBookmarks?: false (Current Document only)} — the settings `toc.generate` takes, saved as a TOC style → {name, styles: count}",
            has_doc,
            save_style
        ),
        cmd!(
            "toc.style.delete",
            "Delete TOC Style",
            [],
            None,
            "{name} — delete a saved TOC style; tables of contents made from it keep their settings and no longer name a style → {name, styles: count}",
            has_doc,
            |s, p| {
                let name = name_param(p, "toc.style.delete")?;
                s.edit(|d, _| {
                    let i =
                        d.toc_styles.iter().position(|t| t.name == name).ok_or_else(|| bad("toc.style.delete", format!("no TOC style `{name}`")))?;
                    d.toc_styles.remove(i);
                    for t in d.tocs.iter_mut().filter(|t| t.style.as_deref() == Some(name.as_str())) {
                        t.style = None;
                    }
                    Ok(json!({"name": name, "styles": d.toc_styles.len()}))
                })
            }
        ),
        cmd!(query "toc.styles", "TOC Styles", [], None, "{} → [{name, title, titleStyle?, entries, pageNumbers, createBookmarks?, scope?, idmlIncludeBookDocuments?}] the saved TOC styles", has_doc, |s, _| {
            Ok(json!(s.doc()?.doc.toc_styles))
        }),
    ]
}

/// The `scope` parameter; `None` when it is left out.
fn scope_param(p: &Value) -> Result<Option<TocScope>> {
    match p.get("scope") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|e| bad("toc", format!("invalid scope: {e}"))),
    }
}

/// The Entire Book tables of contents of `d` that still have their story. Deleting a table's frame leaves its
/// definition in the file, and that must not hold the Book's one table-of-contents slot.
fn live_book_tocs(d: &Document) -> impl Iterator<Item = &Toc> {
    d.tocs.iter().filter(|t| t.scope == TocScope::EntireBook && d.story(t.story).is_some())
}

/// The Entire Book table of contents of `d`: the first, as a book has at most one.
pub(crate) fn book_toc(d: &Document) -> Option<&Toc> {
    live_book_tocs(d).next()
}

/// A book has one Entire Book table of contents, so a document has at most one.
pub(crate) fn one_book_toc(d: &Document, cmd: &str) -> Result<()> {
    if live_book_tocs(d).count() > 1 {
        return Err(bad(
            cmd,
            "multiple Entire Book tables of contents in one book are not supported; change the scope of the others to Current Document",
        ));
    }
    Ok(())
}

/// Book traversal reuses the document collector without sorting across chapter boundaries.
fn book_found(s: &Session, scope: TocScope, entries: &[TocEntry]) -> Result<Option<Vec<Found>>> {
    if scope == TocScope::CurrentDocument {
        return Ok(None);
    }
    if s.book.as_ref().is_some_and(|b| b.numbering_needs_update) {
        if let Some(why) = super::book::pending_toc_save(s) {
            return Err(bad("toc", why));
        }
        return Err(bad("toc", "Book order changed; save and close chapters, run Update Numbering, then reopen the TOC document and update the TOC"));
    }
    let mut collector = BookCollector::new(entries)?;
    super::book::visit_toc(s, |path, d| collector.visit(path, d))?;
    Ok(Some(collector.finish()?))
}

/// One collector for live traversal and isolated, already-numbered Book snapshots.
pub(super) struct BookCollector<'a> {
    entries: &'a [TocEntry],
    found: Vec<Found>,
    styles: std::collections::HashSet<String>,
    next: u32,
}
impl<'a> BookCollector<'a> {
    pub(super) fn new(entries: &'a [TocEntry]) -> Result<Self> {
        if entries.iter().any(|e| e.sort) {
            return Err(bad("toc", "Entire Book uses Book order; alphabetical sorting is available only for Current Document"));
        }
        Ok(Self { entries, found: Vec::new(), styles: Default::default(), next: 1 })
    }
    pub(super) fn visit(&mut self, path: &str, d: &Document) -> Result<()> {
        if d.page_number(0) != self.next {
            return Err(bad(
                "toc",
                format!("Book numbering is not current at {path}; save and close chapters, run Update Numbering, then reopen the TOC document"),
            ));
        }
        self.next = self
            .next
            .checked_add(u32::try_from(d.page_count()).map_err(|_| bad("toc", "too many Book pages"))?)
            .ok_or_else(|| bad("toc", "too many Book pages"))?;
        self.styles.extend(d.styles.paragraph.iter().map(|p| p.name.clone()));
        let mut chapter = collect(d, self.entries, &toc_stories(d));
        for f in &mut chapter {
            f.document = Some(path.to_string());
        }
        self.found.extend(chapter);
        Ok(())
    }
    pub(super) fn finish(self) -> Result<Vec<Found>> {
        for entry in self.entries {
            if !self.styles.contains(&entry.style) {
                return Err(bad("toc", format!("no paragraph style `{}` in the Book", entry.style)));
            }
        }
        Ok(self.found)
    }
}

/// Defensive backstop for TOC commands that did not take the bounded Book stabilization path.
/// Successful native Entire Book commands skip this check in `Session::execute_unguarded`.
/// A bypass must not adopt pagination/heading changes or overset after ordinary reflow. The
/// caller restores the prior document on rejection; this check never writes chapter files.
/// `listed` is whether an open Book lists the document: when it doesn't, updating every table
/// leaves the Entire Book table out, so the refusal names that instead of advising it.
pub(crate) fn validate_book_layout(cmd: &str, before: &Document, after: &Document, listed: bool) -> Result<()> {
    let Some(toc) = book_toc(after) else { return Ok(()) };
    let advice = if listed {
        "update every table of contents (nothing selected) or use Refresh Table of Contents"
    } else {
        "no open Book lists this document, so its Entire Book table of contents was left out of the update; open the Book that lists it, then update every table of contents (nothing selected) or use Refresh Table of Contents"
    };
    if before.page_count() != after.page_count() {
        return Err(bad(cmd, format!("this would change the Book's page count outside the bounded Book stabilization path; {advice}")));
    }
    let old = collect(before, &toc.entries, &toc_stories(before));
    let new = collect(after, &toc.entries, &toc_stories(after));
    if old != new {
        return Err(bad(cmd, format!("this would change the Book's headings outside the bounded Book stabilization path; {advice}")));
    }
    // An Entire Book table that was overset already is the Book refresh's to fix; only new overset is refused.
    let overset = |d: &Document| compose_story(d, toc.story, &Default::default()).overset_at.is_some();
    let was_overset = book_toc(before).is_some_and(|t| t.story == toc.story) && overset(before);
    if !was_overset && overset(after) {
        return Err(bad(
            cmd,
            format!("this would leave the Entire Book table of contents overset outside the bounded Book stabilization path; {advice}"),
        ));
    }
    Ok(())
}

fn has_toc(s: &Session) -> std::result::Result<(), String> {
    match s.doc() {
        Ok(st) if st.doc.tocs.iter().any(|t| st.doc.story(t.story).is_some()) => Ok(()),
        _ => Err("the document has no table of contents".into()),
    }
}

/// The stories of every table of contents, which never list their own lines.
fn toc_stories(d: &Document) -> Vec<StoryId> {
    d.tocs.iter().map(|t| t.story).collect()
}

/// The TOC style `name`: trimmed, 1–256 characters.
fn name_param(p: &Value, cmd: &str) -> Result<String> {
    valid_name(p.get("name"), cmd)
}

fn valid_name(v: Option<&Value>, cmd: &str) -> Result<String> {
    let name = v.and_then(Value::as_str).map(str::trim).unwrap_or_default();
    if name.is_empty() {
        return Err(bad(cmd, "a TOC style name is a non-empty string"));
    }
    if name.chars().count() > MAX_NAME {
        return Err(bad(cmd, format!("TOC style names are at most {MAX_NAME} characters")));
    }
    if designcraft_doc::reserved_toc_style_name(name) {
        return Err(bad(cmd, format!("`{name}` is the default TOC style's name")));
    }
    Ok(name.to_string())
}

const MAX_ENTRIES: usize = designcraft_doc::MAX_TOC_ENTRIES;
const MAX_NAME: usize = 256;
const MAX_TITLE: usize = 1024;
const MAX_SEPARATOR: usize = 64;
const MAX_STYLES: usize = designcraft_doc::MAX_TOC_STYLES;

fn entries_param(p: &Value, cmd: &str) -> Result<Vec<TocEntry>> {
    let mut entries: Vec<TocEntry> = if let Some(v) = p.get("entries") {
        if v.as_array().is_some_and(|a| a.len() > MAX_ENTRIES) {
            return Err(bad(cmd, format!("at most {MAX_ENTRIES} entries")));
        }
        serde_json::from_value(v.clone()).map_err(|e| bad(cmd, e.to_string()))?
    } else if let Some(a) = p.get("styles").and_then(Value::as_array) {
        if a.len() > MAX_ENTRIES {
            return Err(bad(cmd, format!("at most {MAX_ENTRIES} styles")));
        }
        a.iter().enumerate().filter_map(|(i, v)| v.as_str().map(|s| TocEntry::new(s, (i + 1).min(9) as u8))).collect()
    } else {
        return Err(bad(cmd, "give `entries` or `styles`"));
    };
    for e in &mut entries {
        if !(1..=9).contains(&e.level) {
            return Err(bad(cmd, format!("level {} of `{}` is not 1–9", e.level, e.style)));
        }
        let names = [&e.entry_style, &e.page_number_style, &e.separator_style];
        if e.style.chars().count() > MAX_NAME || names.iter().any(|n| n.as_ref().is_some_and(|n| n.chars().count() > MAX_NAME)) {
            return Err(bad(cmd, format!("style names are at most {MAX_NAME} characters")));
        }
        if let Some(sep) = &mut e.separator {
            if sep.chars().count() > MAX_SEPARATOR {
                return Err(bad(cmd, format!("the separator is at most {MAX_SEPARATOR} characters")));
            }
            *sep = one_line(sep);
        }
        // The defaults are stored as `None`, so a definition reads the same however it was made.
        if e.entry_style.as_deref() == Some("") {
            e.entry_style = None;
        }
        if e.separator.as_deref() == Some("\t") {
            e.separator = None;
        }
        for n in [&mut e.page_number_style, &mut e.separator_style] {
            if n.as_deref().is_some_and(|n| n.is_empty() || n == NO_CHAR_STYLE) {
                *n = None;
            }
        }
    }
    Ok(entries)
}

/// Paragraph breaks in a title or separator would shift the paragraph styles after them.
fn one_line(s: &str) -> String {
    s.chars().map(|c| if matches!(c, '\n' | '\r' | '\u{2029}') { ' ' } else { c }).collect()
}

fn para_style_exists(d: &Document, name: &str, cmd: &str) -> Result<()> {
    match d.styles.para(name) {
        Some(_) => Ok(()),
        None => Err(bad(cmd, format!("no paragraph style `{name}`"))),
    }
}

fn char_style_exists(d: &Document, name: &str, cmd: &str) -> Result<()> {
    match d.styles.char_style(name) {
        Some(_) => Ok(()),
        None => Err(bad(cmd, format!("no character style `{name}`"))),
    }
}

/// Sort Entries in Alphabetical Order: the entries of sorted styles change places with each
/// other among their siblings (entries under the same entry of a higher level), each taking the
/// lower-level entries under it along. Other entries keep their places.
fn sort_entries(found: Vec<Found>, entries: &[TocEntry]) -> Vec<Found> {
    if !entries.iter().any(|e| e.sort) {
        return found;
    }
    // Siblings: each entry with the deeper entries that follow it.
    let mut blocks: Vec<Vec<Found>> = Vec::new();
    for f in found {
        match blocks.last_mut() {
            Some(b) if b.first().is_some_and(|head| f.level > head.level) => b.push(f),
            _ => blocks.push(vec![f]),
        }
    }
    // Children first; a child is always deeper than its head, so this stops after nine levels.
    let mut blocks: Vec<Vec<Found>> = blocks
        .into_iter()
        .map(|mut b| {
            let children = b.split_off(1.min(b.len()));
            b.extend(sort_entries(children, entries));
            b
        })
        .collect();
    let sorted = |b: &Vec<Found>| b.first().and_then(|h| entries.get(h.entry)).is_some_and(|e| e.sort);
    let slots: Vec<usize> = (0..blocks.len()).filter(|&i| sorted(&blocks[i])).collect();
    let mut moved: Vec<Vec<Found>> = slots.iter().map(|&i| std::mem::take(&mut blocks[i])).collect();
    let key = |b: &Vec<Found>| b.first().map(|h| (h.heading.to_lowercase(), h.heading.clone())).unwrap_or_default();
    moved.sort_by_cached_key(key);
    for (i, b) in slots.into_iter().zip(moved) {
        blocks[i] = b;
    }
    blocks.into_iter().flatten().collect()
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Found {
    document: Option<String>,
    source: (StoryId, usize),
    pub level: u8,
    /// The heading as the document shows it, its number included.
    pub text: String,
    /// The heading without its number, which entries are sorted by.
    #[serde(skip)]
    heading: String,
    pub page: String,
    entry: usize,
    key: (usize, i64, i64),
}

/// `s` on one line, its tabs as spaces, without other story markers.
fn entry_text(s: &str) -> String {
    let spaced = |c| if matches!(c, '\t' | '\u{2028}' | designcraft_doc::RIGHT_INDENT_TAB) { ' ' } else { c };
    let shown = s.chars().map(spaced).filter(|c| !designcraft_doc::is_story_marker(*c));
    shown.collect::<String>().trim().to_string()
}

fn is_numbered(d: &Document, paragraph: &ParaFormat) -> bool {
    d.styles.resolve_para(paragraph).0.list_type == ListType::Numbers
}

/// Paragraphs in `entries` styles across the document, in page order.
pub fn collect(d: &Document, entries: &[TocEntry], skip: &[StoryId]) -> Vec<Found> {
    let mut out = Vec::new();
    let starts = std::cell::OnceCell::new();
    for (sid, st) in &d.stories {
        if skip.contains(sid) || !st.paras.iter().any(|f| entries.iter().any(|e| e.style == f.style)) {
            continue;
        }
        let cs = compose_story(d, *sid, &ComposeOptions::default());
        // Paragraphs come in story order, so each caret search resumes where the last one ended.
        let mut scan = CaretScan::default();
        let ranges = st.para_ranges();
        let mut labels = ListLabels::new(d, st, &ranges);
        for (pi, r) in ranges.iter().enumerate() {
            let entry = entries.iter().enumerate().find(|(_, e)| e.style == st.paras[pi].style);
            let number = labels.next(pi, r, entry.is_some_and(|_| is_numbered(d, &st.paras[pi])), &|| starts.get_or_init(|| d.number_starts()));
            let Some((ei, e)) = entry else { continue };
            let heading = entry_text(&st.text[r.clone()]);
            if heading.is_empty() {
                continue;
            }
            // Overset paragraphs have no page and are left out (as InDesign does).
            let Some((fi, x, baseline, ..)) = caret_ascending(&cs, r.start, &mut scan) else { continue };
            let Some(ft) = cs.frames.get(fi) else { continue };
            if r.start >= ft.range.end && r.start != ft.range.start {
                continue;
            }
            let Some(loc) = d.find(ft.frame) else { continue };
            let SpreadRef::Doc(si) = loc.spread else { continue };
            let Some(item) = d.item_at(&loc) else { continue };
            // A group's transform moves its members, so measure under the parent groups.
            let b = item.bounds_under(d.parent_xf(&loc)).unwrap_or_default();
            let in_spread = d.spreads[si].page_at_x(b.center().x).unwrap_or(0);
            let abs = d.first_page_of_spread(si) + in_spread;
            out.push(Found {
                document: None,
                source: (*sid, pi),
                level: e.level,
                text: entry_text(&(number.unwrap_or_default() + &heading)),
                heading,
                entry: ei,
                page: d.page_name(abs),
                key: (abs, ((b.y0 + baseline) * 10.0) as i64, ((b.x0 + x) * 10.0) as i64),
            });
        }
    }
    out.sort_by_key(|f| f.key);
    out
}

fn ensure_styles(d: &mut Document, levels: u8, width: f64) {
    let mut want = vec![("TOC Title".to_string(), ParaAttrs { space_after: Some(12.0), ..Default::default() }, Some(16.0))];
    for l in 1..=levels.max(1) {
        let indent = (l as f64 - 1.0) * 12.0;
        want.push((
            format!("TOC Level {l}"),
            ParaAttrs {
                left_indent: Some(indent),
                space_before: Some(if l == 1 { 4.0 } else { 0.0 }),
                align: Some(Align::Left),
                tabs: Some(vec![TabStop { position: width.max(36.0), align: TabAlign::Right, leader: ". ".into(), align_on: String::new() }]),
                ..Default::default()
            },
            None,
        ));
    }
    let missing: Vec<_> = want.into_iter().filter(|(n, ..)| d.styles.para(n).is_none()).collect();
    if missing.is_empty() {
        return;
    }
    let st = d.styles_mut();
    for (name, para, size) in missing {
        let chars = designcraft_doc::CharAttrs { size, ..Default::default() };
        st.paragraph.push(ParagraphStyle {
            name,
            based_on: Some(designcraft_doc::story::BASIC_PARAGRAPH.into()),
            next_style: None,
            para,
            chars,
            shortcut: String::new(),
        });
    }
}

/// Rewrite the TOC story; returns the number of entries. `found` is the Book's headings of an
/// Entire Book table, in Book order; `None` collects those of `d`.
pub(super) fn fill(d: &mut Document, toc: &Toc, width: Option<f64>, found: Option<Vec<Found>>) -> Result<Written> {
    prepare(d, toc, width)?;
    match found {
        Some(found) => Ok(Written { entries: vec![write_table(d, toc, found)?], settled: true }),
        None => write_together(d, &[toc]),
    }
}

/// What `write_together` did.
pub(super) struct Written {
    /// The number of entries of each table.
    entries: Vec<usize>,
    /// Whether the headings stayed as listed after the last write.
    settled: bool,
}

impl Written {
    /// The number of entries of all the tables.
    pub(super) fn total(&self) -> usize {
        self.entries.iter().sum()
    }
}

/// Say in `result` when the headings didn't stay as listed.
fn report_unsettled(result: &mut Value, settled: bool) {
    if !settled {
        result["warnings"] =
            json!(["The table of contents may not match its headings: their numbers and its numbered lines keep changing each other"]);
    }
}

/// Make the styles `toc` needs, and check those it names.
fn prepare(d: &mut Document, toc: &Toc, width: Option<f64>) -> Result<()> {
    if toc.scope == TocScope::EntireBook && toc.create_bookmarks {
        return Err(bad("toc.update", NO_BOOK_BOOKMARKS));
    }
    let levels = toc.entries.iter().map(|e| e.level).max().unwrap_or(1);
    let width = width.unwrap_or_else(|| {
        d.story(toc.story).and_then(|st| st.frames.first()).and_then(|f| d.item(*f)).map(|i| i.text_area().width()).unwrap_or(300.0)
    });
    ensure_styles(d, levels, width);
    for name in toc.entries.iter().filter_map(|e| e.entry_style.as_deref()).chain(toc.title_style.as_deref()) {
        para_style_exists(d, name, "toc.generate")?;
    }
    for name in toc.entries.iter().flat_map(|e| [e.page_number_style.as_deref(), e.separator_style.as_deref()]).flatten() {
        char_style_exists(d, name, "toc.generate")?;
    }
    Ok(())
}

/// Write `tables` with the headings of `d`. Numbered lines of a table count in a list shared with the
/// headings: while one has them, before or after it is written, every table is written again until the
/// headings stay as listed.
fn write_together(d: &mut Document, tables: &[&Toc]) -> Result<Written> {
    // Headings that go in and out of overset text with their numbers would never settle.
    const MAX_ROUNDS: usize = 5;
    // A new table isn't in `tocs` yet, and its own title is no heading.
    let mut skip = toc_stories(d);
    skip.extend(tables.iter().map(|t| t.story));
    let numbers_lines = |d: &Document| {
        let stories = tables.iter().filter_map(|t| d.story(t.story));
        stories.flat_map(|st| &st.paras).any(|f| is_numbered(d, f))
    };
    let mut numbered = numbers_lines(d);
    let mut listed: Vec<Vec<Found>> = Vec::new();
    let mut settled = false;
    for _ in 0..MAX_ROUNDS {
        settled = true;
        for (i, toc) in tables.iter().enumerate() {
            let found = collect(d, &toc.entries, &skip);
            if listed.get(i) == Some(&found) {
                continue;
            }
            write_table(d, toc, found.clone())?;
            settled = false;
            match listed.get_mut(i) {
                Some(last) => *last = found,
                None => listed.push(found),
            }
        }
        numbered |= numbers_lines(d);
        settled |= !numbered;
        if settled {
            break;
        }
    }
    // The last round may have settled them.
    settled = settled || tables.iter().zip(&listed).all(|(toc, last)| collect(d, &toc.entries, &skip) == *last);
    Ok(Written { entries: listed.iter().map(Vec::len).collect(), settled })
}

/// Write the title and the entries of `found` into the story of `toc`; returns the number of entries.
fn write_table(d: &mut Document, toc: &Toc, found: Vec<Found>) -> Result<usize> {
    let found = if toc.scope == TocScope::CurrentDocument { sort_entries(found, &toc.entries) } else { found };
    let mut text = String::new();
    let mut styles = Vec::new();
    // Character styles of page numbers and separators: (byte range, style).
    let mut spans: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    if !toc.title.is_empty() {
        text.push_str(&toc.title);
        styles.push(toc.title_style.clone().unwrap_or_else(|| "TOC Title".into()));
    }
    for f in &found {
        let Some(e) = toc.entries.get(f.entry) else { continue };
        if !text.is_empty() {
            text.push('\n');
        }
        let sep = e.separator.as_deref().unwrap_or("\t");
        let mut push = |text: &mut String, s: &str, style: Option<&str>| {
            let start = text.len();
            text.push_str(s);
            if let Some(style) = style {
                spans.push((start..text.len(), style.to_string()));
            }
        };
        let style = e.entry_style.clone().unwrap_or_else(|| format!("TOC Level {}", f.level.max(1)));
        // A numbered entry style numbers the line itself.
        let numbered = d.styles.resolve_para_style(&style).0.list_type == ListType::Numbers;
        let entry = if numbered { &f.heading } else { &f.text };
        let (number, between) = (e.page_number_style.as_deref(), e.separator_style.as_deref());
        match e.page_number {
            TocPageNumber::After if toc.page_numbers => {
                text.push_str(entry);
                push(&mut text, sep, between);
                push(&mut text, &f.page, number);
            }
            TocPageNumber::Before if toc.page_numbers => {
                push(&mut text, &f.page, number);
                push(&mut text, sep, between);
                text.push_str(entry);
            }
            _ => text.push_str(entry),
        }
        styles.push(style);
    }
    {
        let st = d.story_mut(toc.story).ok_or(designcraft_doc::DocError::NoStory(toc.story))?;
        let len = st.len();
        st.replace(0..len, &text);
        // The text takes the format of the old first character: its character style would spread
        // over the whole table (a page number before the first entry, without a title).
        st.format_chars(0..st.len(), |f| f.style = NO_CHAR_STYLE.into());
        for (r, style) in spans {
            st.format_chars(r, |f| f.style.clone_from(&style));
        }
        for (pi, r) in st.para_ranges().into_iter().enumerate() {
            if let Some(name) = styles.get(pi) {
                st.format_paras(r.start..r.start, |f| *f = ParaFormat { style: name.clone(), ..Default::default() });
            }
        }
    }
    d.prune_story_text_ranges(toc.story);
    Ok(found.len())
}

/// Replace the generated PDF bookmarks with those of every table of contents that creates them,
/// in the order of `Document::tocs`, where the first generated bookmark was.
pub(super) fn refresh_bookmarks(d: &mut Document) {
    let skip = toc_stories(d);
    let made: Vec<_> = d
        .tocs
        .iter()
        .filter(|t| t.create_bookmarks && t.scope == TocScope::CurrentDocument && d.story(t.story).is_some())
        .flat_map(|t| bookmarks(&sort_entries(collect(d, &t.entries, &skip), &t.entries)))
        .collect();
    let insertion = d.bookmarks.iter().position(|b| b.generated_by_toc).unwrap_or(d.bookmarks.len());
    d.bookmarks.retain(|b| !b.generated_by_toc);
    d.bookmarks.splice(insertion..insertion, made);
}

const NO_BOOK_BOOKMARKS: &str = "PDF bookmarks are supported only for Current Document TOCs; Entire Book destinations span multiple documents";

/// The tables `toc.update` regenerates: the one the selection is in, else every one whose story
/// is still there.
fn update_targets(d: &Document, sel: &designcraft_doc::Selection) -> Vec<usize> {
    match d.toc_at(sel) {
        Some(i) => vec![i],
        None => (0..d.tocs.len()).filter(|&i| d.story(d.tocs[i].story).is_some()).collect(),
    }
}

/// Whether `toc.update` sends its targets to the Book. Updating every table (nothing selected)
/// leaves the Entire Book table out while the open Book doesn't list the document, so the
/// Current Document tables still update; updating the Book table itself always goes there.
#[cfg(not(target_arch = "wasm32"))]
fn update_in_book(s: &Session, st: &crate::DocState, which: &[usize]) -> bool {
    let has_book = which.iter().any(|&i| st.doc.tocs[i].scope == TocScope::EntireBook);
    let all = st.doc.toc_at(&st.selection).is_none();
    has_book && (!all || super::book::lists_active(s))
}

/// The scope `toc.generate` makes a table with: the `scope` parameter, else that of the saved
/// TOC style `style`, else Current Document.
fn generate_scope(s: &Session, p: &Value) -> Result<TocScope> {
    if let Some(scope) = scope_param(p)? {
        return Ok(scope);
    }
    let style = p.get("style").and_then(Value::as_str).map(str::trim);
    Ok(style.and_then(|name| s.doc().ok()?.doc.toc_styles.iter().find(|t| t.name == name).map(|t| t.scope)).unwrap_or_default())
}

/// Whether the command runs as an Entire Book TOC, which stabilizes the Book itself and so skips
/// the ordinary post-edit layout in `Session::execute`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn stabilizes(s: &Session, id: &str, p: &Value) -> bool {
    match id {
        "toc.generate" => generate_scope(s, p).is_ok_and(|scope| scope == TocScope::EntireBook),
        "toc.update" => s.active().is_some_and(|st| update_in_book(s, st, &update_targets(&st.doc, &st.selection))),
        _ => false,
    }
}

/// Books need a native file system, so no command stabilizes one here.
#[cfg(target_arch = "wasm32")]
pub(crate) fn stabilizes(_: &Session, _: &str, _: &Value) -> bool {
    false
}

fn update(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.doc()?;
    let which = update_targets(&st.doc, &st.selection);
    let all = st.doc.toc_at(&st.selection).is_none();
    let tocs: Vec<Toc> = which.iter().map(|&i| st.doc.tocs[i].clone()).collect();
    #[cfg(not(target_arch = "wasm32"))]
    let in_book = update_in_book(s, st, &which);
    #[cfg(not(target_arch = "wasm32"))]
    if in_book || (all && tocs.iter().all(|t| t.scope == TocScope::EntireBook) && !tocs.is_empty()) {
        // Nothing local to update without the Book: its own message says what is missing.
        return super::book::active_toc(s, None, p, all);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (all, p);
    // Entire Book tables left out of an update of every table because the open Book doesn't list this document.
    let (book, tocs): (Vec<Toc>, Vec<Toc>) =
        tocs.into_iter().partition(|t| all && t.scope == TocScope::EntireBook && cfg!(not(target_arch = "wasm32")));
    let skipped: Vec<Value> =
        book.iter().map(|t| json!({"story": t.story.0, "reason": "Entire Book needs an open Book that lists this document"})).collect();
    let found = tocs.iter().map(|t| book_found(s, t.scope, &t.entries)).collect::<Result<Vec<_>>>()?;
    s.edit(|d, _| {
        let mut entries = std::collections::BTreeMap::new();
        let mut local = Vec::new();
        for (toc, found) in tocs.iter().zip(found) {
            if found.is_some() {
                entries.insert(toc.story, fill(d, toc, None, found)?.total());
            } else {
                prepare(d, toc, None)?;
                local.push(toc);
            }
        }
        let written = write_together(d, &local)?;
        entries.extend(local.iter().map(|t| t.story).zip(written.entries));
        let done: Vec<_> = tocs.iter().map(|t| json!({"story": t.story.0, "entries": entries.get(&t.story)})).collect();
        let first = done.first().cloned().ok_or_else(|| bad("toc.update", "no table of contents"))?;
        refresh_bookmarks(d);
        let mut result = json!({"story": first["story"], "entries": first["entries"], "tocs": done});
        if !skipped.is_empty() {
            result["skipped"] = Value::Array(skipped);
        }
        report_unsettled(&mut result, written.settled);
        Ok(result)
    })
}

/// Levels are validated to 1–9. Recursion follows strictly increasing levels, including when
/// a document skips a level; each destination is the physical page, not its section label.
fn bookmarks(found: &[Found]) -> Vec<designcraft_doc::Bookmark> {
    /// Collect descendants until the next sibling or ancestor entry.
    fn children(iter: &mut std::iter::Peekable<std::slice::Iter<'_, Found>>, parent: u8) -> Vec<designcraft_doc::Bookmark> {
        let mut out = Vec::new();
        while iter.peek().is_some_and(|f| f.level > parent) {
            let Some(f) = iter.next() else { break };
            out.push(designcraft_doc::Bookmark { name: f.text.clone(), page: f.key.0, children: children(iter, f.level), generated_by_toc: true });
        }
        out
    }
    children(&mut found.iter().peekable(), 0)
}

/// The TOC settings in `p` over those of `base` (a saved TOC style), validated. The name is
/// left empty.
fn settings_param(p: &Value, base: Option<&TocStyle>, cmd: &str) -> Result<TocStyle> {
    let entries = match base {
        Some(b) if p.get("entries").is_none() && p.get("styles").is_none() => b.entries.clone(),
        _ => entries_param(p, cmd)?,
    };
    if entries.is_empty() {
        return Err(bad(cmd, "no entries"));
    }
    let title = str_param(p, "title").or(base.map(|b| b.title.as_str())).unwrap_or("Contents");
    if title.chars().count() > MAX_TITLE {
        return Err(bad(cmd, format!("the title is at most {MAX_TITLE} characters")));
    }
    let title_style = match p.get("titleStyle") {
        Some(_) => str_param(p, "titleStyle").filter(|n| !n.is_empty()).map(str::to_string),
        None => base.and_then(|b| b.title_style.clone()),
    };
    if title_style.as_ref().is_some_and(|n| n.chars().count() > MAX_NAME) {
        return Err(bad(cmd, format!("style names are at most {MAX_NAME} characters")));
    }
    let page_numbers = p.get("pageNumbers").and_then(Value::as_bool).or(base.map(|b| b.page_numbers)).unwrap_or(true);
    let create_bookmarks = match p.get("createBookmarks") {
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "createBookmarks must be a boolean"))?,
        None => base.is_some_and(|b| b.create_bookmarks),
    };
    let scope = scope_param(p)?.or(base.map(|b| b.scope)).unwrap_or_default();
    if scope == TocScope::EntireBook && create_bookmarks {
        return Err(bad(cmd, NO_BOOK_BOOKMARKS));
    }
    if scope == TocScope::EntireBook && entries.iter().any(|e| e.sort) {
        return Err(bad(cmd, "Entire Book uses Book order; alphabetical sorting is available only for Current Document"));
    }
    let idml_include_book_documents = base.and_then(|b| b.idml_include_book_documents);
    Ok(TocStyle {
        name: String::new(),
        title: one_line(title),
        title_style,
        entries,
        page_numbers,
        create_bookmarks,
        scope,
        idml_include_book_documents,
    })
}

/// Every paragraph and character style the settings name exists.
fn styles_exist(d: &Document, t: &TocStyle, cmd: &str) -> Result<()> {
    // An Entire Book table lists styles of other documents of the book too.
    let entries = t.entries.iter().map(|e| e.style.as_str()).filter(|_| t.scope == TocScope::CurrentDocument);
    for name in entries.chain(t.entries.iter().filter_map(|e| e.entry_style.as_deref())).chain(t.title_style.as_deref()) {
        para_style_exists(d, name, cmd)?;
    }
    for name in t.entries.iter().flat_map(|e| [e.page_number_style.as_deref(), e.separator_style.as_deref()]).flatten() {
        char_style_exists(d, name, cmd)?;
    }
    Ok(())
}

/// Validate the settings and save them as a TOC style, replacing one of the same name.
fn save_style(s: &mut Session, p: &Value) -> Result<Value> {
    let name = name_param(p, "toc.style.save")?;
    let style = TocStyle { name: name.clone(), ..settings_param(p, None, "toc.style.save")? };
    s.edit(|d, _| {
        styles_exist(d, &style, "toc.style.save")?;
        match d.toc_styles.iter().position(|t| t.name == name) {
            Some(i) => {
                // The imported Include Book Documents preference is not a setting of this command; the style keeps it.
                let preference = d.toc_styles[i].idml_include_book_documents;
                d.toc_styles[i] = TocStyle { idml_include_book_documents: style.idml_include_book_documents.or(preference), ..style };
            }
            None if d.toc_styles.len() >= MAX_STYLES => return Err(bad("toc.style.save", format!("at most {MAX_STYLES} TOC styles"))),
            None => d.toc_styles.push(style),
        }
        Ok(json!({"name": name, "styles": d.toc_styles.len()}))
    })
}

/// Validate the TOC settings and generate its frame, text, and outline in one edit.
fn generate(s: &mut Session, p: &Value) -> Result<Value> {
    #[cfg(not(target_arch = "wasm32"))]
    if generate_scope(s, p)? == TocScope::EntireBook {
        return super::book::active_toc(s, Some(p), p, false);
    }
    generate_impl(s, p, false)
}

/// Set up the Entire Book table `p` describes without filling it; Book stabilization fills it.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn configure_book(s: &mut Session, p: &Value) -> Result<Value> {
    generate_impl(s, p, true)
}

fn generate_impl(s: &mut Session, p: &Value, configure_only: bool) -> Result<Value> {
    let style = match p.get("style") {
        None | Some(Value::Null) => None,
        v => Some(valid_name(v, "toc.generate")?),
    };
    let base = match &style {
        Some(name) => {
            let found = s.doc()?.doc.toc_styles.iter().find(|t| &t.name == name).cloned();
            Some(found.ok_or_else(|| bad("toc.generate", format!("no TOC style `{name}`")))?)
        }
        None => None,
    };
    let settings = settings_param(p, base.as_ref(), "toc.generate")?;
    let scope = settings.scope;
    // Omitted, it is the style's setting, else that of the table regenerated.
    let keep_bookmarks = p.get("createBookmarks").is_none() && base.is_none();
    let replace = p.get("replace").and_then(Value::as_bool).unwrap_or(true);
    let rect = super::rect_param(p, "rect");
    if rect.is_some_and(|r| ![r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite()) || r.width() <= 0.0 || r.height() <= 0.0) {
        return Err(bad("toc.generate", "`rect` must be finite with a positive size"));
    }
    let page = p.get("page").and_then(Value::as_u64).map_or(Some(0), |n| usize::try_from(n.max(1) - 1).ok());
    let page = page.ok_or_else(|| bad("toc.generate", "no such page"))?;
    let found = if configure_only { None } else { book_found(s, scope, &settings.entries)? };
    s.edit(|d, sel| {
        if scope == TocScope::CurrentDocument {
            for e in &settings.entries {
                para_style_exists(d, &e.style, "toc.generate")?;
            }
        }
        // Tables whose story was deleted can no longer be updated.
        let live: Vec<Toc> = d.tocs.iter().filter(|t| d.story(t.story).is_some()).cloned().collect();
        d.tocs = live;
        // Replace: regenerate in place the table made from the same style, preferring the one at
        // the selection; otherwise make a frame. An Entire Book table set up in a new document
        // takes its empty primary text frame on that page.
        // Only a table of the requested scope: a Current Document table is not turned into the Book's, nor the reverse.
        let same = |t: &Toc| t.style == style && t.scope == scope;
        let target = if replace { d.toc_at(sel).filter(|&i| same(&d.tocs[i])).or_else(|| d.tocs.iter().position(same)) } else { None };
        let primary = d.settings.primary_story.filter(|sid| {
            configure_only
                && target.is_none()
                && rect.is_none()
                && !d.tocs.iter().any(|t| t.story == *sid)
                && d.story(*sid).is_some_and(|st| st.text.is_empty() && st.frames.first().is_some_and(|id| d.page_of_item(*id) == Some(page)))
        });
        let (story, width) = match (target, primary) {
            (Some(i), _) => (d.tocs[i].story, None),
            (None, Some(sid)) => (sid, None),
            (None, None) => {
                let (si, pi) = d.page_loc(page).ok_or_else(|| bad("toc.generate", format!("no page {}", page + 1)))?;
                let r: Rect = rect.unwrap_or_else(|| d.spreads[si].pages[pi].margin_rect());
                let layer = d.default_layer();
                let (fid, sid) = d.add_text_frame(SpreadRef::Doc(si), r, layer, "", ParaFormat::default())?;
                *sel = designcraft_doc::Selection::items(vec![fid]);
                let w = d.item(fid).map(|i| i.text_area().width());
                (sid, w)
            }
        };
        let create_bookmarks = match target {
            // Bookmarks are a Current Document setting; an Entire Book table never inherits them.
            Some(i) if keep_bookmarks && scope == TocScope::CurrentDocument => d.tocs[i].create_bookmarks,
            _ => settings.create_bookmarks,
        };
        let toc = Toc {
            scope,
            idml_include_book_documents: target.and_then(|i| d.tocs[i].idml_include_book_documents).or(settings.idml_include_book_documents),
            story,
            style: style.clone(),
            title: settings.title.clone(),
            entries: settings.entries.clone(),
            page_numbers: settings.page_numbers,
            title_style: settings.title_style.clone(),
            create_bookmarks,
        };
        let written = if configure_only { Written { entries: vec![0], settled: true } } else { fill(d, &toc, width, found)? };
        match target {
            Some(i) => d.tocs[i] = toc,
            None => d.tocs.push(toc),
        }
        one_book_toc(d, "toc.generate")?;
        refresh_bookmarks(d);
        let mut result = json!({"story": story.0, "entries": written.total()});
        report_unsettled(&mut result, written.settled);
        Ok(result)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toc_lists_headings_in_page_order_and_updates() {
        let mut s = Session::new();
        s.execute("file.newSample", &json!({})).unwrap();
        let pages = s.doc().unwrap().doc.page_count();
        s.execute("layout.pages.insert", &json!({"count": 1})).unwrap();
        let r = s.execute("toc.generate", &json!({"styles": ["Headline", "Cover Title"], "page": pages + 1})).unwrap();
        assert!(r["entries"].as_u64().unwrap() >= 2, "{r}");
        let d = &s.doc().unwrap().doc;
        let sid = StoryId(r["story"].as_u64().unwrap());
        let text = d.story(sid).unwrap().text.clone();
        let lines: Vec<&str> = text.split('\n').collect();
        assert_eq!(lines[0], "Contents");
        // Cover title (page 1) comes before the feature headline (page 2+).
        let cover = lines.iter().position(|l| l.starts_with("The Quiet")).unwrap();
        let head = lines.iter().position(|l| l.starts_with("Notes on the Grid")).unwrap();
        assert!(cover < head);
        assert!(lines[head].ends_with("\t2") || lines[head].contains('\t'), "{}", lines[head]);
        assert_eq!(d.story(sid).unwrap().paras[head].style, "TOC Level 1");
        assert!(d.styles.para("TOC Level 2").is_some());
        // Edit a heading, then update.
        let hid = d.stories.iter().find(|(_, st)| st.text.starts_with("Notes on the Grid")).map(|(id, _)| *id).unwrap();
        s.execute("story.replaceRange", &json!({"story": hid.0, "start": 0, "end": 5, "text": "Thoughts"})).unwrap();
        s.execute("toc.update", &json!({})).unwrap();
        let text = s.doc().unwrap().doc.story(sid).unwrap().text.clone();
        assert!(text.contains("Thoughts on the Grid"), "{text}");
        s.doc().unwrap().doc.check().unwrap();
    }

    /// The lines of the table of contents, without their page numbers.
    fn listed(s: &Session) -> Vec<String> {
        let d = &s.doc().unwrap().doc;
        d.story(d.tocs[0].story).unwrap().text.lines().map(|l| l.split('\t').next().unwrap().to_string()).collect()
    }

    #[test]
    fn toc_entries_keep_the_numbers_of_their_headings() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        for (name, para) in [
            ("Chapter", json!({"listType": "numbers", "numberExpression": "^#.^t", "listName": "Headings"})),
            ("Section", json!({"listType": "numbers", "numberExpression": "^1.^#.^y", "listName": "Headings", "listLevel": 2})),
            ("Appendix", json!({})),
            ("Note", json!({"listType": "bullets"})),
        ] {
            s.execute("style.paragraph.create", &json!({"name": name, "para": para})).unwrap();
        }
        let headings =
            [("Chapter", "Zebra"), ("Section", "Lines"), ("Section", "Dots"), ("Appendix", "Sources"), ("Note", "Tip"), ("Chapter", "Ant")];
        let text = headings.map(|(_, t)| t).join("\n");
        let story = s.execute("frame.create", &json!({"rect": [36, 36, 400, 500], "content": "text", "text": text})).unwrap()["story"].clone();
        let mut at = 0;
        for (style, text) in headings {
            s.execute("text.select", &json!({"story": story, "anchor": at, "focus": at})).unwrap();
            s.execute("style.paragraph.apply", &json!({"name": style})).unwrap();
            at += text.len() + 1;
        }
        let entries = |sort: bool| {
            json!([{"style": "Chapter", "level": 1, "sort": sort}, {"style": "Section", "level": 2},
                {"style": "Appendix", "level": 1, "sort": sort}, {"style": "Note", "level": 1, "sort": sort}])
        };
        s.execute("toc.generate", &json!({"entries": entries(false), "title": "", "page": 1, "createBookmarks": true})).unwrap();
        assert_eq!(listed(&s), ["1. Zebra", "1.1. Lines", "1.2. Dots", "Sources", "Tip", "2. Ant"]);
        let marks = &s.doc().unwrap().doc.bookmarks;
        assert_eq!((marks[0].name.as_str(), marks[0].children[1].name.as_str()), ("1. Zebra", "1.2. Dots"));

        // A heading gone: the numbers after it change.
        s.execute("text.select", &json!({"story": story, "anchor": 6, "focus": 12})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
        s.execute("toc.update", &json!({})).unwrap();
        assert_eq!(listed(&s)[..2], ["1. Zebra", "1.1. Dots"]);

        // Sorted by the words, not by the numbers.
        s.execute("toc.generate", &json!({"entries": entries(true), "title": "", "page": 1})).unwrap();
        assert_eq!(listed(&s), ["2. Ant", "Sources", "Tip", "1. Zebra", "1.1. Dots"]);

        // An entry style with numbers of its own adds them when the line is drawn.
        s.execute("toc.generate", &json!({"entries": [{"style": "Chapter", "entryStyle": "Chapter"}], "title": "", "page": 1})).unwrap();
        assert_eq!(listed(&s), ["Zebra", "Ant"]);
    }

    /// A title numbered in the headings' own list takes a number, and the entries have the numbers after it.
    #[test]
    fn a_numbered_title_moves_the_numbers_of_the_entries_on() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        s.execute("list.define", &json!({"name": "Headings", "continueAcrossStories": true})).unwrap();
        let numbered = json!({"listType": "numbers", "numberExpression": "^#.^t", "listName": "Headings"});
        s.execute("style.paragraph.create", &json!({"name": "Chapter", "para": numbered})).unwrap();
        let story =
            s.execute("frame.create", &json!({"spread": 1, "rect": [36, 36, 400, 500], "content": "text", "text": "Ant\nBee"})).unwrap()["story"]
                .clone();
        s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 7})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Chapter"})).unwrap();
        let entries = json!([{"style": "Chapter", "level": 1}]);
        s.execute("toc.generate", &json!({"entries": entries, "title": "Contents", "titleStyle": "Chapter", "page": 1, "createBookmarks": true}))
            .unwrap();
        for _ in 0..2 {
            assert_eq!(listed(&s), ["Contents", "2. Ant", "3. Bee"]);
            let marks: Vec<_> = s.doc().unwrap().doc.bookmarks.iter().map(|b| b.name.clone()).collect();
            assert_eq!(marks, ["2. Ant", "3. Bee"], "the bookmarks agree with the table");
            s.execute("toc.update", &json!({})).unwrap();
        }
    }

    /// A document whose headings, numbered in one list with the "Chapter" lines of any table, are on its last page.
    fn numbered_headings(headings: &[&str]) -> (Session, Value) {
        numbered_headings_in([36.0, 36.0, 400.0, 500.0], headings)
    }

    fn numbered_headings_in(rect: [f64; 4], headings: &[&str]) -> (Session, Value) {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
        s.execute("list.define", &json!({"name": "Headings", "continueAcrossStories": true})).unwrap();
        let numbered = json!({"listType": "numbers", "numberExpression": "^#.^t", "listName": "Headings"});
        s.execute("style.paragraph.create", &json!({"name": "Chapter", "para": numbered})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Plain"})).unwrap();
        let text = headings.join("\n");
        let made = s.execute("frame.create", &json!({"spread": 2, "rect": rect, "content": "text", "text": text})).unwrap();
        let story = made["story"].clone();
        s.execute("text.select", &json!({"story": story, "anchor": 0, "focus": text.len()})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Chapter"})).unwrap();
        (s, story)
    }

    fn lines_of(s: &Session, table: usize) -> Vec<String> {
        let d = &s.doc().unwrap().doc;
        d.story(d.tocs[table].story).unwrap().text.lines().map(|l| l.split('\t').next().unwrap().to_string()).collect()
    }

    /// Two tables, the second with lines in the headings' list: both list the numbers the headings end up with.
    #[test]
    fn a_table_with_numbered_lines_renumbers_the_entries_of_the_one_before_it() {
        let (mut s, story) = numbered_headings(&["Ant", "Bee", "Cat"]);
        for (page, entry_style) in [(1, "Plain"), (2, "Chapter")] {
            let entries = json!([{"style": "Chapter", "level": 1, "entryStyle": entry_style}]);
            s.execute("toc.generate", &json!({"entries": entries, "title": "", "page": page, "replace": false})).unwrap();
        }
        for headings in [3, 2] {
            s.execute("edit.deselectAll", &json!({})).unwrap();
            let done = s.execute("toc.update", &json!({})).unwrap();
            assert_eq!(done["tocs"].as_array().unwrap().iter().map(|t| t["entries"].as_u64()).collect::<Vec<_>>(), [Some(headings); 2]);
            // The headings come after as many numbered lines of the second table.
            let names = ["Ant", "Bee", "Cat"].iter().take(headings as usize);
            let expected: Vec<_> = names.enumerate().map(|(i, name)| format!("{}. {name}", headings as usize + i + 1)).collect();
            assert_eq!(lines_of(&s, 0), expected);
            s.execute("text.select", &json!({"story": story, "anchor": 7, "focus": 11})).unwrap();
            s.execute("text.delete", &json!({})).unwrap();
        }
    }

    /// A title that no longer has a number gives it back to the headings, and the entries follow.
    #[test]
    fn a_title_that_loses_its_number_renumbers_the_entries() {
        let (mut s, _) = numbered_headings(&["Ant", "Bee"]);
        let entries = json!([{"style": "Chapter", "level": 1}]);
        for (title_style, numbers) in [("Chapter", ["2. Ant", "3. Bee"]), ("Plain", ["1. Ant", "2. Bee"]), ("Chapter", ["2. Ant", "3. Bee"])] {
            let p = json!({"entries": entries, "title": "Contents", "titleStyle": title_style, "page": 1, "replace": true, "createBookmarks": true});
            s.execute("toc.generate", &p).unwrap();
            assert_eq!(lines_of(&s, 0)[1..], numbers, "{title_style}");
            let marks: Vec<_> = s.doc().unwrap().doc.bookmarks.iter().map(|b| b.name.clone()).collect();
            assert_eq!(marks, numbers, "{title_style}: the bookmarks agree with the table");
        }
    }

    /// Two headings with Roman numbers in a frame of `width` and two lines: the first takes both of them
    /// when its number is too wide, which leaves the second overset.
    fn headings_in_two_lines(width: f64) -> Session {
        let (mut s, _) = numbered_headings_in([36.0, 36.0, 36.0 + width, 136.0], &["Zebra", "Bee"]);
        let numbers = json!({"numberExpression": "^#. ", "numberStyle": "upperRoman"});
        s.execute("style.paragraph.edit", &json!({"name": "Chapter", "chars": {"size": 40}, "para": numbers})).unwrap();
        s
    }

    /// The number that a title gives back leaves room for the second heading, which is then listed.
    #[test]
    fn a_heading_that_fits_once_the_numbers_settle_is_listed() {
        let mut s = headings_in_two_lines(144.0);
        for (title_style, expected) in [("Chapter", vec!["II. Zebra"]), ("Plain", vec!["I. Zebra", "II. Bee"])] {
            let entries = json!([{"style": "Chapter", "level": 1}]);
            let r = s.execute("toc.generate", &json!({"entries": entries, "title": "Contents", "titleStyle": title_style, "page": 1})).unwrap();
            assert_eq!(
                (lines_of(&s, 0)[1..].to_vec(), r.get("warnings")),
                (expected.iter().map(ToString::to_string).collect(), None),
                "{title_style}"
            );
        }
    }

    /// The table's own lines are numbered: with the second heading listed it no longer fits, without it it does.
    #[test]
    fn a_table_that_never_settles_says_so() {
        let mut s = headings_in_two_lines(158.0);
        let entries = json!([{"style": "Chapter", "level": 1, "entryStyle": "Chapter"}]);
        let made = s.execute("toc.generate", &json!({"entries": entries, "title": "Contents", "titleStyle": "Plain", "page": 1})).unwrap();
        let updated = s.execute("toc.update", &json!({})).unwrap();
        for r in [made, updated] {
            assert!(r["warnings"][0].as_str().is_some_and(|w| w.contains("may not match its headings")), "{r}");
        }
    }

    fn sample_with_toc_page() -> (Session, usize) {
        let mut s = Session::new();
        s.execute("file.newSample", &json!({})).unwrap();
        let pages = s.doc().unwrap().doc.page_count();
        s.execute("layout.pages.insert", &json!({"count": 1})).unwrap();
        (s, pages + 1)
    }

    fn toc_lines(s: &Session) -> Vec<(String, String)> {
        let d = &s.doc().unwrap().doc;
        let st = d.story(d.tocs[0].story).unwrap();
        st.para_ranges().into_iter().zip(&st.paras).map(|(r, f)| (st.text[r].trim_end_matches('\n').to_string(), f.style.clone())).collect()
    }

    #[test]
    fn toc_entry_style_page_number_position_and_separator_survive_update() {
        let (mut s, page) = sample_with_toc_page();
        let basic = designcraft_doc::story::BASIC_PARAGRAPH;
        s.execute(
            "toc.generate",
            &json!({"page": page, "title": "In This Issue", "titleStyle": basic, "entries": [
                {"style": "Cover Title", "level": 1, "pageNumber": "before", "separator": " — "},
                {"style": "Headline", "level": 2, "entryStyle": basic, "pageNumber": "none"},
            ]}),
        )
        .unwrap();
        let check = |s: &Session, headline: &str| {
            let lines = toc_lines(s);
            assert_eq!(lines[0], ("In This Issue".to_string(), basic.to_string()));
            let cover = lines.iter().find(|(t, _)| t.contains("The Quiet")).unwrap();
            assert!(cover.0.starts_with("1 — The Quiet"), "{cover:?}");
            assert_eq!(cover.1, "TOC Level 1");
            let head = lines.iter().find(|(t, _)| t.contains("on the Grid")).unwrap();
            assert!(head.0.starts_with(headline) && !head.0.contains('\t'), "{head:?}");
            assert_eq!(head.1, basic);
        };
        check(&s, "Notes on the Grid");
        let d = &s.doc().unwrap().doc;
        let hid = d.stories.iter().find(|(_, st)| st.text.starts_with("Notes on the Grid")).map(|(id, _)| *id).unwrap();
        s.execute("story.replaceRange", &json!({"story": hid.0, "start": 0, "end": 5, "text": "Thoughts"})).unwrap();
        s.execute("toc.update", &json!({})).unwrap();
        check(&s, "Thoughts on the Grid");
    }

    #[test]
    fn replace_regenerates_the_toc_in_place_and_off_makes_a_new_frame() {
        let (mut s, page) = sample_with_toc_page();
        let stories = |s: &Session| s.doc().unwrap().doc.stories.len();
        let first = s.execute("toc.generate", &json!({"styles": ["Headline"], "page": page})).unwrap()["story"].clone();
        let n = stories(&s);
        let undo = s.doc().unwrap().history.undo.len();
        let r = s.execute("toc.generate", &json!({"styles": ["Headline"], "title": "Inside", "page": page, "replace": true})).unwrap();
        assert_eq!(r["story"], first);
        assert_eq!(stories(&s), n, "one table of contents");
        assert_eq!(s.doc().unwrap().history.undo.len(), undo + 1, "one undo step");
        assert_eq!(toc_lines(&s)[0].0, "Inside");
        let r = s.execute("toc.generate", &json!({"styles": ["Headline"], "page": page, "replace": false})).unwrap();
        assert_ne!(r["story"], first);
        assert_eq!(stories(&s), n + 1);
        assert_eq!(s.doc().unwrap().doc.tocs.last().unwrap().story.0, r["story"].as_u64().unwrap());
    }

    #[test]
    fn hostile_toc_params_are_errors_that_leave_the_document_alone() {
        let (mut s, page) = sample_with_toc_page();
        let long = "x".repeat(5000);
        let many: Vec<Value> = (0..65).map(|_| json!({"style": "Headline"})).collect();
        for p in [
            json!({"entries": [{"style": "Headline", "level": 0}]}),
            json!({"entries": [{"style": "Headline", "level": 10}]}),
            json!({"entries": [{"style": "Headline", "level": 300}]}),
            json!({"entries": [{"style": "Headline", "level": -1}]}),
            json!({"entries": [{"style": "Headline", "pageNumber": "sideways"}]}),
            json!({"entries": [{"style": "No Such Style"}]}),
            json!({"entries": [{"style": "Headline", "entryStyle": "No Such Style"}]}),
            json!({"entries": [{"style": "Headline", "pageNumberStyle": "No Such Style"}]}),
            json!({"entries": [{"style": "Headline", "separatorStyle": "No Such Style"}]}),
            json!({"entries": [{"style": "Headline", "pageNumberStyle": long}]}),
            json!({"entries": [{"style": "Headline", "sort": "yes"}]}),
            json!({"entries": [{"style": "Headline", "separator": long}]}),
            json!({"entries": [{"style": long}]}),
            json!({"entries": many}),
            json!({"entries": "Headline"}),
            json!({"entries": []}),
            json!({"styles": ["Headline"], "titleStyle": "No Such Style"}),
            json!({"styles": ["Headline"], "title": long}),
            json!({"styles": ["Headline"], "rect": [100, 100, 50, 50]}),
            json!({"styles": ["Headline"], "page": u64::MAX}),
            json!([1, 2]),
        ] {
            let rev = s.doc().unwrap().revision;
            assert!(s.execute("toc.generate", &merge(&p, page)).is_err(), "{p}");
            assert_eq!(s.doc().unwrap().revision, rev, "{p}");
            assert!(s.doc().unwrap().doc.tocs.is_empty());
        }
    }

    /// A one-page document whose one story has `paras` (text, paragraph style; the styles are
    /// made here), and an empty second page for the table of contents.
    pub(super) fn doc_with(paras: &[(&str, &str)]) -> (Session, usize) {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let mut names: Vec<&str> = paras.iter().map(|(_, st)| *st).collect();
        names.dedup();
        for n in names {
            if s.doc().unwrap().doc.styles.para(n).is_none() {
                s.execute("style.paragraph.create", &json!({"name": n})).unwrap();
            }
        }
        let text = paras.iter().map(|(t, _)| *t).collect::<Vec<_>>().join("\n");
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 576, 756], "content": "text", "text": text})).unwrap();
        let mut at = 0;
        for (t, st) in paras {
            s.execute("text.select", &json!({"story": r["story"], "anchor": at, "focus": at})).unwrap();
            s.execute("style.paragraph.apply", &json!({"name": st})).unwrap();
            at += t.len() + 1;
        }
        s.execute("layout.pages.insert", &json!({"count": 1})).unwrap();
        (s, 2)
    }

    #[test]
    fn toc_page_number_follows_a_heading_in_a_moved_group() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Head"})).unwrap();
        let pages = &s.doc().unwrap().doc.spreads[1].pages;
        let (left, right) = (pages[0].x, pages[1].x);
        let rect = [left + 36.0, 36.0, left + 236.0, 136.0];
        let r = s.execute("frame.create", &json!({"spread": 1, "rect": rect, "content": "text", "text": "Apples"})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Head"})).unwrap();
        let other = s.execute("frame.create", &json!({"spread": 1, "rect": [left + 36.0, 200.0, left + 86.0, 250.0]})).unwrap();
        let group = s.execute("object.group", &json!({"ids": [r["id"], other["id"]]})).unwrap()["id"].clone();
        s.execute("toc.generate", &json!({"styles": ["Head"], "page": 1})).unwrap();
        assert_eq!(toc_lines(&s)[1].0, "Apples\t2");

        s.execute("transform.move", &json!({"ids": [group], "dx": right - left, "dy": 0})).unwrap();
        s.execute("toc.update", &json!({})).unwrap();
        assert_eq!(toc_lines(&s)[1].0, "Apples\t3");
    }

    /// The table of contents' character runs as (text, character style), merged by style.
    fn toc_runs(s: &Session) -> Vec<(String, String)> {
        let d = &s.doc().unwrap().doc;
        let st = d.story(d.tocs[0].story).unwrap();
        let mut out: Vec<(String, String)> = Vec::new();
        for (r, f) in st.runs() {
            match out.last_mut() {
                Some(last) if last.1 == f.style => last.0.push_str(&st.text[r]),
                _ => out.push((st.text[r].to_string(), f.style.clone())),
            }
        }
        out
    }

    #[test]
    fn page_number_and_separator_character_styles_are_applied_and_survive_update() {
        let (mut s, page) = doc_with(&[("Apples", "Head"), ("Pears", "Head")]);
        s.execute("style.character.create", &json!({"name": "Number", "chars": {"fontStyle": "Bold"}})).unwrap();
        s.execute("style.character.create", &json!({"name": "Dots", "chars": {"fill": "[Registration]"}})).unwrap();
        let none = designcraft_doc::NO_CHAR_STYLE.to_string();
        s.execute(
            "toc.generate",
            &json!({"page": page, "title": "", "entries": [
                {"style": "Head", "pageNumberStyle": "Number", "separatorStyle": "Dots", "separator": " … "},
            ]}),
        )
        .unwrap();
        let want = |n: &str| -> Vec<(String, String)> {
            vec![
                ("Apples".into(), none.clone()),
                (" … ".into(), "Dots".into()),
                ("1".into(), "Number".into()),
                (format!("\n{n}"), none.clone()),
                (" … ".into(), "Dots".into()),
                ("1".into(), "Number".into()),
            ]
        };
        assert_eq!(toc_runs(&s), want("Pears"));
        let e = &s.doc().unwrap().doc.tocs[0].entries[0];
        assert_eq!((e.page_number_style.as_deref(), e.separator_style.as_deref()), (Some("Number"), Some("Dots")));
        s.execute("toc.update", &json!({})).unwrap();
        assert_eq!(toc_runs(&s), want("Pears"));

        // Before the entry, without a title: the first character is a styled page number, and
        // regenerating doesn't spread its style over the rest of the story.
        s.execute(
            "toc.generate",
            &json!({"page": page, "title": "", "entries": [{"style": "Head", "pageNumber": "before", "pageNumberStyle": "Number"}]}),
        )
        .unwrap();
        s.execute("toc.update", &json!({})).unwrap();
        assert_eq!(
            toc_runs(&s),
            vec![
                ("1".to_string(), "Number".to_string()),
                ("\tApples\n".into(), none.clone()),
                ("1".into(), "Number".into()),
                ("\tPears".into(), none.clone()),
            ]
        );
        // Without styles everything is [None].
        s.execute("toc.generate", &json!({"page": page, "entries": [{"style": "Head"}]})).unwrap();
        assert!(toc_runs(&s).iter().all(|(_, st)| *st == none), "{:?}", toc_runs(&s));
    }

    #[test]
    fn sorted_styles_list_their_entries_alphabetically_and_keep_their_children() {
        let (mut s, page) = doc_with(&[
            ("Zucchini", "Chapter"),
            ("Zest", "Section"),
            ("Bake", "Section"),
            ("apricot", "Chapter"),
            ("Mix", "Section"),
            ("Bread", "Chapter"),
        ]);
        let lines = |s: &Session| toc_lines(s).into_iter().skip(1).map(|(t, _)| t.split('\t').next().unwrap().to_string()).collect::<Vec<_>>();
        // Chapters sorted (case-insensitively), sections stay in page order under their chapter.
        s.execute(
            "toc.generate",
            &json!({"page": page, "entries": [{"style": "Chapter", "level": 1, "sort": true}, {"style": "Section", "level": 2}]}),
        )
        .unwrap();
        assert_eq!(lines(&s), ["apricot", "Mix", "Bread", "Zucchini", "Zest", "Bake"]);
        assert!(s.doc().unwrap().doc.tocs[0].entries[0].sort);
        // Sections sorted within each chapter only.
        s.execute(
            "toc.generate",
            &json!({"page": page, "entries": [{"style": "Chapter", "level": 1}, {"style": "Section", "level": 2, "sort": true}]}),
        )
        .unwrap();
        assert_eq!(lines(&s), ["Zucchini", "Bake", "Zest", "apricot", "Mix", "Bread"]);
        s.execute("toc.update", &json!({})).unwrap();
        assert_eq!(lines(&s), ["Zucchini", "Bake", "Zest", "apricot", "Mix", "Bread"]);
        // The preview lists them as they will be set.
        let preview = s.execute("toc.entries", &json!({"entries": [{"style": "Chapter", "level": 1, "sort": true}]})).unwrap();
        let texts: Vec<&str> = preview.as_array().unwrap().iter().map(|e| e["text"].as_str().unwrap()).collect();
        assert_eq!(texts, ["apricot", "Bread", "Zucchini"]);
        // Unsorted: page order.
        s.execute("toc.generate", &json!({"page": page, "styles": ["Chapter", "Section"]})).unwrap();
        assert_eq!(lines(&s), ["Zucchini", "Zest", "Bake", "apricot", "Mix", "Bread"]);
    }

    #[test]
    fn renaming_or_deleting_a_character_style_updates_the_toc_definition() {
        let (mut s, page) = doc_with(&[("Apples", "Head")]);
        s.execute("style.character.create", &json!({"name": "Number"})).unwrap();
        s.execute("style.character.create", &json!({"name": "Dots"})).unwrap();
        s.execute("toc.generate", &json!({"page": page, "entries": [{"style": "Head", "pageNumberStyle": "Number", "separatorStyle": "Dots"}]}))
            .unwrap();
        s.execute("style.character.edit", &json!({"name": "Number", "rename": "Folio"})).unwrap();
        s.execute("style.character.delete", &json!({"name": "Dots"})).unwrap();
        let e = s.doc().unwrap().doc.tocs[0].entries[0].clone();
        assert_eq!((e.page_number_style.as_deref(), e.separator_style), (Some("Folio"), None));
        s.execute("toc.update", &json!({})).unwrap();
        assert!(toc_runs(&s).iter().any(|(t, st)| t == "1" && st == "Folio"), "{:?}", toc_runs(&s));
    }

    /// Refresh preserves manual outline positions, nested destinations, storage, and undo.
    #[test]
    fn toc_bookmarks_refresh_nested_page_destinations_and_preserve_manual_bookmarks() {
        let (mut s, page) = doc_with(&[("First", "Head"), ("Child", "Sub"), ("Last", "Head")]);
        s.execute("layout.section", &json!({"page": 1, "style": "lowerRoman", "startNumber": 4})).unwrap();
        s.execute("bookmark.add", &json!({"name": "Manual", "page": page})).unwrap();
        let p = json!({"page": page, "createBookmarks": true, "entries": [
            {"style": "Head", "level": 1}, {"style": "Sub", "level": 3}
        ]});
        s.execute("toc.generate", &p).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.bookmarks.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Manual", "First", "Last"]);
        assert_eq!(d.bookmarks[1].page, 0, "physical page, although its label is iv");
        assert_eq!(d.bookmarks[1].children[0].name, "Child");
        assert!(d.bookmarks[1].children[0].generated_by_toc);
        let sid = d.stories.iter().find(|(_, st)| st.text.starts_with("First")).map(|(sid, _)| *sid).unwrap();
        s.execute("bookmark.add", &json!({"name": "Manual after", "page": page})).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 5})).unwrap();
        s.execute("text.insert", &json!({"text": "Changed"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.bookmarks[1].name, "First", "refresh is explicit");
        s.execute("toc.update", &json!({})).unwrap();
        let refreshed = s.doc().unwrap().doc.bookmarks.clone();
        assert_eq!(refreshed.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Manual", "Changed", "Last", "Manual after"]);
        s.execute("toc.update", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.bookmarks, refreshed, "updates do not duplicate bookmarks");
        // Native storage retains both the option and ownership; old bookmarks default to manual.
        let stored = serde_json::to_value(&s.doc().unwrap().doc).unwrap();
        let back: Document = serde_json::from_value(stored).unwrap();
        assert!(back.tocs[0].create_bookmarks);
        assert_eq!(back.bookmarks, refreshed);
        let old: designcraft_doc::Bookmark = serde_json::from_value(json!({"name": "Old", "page": 0})).unwrap();
        assert!(!old.generated_by_toc);
        let mut disabled = p;
        disabled["createBookmarks"] = json!(false);
        s.execute("toc.generate", &disabled).unwrap();
        assert_eq!(s.doc().unwrap().doc.bookmarks.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Manual", "Manual after"]);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.bookmarks, refreshed);
    }

    #[test]
    fn toc_entry_options_round_trip_through_the_native_format() {
        let mut e = TocEntry::new("Head", 2);
        e.page_number_style = Some("Number".into());
        e.separator_style = Some("Dots".into());
        e.sort = true;
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!((&v["pageNumberStyle"], &v["separatorStyle"], &v["sort"]), (&json!("Number"), &json!("Dots"), &json!(true)));
        assert_eq!(serde_json::from_value::<TocEntry>(v).unwrap(), e);
        // Files written before these options read with none of them.
        let old: TocEntry = serde_json::from_value(json!({"style": "Head", "level": 1, "pageNumber": "after"})).unwrap();
        assert_eq!(old, TocEntry::new("Head", 1));
        assert!(serde_json::to_value(&old).unwrap().get("sort").is_none());
    }

    #[test]
    fn two_tables_from_two_saved_styles_coexist_and_update_together() {
        let (mut s, page) = doc_with(&[("Apples", "Head"), ("Figure: a pear", "Caption"), ("Pears", "Head")]);
        s.execute("toc.style.save", &json!({"name": "Contents", "styles": ["Head"]})).unwrap();
        s.execute("toc.style.save", &json!({"name": "Figures", "title": "Figures", "styles": ["Caption"], "pageNumbers": false})).unwrap();
        // Saving leaves the generated styles to `toc.generate`, which sets their tab for the frame it fills.
        assert!(s.doc().unwrap().doc.styles.para("TOC Title").is_none());
        let styles = s.execute("toc.styles", &json!({})).unwrap();
        assert_eq!(styles.as_array().unwrap().len(), 2, "{styles}");
        let contents = s.execute("toc.generate", &json!({"style": "Contents", "page": page})).unwrap()["story"].as_u64().unwrap();
        // Nothing selected: no table made from the style, so a new frame.
        s.execute("edit.deselectAll", &json!({})).unwrap();
        let figures = s.execute("toc.generate", &json!({"style": "Figures", "page": page})).unwrap()["story"].as_u64().unwrap();
        assert_ne!(contents, figures, "the second table gets its own frame");
        let text = |s: &Session, sid: u64| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().text.clone();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.tocs.len(), 2);
        assert!(d.tocs.iter().any(|t| t.style.as_deref() == Some("Figures") && !t.page_numbers));
        assert!(text(&s, contents).contains("Pears") && !text(&s, contents).contains("pear\t"));
        assert!(text(&s, figures).starts_with("Figures") && text(&s, figures).contains("Figure: a pear"));
        // Regenerating from a style replaces the table made from it, not the other one.
        s.execute("edit.deselectAll", &json!({})).unwrap();
        let again = s.execute("toc.generate", &json!({"style": "Contents", "title": "Inside"})).unwrap()["story"].as_u64().unwrap();
        assert_eq!(again, contents);
        assert!(text(&s, contents).starts_with("Inside"));
        // With the contents selected, generating from the other style still replaces that style's table.
        let frame = s.doc().unwrap().doc.story(StoryId(contents)).unwrap().frames[0];
        s.execute("selection.set", &json!({"ids": [frame.0]})).unwrap();
        let other = s.execute("toc.generate", &json!({"style": "Figures", "title": "Pictures"})).unwrap()["story"].as_u64().unwrap();
        assert_eq!(other, figures);
        assert!(text(&s, contents).starts_with("Inside") && text(&s, figures).starts_with("Pictures"));
        assert_eq!(s.doc().unwrap().doc.tocs.len(), 2);

        let body = s.doc().unwrap().doc.stories.iter().find(|(_, st)| st.text.starts_with("Apples")).map(|(id, _)| *id).unwrap();
        s.execute("story.replaceRange", &json!({"story": body.0, "start": 0, "end": 6, "text": "Plums"})).unwrap();
        s.execute("story.replaceRange", &json!({"story": body.0, "start": 14, "end": 15, "text": "A"})).unwrap();
        s.execute("edit.deselectAll", &json!({})).unwrap();
        let r = s.execute("toc.update", &json!({})).unwrap();
        assert_eq!(r["tocs"].as_array().unwrap().len(), 2, "{r}");
        assert!(text(&s, contents).contains("Plums"), "{}", text(&s, contents));
        assert!(text(&s, figures).contains("Figure: A pear"), "{}", text(&s, figures));

        // Deleting a style leaves its table working.
        s.execute("toc.style.delete", &json!({"name": "Figures"})).unwrap();
        assert!(s.doc().unwrap().doc.tocs.iter().all(|t| t.style.as_deref() != Some("Figures")));
        s.execute("toc.update", &json!({})).unwrap();
        assert!(text(&s, figures).contains("Figure: A pear"));
        for bad in [json!({"name": ""}), json!({"name": "x".repeat(300)}), json!({"name": "Nope"})] {
            assert!(s.execute("toc.style.delete", &bad).is_err(), "{bad}");
        }
        for name in ["  ", "[default]", "$id/defaulttocstylename"] {
            assert!(s.execute("toc.style.save", &json!({"name": name, "styles": ["Head"]})).is_err(), "{name}");
        }
        assert!(s.execute("toc.style.save", &json!({"name": "Bad", "styles": ["No Such Style"]})).is_err());
        assert!(s.execute("toc.generate", &json!({"style": "Figures"})).is_err(), "a deleted style");
        s.doc().unwrap().doc.check().unwrap();
    }

    #[test]
    fn a_document_saved_with_one_toc_object_loads_it() {
        let (mut s, page) = doc_with(&[("Apples", "Head")]);
        s.execute("toc.generate", &json!({"page": page, "styles": ["Head"]})).unwrap();
        let mut v = serde_json::to_value(&s.doc().unwrap().doc).unwrap();
        let o = v.as_object_mut().unwrap();
        let tocs = o.remove("tocs").unwrap();
        assert!(o.get("tocStyles").is_none(), "nothing written without saved styles");
        o.insert("toc".into(), tocs[0].clone());
        let old: Document = serde_json::from_value(v).unwrap();
        assert_eq!(old.tocs, s.doc().unwrap().doc.tocs);
    }

    /// `p` with the TOC page added when it is an object and has none.
    fn merge(p: &Value, page: usize) -> Value {
        let mut p = p.clone();
        if let Some(o) = p.as_object_mut() {
            o.entry("page").or_insert(json!(page));
        }
        p
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "toc/book_tests.rs"]
pub(crate) mod book_tests;
