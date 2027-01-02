//! Interactive PDF: hyperlink annotations (frames and text ranges → URLs, e-mail, pages) and the
//! bookmark outline.

use craft_pdf::write::backend as krilla;
use designcraft_doc::{Bookmark, Document, HyperlinkDest, HyperlinkSource, ItemLoc, SpreadRef, Story, Toc};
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
            || (it.nonprinting && matches!(loc.spread, SpreadRef::Parent(_)))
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

/// Spread-space rectangles covered by a hyperlink source on spread `si`.
fn source_rects(doc: &Document, cache: &designcraft_compose::Cache, src: &HyperlinkSource, si: usize) -> Vec<Rect> {
    match src {
        HyperlinkSource::Item { id } => {
            let (Some(loc), Some(it)) = (doc.find(*id), doc.item(*id)) else { return vec![] };
            page_slots(doc, si).filter_map(|pi| placed_on(doc, &loc, si, pi)).map(|xf| xf.transform_rect_bbox(it.bounds())).collect()
        }
        HyperlinkSource::Text { story, start, end } => {
            let first = doc.first_page_of_spread(si);
            let own = cache.get(doc, *story, None);
            let on_parent = own.frames.iter().any(|ft| doc.find(ft.frame).is_some_and(|l| matches!(l.spread, SpreadRef::Parent(_))));
            let mut out = Vec::new();
            for pi in page_slots(doc, si) {
                // Text on a parent page is composed for each page that shows it (its page numbers).
                let cs = match pi {
                    None => own.clone(),
                    Some(pi) if on_parent => cache.get(doc, *story, Some(first + pi)),
                    Some(_) => continue,
                };
                for ft in &cs.frames {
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
                            let Some(placement) =
                                designcraft_compose::frame_placement_with(doc, *story, ft.frame, &mut |host| cache.get(doc, host, None))
                            else {
                                continue;
                            };
                            if placement.spread != SpreadRef::Doc(si) {
                                continue;
                            }
                            placement.xf * doc.text_xf(it)
                        }
                    };
                    for l in &ft.lines {
                        if l.range.end <= *start || l.range.start >= *end {
                            continue;
                        }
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

/// The parts of a hyperlink source that show on the sheet, in its coordinates.
fn sheet_rects(doc: &Document, cache: &designcraft_compose::Cache, src: &HyperlinkSource, sh: &Sheet) -> Vec<krilla::geom::Rect> {
    let shown = source_rects(doc, cache, src, sh.spread).into_iter().map(|r| r.intersect(sh.shown()));
    shown
        .filter(|r| r.width() > 0.0 && r.height() > 0.0)
        .filter_map(|r| {
            krilla::geom::Rect::from_ltrb(
                (r.x0 - sh.media.x0) as f32,
                (r.y0 - sh.media.y0) as f32,
                (r.x1 - sh.media.x0) as f32,
                (r.y1 - sh.media.y0) as f32,
            )
        })
        .collect()
}

/// The tables of contents whose entries have pages to link to, with their stories.
fn linkable_tocs(doc: &Document) -> impl Iterator<Item = (&Toc, &Story)> {
    doc.tocs.iter().filter(|t| !t.entry_pages.is_empty()).filter_map(|t| Some((t, doc.story(t.story)?)))
}

/// The entries of a table of contents: the index and text range of each one's paragraph, and the
/// page it points at. `None` when the text under the title was edited since the last update, as
/// pairing its lines could link one to another entry's page: it is not the text the update wrote,
/// or no longer has one paragraph for each entry. Only the paragraphs are counted for a table from
/// a file saved before the text's fingerprint was stored.
fn toc_entries(toc: &Toc, story: &Story) -> Option<Vec<(usize, std::ops::Range<usize>, usize)>> {
    if toc.entry_text.is_some_and(|written| written != toc.entries_fingerprint(story)) {
        return None;
    }
    let title = usize::from(!toc.title.is_empty());
    let paras = story.para_ranges();
    (paras.len() == title + toc.entry_pages.len())
        .then(|| paras.into_iter().enumerate().skip(title).zip(&toc.entry_pages).map(|((i, r), page)| (i, r, *page)).collect())
}

/// All the text of a story, as a hyperlink source.
fn whole_story(story: &Story) -> HyperlinkSource {
    HyperlinkSource::Text { story: story.id, start: 0, end: story.len() }
}

/// Whether the sheets show a table of contents that gets no links because it was edited since its
/// last update ([`toc_entries`]).
pub(crate) fn toc_out_of_step(doc: &Document, cache: &designcraft_compose::Cache, sheets: &[Sheet]) -> bool {
    linkable_tocs(doc)
        .filter(|(toc, story)| toc_entries(toc, story).is_none())
        .any(|(_, story)| sheets.iter().any(|sh| !sheet_rects(doc, cache, &whole_story(story), sh).is_empty()))
}

/// Link annotations for the sheet at `idx`; those on text come apart, with their paragraph.
/// `buttons_as_fields`: buttons are written as fields with their actions, so they get no link.
pub(crate) fn annotations(
    doc: &Document,
    cache: &designcraft_compose::Cache,
    sheets: &[Sheet],
    idx: usize,
    buttons_as_fields: bool,
) -> (Vec<Annotation>, Vec<StoryLink>) {
    let sh = &sheets[idx];
    let mut out = Vec::new();
    let mut tagged = Vec::new();
    for h in &doc.hyperlinks {
        let para = match &h.source {
            HyperlinkSource::Text { story, start, .. } => doc.story(*story).map(|st| (*story, st.para_at((*start).min(st.len())))),
            HyperlinkSource::Item { .. } => None,
        };
        for r in source_rects(doc, cache, &h.source, sh.spread) {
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
                let Some(i) = index.page_index(x.target).and_then(|p| sheet_of_page(doc, sheets, p)) else { continue };
                let src = HyperlinkSource::Text { story: st.id, start: pos, end: pos + designcraft_doc::XREF_MARK.len_utf8() };
                for rect in sheet_rects(doc, cache, &src, sh) {
                    let target = Target::Destination(XyzDestination::new(i, krilla::geom::Point::from_xy(0.0, 0.0)).into());
                    tagged.push((
                        Annotation::new_link(LinkAnnotation::new(rect, target), Some(format!("Cross-reference: {}", x.format))),
                        (st.id, st.para_at(pos)),
                    ));
                }
            }
        }
    }
    // Entries of a table of contents link to the pages their headings were on at its last update.
    for (toc, story) in linkable_tocs(doc) {
        let Some(entries) = toc_entries(toc, story) else { continue };
        // Most sheets show none of the table: don't look for each entry there.
        if sheet_rects(doc, cache, &whole_story(story), sh).is_empty() {
            continue;
        }
        for (para, range, page) in entries {
            let Some(i) = sheet_of_page(doc, sheets, page) else { continue };
            let alt = story.slice(range.clone()).to_string();
            let src = HyperlinkSource::Text { story: story.id, start: range.start, end: range.end };
            for rect in sheet_rects(doc, cache, &src, sh) {
                let target = Target::Destination(XyzDestination::new(i, krilla::geom::Point::from_xy(0.0, 0.0)).into());
                tagged.push((Annotation::new_link(LinkAnnotation::new(rect, target), Some(alt.clone())), (story.id, para)));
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
