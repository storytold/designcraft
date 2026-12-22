//! Every stored reference to a style, found by one walk ([`walk`]). Renames, the redirect of a deleted style's uses and
//! the check of what a deletion can't keep all go through it, so none of them sees a reference the others miss.
//!
//! Left out, because they hold no reference to a document style: a TOC's saved TOC style name (TOC styles are not
//! style kinds), a composite font entry's font style, the style map of a linked text file (imported names, filtered
//! against the document's styles when the link is updated) and the table style of a linked spreadsheet (applied only
//! when the link is updated, and [Basic Table] when it names none).

use designcraft_doc::{Document, NO_CHAR_STYLE, ParaAttrs, StyleKind, Styles};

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
    /// The footnote and endnote paragraph styles and the endnote heading style.
    NoteParagraph,
    /// The footnote reference's character style.
    FootnoteReference,
    /// A footnote custom mark's character style.
    FootnoteMark,
    /// The paragraph style whose paragraphs a table of contents (or TOC style) entry lists.
    TocEntry,
    /// A table of contents' (or TOC style's) entry or title paragraph style.
    TocFormat,
    /// A TOC entry's page number or separator character style; [None] is stored as none.
    TocCharFormat,
    /// The style a Running Header variable picks up.
    RunningHeader,
    /// The paragraph style EPUB export splits at.
    EpubSplit,
    /// The paragraph style an XML tag is mapped from.
    XmlMap,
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

/// The character style names in paragraph attributes: nested, nested line and GREP styles, the drop cap style, and the
/// bullet and number character styles.
pub(crate) fn char_refs(p: &mut ParaAttrs) -> impl Iterator<Item = &mut String> {
    let names = p.nested_styles.iter_mut().flatten().map(|n| &mut n.style);
    let names = names.chain(p.nested_line_styles.iter_mut().flatten().map(|n| &mut n.style));
    let names = names.chain(p.drop_cap_style.iter_mut());
    let names = names.chain(p.bullet_char_style.iter_mut().chain(p.number_char_style.iter_mut()));
    names.chain(p.grep_styles.iter_mut().flatten().map(|g| &mut g.style))
}

/// Calls `f` with each reference it was made for.
struct Visit<'a> {
    name: &'a str,
    f: &'a mut dyn FnMut(&Site, &mut Option<String>),
}

impl Visit<'_> {
    /// A reference stored as a name: `f` sees it as `Some`, and `None` back leaves it empty.
    fn name(&mut self, site: impl FnOnce() -> Site, r: &mut String) -> bool {
        if r != self.name {
            return false;
        }
        let mut slot = Some(std::mem::take(r));
        (self.f)(&site(), &mut slot);
        *r = slot.unwrap_or_default();
        true
    }

    /// A reference stored as an optional name.
    fn opt(&mut self, site: impl FnOnce() -> Site, r: &mut Option<String>) -> bool {
        if r.as_deref() != Some(self.name) {
            return false;
        }
        (self.f)(&site(), r);
        true
    }
}

/// Call `f` with every stored reference to style `name` of `kind`, and where it sits; what `f` leaves in the slot is
/// stored (`None` clears an optional reference). The style's own entry is not a reference.
pub(crate) fn walk(d: &mut Document, kind: StyleKind, name: &str, f: &mut dyn FnMut(&Site, &mut Option<String>)) {
    let mut v = Visit { name, f };
    let (para, chars) = (kind == StyleKind::Paragraph, kind == StyleKind::Character);
    catalog(d.styles_mut(), kind, &mut v);
    if para {
        let (fo, eo) = (&mut d.footnote_options, &mut d.endnote_options);
        for r in [&mut fo.para_style, &mut eo.para_style, &mut eo.heading_style] {
            v.name(|| Site::NoteParagraph, r);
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
        let tocs = d.tocs.iter_mut().map(|t| (&mut t.entries, &mut t.title_style));
        for (entries, title) in tocs.chain(d.toc_styles.iter_mut().map(|t| (&mut t.entries, &mut t.title_style))) {
            if para {
                v.opt(|| Site::TocFormat, title);
            }
            for e in entries {
                if para {
                    v.name(|| Site::TocEntry, &mut e.style);
                    v.opt(|| Site::TocFormat, &mut e.entry_style);
                } else {
                    for n in [&mut e.page_number_style, &mut e.separator_style] {
                        v.opt(|| Site::TocCharFormat, n);
                        if n.as_deref() == Some(NO_CHAR_STYLE) {
                            *n = None;
                        }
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
        StyleKind::Table => crate::cmd::table::change_document_tables(
            d,
            |t| t.style == name,
            |t| {
                v.name(|| Site::Table, &mut t.style);
            },
        ),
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

/// The references in text: every story, its table cells, footnotes and endnotes. A story is copied out of the undo
/// history only when it holds one.
fn text(d: &mut Document, para: bool, v: &mut Visit) {
    let name = v.name;
    let holds = |st: &designcraft_doc::Story| {
        if para {
            st.paras.iter().any(|f| f.style == name)
        } else {
            st.chars.iter().any(|r| r.format.style == name) || st.paras.iter().any(|f| char_refs(&mut f.para.clone()).any(|n| n == name))
        }
    };
    for sid in d.stories.keys().copied().collect::<Vec<_>>() {
        let mut any = false;
        if let Some(story) = d.story(sid) {
            story.for_each_text(&mut |t| any |= holds(t));
        }
        if !any {
            continue;
        }
        let Some(story) = d.story_mut(sid) else { continue };
        let mut visit = |st: &mut designcraft_doc::Story| {
            let mut hit = false;
            if para {
                for f in &mut st.paras {
                    hit |= v.name(|| Site::Text, &mut f.style);
                }
            } else {
                for r in &mut st.chars {
                    hit |= v.name(|| Site::Text, &mut r.format.style);
                }
                for f in &mut st.paras {
                    for n in char_refs(&mut f.para) {
                        hit |= v.name(|| Site::ParaSetting, n);
                    }
                }
            }
            if hit {
                st.rev = st.rev.wrapping_add(1);
            }
        };
        story.for_each_text_mut(&mut visit);
        // `for_each_text_mut` leaves endnotes to its callers.
        for e in &mut story.endnotes {
            std::sync::Arc::make_mut(e).text.for_each_text_mut(&mut visit);
        }
    }
}
