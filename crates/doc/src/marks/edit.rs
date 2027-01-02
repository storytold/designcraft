//! Editing markers: insert, delete, repair, check and copy for every point-marker kind, typed
//! lookups, and text moves that keep marker identity.

use std::any::TypeId;
use std::ops::Range;
use std::sync::Arc;

use super::{AnchorKind, PointKind, PointVisitor};
use crate::ids::StoryId;
use crate::story::{CharFormat, Story, TextCut, floor_char_boundary};

/// Where [`Story::move_text_reporting`] put the moved text, in the terms
/// [`crate::Document::moved_text_ranges`] needs to carry the document's text ranges along.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextMove {
    /// The moved text's new range.
    pub range: Range<usize>,
    /// The destination in the text after the delete, before `returns` were inserted.
    pub to: usize,
    /// Byte offsets, ascending and in the same text as `to`, where the delete's table fix-up
    /// inserted paragraph returns; the moved text went in after those at or before `to`.
    pub returns: Vec<usize>,
}

/// The payloads of the markers numbered `span` (in text order), as far as `list` holds them.
fn marked<T: Clone>(list: &[T], span: Range<usize>) -> Vec<T> {
    let n = list.len();
    list.get(span.start.min(n)..span.end.min(n)).map(<[T]>::to_vec).unwrap_or_default()
}

/// Kinds whose ids are unique in the document, not only in their story: joining stories keeps
/// their payloads as they are, so references to them from elsewhere keep resolving.
fn document_unique_ids<K: PointKind>() -> bool {
    TypeId::of::<K>() == TypeId::of::<AnchorKind>()
}

impl Story {
    /// The number of `K` markers before byte `pos` (floored to a character boundary): the index
    /// in `K`'s list a marker inserted at `pos` takes.
    pub fn point_index_before<K: PointKind>(&self, pos: usize) -> usize {
        let pos = floor_char_boundary(&self.text, pos);
        self.text[..pos].matches(K::CHAR).count()
    }

    /// The payload of the `K` marker whose character starts at byte `pos`.
    pub fn point_at<K: PointKind>(&self, pos: usize) -> Option<&K::Payload> {
        if !self.text.get(pos..)?.starts_with(K::CHAR) {
            return None;
        }
        K::list(self).get(self.point_index_before::<K>(pos)).map(|p| &**p)
    }

    /// Byte offset of the `index`-th `K` marker.
    pub fn point_pos<K: PointKind>(&self, index: usize) -> Option<usize> {
        self.text.match_indices(K::CHAR).nth(index).map(|(i, _)| i)
    }

    /// Insert a `K` marker at `pos` with the format typing there takes ([`Story::insert`]) and
    /// put `payload` in its slot. Returns its index in `K`'s list.
    pub fn insert_point<K: PointKind>(&mut self, pos: usize, payload: K::Payload) -> usize {
        let pos = floor_char_boundary(&self.text, pos);
        let fmt = self.insert_format_at(pos).clone();
        self.insert_point_with::<K>(pos, fmt, |_| payload)
    }

    /// Insert a `K` marker at `pos` in `fmt`; its slot gets `make(blank)`, `blank` being the
    /// payload a typed marker gets (with a fresh id where the kind has ids). Returns the index.
    pub(crate) fn insert_point_with<K: PointKind>(&mut self, pos: usize, fmt: CharFormat, make: impl FnOnce(K::Payload) -> K::Payload) -> usize {
        let pos = floor_char_boundary(&self.text, pos);
        self.insert_with(pos, K::CHAR.encode_utf8(&mut [0; 4]), fmt);
        // A file may hold fewer payloads than markers; give every marker one.
        self.fix_kind::<K>();
        let k = self.point_index_before::<K>(pos);
        if let Some(slot) = K::list_mut(self).get_mut(k) {
            let blank = (**slot).clone();
            *slot = Arc::new(make(blank));
        }
        k
    }

    /// Keep the payload lists in step with an insertion of `text` at `pos` (before it happens):
    /// each new marker character gets a blank payload ([`PointKind::blanks`]).
    pub(crate) fn points_inserted(&mut self, pos: usize, text: &str) {
        struct V<'a> {
            st: &'a mut Story,
            pos: usize,
            text: &'a str,
        }
        impl PointVisitor for V<'_> {
            fn visit<K: PointKind>(&mut self) {
                let n = self.text.matches(K::CHAR).count();
                if n == 0 {
                    return;
                }
                let k = self.st.point_index_before::<K>(self.pos);
                let blanks = K::blanks(self.st, n);
                let list = K::list_mut(self.st);
                let k = k.min(list.len());
                list.splice(k..k, blanks.into_iter().map(Arc::new));
            }
        }
        if text.contains(super::POINT_MARKS) {
            crate::for_each_point_kind!(V { st: self, pos, text });
        }
    }

    /// Keep the payload lists in step with a deletion of `a..b` (before it happens): the deleted
    /// markers' payloads go, and the story drops links to them ([`PointKind::removed`]).
    pub(crate) fn points_deleted(&mut self, a: usize, b: usize) {
        struct V<'a> {
            st: &'a mut Story,
            a: usize,
            b: usize,
        }
        impl PointVisitor for V<'_> {
            fn visit<K: PointKind>(&mut self) {
                let n = self.st.text[self.a..self.b].matches(K::CHAR).count();
                if n == 0 {
                    return;
                }
                let k = self.st.point_index_before::<K>(self.a);
                let list = K::list_mut(self.st);
                let len = list.len();
                let gone: Vec<_> = list.drain(k.min(len)..(k + n).min(len)).collect();
                if !gone.is_empty() {
                    K::removed(self.st, &gone);
                }
            }
        }
        let b = floor_char_boundary(&self.text, b);
        let a = floor_char_boundary(&self.text, a).min(b);
        if self.text[a..b].contains(super::POINT_MARKS) {
            crate::for_each_point_kind!(V { st: self, a, b });
        }
    }

    /// Make `K`'s list match its marker characters: drop payloads past the last marker, give
    /// markers without one a blank.
    fn fix_kind<K: PointKind>(&mut self) {
        let n = self.text.matches(K::CHAR).count();
        let have = K::list(self).len();
        if have > n {
            K::list_mut(self).truncate(n);
        } else if have < n {
            let blanks = K::blanks(self, n - have);
            K::list_mut(self).extend(blanks.into_iter().map(Arc::new));
        }
    }

    /// Make every payload list match its marker characters (after wholesale text changes).
    pub fn fix_points(&mut self) {
        struct V<'a>(&'a mut Story);
        impl PointVisitor for V<'_> {
            fn visit<K: PointKind>(&mut self) {
                self.0.fix_kind::<K>();
            }
        }
        crate::for_each_point_kind!(V(self));
    }

    /// Every kind has one payload per marker character.
    pub(crate) fn check_points(&self) -> Result<(), String> {
        struct V<'a>(&'a Story, Result<(), String>);
        impl PointVisitor for V<'_> {
            fn visit<K: PointKind>(&mut self) {
                if self.1.is_err() {
                    return;
                }
                let n = self.0.text.matches(K::CHAR).count();
                let m = K::list(self.0).len();
                if n != m {
                    self.1 = Err(format!("story {}: {n} {} marks for {m} payloads", self.0.id.0, K::NAME));
                }
            }
        }
        let mut v = V(self, Ok(()));
        crate::for_each_point_kind!(v);
        v.1
    }

    /// Copy the payloads of the markers in `a..b` (character boundaries) into `out`, the slice
    /// [`Story::extract`] makes, and give its markers without one a blank.
    pub(crate) fn extract_points(&self, a: usize, b: usize, out: &mut Story) {
        struct V<'a> {
            src: &'a Story,
            out: &'a mut Story,
            a: usize,
            b: usize,
        }
        impl PointVisitor for V<'_> {
            fn visit<K: PointKind>(&mut self) {
                // A file may hold fewer payloads than markers, so the list is read as far as it goes.
                let lo = self.src.text[..self.a].matches(K::CHAR).count();
                let n = self.src.text[self.a..self.b].matches(K::CHAR).count();
                *K::list_mut(self.out) = marked(K::list(self.src), lo..lo + n);
            }
        }
        crate::for_each_point_kind!(V { src: self, out: &mut *out, a, b });
        out.fix_points();
    }

    /// Fill the slots of markers just inserted at `pos` from `src` (pasted text): each copied
    /// payload lands in its new marker's blank through [`PointKind::adopt`], so ids stay fresh
    /// where the kind has ids. Copies stop at `src`'s marker count, so excess source payloads
    /// cannot overwrite payloads after the insertion.
    pub(crate) fn adopt_points(&mut self, pos: usize, src: &Story) {
        struct V<'a> {
            st: &'a mut Story,
            src: &'a Story,
            pos: usize,
        }
        impl PointVisitor for V<'_> {
            fn visit<K: PointKind>(&mut self) {
                let m = self.src.text.matches(K::CHAR).count();
                if m == 0 {
                    return;
                }
                let first = self.st.point_index_before::<K>(self.pos);
                let list = K::list_mut(self.st);
                for (k, copied) in K::list(self.src).iter().take(m).enumerate() {
                    if let Some(slot) = list.get_mut(first + k) {
                        let blank = (**slot).clone();
                        *slot = Arc::new(K::adopt(copied, blank));
                    }
                }
            }
        }
        crate::for_each_point_kind!(V { st: self, src, pos });
    }

    /// Append the payloads of `other`'s markers to this story's lists, for `other`'s text joined
    /// after this story's. Kinds with story-local ids get ids free in this story; anchors keep
    /// theirs (document-unique) so cross-references and hyperlinks to them keep resolving.
    pub(crate) fn append_points(&mut self, other: &Story) {
        struct V<'a> {
            st: &'a mut Story,
            other: &'a Story,
        }
        impl PointVisitor for V<'_> {
            fn visit<K: PointKind>(&mut self) {
                let m = self.other.text.matches(K::CHAR).count();
                if m == 0 {
                    return;
                }
                let copied = K::list(self.other);
                let keep = document_unique_ids::<K>();
                let new: Vec<Arc<K::Payload>> = K::blanks(self.st, m)
                    .into_iter()
                    .enumerate()
                    .map(|(k, blank)| match copied.get(k) {
                        Some(c) if keep => c.clone(),
                        Some(c) => Arc::new(K::adopt(c, blank)),
                        None => Arc::new(blank),
                    })
                    .collect();
                K::list_mut(self.st).extend(new);
            }
        }
        crate::for_each_point_kind!(V { st: self, other });
    }

    /// Move the text in `range` to byte `to` (an offset before the move), keeping every marker's
    /// payload as it is: anchor, footnote, endnote and editorial-note ids, object item ids and
    /// caption links, also those between an object inside the moved text and one outside it.
    /// Returns the moved text's new range. `to` inside `range` or at its edges changes nothing
    /// and returns `range`.
    pub fn move_text(&mut self, range: Range<usize>, to: usize) -> Range<usize> {
        self.move_text_reporting(range, to).range
    }

    /// [`Story::move_text`], also telling where the delete inserted paragraph returns.
    pub fn move_text_reporting(&mut self, range: Range<usize>, to: usize) -> TextMove {
        let b = floor_char_boundary(&self.text, range.end);
        let a = floor_char_boundary(&self.text, range.start).min(b);
        let to = floor_char_boundary(&self.text, to);
        if a == b || (a..=b).contains(&to) {
            return TextMove { to: a, range, returns: Vec::new() };
        }
        // A damaged story's lists are first matched to their markers, so every payload is put back.
        self.fix_points();
        // Each kind's payloads and the list span of the moved markers, before the edit.
        struct Save<'a> {
            st: &'a Story,
            saved: Story,
            spans: Vec<Range<usize>>,
            a: usize,
            b: usize,
        }
        impl PointVisitor for Save<'_> {
            fn visit<K: PointKind>(&mut self) {
                let lo = self.st.text[..self.a].matches(K::CHAR).count();
                let n = self.st.text[self.a..self.b].matches(K::CHAR).count();
                self.spans.push(lo..lo + n);
                *K::list_mut(&mut self.saved) = K::list(self.st).clone();
            }
        }
        let mut save = Save { st: self, saved: Story::new(StoryId(0)), spans: Vec::new(), a, b };
        crate::for_each_point_kind!(save);
        let Save { saved, spans, .. } = save;

        let piece = self.extract(a..b);
        // Objects in the moved tables' cells: the paste below drops their links to captions outside
        // the moved text. Their item ids stay (the delete freed them).
        let cell_links = crate::anchored::captions_in_tables(&piece);
        let TextCut { returns, .. } = self.delete_reporting(a..b);
        // The character at `to` moves back by the deleted length and on past each return the
        // table fix-up inserted at or before it.
        let to = if to > b { to - (b - a) } else { to };
        let at = floor_char_boundary(&self.text, to + returns.partition_point(|&r| r <= to));
        let old_tables: std::collections::HashSet<u64> = self.tables.keys().copied().collect();
        let end = self.insert_story(at, &piece);
        if !cell_links.is_empty() {
            let moved: std::collections::HashSet<u64> = self.tables.keys().copied().filter(|id| !old_tables.contains(id)).collect();
            crate::anchored::restore_captions_in_tables(self, &moved, &cell_links);
        }

        // The delete dropped links to the moved payloads and the insert gave them blank ids:
        // put the saved payloads back, the moved ones at their new place.
        struct Restore<'a> {
            st: &'a mut Story,
            saved: &'a Story,
            spans: std::vec::IntoIter<Range<usize>>,
            at: usize,
        }
        impl PointVisitor for Restore<'_> {
            fn visit<K: PointKind>(&mut self) {
                let Some(span) = self.spans.next() else { return };
                let mut list = K::list(self.saved).clone();
                if K::list(self.st).len() != list.len() {
                    // Out of step although repaired above: keep what the edit made.
                    return;
                }
                let n = list.len();
                let moved: Vec<_> = list.drain(span.start.min(n)..span.end.min(n)).collect();
                let k = self.st.point_index_before::<K>(self.at).min(list.len());
                list.splice(k..k, moved);
                *K::list_mut(self.st) = list;
            }
        }
        crate::for_each_point_kind!(Restore { st: self, saved: &saved, spans: spans.into_iter(), at });
        self.rev = self.rev.wrapping_add(1);
        TextMove { range: at..end, to, returns }
    }
}
