//! Story markers: private-use characters in story text that stand for something other than a
//! glyph.
//!
//! Point markers are one character each with one payload per character, kept on [`Story`] in one
//! list per kind in text order. A kind is described once by a [`PointKind`] impl, and
//! [`for_each_point_kind!`] lists the kinds, so the story's insert, delete, repair, check and
//! copy code handles every kind the same way.
//!
//! Adding a kind: a payload list on [`Story`] with
//! `#[serde(default, skip_serializing_if = "Vec::is_empty")]`, a private-use character in
//! U+E000..=U+E0FF that no other marker uses, a [`PointKind`] impl, and one line in
//! [`for_each_point_kind!`] and [`POINT_MARKS`].

use std::sync::Arc;

use crate::anchored::{AnchoredObject, OBJECT_MARK};
use crate::endnotes::{ENDNOTE_REF, EditorialNote, NOTE_MARK};
use crate::ids::{StoryId, next_local_id};
use crate::index::{INDEX_MARK, IndexRef};
use crate::notes::{FOOTNOTE_REF, Footnote};
use crate::selection::CellAddr;
use crate::story::{CharFormat, Story};
use crate::xref::{ANCHOR_MARK, CrossRef, TextAnchor, XREF_MARK};

/// A point-marker kind. Each kind is a zero-sized type; its payloads live on [`Story`].
pub trait PointKind: 'static {
    type Payload: Clone + PartialEq;
    /// The marker character.
    const CHAR: char;
    /// Lower-case name used in check errors and in `story.marks` results.
    const NAME: &'static str;
    fn list(st: &Story) -> &Vec<Arc<Self::Payload>>;
    fn list_mut(st: &mut Story) -> &mut Vec<Arc<Self::Payload>>;
    /// `n` payloads for marker characters that arrive without one (typed, raw insert, damaged
    /// file), with fresh ids where the kind has ids. Called once per batch, so id search stays linear.
    fn blanks(st: &Story, n: usize) -> Vec<Self::Payload>;
    /// A copied payload landing in a slot made by `blanks` (paste). Default: the copy as is.
    fn adopt(copied: &Self::Payload, blank: Self::Payload) -> Self::Payload {
        let _ = blank;
        copied.clone()
    }
    /// Payloads a deletion removed, so the story can drop links to them. Default: nothing.
    fn removed(_st: &mut Story, _gone: &[Arc<Self::Payload>]) {}
}

/// Called by [`for_each_point_kind!`] once per kind.
pub trait PointVisitor {
    fn visit<K: PointKind>(&mut self);
}

/// Call `visitor.visit::<K>()` for every point-marker kind, in [`POINT_MARKS`] order.
#[macro_export]
macro_rules! for_each_point_kind {
    ($visitor:expr) => {{
        let v = &mut $visitor;
        $crate::marks::PointVisitor::visit::<$crate::marks::FootnoteKind>(v);
        $crate::marks::PointVisitor::visit::<$crate::marks::EndnoteKind>(v);
        $crate::marks::PointVisitor::visit::<$crate::marks::EditorialKind>(v);
        $crate::marks::PointVisitor::visit::<$crate::marks::AnchorKind>(v);
        $crate::marks::PointVisitor::visit::<$crate::marks::XrefKind>(v);
        $crate::marks::PointVisitor::visit::<$crate::marks::IndexKind>(v);
        $crate::marks::PointVisitor::visit::<$crate::marks::ObjectKind>(v);
    }};
}

/// The point-marker characters, in [`for_each_point_kind!`] order.
pub const POINT_MARKS: [char; 7] = [FOOTNOTE_REF, ENDNOTE_REF, NOTE_MARK, ANCHOR_MARK, XREF_MARK, INDEX_MARK, OBJECT_MARK];

/// The point-marker kind name for a marker character (see [`PointKind::NAME`]).
pub fn point_kind_name(c: char) -> Option<&'static str> {
    struct Name(char, Option<&'static str>);
    impl PointVisitor for Name {
        fn visit<K: PointKind>(&mut self) {
            if K::CHAR == self.0 {
                self.1 = Some(K::NAME);
            }
        }
    }
    let mut v = Name(c, None);
    for_each_point_kind!(v);
    v.1
}

/// Whether `c` is a story marker character: a point marker, a table anchor, a text variable,
/// a page number or a break character (the private-use block U+E000..=U+E1FF).
pub fn is_story_marker(c: char) -> bool {
    ('\u{E000}'..='\u{E1FF}').contains(&c)
}

/// Whether `c` is a story marker that stands for itself: a page number, a section marker, a
/// break or an indent character. Typing or Change to puts one in as it is.
pub fn is_standalone_marker(c: char) -> bool {
    use crate::story::{
        COLUMN_BREAK, EVEN_PAGE_BREAK, FRAME_BREAK, INDENT_HERE, NEXT_PAGE_NUMBER, ODD_PAGE_BREAK, PAGE_BREAK, PAGE_NUMBER, PREV_PAGE_NUMBER,
        RIGHT_INDENT_TAB, SECTION_MARKER,
    };
    matches!(
        c,
        PAGE_NUMBER
            | SECTION_MARKER
            | COLUMN_BREAK
            | FRAME_BREAK
            | PAGE_BREAK
            | INDENT_HERE
            | RIGHT_INDENT_TAB
            | NEXT_PAGE_NUMBER
            | PREV_PAGE_NUMBER
            | ODD_PAGE_BREAK
            | EVEN_PAGE_BREAK
    )
}

/// Whether `c` is a story marker that a bare character can't stand for: a point marker
/// ([`POINT_MARKS`]), a table anchor or a text variable, whose object, note, table or variable
/// lives outside the text, or a code point of the marker block that no marker uses. Text that
/// Change to builds may hold one only where it keeps a marker already in the story; anywhere
/// else it would be a marker without its payload.
pub fn is_bound_marker(c: char) -> bool {
    is_story_marker(c) && !is_standalone_marker(c)
}

/// The characters of `s` without story markers ([`is_story_marker`]).
pub fn without_markers(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().filter(|&c| !is_story_marker(c))
}

/// A point marker found by [`Story::points`]: its character, byte offset and index in its kind's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointAt {
    pub ch: char,
    pub pos: usize,
    pub index: usize,
}

/// A point marker found by [`Story::points_in_reading_order`]: the path of table cells from the
/// outer story inwards (empty for the story's own text), and the marker's byte offset and list
/// index in that cell's story.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointPath {
    pub cells: Vec<CellAddr>,
    pub pos: usize,
    pub index: usize,
}

/// An empty note text, as a newly typed footnote or endnote gets.
fn empty_note_text() -> Story {
    let mut text = Story::new(StoryId(0));
    text.chars[0].format = CharFormat::default();
    text
}

/// `n` fresh ids after the largest of `used`, with the free-id search past `u64::MAX`.
fn fresh_ids(used: impl Iterator<Item = u64> + Clone, n: usize) -> Vec<u64> {
    let mut max = used.clone().max().unwrap_or(0);
    let mut out: Vec<u64> = Vec::with_capacity(n);
    for _ in 0..n {
        let id = max.checked_add(1).unwrap_or_else(|| next_local_id(used.clone().chain(out.iter().copied())));
        max = max.max(id);
        out.push(id);
    }
    out
}

pub struct FootnoteKind;
pub struct EndnoteKind;
pub struct EditorialKind;
pub struct AnchorKind;
pub struct XrefKind;
pub struct IndexKind;
pub struct ObjectKind;

impl PointKind for FootnoteKind {
    type Payload = Footnote;
    const CHAR: char = FOOTNOTE_REF;
    const NAME: &'static str = "footnote";
    fn list(st: &Story) -> &Vec<Arc<Footnote>> {
        &st.notes
    }
    fn list_mut(st: &mut Story) -> &mut Vec<Arc<Footnote>> {
        &mut st.notes
    }
    fn blanks(st: &Story, n: usize) -> Vec<Footnote> {
        fresh_ids(st.notes.iter().map(|x| x.id), n).into_iter().map(|id| Footnote { id, text: empty_note_text() }).collect()
    }
    fn adopt(copied: &Footnote, blank: Footnote) -> Footnote {
        Footnote { id: blank.id, text: copied.text.clone() }
    }
}

impl PointKind for EndnoteKind {
    type Payload = Footnote;
    const CHAR: char = ENDNOTE_REF;
    const NAME: &'static str = "endnote";
    fn list(st: &Story) -> &Vec<Arc<Footnote>> {
        &st.endnotes
    }
    fn list_mut(st: &mut Story) -> &mut Vec<Arc<Footnote>> {
        &mut st.endnotes
    }
    fn blanks(st: &Story, n: usize) -> Vec<Footnote> {
        fresh_ids(st.endnotes.iter().map(|x| x.id), n).into_iter().map(|id| Footnote { id, text: empty_note_text() }).collect()
    }
    fn adopt(copied: &Footnote, blank: Footnote) -> Footnote {
        Footnote { id: blank.id, text: copied.text.clone() }
    }
}

impl PointKind for EditorialKind {
    type Payload = EditorialNote;
    const CHAR: char = NOTE_MARK;
    const NAME: &'static str = "editorial";
    fn list(st: &Story) -> &Vec<Arc<EditorialNote>> {
        &st.editorial
    }
    fn list_mut(st: &mut Story) -> &mut Vec<Arc<EditorialNote>> {
        &mut st.editorial
    }
    fn blanks(st: &Story, n: usize) -> Vec<EditorialNote> {
        fresh_ids(st.editorial.iter().map(|x| x.id), n).into_iter().map(|id| EditorialNote { id, ..Default::default() }).collect()
    }
    fn adopt(copied: &EditorialNote, blank: EditorialNote) -> EditorialNote {
        EditorialNote { id: blank.id, ..copied.clone() }
    }
}

impl PointKind for AnchorKind {
    type Payload = TextAnchor;
    const CHAR: char = ANCHOR_MARK;
    const NAME: &'static str = "anchor";
    fn list(st: &Story) -> &Vec<Arc<TextAnchor>> {
        &st.anchors
    }
    fn list_mut(st: &mut Story) -> &mut Vec<Arc<TextAnchor>> {
        &mut st.anchors
    }
    fn blanks(st: &Story, n: usize) -> Vec<TextAnchor> {
        let first = st.next_anchor_id();
        (0..n as u64)
            .map(|i| {
                let id = first.wrapping_add(i);
                TextAnchor { id, name: format!("Anchor {}", id & 0xFF_FFFF) }
            })
            .collect()
    }
    fn adopt(copied: &TextAnchor, blank: TextAnchor) -> TextAnchor {
        TextAnchor { id: blank.id, name: copied.name.clone() }
    }
}

impl PointKind for XrefKind {
    type Payload = CrossRef;
    const CHAR: char = XREF_MARK;
    const NAME: &'static str = "xref";
    fn list(st: &Story) -> &Vec<Arc<CrossRef>> {
        &st.xrefs
    }
    fn list_mut(st: &mut Story) -> &mut Vec<Arc<CrossRef>> {
        &mut st.xrefs
    }
    fn blanks(_st: &Story, n: usize) -> Vec<CrossRef> {
        vec![CrossRef::default(); n]
    }
}

impl PointKind for IndexKind {
    type Payload = IndexRef;
    const CHAR: char = INDEX_MARK;
    const NAME: &'static str = "index";
    fn list(st: &Story) -> &Vec<Arc<IndexRef>> {
        &st.index_refs
    }
    fn list_mut(st: &mut Story) -> &mut Vec<Arc<IndexRef>> {
        &mut st.index_refs
    }
    fn blanks(_st: &Story, n: usize) -> Vec<IndexRef> {
        vec![IndexRef::default(); n]
    }
}

impl PointKind for ObjectKind {
    type Payload = AnchoredObject;
    const CHAR: char = OBJECT_MARK;
    const NAME: &'static str = "object";
    fn list(st: &Story) -> &Vec<Arc<AnchoredObject>> {
        &st.objects
    }
    fn list_mut(st: &mut Story) -> &mut Vec<Arc<AnchoredObject>> {
        &mut st.objects
    }
    fn blanks(_st: &Story, n: usize) -> Vec<AnchoredObject> {
        (0..n).map(|_| AnchoredObject::default()).collect()
    }
    // Item ids were made fresh before a paste lands (`prepare_anchored_fragment`).
    fn removed(st: &mut Story, gone: &[Arc<AnchoredObject>]) {
        // A deleted caption cannot remain referenced by an image in this story.
        let gone: std::collections::HashSet<_> = gone.iter().map(|o| o.item.id).collect();
        for obj in &mut st.objects {
            if obj.caption_id.is_some_and(|id| gone.contains(&id)) {
                Arc::make_mut(obj).caption_id = None;
            }
        }
    }
}

mod edit;
mod read;
pub use edit::TextMove;
pub(crate) use edit::document_unique_ids;
pub use read::AttrSpan;

#[cfg(test)]
mod tests;
