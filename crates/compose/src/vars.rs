//! Text variable resolution at composition time, including running headers (which depend on
//! where paragraphs of a style land in the composed document).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use designcraft_doc::vars::{Use, VarKind, var_index};
use designcraft_doc::{Document, SpreadRef, Story, StoryId};

use crate::ComposedStory;

const MAX_NESTING: usize = 32;

fn story_any(st: &Story, depth: usize, f: &impl Fn(&Story) -> bool) -> bool {
    if f(st) {
        return true;
    }
    if depth >= MAX_NESTING {
        return false;
    }
    st.tables.values().flat_map(|t| &t.cells).any(|c| story_any(&c.text, depth + 1, f))
        || st.notes.iter().chain(&st.endnotes).any(|n| story_any(&n.text, depth + 1, f))
}

/// Calls `f` with the story and every embedded table cell, footnote and endnote text that
/// [`has_vars`] looks at.
fn story_each(st: &Story, depth: usize, f: &mut impl FnMut(&Story)) {
    f(st);
    if depth >= MAX_NESTING {
        return;
    }
    for c in st.tables.values().flat_map(|t| &t.cells) {
        story_each(&c.text, depth + 1, f);
    }
    for n in st.notes.iter().chain(&st.endnotes) {
        story_each(&n.text, depth + 1, f);
    }
}

/// The text variables the story (or any embedded table cell, footnote or endnote) shows, by
/// index into the document's variables, sorted and without repeats. Empty exactly when
/// [`has_vars`] is false.
pub fn var_uses(st: &Story) -> Vec<usize> {
    let mut out = std::collections::BTreeSet::new();
    story_each(st, 0, &mut |s| out.extend(s.text.chars().filter_map(var_index)));
    out.into_iter().collect()
}

/// Is any of the variables `uses` names a running header? With `uses` from [`var_uses`], the
/// same answer as [`has_running`].
pub fn uses_running(doc: &Document, uses: &[usize]) -> bool {
    uses.iter().any(|&i| matches!(doc.text_variables.get(i).map(|v| &v.kind), Some(VarKind::RunningHeader { .. })))
}

/// Does the story (or any embedded table cell, footnote or endnote) contain a text variable
/// instance?
pub fn has_vars(st: &Story) -> bool {
    story_any(st, 0, &|s| s.text.chars().any(|c| var_index(c).is_some()))
}

/// Does `text` contain a running-header variable instance?
fn text_has_running(doc: &Document, text: &str) -> bool {
    text.chars().filter_map(var_index).any(|i| matches!(doc.text_variables.get(i).map(|v| &v.kind), Some(VarKind::RunningHeader { .. })))
}

/// Does the story (or any embedded table cell, footnote or endnote) contain a running-header
/// variable instance?
pub fn has_running(doc: &Document, st: &Story) -> bool {
    story_any(st, 0, &|s| text_has_running(doc, &s.text))
}

/// Byte position in `st`'s own text of its first running-header instance, or `Some(0)` when one
/// is only in a table cell, footnote or endnote (its text can move the story's later text).
/// `None` when the story has no running-header instance.
fn first_running_pos(doc: &Document, st: &Story) -> Option<usize> {
    let own = st.text.char_indices().find_map(|(p, c)| {
        var_index(c).filter(|&i| matches!(doc.text_variables.get(i).map(|v| &v.kind), Some(VarKind::RunningHeader { .. }))).map(|_| p)
    });
    own.or_else(|| has_running(doc, st).then_some(0))
}

/// Absolute page showing story byte `pos` of a composed story.
pub fn page_of(doc: &Document, cs: &ComposedStory, pos: usize) -> Option<usize> {
    let (fi, ..) = crate::caret(cs, pos)?;
    // Overset text has no page.
    let ft = cs.frames.get(fi)?;
    if pos > ft.range.end && cs.overset_at.is_some_and(|o| pos >= o) {
        return None;
    }
    place(doc, cs, pos).map(|p| p.0)
}

/// Per (style, is character style): page → (first text, last text) on that page.
#[derive(Debug, Default)]
pub struct RunningIndex {
    map: HashMap<(String, bool), BTreeMap<usize, (String, String)>>,
}

fn clean(s: &str) -> String {
    let t: String = designcraft_doc::without_markers(s).map(|c| if c == '\t' || c == '\u{2028}' { ' ' } else { c }).collect();
    t.trim().to_string()
}

/// (absolute page, y, x) of story byte `pos` in a composed story.
pub(crate) fn place(doc: &Document, cs: &ComposedStory, pos: usize) -> Option<(usize, i64, i64)> {
    let (fi, x, baseline, ..) = crate::caret(cs, pos)?;
    let ft = cs.frames.get(fi)?;
    let loc = doc.find(ft.frame)?;
    let SpreadRef::Doc(si) = loc.spread else { return None };
    let b = doc.item_at(&loc)?.bounds_under(doc.parent_xf(&loc)).unwrap_or_default();
    let pi = doc.spreads.get(si)?.page_at_x(b.center().x).unwrap_or(0);
    Some((doc.first_page_of_spread(si) + pi, ((b.y0 + baseline) * 10.0) as i64, ((b.x0 + x) * 10.0) as i64))
}

/// A paragraph or run a running header may show: where it starts ([`place`]), its story and byte
/// there, and its text.
struct Hit {
    at: (usize, i64, i64),
    story: StoryId,
    pos: usize,
    text: String,
}

/// (page, text) in the order running headers read a page: text order within a story (a story's
/// second column comes after its first, however high its entries sit), and stories by where their
/// first entry on the page is (top to bottom, then left to right).
fn in_page_order(hits: Vec<Hit>) -> Vec<(usize, String)> {
    // Each story on a page is placed by its first hit there in text order (not its highest hit,
    // which in a later column could put the whole story ahead of another).
    let mut first: HashMap<(usize, StoryId), (usize, (i64, i64))> = HashMap::new();
    for h in &hits {
        let (page, y, x) = h.at;
        first.entry((page, h.story)).and_modify(|f| *f = (*f).min((h.pos, (y, x)))).or_insert((h.pos, (y, x)));
    }
    let mut hits: Vec<_> =
        hits.into_iter().map(|h| (h.at.0, first.get(&(h.at.0, h.story)).map_or((h.at.1, h.at.2), |f| f.1), h.story, h.pos, h.text)).collect();
    hits.sort_by_key(|a| (a.0, a.1, a.2.0, a.3));
    hits.into_iter().map(|(page, _, _, _, text)| (page, text)).collect()
}

impl RunningIndex {
    /// Index the paragraphs / runs that running-header variables refer to. `get` composes a story
    /// (normally through the cache); a paragraph or run that holds a running header is skipped.
    pub fn build(doc: &Document, get: &dyn Fn(StoryId) -> Arc<ComposedStory>) -> RunningIndex {
        let wanted: Vec<(String, bool)> = doc
            .text_variables
            .iter()
            .filter_map(|v| match &v.kind {
                VarKind::RunningHeader { style, character, .. } => Some((style.clone(), *character)),
                _ => None,
            })
            .collect();
        // (place, story, byte) of each paragraph or run, with its text.
        let mut hits: HashMap<(String, bool), Vec<Hit>> = HashMap::new();
        if wanted.is_empty() {
            return RunningIndex::default();
        }
        for (sid, st) in &doc.stories {
            let para_hit = st.paras.iter().any(|f| wanted.iter().any(|(s, c)| !c && *s == f.style));
            let char_hit = wanted.iter().any(|(_, c)| *c) && st.runs().any(|(_, f)| wanted.iter().any(|(s, c)| *c && *s == f.style));
            if !para_hit && !char_hit {
                continue;
            }
            let cs = get(*sid);
            // A provisional composition of a story with a running header can place its later
            // text differently once the header has its text (a long header wraps a line and can
            // push it to the next page), so positions at or after the first running-header
            // instance are not published. Text before it does not depend on the header's width.
            let first_running = first_running_pos(doc, st);
            if para_hit {
                for (pi, r) in st.para_ranges().into_iter().enumerate() {
                    let key = (st.paras[pi].style.clone(), false);
                    if !wanted.contains(&key) || first_running.is_some_and(|p| r.start >= p) {
                        continue;
                    }
                    if text_has_running(doc, &st.text[r.clone()]) {
                        continue;
                    }
                    let text = clean(&st.text[r.clone()]);
                    if text.is_empty() {
                        continue;
                    }
                    if let Some(at) = place(doc, &cs, r.start) {
                        hits.entry(key).or_default().push(Hit { at, story: *sid, pos: r.start, text });
                    }
                }
            }
            if char_hit {
                for (r, f) in st.runs() {
                    let key = (f.style.clone(), true);
                    if !wanted.contains(&key) || first_running.is_some_and(|p| r.start >= p) {
                        continue;
                    }
                    if text_has_running(doc, &st.text[r.clone()]) {
                        continue;
                    }
                    let text = clean(&st.text[r.clone()]);
                    if text.is_empty() {
                        continue;
                    }
                    if let Some(at) = place(doc, &cs, r.start) {
                        hits.entry(key).or_default().push(Hit { at, story: *sid, pos: r.start, text });
                    }
                }
            }
        }
        let mut map = HashMap::new();
        for (key, v) in hits {
            let mut pages: BTreeMap<usize, (String, String)> = BTreeMap::new();
            for (page, text) in in_page_order(v) {
                pages.entry(page).and_modify(|e| e.1 = text.clone()).or_insert((text.clone(), text));
            }
            map.insert(key, pages);
        }
        RunningIndex { map }
    }

    /// The running header for `page`: the first/last on the page, else the same (first/last) of
    /// the nearest earlier page that has one (measured in InDesign 2026: a page with no heading
    /// after a page with three shows that page's first heading for First on Page and its last for
    /// Last on Page).
    pub fn value(&self, style: &str, character: bool, use_: Use, page: usize) -> String {
        let Some(pages) = self.map.get(&(style.to_string(), character)) else { return String::new() };
        let pick = |(first, last): &(String, String)| if use_ == Use::FirstOnPage { first.clone() } else { last.clone() };
        pages.get(&page).or_else(|| pages.range(..page).next_back().map(|(_, e)| e)).map(pick).unwrap_or_default()
    }
}

/// Values of every variable on `page`.
pub fn values(doc: &Document, page: Option<usize>, running: Option<&RunningIndex>) -> Vec<String> {
    values_shown(doc, page, false, running)
}

/// [`values`] as text shows them: on a parent page itself (`parent`, with no `page`), a running
/// header has no entries of its own and shows which variable sits there, `<Name>`, as InDesign
/// does. Elsewhere without a page (the pasteboard), it is its text before and after.
pub fn values_shown(doc: &Document, page: Option<usize>, parent: bool, running: Option<&RunningIndex>) -> Vec<String> {
    doc.text_variables
        .iter()
        .enumerate()
        .map(|(i, v)| match &v.kind {
            VarKind::RunningHeader { .. } if parent && page.is_none() => format!("<{}>", v.name),
            VarKind::RunningHeader { style, use_, character } => {
                let body = match (running, page) {
                    (Some(r), Some(p)) => r.value(style, *character, *use_, p),
                    _ => String::new(),
                };
                // A page with nothing to show has no text before and after it either (InDesign 2026).
                if body.is_empty() && page.is_some() && running.is_some() {
                    return String::new();
                }
                format!("{}{}{}", v.before, body, v.after)
            }
            _ => doc.variable_value(i, page).unwrap_or_default(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page with no match shows the same kind of value (first or last) from the nearest earlier
    /// page that has one, and nothing before the first (measured in InDesign 2026).
    #[test]
    fn a_page_without_a_match_shows_the_first_or_last_of_the_nearest_earlier_page() {
        let mut pages = BTreeMap::new();
        pages.insert(1, ("Alpha".to_string(), "Gamma".to_string()));
        pages.insert(4, ("Delta".to_string(), "Zeta".to_string()));
        let index = RunningIndex { map: HashMap::from([(("H".to_string(), false), pages)]) };
        let at = |use_, page| index.value("H", false, use_, page);
        assert_eq!((at(Use::FirstOnPage, 1), at(Use::LastOnPage, 1)), ("Alpha".into(), "Gamma".into()));
        for page in [2, 3] {
            assert_eq!((at(Use::FirstOnPage, page), at(Use::LastOnPage, page)), ("Alpha".into(), "Gamma".into()), "page {page}");
        }
        assert_eq!((at(Use::FirstOnPage, 4), at(Use::LastOnPage, 4)), ("Delta".into(), "Zeta".into()));
        assert_eq!((at(Use::FirstOnPage, 5), at(Use::LastOnPage, 5)), ("Delta".into(), "Zeta".into()));
        assert_eq!((at(Use::FirstOnPage, 0), at(Use::LastOnPage, 0)), (String::new(), String::new()));
        assert_eq!(index.value("Other", false, Use::FirstOnPage, 2), "");
    }

    /// With nothing to show, a running header has no text before and after it either.
    #[test]
    fn a_running_header_with_nothing_to_show_shows_no_text_around_it() {
        use designcraft_doc::{build::NewDocument, vars::TextVariable};
        let mut d = Document::new(&NewDocument::default());
        let mut v = TextVariable::new("Head", VarKind::RunningHeader { style: "H".into(), use_: Use::FirstOnPage, character: false });
        v.before = "<".into();
        v.after = ">".into();
        d.text_variables = vec![v];
        let mut pages = BTreeMap::new();
        pages.insert(1, ("Alpha".to_string(), "Alpha".to_string()));
        let index = RunningIndex { map: HashMap::from([(("H".to_string(), false), pages)]) };
        let shown = |page| values_shown(&d, Some(page), false, Some(&index));
        assert_eq!(shown(0), [String::new()], "before the first heading");
        assert_eq!(shown(1), ["<Alpha>".to_string()]);
        assert_eq!(shown(3), ["<Alpha>".to_string()], "carried over");
    }
}
