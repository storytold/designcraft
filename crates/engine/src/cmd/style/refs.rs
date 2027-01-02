//! Every stored name of a document style, found by one walk ([`walk`]). Renames, the redirect of a deleted style's uses
//! and the check of what a deletion can't keep all go through it, so none of them sees a reference the others miss. That
//! includes names only a later command reads: a link's import options (Update Link) and the settings a table of contents
//! or the endnote frame is rebuilt from.
//!
//! Lists with one entry per style (XML tag mappings, a table of contents' entries) keep one, with one exception:
//! [`one_entry_each`] runs before the walk.
//!
//! Left out, because they name no document style: a TOC's saved TOC style name (TOC styles are not style kinds) and a
//! composite font entry's font style.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use designcraft_doc::{BASIC_TABLE, Document, NO_CHAR_STYLE, ParaAttrs, Story, StoryId, StyleKind, Styles, TextFileLink, TocEntry, TocScope};

/// Where a reference to a style sits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Site {
    /// The Based On of the style named (same kind).
    BasedOn(String),
    /// The Next Style of the paragraph style named.
    NextStyle(String),
    /// A drop cap, nested, nested line, GREP, bullet or number character style of the paragraph style named.
    ParaStyleSetting(String),
    /// The paragraph style the object style named gives its text frames.
    ObjectStyleParagraph(String),
    /// The paragraph style the cell style named gives its cells.
    CellStyleParagraph(String),
    /// A header, body, footer, left or right column cell style of the table style named.
    TableRegion(String),
    /// The document's default style of the kind (either frame default for object styles).
    Default,
    /// The paragraph style new footnotes start with.
    FootnoteParagraph,
    /// The endnote paragraph or heading style, and the endnote frame's story, rebuilt from them after every change.
    EndnoteFormat(Option<StoryId>),
    /// The footnote reference's character style.
    FootnoteReference,
    /// A footnote custom mark's character style.
    FootnoteMark,
    /// The paragraph style whose paragraphs a table of contents (or TOC style) entry lists.
    TocEntry,
    /// A table of contents' (or TOC style's) entry or title paragraph style, or an entry's page number or separator
    /// character style ([None] is stored as none), and the table's story, which an update rebuilds from them. A TOC
    /// style has none.
    TocFormat(Option<StoryId>),
    /// The style a Running Header variable picks up.
    RunningHeader,
    /// The paragraph style EPUB export splits at.
    EpubSplit,
    /// The paragraph style an XML tag is mapped from.
    XmlMap,
    /// The style a linked text file's style is mapped to, or the table style of a linked spreadsheet ([Basic Table] is
    /// stored as none), and the linked story, which Update Link rebuilds from them.
    Link(StoryId),
    /// A paragraph's style, or a run's character style.
    Text,
    /// A paragraph's own drop cap, nested, nested line, GREP, bullet or number character style.
    ParaSetting,
    /// A placed item's object style.
    Item,
    /// A table cell's cell style.
    Cell,
    /// A table's table style.
    Table,
}

impl Site {
    /// The story that is rebuilt from the setting: its text has the style's look only until then.
    pub(crate) fn rebuilds(&self) -> Option<StoryId> {
        match self {
            Site::EndnoteFormat(story) | Site::TocFormat(story) => *story,
            Site::Link(story) => Some(*story),
            _ => None,
        }
    }
}

/// The character style names in paragraph attributes: nested, nested line and GREP styles, the drop cap style, and the
/// bullet and number character styles.
macro_rules! char_names {
    ($p:ident, $iter:ident $(, $m:tt)?) => {
        $p.nested_styles
            .$iter()
            .flatten()
            .map(|n| &$($m)? n.style)
            .chain($p.nested_line_styles.$iter().flatten().map(|n| &$($m)? n.style))
            .chain($p.grep_styles.$iter().flatten().map(|g| &$($m)? g.style))
            .chain($p.drop_cap_style.$iter())
            .chain($p.bullet_char_style.$iter())
            .chain($p.number_char_style.$iter())
    };
}

/// [`char_names`], to change them.
pub(crate) fn char_refs(p: &mut ParaAttrs) -> impl Iterator<Item = &mut String> {
    char_names!(p, iter_mut, mut)
}

/// [`char_names`], to read them.
pub(crate) fn char_refs_in(p: &ParaAttrs) -> impl Iterator<Item = &String> {
    char_names!(p, iter)
}

/// Calls `f` with each reference it was made for.
struct Visit<'a> {
    name: &'a str,
    f: &'a mut dyn FnMut(&Site, &mut Option<String>),
}

impl Visit<'_> {
    /// A reference stored as a name: `f` sees it as `Some`, and `None` back leaves it empty.
    fn name(&mut self, site: impl FnOnce() -> Site, r: &mut String) {
        if r == self.name {
            let mut slot = Some(std::mem::take(r));
            (self.f)(&site(), &mut slot);
            *r = slot.unwrap_or_default();
        }
    }

    /// A reference stored as an optional name.
    fn opt(&mut self, site: impl FnOnce() -> Site, r: &mut Option<String>) {
        if r.as_deref() == Some(self.name) {
            (self.f)(&site(), r);
        }
    }

    /// A reference stored as an optional name, where none stands for the style `none`.
    fn or(&mut self, site: impl FnOnce() -> Site, r: &mut Option<String>, none: &str) {
        if r.is_none() && none == self.name {
            *r = Some(none.to_string());
        }
        self.opt(site, r);
    }
}

/// Call `f` with every stored reference to style `name` of `kind`, and where it sits; what `f` leaves in the slot is
/// stored (`None` clears an optional reference). The style's own entry is not a reference.
pub(crate) fn walk(d: &mut Document, kind: StyleKind, name: &str, f: &mut dyn FnMut(&Site, &mut Option<String>)) {
    let mut v = Visit { name, f };
    let (para, chars) = (kind == StyleKind::Paragraph, kind == StyleKind::Character);
    catalog(d.styles_mut(), kind, &mut v);
    if para {
        v.name(|| Site::FootnoteParagraph, &mut d.footnote_options.para_style);
        let (frame, eo) = (d.endnote_story, &mut d.endnote_options);
        for r in [&mut eo.para_style, &mut eo.heading_style] {
            v.name(|| Site::EndnoteFormat(frame), r);
        }
        if let designcraft_doc::EpubSplit::Style(n) = &mut d.settings.epub_split {
            v.name(|| Site::EpubSplit, n);
        }
        for (style, _) in &mut d.xml.style_map {
            v.name(|| Site::XmlMap, style);
        }
    }
    if chars {
        v.name(|| Site::FootnoteReference, &mut d.footnote_options.ref_char_style);
        for m in d.footnote_options.custom_marks.iter_mut().flat_map(|c| &mut c.marks) {
            v.name(|| Site::FootnoteMark, &mut m.char_style);
        }
    }
    if para || chars {
        for (story, entries, title) in tocs(d) {
            let site = || Site::TocFormat(story);
            if para {
                v.or(site, title, "TOC Title");
            }
            for e in entries {
                if para {
                    v.name(|| Site::TocEntry, &mut e.style);
                    v.or(site, &mut e.entry_style, &format!("TOC Level {}", e.level.max(1)));
                } else {
                    for n in [&mut e.page_number_style, &mut e.separator_style] {
                        v.opt(site, n);
                        n.take_if(|n| n == NO_CHAR_STYLE);
                    }
                }
            }
        }
        for var in &mut d.text_variables {
            // A variable of the other kind keeps its style, even under the same name.
            if let designcraft_doc::vars::VarKind::RunningHeader { style, character, .. } = &mut var.kind
                && *character == chars
            {
                v.name(|| Site::RunningHeader, style);
            }
        }
        text(d, para, &mut v);
        link_maps(d, chars, &mut v);
    }
    match kind {
        StyleKind::Object => {
            d.update_placed_items(
                |it| it.object_style == name,
                |it| {
                    v.name(|| Site::Item, &mut it.object_style);
                },
            );
        }
        StyleKind::Cell => crate::cmd::table::change_document_tables(
            d,
            |t| t.cells.iter().any(|c| c.style == name),
            |t| {
                for c in &mut t.cells {
                    v.name(|| Site::Cell, &mut c.style);
                }
            },
        ),
        StyleKind::Table => {
            crate::cmd::table::change_document_tables(
                d,
                |t| t.style == name,
                |t| {
                    v.name(|| Site::Table, &mut t.style);
                },
            );
            change_links(
                d,
                |l| l.sheet.as_ref().is_some_and(|s| s.table_style.as_deref() == Some(name)),
                |sid, l| {
                    let Some(sheet) = &mut l.sheet else { return };
                    v.opt(|| Site::Link(sid), &mut sheet.table_style);
                    sheet.table_style.take_if(|n| n == BASIC_TABLE);
                },
            );
        }
        StyleKind::Paragraph | StyleKind::Character => {}
    }
}

/// The references inside the style catalog.
fn catalog(st: &mut Styles, kind: StyleKind, v: &mut Visit) {
    match kind {
        StyleKind::Paragraph => {
            for s in &mut st.paragraph {
                let owner = s.name.clone();
                v.opt(|| Site::BasedOn(owner.clone()), &mut s.based_on);
                v.opt(|| Site::NextStyle(owner.clone()), &mut s.next_style);
            }
            for o in &mut st.object {
                let owner = o.name.clone();
                v.opt(|| Site::ObjectStyleParagraph(owner), &mut o.paragraph_style);
            }
            for c in &mut st.cell {
                let owner = c.name.clone();
                v.opt(|| Site::CellStyleParagraph(owner), &mut c.paragraph_style);
            }
            v.name(|| Site::Default, &mut st.default_paragraph);
        }
        StyleKind::Character => {
            for s in &mut st.character {
                let owner = s.name.clone();
                v.opt(|| Site::BasedOn(owner), &mut s.based_on);
            }
            for s in &mut st.paragraph {
                let owner = s.name.clone();
                for r in char_refs(&mut s.para) {
                    v.name(|| Site::ParaStyleSetting(owner.clone()), r);
                }
            }
            v.name(|| Site::Default, &mut st.default_character);
        }
        StyleKind::Object => {
            for s in &mut st.object {
                let owner = s.name.clone();
                v.opt(|| Site::BasedOn(owner), &mut s.based_on);
            }
            for r in [&mut st.default_text_frame, &mut st.default_graphic_frame] {
                v.name(|| Site::Default, r);
            }
        }
        StyleKind::Cell => {
            for s in &mut st.cell {
                let owner = s.name.clone();
                v.opt(|| Site::BasedOn(owner), &mut s.based_on);
            }
            for t in &mut st.table {
                let owner = t.name.clone();
                for region in [&mut t.header, &mut t.body, &mut t.footer, &mut t.left_column, &mut t.right_column] {
                    v.opt(|| Site::TableRegion(owner.clone()), region);
                }
            }
        }
        StyleKind::Table => {
            for s in &mut st.table {
                let owner = s.name.clone();
                v.opt(|| Site::BasedOn(owner), &mut s.based_on);
            }
            v.name(|| Site::Default, &mut st.default_table);
        }
    }
}

/// Every table of contents and TOC style: the table's story, the entries and the title style.
fn tocs(d: &mut Document) -> impl Iterator<Item = (Option<StoryId>, &mut Vec<TocEntry>, &mut Option<String>)> {
    let made = d.tocs.iter_mut().map(|t| (Some(t.story), &mut t.entries, &mut t.title_style));
    made.chain(d.toc_styles.iter_mut().map(|t| (None, &mut t.entries, &mut t.title_style)))
}

/// Before `moves` (a style's name → the name its references take) go through [`walk`]: in each list that holds one entry
/// per style, drop the entries that would be a second one for the new name, since readers take the first.
///
/// - A deletion (`replaced`): the replacement's own entry stays, and the deleted styles' go. Without one, the first of
///   the deleted styles' entries stays.
/// - A rename: the new name is no style of this document yet. An entry already under it is a leftover, and goes, when
///   the list also has one for the renamed style. When it is the only one, it stays, for the renamed style.
/// - A rename, in a table of contents or TOC style with Entire Book scope: such an entry is for a style only another
///   document of the book has, so it stays, and the renamed style's goes.
/// - A rename, in one imported with IDML's Include Book Documents on, which lists this document until its scope is
///   changed: both stay, since either can be the one in use.
pub(crate) fn one_entry_each(d: &mut Document, kind: StyleKind, moves: &HashMap<&str, &str>, replaced: bool) {
    fn thin<T>(list: &mut Vec<T>, name: impl Fn(&T) -> &str, moves: &HashMap<&str, &str>, keep_own: bool) {
        // The new names of the styles the list has.
        let new: HashSet<&str> = list.iter().filter_map(|e| moves.get(name(e)).copied()).collect();
        let mut taken: HashSet<&str> = if keep_own { list.iter().filter_map(|e| new.get(name(e)).copied()).collect() } else { HashSet::new() };
        list.retain(|e| match moves.get(name(e)) {
            Some(to) => taken.insert(to),
            None => keep_own || !new.contains(name(e)),
        });
    }
    if kind != StyleKind::Paragraph {
        return;
    }
    thin(&mut d.xml.style_map, |(style, _)| style, moves, replaced);
    let made = d.tocs.iter_mut().map(|t| (t.scope, t.idml_include_book_documents, &mut t.entries));
    let saved = d.toc_styles.iter_mut().map(|t| (t.scope, t.idml_include_book_documents, &mut t.entries));
    for (scope, include_book, entries) in made.chain(saved) {
        let book = scope == TocScope::EntireBook;
        if replaced || book || include_book != Some(true) {
            thin(entries, |e| &e.style, moves, replaced || book);
        }
    }
}

/// Whether the document can name style `name` of `kind`: it has it, or it is the kind's plain style.
pub(crate) fn nameable(st: &Styles, kind: StyleKind, name: &str) -> bool {
    name == kind.plain() || st.has(kind, name)
}

/// `map` (imported name → document style) without the entries that name no style of `kind`.
pub(crate) fn live_map(st: &Styles, kind: StyleKind, map: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    map.iter().filter(|(_, to)| nameable(st, kind, to)).map(|(from, to)| (from.clone(), to.clone())).collect()
}

/// Change the links of the stories `pred` picks. A story is copied out of the undo history only when it is picked.
fn change_links(d: &mut Document, pred: impl Fn(&TextFileLink) -> bool, mut change: impl FnMut(StoryId, &mut TextFileLink)) {
    let picked = |st: &Arc<Story>| st.file_link.as_ref().is_some_and(&pred);
    for sid in d.stories.iter().filter(|(_, st)| picked(st)).map(|(sid, _)| *sid).collect::<Vec<_>>() {
        if let Some(link) = d.story_mut(sid).and_then(|st| st.file_link.as_mut()) {
            change(sid, link);
        }
    }
}

/// The styles linked text files' paragraph (or `chars`) styles are mapped to. One stored map can serve both kinds, and
/// the other kind's mappings stay what they are, so the two are told apart by which styles the document has and
/// stored apart where they differ.
fn link_maps(d: &mut Document, chars: bool, v: &mut Visit) {
    let name = v.name;
    let styles = Arc::clone(&d.styles);
    change_links(
        d,
        |l| l.mapped(chars).values().any(|n| n == name),
        |sid, l| {
            let mut own = l.mapped(chars).clone();
            for to in own.values_mut() {
                v.name(|| Site::Link(sid), to);
            }
            let (this, other) = if chars { (StyleKind::Character, StyleKind::Paragraph) } else { (StyleKind::Paragraph, StyleKind::Character) };
            let own = live_map(&styles, this, &own);
            let other = live_map(&styles, other, l.mapped(!chars));
            let (para, character) = if chars { (other, own) } else { (own, other) };
            l.set_mapped(para, character);
        },
    );
}

/// No linked file brings in paragraph (or `chars`) style `name` any more: it was just deleted, and a later style under
/// its name is another one.
pub(crate) fn forget_in_linked_files(d: &mut Document, chars: bool, name: &str) {
    let has_it = |link: &TextFileLink| link.own_styles.as_ref().is_some_and(|own| own.names(chars).contains(name));
    change_links(d, has_it, |_, link| {
        if let Some(own) = &mut link.own_styles {
            own.names_mut(chars).remove(name);
        }
    });
}

/// Linked files that have a style `from` of their own bring it in as `to`, which it was just renamed to: under its
/// own name, Update Link would add it to the document again.
pub(crate) fn map_linked_files(d: &mut Document, kind: StyleKind, from: &str, to: &str) {
    let chars = match kind {
        StyleKind::Paragraph => false,
        StyleKind::Character => true,
        _ => return,
    };
    let has_it = |st: &Story| {
        st.file_link.as_ref().is_some_and(|link| match &link.own_styles {
            Some(own) => own.names(chars).contains(from),
            // An older link: the style is the file's if its text has it and no other style of the file is mapped to it.
            None => uses(st, kind, to) && !link.mapped(chars).values().any(|n| n == to),
        })
    };
    let picked: Vec<StoryId> = d.stories.iter().filter(|(_, st)| has_it(st)).map(|(sid, _)| *sid).collect();
    let styles = Arc::clone(&d.styles);
    for sid in picked {
        let Some(link) = d.story_mut(sid).and_then(|st| st.file_link.as_mut()) else { continue };
        if let Some(own) = &mut link.own_styles {
            own.names_mut(chars).remove(from);
        }
        let mut para = live_map(&styles, StyleKind::Paragraph, link.mapped(false));
        let mut character = live_map(&styles, StyleKind::Character, link.mapped(true));
        let map = if chars { &mut character } else { &mut para };
        map.insert(from.to_string(), to.to_string());
        link.set_mapped(para, character);
    }
}

/// Change every text inside `st` (its own, table cells', footnotes' and endnotes') that `holds` picks, copying only
/// those.
pub(crate) fn change_texts(st: &mut Story, holds: &impl Fn(&Story) -> bool, change: &mut impl FnMut(&mut Story)) {
    let any = |st: &Story| {
        let mut any = false;
        st.for_each_text(&mut |t| any = any || holds(t));
        any
    };
    if holds(st) {
        change(st);
    }
    for t in st.tables.values_mut().filter(|t| t.cells.iter().any(|c| any(&c.text))) {
        for c in &mut Arc::make_mut(t).cells {
            change_texts(&mut c.text, holds, change);
        }
    }
    for n in st.notes.iter_mut().chain(&mut st.endnotes).filter(|n| any(&n.text)) {
        change_texts(&mut Arc::make_mut(n).text, holds, change);
    }
}

/// Whether `st` or a text inside it uses paragraph (`para`) or character style `name` for its text.
pub(crate) fn text_uses(st: &Story, para: bool, name: &str) -> bool {
    if para { st.paras.iter().any(|f| f.style == name) } else { st.chars.iter().any(|r| r.format.style == name) }
}

/// Whether `story` or a text inside it has text or tables in style `name` of `kind`.
fn uses(story: &Story, kind: StyleKind, name: &str) -> bool {
    let here = |st: &Story| match kind {
        StyleKind::Paragraph => text_uses(st, true, name),
        StyleKind::Character => text_uses(st, false, name),
        StyleKind::Table => st.tables.values().any(|t| t.style == name),
        StyleKind::Cell => st.tables.values().any(|t| t.cells.iter().any(|c| c.style == name)),
        StyleKind::Object => false,
    };
    let mut any = false;
    story.for_each_text(&mut |t| any = any || here(t));
    any
}

/// The stories with text or tables in style `name` of `kind`.
pub(crate) fn stories_using(d: &Document, kind: StyleKind, name: &str) -> HashSet<StoryId> {
    d.stories.iter().filter(|(_, st)| uses(st, kind, name)).map(|(sid, _)| *sid).collect()
}

/// The references in text: every story, its table cells, footnotes and endnotes. A story is copied out of the undo
/// history only when it holds one.
fn text(d: &mut Document, para: bool, v: &mut Visit) {
    let name = v.name;
    let holds = |st: &Story| text_uses(st, para, name) || (!para && st.paras.iter().any(|f| char_refs_in(&f.para).any(|n| n == name)));
    for sid in d.stories.keys().copied().collect::<Vec<_>>() {
        let mut any = false;
        if let Some(story) = d.story(sid) {
            story.for_each_text(&mut |t| any = any || holds(t));
        }
        if !any {
            continue;
        }
        let Some(story) = d.story_mut(sid) else { continue };
        change_texts(story, &holds, &mut |st| {
            if para {
                for f in &mut st.paras {
                    v.name(|| Site::Text, &mut f.style);
                }
            } else {
                for r in &mut st.chars {
                    v.name(|| Site::Text, &mut r.format.style);
                }
                for f in &mut st.paras {
                    for n in char_refs(&mut f.para) {
                        v.name(|| Site::ParaSetting, n);
                    }
                }
            }
            st.rev = st.rev.wrapping_add(1);
        });
    }
}
