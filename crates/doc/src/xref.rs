//! Text anchors and cross-references (Type › Hyperlinks & Cross-References).
//!
//! A text anchor is a zero-width [`ANCHOR_MARK`] character; the story's [`Story::anchors`] holds
//! one [`TextAnchor`] per mark in text order (like footnotes). A cross-reference is an
//! [`XREF_MARK`] character with one [`CrossRef`] per mark in [`Story::xrefs`]; it shows text
//! generated from its format (paragraph text, page number, …) and is resolved at composition, so
//! it never goes stale (InDesign's cross-references need Update Cross-References).
//!
//! Anchor ids are document-unique: `story id << 24 | n` when created, kept when text moves.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::Document;
use crate::ids::StoryId;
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

/// A cross-reference format: building blocks between literal text, with an optional format-wide
/// character style and optional per-component `<cs name="Style">…</cs>` spans.
///
/// Blocks: `<fullPara />`, `<paraText />` (without the list number), `<paraNum />`,
/// `<pageNum />`, `<txtAnchrName />`, `<chapNum />`, `<fileName />`,
/// `<partialPara delim="x" includeDelim="false" />`, `<cs name="Style">…</cs>`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XrefFormat {
    pub name: String,
    pub definition: String,
    /// Optional character style applied to the entire cross-reference (`None` = inherit surrounding text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub char_style: Option<String>,
}

/// One run of expanded cross-reference text, with its ordered character-style layers
/// (outermost to innermost, after any explicit `[None]` reset; empty inherits surrounding text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XrefSpan {
    pub text: String,
    pub char_styles: Vec<String>,
}

/// Normalize a cross-reference character style name (`None` for blank or `[None]`, preserving spaces in valid names).
pub fn normalize_char_style(style: Option<&str>) -> Option<String> {
    style.filter(|s| !s.trim().is_empty() && *s != crate::NO_CHAR_STYLE).map(str::to_owned)
}

/// Escape an attribute value for a cross-reference building-block tag (e.g. `<cs name="…">`).
pub fn escape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

/// Decode attribute escapes written by [`escape_attr`], leaving unknown `&…` sequences literal.
pub fn unescape_attr(value: &str) -> String {
    if !value.contains('&') {
        return value.to_owned();
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if let Some(after) = tail.strip_prefix("&quot;") {
            out.push('"');
            rest = after;
        } else if let Some(after) = tail.strip_prefix("&amp;") {
            out.push('&');
            rest = after;
        } else if let Some(after) = tail.strip_prefix("&lt;") {
            out.push('<');
            rest = after;
        } else if let Some(after) = tail.strip_prefix("&gt;") {
            out.push('>');
            rest = after;
        } else {
            out.push('&');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Format an opening `<cs name="…">` tag with the character style name properly escaped.
pub fn cs_open_tag(style: &str) -> String {
    format!("<cs name=\"{}\">", escape_attr(style))
}

pub fn default_formats() -> Vec<XrefFormat> {
    let f = |name: &str, definition: &str| XrefFormat { name: name.into(), definition: definition.into(), char_style: None };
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

/// Expand a format definition to plain text (character-style tags are stripped).
pub fn expand(definition: &str, v: &XrefValues) -> String {
    expand_within(definition, v, usize::MAX).unwrap_or_default()
}

/// [`expand`], giving up (`None`) once the text is over `max` bytes.
pub fn expand_within(definition: &str, v: &XrefValues, max: usize) -> Option<String> {
    let spans = expand_styled_within(definition, None, v, max)?;
    let total: usize = spans.iter().map(|s| s.text.len()).sum();
    let mut out = String::with_capacity(total);
    for s in spans {
        out.push_str(&s.text);
    }
    Some(out)
}

/// Expand a format definition into styled runs, with `default_style` beneath any `<cs name="…">…</cs>` spans.
pub fn expand_styled(definition: &str, default_style: Option<&str>, v: &XrefValues) -> Vec<XrefSpan> {
    expand_styled_within(definition, default_style, v, usize::MAX).unwrap_or_default()
}

/// Compute the ordered style layers active at the top of `style_stack`: everything after the last
/// explicit `None` (`[None]` reset) is layered from outermost to innermost.
fn active_styles(style_stack: &[Option<String>]) -> Vec<String> {
    let start = style_stack.iter().rposition(Option::is_none).map_or(0, |k| k + 1);
    let mut out = Vec::with_capacity(style_stack.len().saturating_sub(start));
    for s in style_stack[start..].iter().flatten() {
        if out.last() != Some(s) {
            out.push(s.clone());
        }
    }
    out
}

/// [`expand_styled`], giving up (`None`) once the total text is over `max` bytes.
pub fn expand_styled_within(definition: &str, default_style: Option<&str>, v: &XrefValues, max: usize) -> Option<Vec<XrefSpan>> {
    const MAX_STYLE_DEPTH: usize = 32;
    let mut spans: Vec<XrefSpan> = Vec::new();
    let mut style_stack: Vec<Option<String>> = vec![normalize_char_style(default_style)];
    let mut total: usize = 0;
    let mut prev = ' ';
    let mut rest = definition;
    let mut push = |chunk: &str, styles: &[String]| -> bool { push_styled_chunk(&mut spans, &mut total, &mut prev, styles, chunk, max) };

    while let Some(i) = rest.find('<') {
        let cur = active_styles(&style_stack);
        if !push(&rest[..i], &cur) {
            return None;
        }
        let Some(j) = tag_end(&rest[i..]) else {
            if !push(&rest[i..], &cur) {
                return None;
            }
            rest = "";
            break;
        };
        let raw_tag = rest[i + 1..i + j].trim();
        if let Some(closing) = raw_tag.strip_prefix('/') {
            let close_name = closing.split_whitespace().next().unwrap_or("");
            if close_name == "cs" {
                if style_stack.len() > 1 {
                    style_stack.pop();
                }
            } else if !push(&rest[i..i + j + 1], &cur) {
                return None;
            }
            rest = &rest[i + j + 1..];
            continue;
        }
        let self_closing = raw_tag.ends_with('/');
        let tag = raw_tag.trim_end_matches('/').trim();
        let name = tag.split_whitespace().next().unwrap_or("");
        let ok = match name {
            "cs" => {
                if !self_closing && style_stack.len() < MAX_STYLE_DEPTH {
                    let next = normalize_char_style(attr_unescaped(tag, "name").as_deref());
                    style_stack.push(next);
                }
                true
            }
            "fullPara" => {
                if !v.para_num.is_empty() {
                    push(&v.para_num, &cur) && push(" ", &cur) && push(&v.para, &cur)
                } else {
                    push(&v.para, &cur)
                }
            }
            "paraText" => push(&v.para, &cur),
            "paraNum" => push(&v.para_num, &cur),
            "pageNum" => push(&v.page, &cur),
            "txtAnchrName" => push(&v.anchor_name, &cur),
            "chapNum" => push(&v.chapter, &cur),
            "fileName" => push(&v.file_name, &cur),
            "partialPara" => {
                let delim = attr(tag, "delim").unwrap_or_default();
                let include = attr(tag, "includeDelim").is_some_and(|x| x == "true");
                let slice = match (!delim.is_empty()).then(|| v.para.find(&delim)).flatten() {
                    Some(k) => &v.para[..if include { k + delim.len() } else { k }],
                    None => &v.para,
                };
                push(slice, &cur)
            }
            _ => push(&rest[i..i + j + 1], &cur),
        };
        if !ok {
            return None;
        }
        rest = &rest[i + j + 1..];
    }
    let cur = active_styles(&style_stack);
    if !push(rest, &cur) {
        return None;
    }
    Some(spans)
}

/// Update `<cs name="…">` tags in `definition` when character style `from` is renamed to `to`
/// (or deleted, when `to` is `[None]` or empty, which removes the matching `<cs>`/`</cs>` pair).
pub fn rename_char_style(definition: &mut String, from: &str, to: &str) {
    if !definition.contains("<cs") {
        return;
    }
    let remove = to.is_empty() || to == crate::NO_CHAR_STYLE;
    let mut out = String::with_capacity(definition.len());
    let mut stripped_stack: Vec<bool> = Vec::new();
    let mut rest = definition.as_str();
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some(j) = tag_end(&rest[i..]) else {
            out.push_str(&rest[i..]);
            rest = "";
            break;
        };
        let raw_slice = &rest[i..i + j + 1];
        let raw_tag = rest[i + 1..i + j].trim();
        if let Some(closing) = raw_tag.strip_prefix('/')
            && closing.split_whitespace().next() == Some("cs")
        {
            let stripped = stripped_stack.pop().unwrap_or(false);
            if !stripped {
                out.push_str(raw_slice);
            }
        } else {
            let self_closing = raw_tag.ends_with('/');
            let tag = raw_tag.trim_end_matches('/').trim();
            if tag.split_whitespace().next() == Some("cs") && !self_closing {
                let matched = attr_unescaped(tag, "name").as_deref() == Some(from);
                if matched && remove {
                    stripped_stack.push(true);
                } else {
                    stripped_stack.push(false);
                    if matched {
                        out.push_str(&cs_open_tag(to));
                    } else {
                        out.push_str(raw_slice);
                    }
                }
            } else {
                out.push_str(raw_slice);
            }
        }
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    *definition = out;
}

/// Append `chunk` to `spans` with typographic quotes, enforcing the `max` byte budget.
fn push_styled_chunk(spans: &mut Vec<XrefSpan>, total: &mut usize, prev: &mut char, styles: &[String], chunk: &str, max: usize) -> bool {
    if chunk.is_empty() {
        return true;
    }
    let mut transformed = String::with_capacity(chunk.len());
    for c in chunk.chars() {
        let emitted = match c {
            '"' if prev.is_whitespace() || matches!(*prev, '(' | '[') => '\u{201C}',
            '"' => '\u{201D}',
            c => c,
        };
        *prev = c;
        let next = total.saturating_add(emitted.len_utf8());
        if next > max {
            return false;
        }
        *total = next;
        transformed.push(emitted);
    }
    if let Some(last) = spans.last_mut().filter(|s| s.char_styles == styles) {
        last.text.push_str(&transformed);
    } else {
        spans.push(XrefSpan { text: transformed, char_styles: styles.to_vec() });
    }
    true
}

/// Byte index of the `>` that ends the tag starting at `s`, skipping quoted attribute values.
/// An unterminated quote falls back to the first `>`, so only that malformed tag is affected.
pub fn tag_end(s: &str) -> Option<usize> {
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

/// Extract raw `key="…"` from a cross-reference building-block tag (preserving literal delimiters).
pub fn attr(tag: &str, key: &str) -> Option<String> {
    let k = tag.find(&format!("{key}=\""))? + key.len() + 2;
    let e = tag[k..].find('"')?;
    Some(tag[k..k + e].to_string())
}

/// Extract and unescape `key="…"` from a cross-reference tag written with [`escape_attr`] (such as `<cs name="…">`).
pub fn attr_unescaped(tag: &str, key: &str) -> Option<String> {
    attr(tag, key).map(|v| unescape_attr(&v))
}

impl Story {
    fn marks_before(&self, mark: char, pos: usize) -> usize {
        let pos = crate::story::floor_char_boundary(&self.text, pos);
        self.text[..pos].matches(mark).count()
    }

    /// Byte offset of an anchor's mark.
    pub fn anchor_pos(&self, id: u64) -> Option<usize> {
        let k = self.anchors.iter().position(|a| a.id == id)?;
        self.text.match_indices(ANCHOR_MARK).nth(k).map(|(i, _)| i)
    }

    /// The cross-reference whose mark is at byte `pos`.
    pub fn xref_at(&self, pos: usize) -> Option<&CrossRef> {
        if !self.text[pos.min(self.text.len())..].starts_with(XREF_MARK) {
            return None;
        }
        self.xrefs.get(self.marks_before(XREF_MARK, pos)).map(|x| &**x)
    }

    fn next_anchor_id(&self) -> u64 {
        let base = self.id.0 << 24;
        self.anchors.iter().filter(|a| a.id >> 24 == self.id.0).map(|a| a.id + 1).max().unwrap_or(base + 1).max(base + 1)
    }

    /// Insert a text anchor at `pos`. Returns its id.
    pub fn insert_anchor(&mut self, pos: usize, name: &str) -> u64 {
        let pos = crate::story::floor_char_boundary(&self.text, pos.min(self.len()));
        self.insert(pos, &ANCHOR_MARK.to_string());
        let k = self.marks_before(ANCHOR_MARK, pos);
        let a = Arc::make_mut(&mut self.anchors[k]);
        a.name = name.to_string();
        a.id
    }

    /// Insert a cross-reference at `pos` (replacing nothing).
    pub fn insert_xref(&mut self, pos: usize, xref: CrossRef) {
        let pos = crate::story::floor_char_boundary(&self.text, pos.min(self.len()));
        self.insert(pos, &XREF_MARK.to_string());
        let k = self.marks_before(XREF_MARK, pos);
        self.xrefs[k] = Arc::new(xref);
    }

    /// Keep anchor/xref lists in step with an insertion of `text` at `pos` (before it happens).
    pub(crate) fn marks_inserted(&mut self, pos: usize, text: &str) {
        let n = text.matches(ANCHOR_MARK).count();
        if n > 0 {
            let k = self.marks_before(ANCHOR_MARK, pos);
            for i in 0..n {
                let id = self.next_anchor_id();
                self.anchors.insert(k + i, Arc::new(TextAnchor { id, name: format!("Anchor {}", id & 0xFF_FFFF) }));
            }
        }
        let n = text.matches(XREF_MARK).count();
        if n > 0 {
            let k = self.marks_before(XREF_MARK, pos);
            for i in 0..n {
                self.xrefs.insert(k + i, Arc::new(CrossRef::default()));
            }
        }
        let n = text.matches(crate::index::INDEX_MARK).count();
        if n > 0 {
            let k = self.marks_before(crate::index::INDEX_MARK, pos);
            for i in 0..n {
                self.index_refs.insert(k + i, Arc::new(crate::index::IndexRef::default()));
            }
        }
        let n = text.matches(crate::endnotes::NOTE_MARK).count();
        if n > 0 {
            let k = self.marks_before(crate::endnotes::NOTE_MARK, pos);
            for i in 0..n {
                let id = self.editorial.iter().map(|x| x.id).max().unwrap_or(0) + 1;
                self.editorial.insert((k + i).min(self.editorial.len()), Arc::new(crate::endnotes::EditorialNote { id, ..Default::default() }));
            }
        }
        let n = text.matches(crate::anchored::OBJECT_MARK).count();
        if n > 0 {
            let k = self.marks_before(crate::anchored::OBJECT_MARK, pos);
            for i in 0..n {
                self.objects.insert(k + i, Arc::new(crate::anchored::AnchoredObject::default()));
            }
        }
    }

    /// Insert an index page reference at `pos`.
    pub fn insert_index_ref(&mut self, pos: usize, r: crate::index::IndexRef) {
        let pos = crate::story::floor_char_boundary(&self.text, pos.min(self.len()));
        self.insert(pos, &crate::index::INDEX_MARK.to_string());
        let k = self.marks_before(crate::index::INDEX_MARK, pos);
        self.index_refs[k] = Arc::new(r);
    }

    /// Keep anchor/xref lists in step with a deletion of `a..b` (before it happens).
    pub(crate) fn marks_deleted(&mut self, a: usize, b: usize) {
        for mark in [ANCHOR_MARK, XREF_MARK, crate::index::INDEX_MARK, crate::anchored::OBJECT_MARK, crate::endnotes::NOTE_MARK] {
            let n = self.text[a..b].matches(mark).count();
            if n == 0 {
                continue;
            }
            let k = self.marks_before(mark, a);
            if mark == ANCHOR_MARK {
                self.anchors.drain(k..(k + n).min(self.anchors.len()));
            } else if mark == XREF_MARK {
                self.xrefs.drain(k..(k + n).min(self.xrefs.len()));
            } else if mark == crate::index::INDEX_MARK {
                self.index_refs.drain(k..(k + n).min(self.index_refs.len()));
            } else if mark == crate::endnotes::NOTE_MARK {
                self.editorial.drain(k..(k + n).min(self.editorial.len()));
            } else {
                let removed: std::collections::HashSet<_> = self.objects[k..(k + n).min(self.objects.len())].iter().map(|o| o.item.id).collect();
                self.objects.drain(k..(k + n).min(self.objects.len()));
                // A deleted caption cannot remain referenced by an image in this story.
                for obj in &mut self.objects {
                    if obj.caption_id.is_some_and(|id| removed.contains(&id)) {
                        std::sync::Arc::make_mut(obj).caption_id = None;
                    }
                }
            }
        }
    }

    /// Make the lists match the marks after wholesale text changes.
    pub fn fix_marks(&mut self) {
        let n = self.text.matches(ANCHOR_MARK).count();
        while self.anchors.len() > n {
            self.anchors.pop();
        }
        while self.anchors.len() < n {
            let id = self.next_anchor_id();
            self.anchors.push(Arc::new(TextAnchor { id, name: format!("Anchor {}", id & 0xFF_FFFF) }));
        }
        let n = self.text.matches(XREF_MARK).count();
        self.xrefs.truncate(n);
        while self.xrefs.len() < n {
            self.xrefs.push(Arc::new(CrossRef::default()));
        }
        let n = self.text.matches(crate::index::INDEX_MARK).count();
        self.index_refs.truncate(n);
        while self.index_refs.len() < n {
            self.index_refs.push(Arc::new(crate::index::IndexRef::default()));
        }
        let n = self.text.matches(crate::endnotes::NOTE_MARK).count();
        self.editorial.truncate(n);
        while self.editorial.len() < n {
            let id = self.editorial.iter().map(|x| x.id).max().unwrap_or(0) + 1;
            self.editorial.push(Arc::new(crate::endnotes::EditorialNote { id, ..Default::default() }));
        }
        let n = self.text.matches(crate::anchored::OBJECT_MARK).count();
        self.objects.truncate(n);
        while self.objects.len() < n {
            self.objects.push(Arc::new(crate::anchored::AnchoredObject::default()));
        }
    }

    pub(crate) fn check_marks(&self) -> Result<(), String> {
        let (a, x) = (self.text.matches(ANCHOR_MARK).count(), self.text.matches(XREF_MARK).count());
        if a != self.anchors.len() || x != self.xrefs.len() {
            return Err(format!("story {}: {a} anchor / {x} xref marks for {} anchors / {} xrefs", self.id.0, self.anchors.len(), self.xrefs.len()));
        }
        let o = self.text.matches(crate::anchored::OBJECT_MARK).count();
        if o != self.objects.len() {
            return Err(format!("story {}: {o} object marks for {} anchored objects", self.id.0, self.objects.len()));
        }
        let e = self.text.matches(crate::endnotes::NOTE_MARK).count();
        if e != self.editorial.len() {
            return Err(format!("story {}: {e} note marks for {} notes", self.id.0, self.editorial.len()));
        }
        let i = self.text.matches(crate::index::INDEX_MARK).count();
        if i != self.index_refs.len() {
            return Err(format!("story {}: {i} index marks for {} references", self.id.0, self.index_refs.len()));
        }
        Ok(())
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
    /// shown.
    pub fn drop_generated_xref_text(&mut self) {
        let generated: Vec<(StoryId, usize)> = self
            .stories
            .iter()
            .flat_map(|(sid, st)| st.xrefs.iter().enumerate().map(move |(k, x)| (*sid, k, x)))
            .filter(|(_, _, x)| x.text.as_ref().is_some_and(|t| self.generated_xref_text(x.target, &x.format).as_ref() == Some(t)))
            .map(|(sid, k, _)| (sid, k))
            .collect();
        for (sid, k) in generated {
            if let Some(x) = self.story_mut(sid).and_then(|st| st.xrefs.get_mut(k)) {
                let x = Arc::make_mut(x);
                x.text = None;
                x.page = None;
            }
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
            let k = st.marks_before(ANCHOR_MARK, r.start);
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
    let t: String =
        s.chars().filter(|c| !('\u{E000}'..='\u{E1FF}').contains(c)).map(|c| if c == '\t' || c == '\u{2028}' { ' ' } else { c }).collect();
    t.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn expand_styled_layers_styles_resets_none_and_preserves_quotes_and_spaces() {
        let v = XrefValues { para: "Intro".into(), page: "7".into(), ..Default::default() };
        let def = "\"<cs name=\"Italic\"><paraText /></cs>\" on <cs name=\"[None]\">plain</cs> <cs name=\"Bold\">page <pageNum /></cs>";
        let spans = expand_styled(def, Some("Base"), &v);
        assert_eq!(
            spans,
            vec![
                XrefSpan { text: "\u{201C}".into(), char_styles: vec!["Base".into()] },
                XrefSpan { text: "Intro".into(), char_styles: vec!["Base".into(), "Italic".into()] },
                XrefSpan { text: "\u{201D} on ".into(), char_styles: vec!["Base".into()] },
                XrefSpan { text: "plain".into(), char_styles: vec![] },
                XrefSpan { text: " ".into(), char_styles: vec!["Base".into()] },
                XrefSpan { text: "page 7".into(), char_styles: vec!["Base".into(), "Bold".into()] },
            ]
        );
        // Nested <cs> layers accumulate and restore outer layers on </cs>.
        let nested = expand_styled("<cs name=\"Outer\"><cs name=\"Inner\">x</cs>y</cs>", None, &v);
        assert_eq!(
            nested,
            vec![
                XrefSpan { text: "x".into(), char_styles: vec!["Outer".into(), "Inner".into()] },
                XrefSpan { text: "y".into(), char_styles: vec!["Outer".into()] },
            ]
        );
        // Double quotes, ampersands, and trailing spaces in style names survive encoding/decoding.
        let quoted_name = "Big \"Emph\" & Co ";
        let quoted_def = format!("{}<paraText /></cs>", cs_open_tag(quoted_name));
        let quoted_spans = expand_styled(&quoted_def, Some("Trail "), &v);
        assert_eq!(quoted_spans, vec![XrefSpan { text: "Intro".into(), char_styles: vec!["Trail ".into(), quoted_name.into()] }]);
        // Existing partialPara delimiters stay literal (not HTML-entity decoded).
        let lit = XrefValues { para: "A&B&amp;C".into(), ..Default::default() };
        assert_eq!(expand("<partialPara delim=\"&amp;\" includeDelim=\"false\" />", &lit), "A&B");
        // Plain expansion strips character-style tags while preserving typographic quotes.
        assert_eq!(expand(def, &v), "\u{201C}Intro\u{201D} on plain page 7");
        // Stray closing tag and deep nesting stay safe and respect the byte budget.
        assert_eq!(expand("a </cs> b", &v), "a  b");
        let deep = format!("{}ok{}", "<cs name=\"A\">".repeat(64), "</cs>".repeat(64));
        assert_eq!(expand(&deep, &v), "ok");
        assert!(expand_styled_within(def, None, &v, 5).is_none());
    }

    #[test]
    fn rename_char_style_updates_escaped_names_and_unwraps_deleted_tags() {
        let mut def = "<cs name=\"Emph \"><paraText /></cs> <cs name=\"Keep\"><cs name=\"Emph \"><pageNum /></cs></cs>".to_string();
        rename_char_style(&mut def, "Emph ", "Big \"Italic\" & Co");
        assert_eq!(
            def,
            "<cs name=\"Big &quot;Italic&quot; &amp; Co\"><paraText /></cs> <cs name=\"Keep\"><cs name=\"Big &quot;Italic&quot; &amp; Co\"><pageNum /></cs></cs>"
        );
        rename_char_style(&mut def, "Big \"Italic\" & Co", crate::NO_CHAR_STYLE);
        assert_eq!(def, "<paraText /> <cs name=\"Keep\"><pageNum /></cs>");
    }
}
