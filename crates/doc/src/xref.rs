//! Text anchors and cross-references (Type › Hyperlinks & Cross-References).
//!
//! A text anchor is a zero-width [`ANCHOR_MARK`] character; the story's [`Story::anchors`] holds
//! one [`TextAnchor`] per mark in text order (like footnotes). A cross-reference is an
//! [`XREF_MARK`] character with one [`CrossRef`] per mark in [`Story::xrefs`]; it shows text
//! generated from its format (paragraph text, page number, …) and is resolved at composition, so
//! it never goes stale (InDesign's cross-references need Update Cross-References).
//!
//! Anchor ids are document-unique: `story id << 24 | n` when created, kept when text moves.

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::Document;
use crate::ids::StoryId;
use crate::marks::{AnchorKind, XrefKind};
use crate::story::Story;

/// A text anchor (destination of cross-references and hyperlinks).
pub const ANCHOR_MARK: char = '\u{E00B}';
/// A cross-reference source (generated text).
pub const XREF_MARK: char = '\u{E00C}';

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextAnchor {
    pub id: u64,
    /// Shown in the Hyperlinks panel; paragraph destinations get a generated name.
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrossRef {
    /// The destination anchor (0 = unresolved, e.g. pasted without its destination).
    pub target: u64,
    /// Name of the format in [`Document::xref_formats`].
    pub format: String,
    /// Text typed over the generated text (InDesign keeps a cross-reference's edited text until
    /// it is updated): shown as is, except that each `<pageNum />` shows the destination's page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The page last shown (for edited text whose destination is gone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

/// The `<pageNum />` building block, as it appears in [`CrossRef::text`].
pub const PAGE_NUM_BLOCK: &str = "<pageNum />";

/// Edited cross-reference text with its page numbers filled in (quotes kept as typed).
pub fn expand_edited(text: &str, page: &str) -> String {
    text.replace(PAGE_NUM_BLOCK, page)
}

/// A cross-reference format: building blocks between literal text.
///
/// Blocks: `<fullPara />`, `<paraText />` (without the list number), `<paraNum />`,
/// `<pageNum />`, `<txtAnchrName />`, `<chapNum />`, `<fileName />`,
/// `<partialPara delim="x" includeDelim="false" />`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XrefFormat {
    pub name: String,
    pub definition: String,
}

pub fn default_formats() -> Vec<XrefFormat> {
    let f = |name: &str, definition: &str| XrefFormat { name: name.into(), definition: definition.into() };
    vec![
        f("Full Paragraph & Page Number", "\"<fullPara />\" on page <pageNum />"),
        f("Full Paragraph", "\"<fullPara />\""),
        f("Paragraph Text & Page Number", "\"<paraText />\" on page <pageNum />"),
        f("Paragraph Text", "\"<paraText />\""),
        f("Paragraph Number & Page Number", "<paraNum /> on page <pageNum />"),
        f("Paragraph Number", "<paraNum />"),
        f("Text Anchor Name & Page Number", "\"<txtAnchrName />\" on page <pageNum />"),
        f("Text Anchor Name", "\"<txtAnchrName />\""),
        f("Page Number", "page <pageNum />"),
        f("Partial Paragraph & Page Number", "\"<partialPara delim=\":\" includeDelim=\"false\" />\" on page <pageNum />"),
        f("Partial Paragraph", "\"<partialPara delim=\":\" includeDelim=\"false\" />\""),
    ]
}

/// Values a format can show for one destination.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct XrefValues {
    pub para: String,
    pub para_num: String,
    pub page: String,
    pub anchor_name: String,
    pub chapter: String,
    pub file_name: String,
}

/// Expand a format definition.
pub fn expand(definition: &str, v: &XrefValues) -> String {
    expand_within(definition, v, usize::MAX).unwrap_or_default()
}

/// [`expand`], giving up (`None`) once the text is over `max` bytes.
pub fn expand_within(definition: &str, v: &XrefValues, max: usize) -> Option<String> {
    let mut out = String::new();
    let mut rest = definition;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some(j) = tag_end(&rest[i..]) else {
            out.push_str(&rest[i..]);
            rest = "";
            break;
        };
        let tag = rest[i + 1..i + j].trim().trim_end_matches('/').trim();
        let name = tag.split_whitespace().next().unwrap_or("");
        match name {
            "fullPara" => {
                if !v.para_num.is_empty() {
                    out.push_str(&v.para_num);
                    out.push(' ');
                }
                out.push_str(&v.para);
            }
            "paraText" => out.push_str(&v.para),
            "paraNum" => out.push_str(&v.para_num),
            "pageNum" => out.push_str(&v.page),
            "txtAnchrName" => out.push_str(&v.anchor_name),
            "chapNum" => out.push_str(&v.chapter),
            "fileName" => out.push_str(&v.file_name),
            "partialPara" => {
                let delim = attr(tag, "delim").unwrap_or_default();
                let include = attr(tag, "includeDelim").is_some_and(|x| x == "true");
                match (!delim.is_empty()).then(|| v.para.find(&delim)).flatten() {
                    Some(k) => out.push_str(&v.para[..if include { k + delim.len() } else { k }]),
                    None => out.push_str(&v.para),
                }
            }
            _ => out.push_str(&rest[i..i + j + 1]),
        }
        rest = &rest[i + j + 1..];
        if out.len() > max {
            return None;
        }
    }
    out.push_str(rest);
    Some(typographic_quotes(&out)).filter(|s| s.len() <= max)
}

/// Byte index of the `>` that ends the tag starting at `s`, skipping quoted attribute values.
/// An unterminated quote falls back to the first `>`, so only that malformed tag is affected.
fn tag_end(s: &str) -> Option<usize> {
    let mut in_quote = false;
    for (k, c) in s.char_indices() {
        match c {
            '"' => in_quote = !in_quote,
            '>' if !in_quote => return Some(k),
            _ => {}
        }
    }
    s.find('>')
}

/// Straight double quotes in format text become typographer's quotes.
fn typographic_quotes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev = ' ';
    for c in s.chars() {
        out.push(match c {
            '"' if prev.is_whitespace() || matches!(prev, '(' | '[') => '\u{201C}',
            '"' => '\u{201D}',
            c => c,
        });
        prev = c;
    }
    out
}

fn attr(tag: &str, key: &str) -> Option<String> {
    let k = tag.find(&format!("{key}=\""))? + key.len() + 2;
    let e = tag[k..].find('"')?;
    Some(tag[k..k + e].to_string())
}

impl Story {
    /// Byte offset of an anchor's mark.
    pub fn anchor_pos(&self, id: u64) -> Option<usize> {
        let k = self.anchors.iter().position(|a| a.id == id)?;
        self.point_pos::<AnchorKind>(k)
    }

    /// The cross-reference whose mark is at byte `pos`.
    pub fn xref_at(&self, pos: usize) -> Option<&CrossRef> {
        self.point_at::<XrefKind>(pos)
    }

    pub(crate) fn next_anchor_id(&self) -> u64 {
        let base = self.id.0 << 24;
        self.anchors.iter().filter(|a| a.id >> 24 == self.id.0).map(|a| a.id + 1).max().unwrap_or(base + 1).max(base + 1)
    }

    /// Give the anchors just inserted at `pos` from `src` ids above every id in `src` where one
    /// took an id `src` holds. After a cut the copied anchors are gone, so the ids made for the new
    /// markers can be theirs again, and a reference to a cut anchor would find the paste.
    pub(crate) fn renumber_pasted_anchors(&mut self, pos: usize, src: &Story) {
        let m = src.text.matches(ANCHOR_MARK).count();
        if m == 0 {
            return;
        }
        let copied: std::collections::HashSet<u64> = src.anchors.iter().map(|a| a.id).collect();
        let first = self.point_index_before::<AnchorKind>(pos).min(self.anchors.len());
        let end = (first + m).min(self.anchors.len());
        if !self.anchors[first..end].iter().any(|a| copied.contains(&a.id)) {
            return;
        }
        let above = copied.iter().filter(|id| *id >> 24 == self.id.0).map(|id| id + 1).max().unwrap_or(0);
        let mut next = self.next_anchor_id().max(above);
        for a in &mut self.anchors[first..end] {
            if copied.contains(&a.id) {
                Arc::make_mut(a).id = next;
                next += 1;
            }
        }
    }

    /// Insert a text anchor at `pos`. Returns its id.
    pub fn insert_anchor(&mut self, pos: usize, name: &str) -> u64 {
        let pos = crate::story::floor_char_boundary(&self.text, pos);
        let fmt = self.insert_format_at(pos).clone();
        let k = self.insert_point_with::<AnchorKind>(pos, fmt, |blank| TextAnchor { name: name.to_string(), ..blank });
        self.anchors.get(k).map_or(0, |a| a.id)
    }

    /// Insert a cross-reference at `pos` (replacing nothing).
    pub fn insert_xref(&mut self, pos: usize, xref: CrossRef) {
        self.insert_point::<XrefKind>(pos, xref);
    }

    /// Insert an index page reference at `pos`.
    pub fn insert_index_ref(&mut self, pos: usize, r: crate::index::IndexRef) {
        self.insert_point::<crate::marks::IndexKind>(pos, r);
    }
}

impl Document {
    /// The text a cross-reference to `target` in `format` generates, with each page number as
    /// [`PAGE_NUM_BLOCK`] (the form saved text takes); `None` when the destination is gone.
    pub fn generated_xref_text(&self, target: u64, format: &str) -> Option<String> {
        let mut v = self.xref_values(target)?;
        v.page = PAGE_NUM_BLOCK.into();
        Some(expand(self.xref_format(format).map_or("<fullPara />", |f| f.definition.as_str()), &v))
    }

    /// Forget saved cross-reference text that is exactly what its format generates for its
    /// destination, so it is generated again (and follows edits to the destination). Any other
    /// saved text was typed over the generated text, or its destination is gone: it is kept as
    /// shown. Table cells at any depth and footnotes are read too; endnotes are not, since IDML
    /// import, which this is for, makes none.
    pub fn drop_generated_xref_text(&mut self) {
        // What a reference generates depends on its destination and format, not on the text it is in.
        let mut generated: HashMap<(u64, String), Option<String>> = HashMap::new();
        let mut changed: Vec<StoryId> = Vec::new();
        for (sid, story) in &self.stories {
            let mut any = false;
            story.for_each_text(&mut |st| {
                for x in &st.xrefs {
                    if x.text.is_some() {
                        let text = generated.entry((x.target, x.format.clone())).or_insert_with(|| self.generated_xref_text(x.target, &x.format));
                        any |= *text == x.text;
                    }
                }
            });
            if any {
                changed.push(*sid);
            }
        }
        for sid in changed {
            let Some(story) = self.story_mut(sid) else { continue };
            story.for_each_text_mut(&mut |st| {
                for x in &mut st.xrefs {
                    if x.text.is_some() && generated.get(&(x.target, x.format.clone())).is_some_and(|text| *text == x.text) {
                        let x = Arc::make_mut(x);
                        x.text = None;
                        x.page = None;
                    }
                }
            });
        }
    }

    /// (story, byte) of anchor `id`.
    pub fn find_anchor(&self, id: u64) -> Option<(StoryId, usize)> {
        if id == 0 {
            return None;
        }
        // Fast path: the story the id was created in.
        let home = StoryId(id >> 24);
        if let Some(p) = self.story(home).and_then(|s| s.anchor_pos(id)) {
            return Some((home, p));
        }
        self.stories.values().find_map(|s| s.anchor_pos(id).map(|p| (s.id, p)))
    }

    pub fn anchor(&self, id: u64) -> Option<&TextAnchor> {
        self.stories.values().find_map(|s| s.anchors.iter().find(|a| a.id == id).map(|a| &**a))
    }

    /// The anchor at the start of paragraph containing `pos` in `sid`, creating one if needed
    /// (cross-references to paragraphs point at such an anchor).
    pub fn paragraph_anchor(&mut self, sid: StoryId, pos: usize) -> Option<u64> {
        let st = self.story(sid)?;
        let pi = st.para_at(pos);
        let r = st.para_ranges()[pi].clone();
        if st.text[r.clone()].starts_with(ANCHOR_MARK) {
            let k = st.point_index_before::<AnchorKind>(r.start);
            return st.anchors.get(k).map(|a| a.id);
        }
        let name: String = clean(&st.text[r.clone()]).chars().take(40).collect();
        let st = self.story_mut(sid)?;
        Some(st.insert_anchor(r.start, &name))
    }

    /// Values for the paragraph holding anchor `id` (page left empty: it needs composition).
    pub fn xref_values(&self, id: u64) -> Option<XrefValues> {
        let cell = std::cell::OnceCell::new();
        self.xref_values_with(id, &|| cell.get_or_init(|| self.number_starts()))
    }

    /// [`Document::xref_values`] with `starts`, where document-wide numbering starts, for a caller
    /// that holds [`Document::number_starts`] already. It is asked for only when the destination
    /// is numbered in a list that continues across stories.
    pub fn xref_values_with<'s>(&self, id: u64, starts: &dyn Fn() -> &'s crate::numbering::NumberStarts) -> Option<XrefValues> {
        crate::generated::XrefTargets::new(self).values(id, starts)
    }

    pub fn xref_format(&self, name: &str) -> Option<&XrefFormat> {
        self.xref_formats.iter().find(|f| f.name == name)
    }
}

/// Paragraph text without markers, tabs and breaks.
pub fn clean(s: &str) -> String {
    let t: String = crate::marks::without_markers(s).map(|c| if c == '\t' || c == '\u{2028}' { ' ' } else { c }).collect();
    t.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::NewDocument;
    use crate::table::Table;

    #[test]
    fn gt_inside_quoted_attribute_does_not_end_tag() {
        let v = XrefValues { para: "Intro > the start".into(), ..Default::default() };
        assert_eq!(expand("<partialPara delim=\">\" includeDelim=\"false\" />|", &v), "Intro |");
    }

    #[test]
    fn unterminated_lt_still_gets_typographic_quotes() {
        let v = XrefValues { para: "Intro".into(), ..Default::default() };
        assert_eq!(expand("\"<paraText />\" <", &v), "\u{201C}Intro\u{201D} <");
    }

    #[test]
    fn unterminated_quote_only_affects_its_own_tag() {
        let v = XrefValues { para: "Intro > the start".into(), ..Default::default() };
        let out = expand("<x a=\"b> <fullPara />", &v);
        assert!(out.contains("Intro > the start"), "{out}");
    }

    #[test]
    fn edited_text_fills_in_its_page_numbers() {
        assert_eq!(expand_edited("p. <pageNum /> and <pageNum />", "4"), "p. 4 and 4");
    }

    #[test]
    fn formats_expand() {
        let v =
            XrefValues { para: "Intro: the start".into(), page: "7".into(), para_num: "2.".into(), anchor_name: "A".into(), ..Default::default() };
        let fs = default_formats();
        let get = |n: &str| expand(&fs.iter().find(|f| f.name == n).unwrap().definition, &v);
        assert_eq!(get("Full Paragraph & Page Number"), "\u{201C}2. Intro: the start\u{201D} on page 7");
        assert_eq!(get("Paragraph Text"), "\u{201C}Intro: the start\u{201D}");
        assert_eq!(get("Partial Paragraph"), "\u{201C}Intro\u{201D}");
        assert_eq!(get("Page Number"), "page 7");
        assert_eq!(get("Text Anchor Name"), "\u{201C}A\u{201D}");
        assert_eq!(expand("see <bogus /> x", &v), "see <bogus /> x");
    }

    #[test]
    fn marks_follow_edits() {
        let mut s = Story::with_text(StoryId(3), "Heading\nBody text.", Default::default());
        let a = s.insert_anchor(0, "Heading");
        assert_eq!(a >> 24, 3);
        s.insert_xref(13, CrossRef { target: a, format: "Page Number".into(), ..Default::default() });
        s.check().unwrap();
        assert_eq!(s.anchor_pos(a), Some(0));
        s.insert(0, "New ");
        assert_eq!(s.anchor_pos(a), Some(4));
        let x = s.text.find(XREF_MARK).unwrap();
        assert_eq!(s.xref_at(x).unwrap().target, a);
        s.delete(x..x + XREF_MARK.len_utf8());
        s.check().unwrap();
        assert!(s.xrefs.is_empty());
        s.delete(0..8);
        s.check().unwrap();
        assert!(s.anchors.is_empty());
    }

    /// A document whose second story holds `xref` in its own text, in a table cell, in a cell of a
    /// table nested in that cell, in a footnote and in a cell of a table in that footnote. `xref`
    /// is given the destination: the one paragraph of the first story.
    fn doc_with_xref_everywhere(xref: impl Fn(u64) -> CrossRef) -> (Document, StoryId, StoryId) {
        let mut d = Document::new(&NewDocument::default());
        let (dest, sid) = (StoryId(701), StoryId(702));
        d.stories.insert(dest, Arc::new(Story::with_text(dest, "Results", Default::default())));
        let target = d.paragraph_anchor(dest, 0).unwrap();
        let with_xref = |text: &str| {
            let mut st = Story::with_text(StoryId(0), text, Default::default());
            st.insert_xref(st.len(), xref(target));
            st
        };
        let table = |id: u64, text: Story| {
            let mut t = Table::new(id, 1, 1, 0, 0, 100.0);
            t.cells[0].text = text;
            t
        };
        let mut cell = with_xref("Cell ");
        cell.insert_table(cell.len(), table(901, with_xref("Nested ")));
        let mut story = Story { id: sid, ..with_xref("Story ") };
        let st = &mut story;
        let note = st.insert_note(st.len(), "", Default::default()).unwrap();
        let mut note_text = with_xref("Note ");
        note_text.insert_table(note_text.len(), table(902, with_xref("Note cell ")));
        st.note_mut(note).unwrap().text = note_text;
        st.insert_table(st.len(), table(900, cell));
        st.check().unwrap();
        d.stories.insert(sid, Arc::new(story));
        (d, dest, sid)
    }

    /// Every cross-reference in story `sid`, in the texts inside it too.
    fn all_xrefs(d: &Document, sid: StoryId) -> Vec<CrossRef> {
        let mut out = Vec::new();
        d.story(sid).unwrap().for_each_text(&mut |st| out.extend(st.xrefs.iter().map(|x| CrossRef::clone(x))));
        out
    }

    #[test]
    fn saved_text_the_format_generates_is_dropped_in_cells_and_footnotes_too() {
        let format = "Paragraph Text & Page Number";
        let (mut d, dest, sid) = doc_with_xref_everywhere(|target| CrossRef {
            target,
            format: format.into(),
            text: Some("\u{201C}Results\u{201D} on page <pageNum />".into()),
            page: Some("1".into()),
        });
        assert_eq!(all_xrefs(&d, sid).len(), 5);
        d.drop_generated_xref_text();
        for x in all_xrefs(&d, sid) {
            assert_eq!((&x.text, &x.page), (&None, &None));
        }
        // So each of them follows its destination.
        let end = d.story(dest).unwrap().len();
        d.story_mut(dest).unwrap().insert(end, " again");
        let starts = d.number_starts();
        let targets = crate::generated::XrefTargets::new(&d);
        for x in all_xrefs(&d, sid) {
            let shown = targets.shown(&x, Some("1"), &|| &starts, usize::MAX).unwrap();
            assert!(shown.contains("Results again"), "{shown}");
        }
    }

    #[test]
    fn saved_text_typed_over_or_without_its_destination_is_kept_in_every_text() {
        let typed = |target| CrossRef { target, format: "Paragraph Text".into(), text: Some("see the results".into()), page: Some("1".into()) };
        // What the format would generate, but for a destination that isn't there.
        let gone = |_| CrossRef { text: Some("\u{201C}Results\u{201D}".into()), ..typed(0) };
        for (mut d, _, sid) in [doc_with_xref_everywhere(typed), doc_with_xref_everywhere(gone)] {
            let before = all_xrefs(&d, sid);
            d.drop_generated_xref_text();
            assert_eq!(all_xrefs(&d, sid), before);
        }
    }

    /// One text may hold both kinds: each reference is judged by its own saved text.
    #[test]
    fn only_the_generated_text_is_dropped_within_one_cell() {
        let generated = "\u{201C}Results\u{201D}";
        let (mut d, _, sid) =
            doc_with_xref_everywhere(|target| CrossRef { target, format: "Paragraph Text".into(), text: Some(generated.into()), page: None });
        let cell = crate::CellAddr { table: 900, row: 0, col: 0 };
        let st = d.text_story_mut(sid, Some(cell)).unwrap();
        let typed = CrossRef { text: Some("see the results".into()), ..CrossRef::clone(&st.xrefs[0]) };
        st.insert_xref(0, typed);
        d.drop_generated_xref_text();
        let texts: Vec<_> = d.text_story(sid, Some(cell)).unwrap().xrefs.iter().map(|x| x.text.as_deref()).collect();
        assert_eq!(texts, [Some("see the results"), None]);
    }
}
