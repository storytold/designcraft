//! Footnotes.
//!
//! A footnote reference is a [`FOOTNOTE_REF`] character in a story; the story's
//! [`Story::notes`] holds one [`Footnote`] per reference, in text order (the k-th reference
//! character owns `notes[k]`). Deleting the reference deletes the footnote; inserting text that
//! contains reference characters inserts empty footnotes. Each footnote's text is a frameless
//! [`Story`] (like a table cell) composed at the bottom of the column its reference lands in.
//!
//! Numbering and layout come from the document-wide [`FootnoteOptions`]
//! (Type › Document Footnote Options). Besides the built-in numbering styles, the marks can be a
//! sequence the user defines ([`CustomMarks`]), each mark any text with its own character style.
//!
//!
//! Footnotes nest: a footnote's text can hold footnote references of its own, down to
//! [`MAX_NOTE_DEPTH`] levels (InDesign can't do this). A nested note is printed under the note it
//! comes from and numbered in reading order. Footnote ids are unique across a story and all its
//! nested notes, so an id alone ([`crate::CellAddr::footnote`]) finds a note at any depth.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::attrs::{NumberStyle, Position};
use crate::ids::StoryId;
use crate::item::FirstBaseline;
use crate::marks::FootnoteKind;
use crate::story::{BASIC_PARAGRAPH, CharFormat, NO_CHAR_STYLE, ParaFormat, Story};

/// Footnote reference character (the number shown in the text).
pub const FOOTNOTE_REF: char = '\u{E00A}';

/// Footnote addresses reuse [`crate::CellAddr`] with this pseudo table id (the row is the
/// footnote id): text selections, typing and formatting reach footnote text like cell text.
pub const FOOTNOTE_TABLE: u64 = u64::MAX;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Footnote {
    /// Stable within the story (selection addresses).
    pub id: u64,
    /// The footnote text (no frames).
    pub text: Story,
}

/// How deep footnotes nest: a footnote (depth 1) can hold notes down to this depth. Deeper notes
/// in a file are kept but not shown or numbered.
pub const MAX_NOTE_DEPTH: usize = 5;

/// The load warning for `folded` footnotes nested past [`MAX_NOTE_DEPTH`] that
/// [`crate::Document::fold_deep_notes`] wrote into the text of the note holding them.
pub fn deep_notes_warning(folded: usize) -> String {
    format!("{folded} footnote(s) nested more than {MAX_NOTE_DEPTH} deep were written into the text of the note holding them")
}

impl Footnote {
    /// This footnote's text with its nested notes written out as InDesign can hold them, and as
    /// GDT-style layouts do by hand: each nested reference becomes its mark as superscript text,
    /// and each nested note follows the note it comes from after a forced line break: its mark
    /// (superscript), `separator`, then its text (its first paragraph joins the paragraph it
    /// follows; later ones stay paragraphs). `mark` gives a nested note's mark by id.
    pub fn flattened(&self, mark: &dyn Fn(u64) -> String, separator: &str) -> Story {
        fn superscript(st: &Story, at: usize) -> CharFormat {
            let mut f = st.char_format_at(at).clone();
            f.over.position = Some(Position::Superscript);
            f
        }
        /// `st` with each footnote reference replaced by its mark (its notes go with it).
        fn marked(st: &Story, mark: &dyn Fn(u64) -> String) -> Story {
            let mut out = st.clone();
            let refs: Vec<(usize, u64)> = st.text.match_indices(FOOTNOTE_REF).zip(&st.notes).map(|((at, _), n)| (at, n.id)).collect();
            for (at, id) in refs.into_iter().rev() {
                let f = superscript(&out, at);
                out.delete(at..at + FOOTNOTE_REF.len_utf8());
                out.insert_with(at, &mark(id), f);
            }
            out
        }
        /// Each of `st`'s notes after `out`: a forced line break, its mark, the separator and its
        /// text, then its own nested notes the same way.
        fn append(out: &mut Story, st: &Story, depth: usize, mark: &dyn Fn(u64) -> String, separator: &str) {
            if depth > MAX_NOTE_DEPTH {
                return;
            }
            for n in &st.notes {
                let end = out.len();
                let f = out.char_format_at(end).clone();
                out.insert_with(end, &crate::story::FORCED_LINE_BREAK.to_string(), f.clone());
                let end = out.len();
                out.insert_with(end, &mark(n.id), superscript(out, end));
                let end = out.len();
                out.insert_with(end, separator, f);
                let end = out.len();
                out.insert_story(end, &marked(&n.text, mark));
                append(out, &n.text, depth + 1, mark, separator);
            }
        }
        let mut out = marked(&self.text, mark);
        append(&mut out, &self.text, 2, mark, separator);
        out
    }

    /// The footnotes nested in this (top-level) footnote, in reading order: each note, then the
    /// notes nested in it, before its next sibling, down to [`MAX_NOTE_DEPTH`]. Read in this order
    /// they are numbered and printed under it.
    pub fn nested(&self) -> Vec<&Footnote> {
        /// `st`'s notes and theirs, in reading order, into `out`.
        fn walk<'a>(st: &'a Story, depth: usize, out: &mut Vec<&'a Footnote>) {
            if depth > MAX_NOTE_DEPTH {
                return;
            }
            for n in &st.notes {
                out.push(n);
                walk(&n.text, depth + 1, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.text, 2, &mut out);
        out
    }
}

/// Restart Numbering Every.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoteRestart {
    /// Continuous through the document.
    #[default]
    Never,
    Page,
    Spread,
    Section,
}

/// Where the prefix/suffix appear.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AffixIn {
    #[default]
    None,
    Reference,
    Text,
    Both,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NoteRule {
    pub on: bool,
    pub weight: f64,
    pub color: String,
    pub tint: f32,
    /// Rule length.
    pub width: f64,
    /// Baseline offset below the top of the footnote area.
    pub offset: f64,
    pub left_indent: f64,
}

impl Default for NoteRule {
    fn default() -> Self {
        NoteRule { on: true, weight: 1.0, color: designcraft_color::swatch::BLACK.into(), tint: 1.0, width: 72.0, offset: 0.0, left_indent: 0.0 }
    }
}

/// Type › Document Footnote Options (Numbering and Formatting, Layout).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FootnoteOptions {
    pub style: NumberStyle,
    pub start_at: u32,
    pub restart: NoteRestart,
    pub prefix: String,
    pub suffix: String,
    pub affix_in: AffixIn,
    /// Footnote reference number in text.
    pub ref_position: Position,
    pub ref_char_style: String,
    /// Footnote text formatting.
    pub para_style: String,
    /// Between the number and the footnote text.
    pub separator: String,
    /// Minimum space between the text and the first footnote.
    pub space_before: f64,
    pub space_between: f64,
    pub first_baseline: FirstBaseline,
    pub first_baseline_min: f64,
    /// Footnotes span all columns of a multi-column frame (else each column gets its own).
    pub span_columns: bool,
    /// Rule above the first footnote in a column.
    pub rule: NoteRule,
    /// Marks the user defines, used instead of [`FootnoteOptions::style`] when set (InDesign has
    /// no such option: IDML export writes its Symbols style and keeps these in a document label).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_marks: Option<CustomMarks>,
}

/// The most marks a custom sequence uses, and the most characters of each mark: past them a file
/// or a command can't make a label of unbounded size.
pub const MAX_CUSTOM_MARKS: usize = 64;
pub const MAX_MARK_CHARS: usize = 32;
/// The longest character-style name a custom mark takes, so the marks always fit the IDML label
/// that keeps them (`designcraft-idml`'s limit is worked out from these three).
pub const MAX_MARK_STYLE_CHARS: usize = 256;
/// [`MarksAfter::Double`] writes a mark at most this many times; past that it counts instead
/// ([`MarksAfter::Counter`]'s form).
const MAX_MARK_REPEATS: u32 = 10;

/// A sequence of footnote marks the user defines: the first footnote takes the first mark, the
/// next the second, and so on; [`CustomMarks::after`] says what comes after the last.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CustomMarks {
    pub marks: Vec<NoteMark>,
    pub after: MarksAfter,
}

/// One mark of a [`CustomMarks`] sequence: any text (a symbol, several characters, an emoji),
/// and the character style it takes on top of the reference's (a font that has the glyph, say).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NoteMark {
    pub text: String,
    /// [`NO_CHAR_STYLE`]: none of its own.
    pub char_style: String,
}

impl Default for NoteMark {
    fn default() -> Self {
        NoteMark { text: String::new(), char_style: NO_CHAR_STYLE.into() }
    }
}

/// What the footnotes after the last mark of a [`CustomMarks`] sequence take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MarksAfter {
    /// The marks again, doubled, then tripled (`*`, `†`, then `**`, `††`), as the built-in
    /// Symbols style does.
    #[default]
    Double,
    /// The marks again, as they are.
    Repeat,
    /// The marks again with a count (`✦`, `✧`, then `✦2`, `✧2`).
    Counter,
    /// Numbers (1, 2, 3, …), starting at 1 after the last mark.
    Numbers,
}

impl CustomMarks {
    /// The usable marks: the first [`MAX_CUSTOM_MARKS`] with text, each cut to
    /// [`MAX_MARK_CHARS`] characters.
    fn usable(&self) -> impl Iterator<Item = (&str, &str)> {
        self.marks.iter().filter(|m| !m.text.is_empty()).take(MAX_CUSTOM_MARKS).map(|m| {
            let end = m.text.char_indices().nth(MAX_MARK_CHARS).map_or(m.text.len(), |(i, _)| i);
            (&m.text[..end], m.char_style.as_str())
        })
    }

    /// The mark of footnote `n` (1-based) and its character style (`None`: none of its own, or a
    /// number past the marks); `None` when the sequence has no marks.
    pub fn mark(&self, n: u32) -> Option<(String, Option<String>)> {
        let marks: Vec<(&str, &str)> = self.usable().collect();
        let len = u32::try_from(marks.len()).ok().filter(|l| *l > 0)?;
        let i = n.max(1) - 1;
        let (round, k) = (i / len, (i % len) as usize);
        let (text, style) = *marks.get(k)?;
        let style = (style != NO_CHAR_STYLE && !style.is_empty()).then(|| style.to_string());
        let counted = |round: u32| format!("{text}{}", round + 1);
        Some(match self.after {
            _ if round == 0 => (text.to_string(), style),
            MarksAfter::Repeat => (text.to_string(), style),
            MarksAfter::Double if round < MAX_MARK_REPEATS => (text.repeat(round as usize + 1), style),
            MarksAfter::Double | MarksAfter::Counter => (counted(round), style),
            MarksAfter::Numbers => ((i - len + 1).to_string(), None),
        })
    }
}

impl Default for FootnoteOptions {
    fn default() -> Self {
        FootnoteOptions {
            style: NumberStyle::Arabic,
            start_at: 1,
            restart: NoteRestart::Never,
            prefix: String::new(),
            suffix: String::new(),
            affix_in: AffixIn::None,
            ref_position: Position::Superscript,
            ref_char_style: NO_CHAR_STYLE.into(),
            para_style: BASIC_PARAGRAPH.into(),
            separator: "\t".into(),
            space_before: 0.0,
            space_between: 0.0,
            first_baseline: FirstBaseline::Leading,
            first_baseline_min: 0.0,
            span_columns: false,
            rule: NoteRule::default(),
            custom_marks: None,
        }
    }
}

impl FootnoteOptions {
    /// The custom marks in use: set and with at least one mark.
    pub fn custom(&self) -> Option<&CustomMarks> {
        self.custom_marks.as_ref().filter(|c| c.marks.iter().any(|m| !m.text.is_empty()))
    }

    /// The character style of footnote `n`'s mark, when its custom mark has one of its own.
    pub fn mark_style(&self, n: u32) -> Option<String> {
        self.custom().and_then(|c| c.mark(n)).and_then(|(_, style)| style)
    }

    /// The number as shown at the reference (`text == false`) or before the footnote text.
    pub fn label(&self, n: u32, text: bool) -> String {
        let (before, num, after) = self.label_parts(n, text);
        format!("{before}{num}{after}")
    }

    /// [`FootnoteOptions::label`] in its parts: the prefix (if shown), the number or mark (the
    /// part a custom mark's character style applies to), and the suffix (if shown).
    pub fn label_parts(&self, n: u32, text: bool) -> (&str, String, &str) {
        let num = match self.custom().and_then(|c| c.mark(n)) {
            Some((mark, _)) => mark,
            None => self.style.format(n),
        };
        let affix = match self.affix_in {
            AffixIn::None => false,
            AffixIn::Both => true,
            AffixIn::Reference => !text,
            AffixIn::Text => text,
        };
        if affix { (&self.prefix, num, &self.suffix) } else { ("", num, "") }
    }
}

impl Story {
    /// Index (in [`Story::notes`]) of the footnote whose reference is the k-th reference before `pos`.
    pub fn notes_before(&self, pos: usize) -> usize {
        self.point_index_before::<FootnoteKind>(pos)
    }

    /// Footnote `id`, at any depth (nested notes included).
    pub fn note(&self, id: u64) -> Option<&Footnote> {
        let path = self.note_path(id)?;
        let mut st = self;
        let mut found = None;
        for k in path {
            let n = st.notes.get(k)?;
            found = Some(&**n);
            st = &n.text;
        }
        found
    }

    /// Indices from this story down to footnote `id`: `notes[a]`, then that note's `notes[b]`,
    /// and so on (at most [`MAX_NOTE_DEPTH`] + 1 steps).
    pub fn note_path(&self, id: u64) -> Option<Vec<usize>> {
        /// Whether note `id` is under `st`, with the indices to it pushed onto `path`.
        fn walk(st: &Story, id: u64, depth: usize, path: &mut Vec<usize>) -> bool {
            for (k, n) in st.notes.iter().enumerate() {
                path.push(k);
                if n.id == id || (depth < MAX_NOTE_DEPTH && walk(&n.text, id, depth + 1, path)) {
                    return true;
                }
                path.pop();
            }
            false
        }
        let mut path = Vec::new();
        walk(self, id, 1, &mut path).then_some(path)
    }

    /// Mutable footnote at any depth (copy-on-write along its path); bumps the revision of every
    /// story on the way, so the compositions that show it are made again.
    pub fn note_mut(&mut self, id: u64) -> Option<&mut Footnote> {
        let path = self.note_path(id)?;
        let (last, steps) = path.split_last()?;
        let mut st = self;
        for &k in steps {
            st.rev = st.rev.wrapping_add(1);
            st = &mut Arc::make_mut(st.notes.get_mut(k)?).text;
        }
        st.rev = st.rev.wrapping_add(1);
        Some(Arc::make_mut(st.notes.get_mut(*last)?))
    }

    /// The story that holds footnote `id`'s reference: this story, or the text of the note it's
    /// nested in.
    pub fn note_holder(&self, id: u64) -> Option<&Story> {
        let path = self.note_path(id)?;
        let mut st = self;
        for &k in &path[..path.len() - 1] {
            st = &st.notes.get(k)?.text;
        }
        Some(st)
    }

    /// The id of the footnote whose text holds footnote `id`'s reference (`None` at the top level
    /// or when there's no such note).
    pub fn note_parent(&self, id: u64) -> Option<u64> {
        let path = self.note_path(id)?;
        let (_, up) = path.split_last()?;
        let (&last, steps) = up.split_last()?;
        let mut st = self;
        for &k in steps {
            st = &st.notes.get(k)?.text;
        }
        st.notes.get(last).map(|n| n.id)
    }

    /// How deep footnote `id` sits: 1 for a footnote of this story, 2 for one nested in it, …
    pub fn note_depth(&self, id: u64) -> Option<usize> {
        self.note_path(id).map(|p| p.len())
    }

    /// The footnotes nested in this story's footnotes, in reading order (each followed by its own
    /// nested notes, before its next sibling), down to [`MAX_NOTE_DEPTH`].
    pub fn nested_notes(&self) -> Vec<&Footnote> {
        self.notes.iter().flat_map(|n| n.nested()).collect()
    }

    /// Every footnote id in this story and its nested notes.
    fn note_ids_deep(&self) -> Vec<u64> {
        /// The ids of `st`'s notes and theirs, into `out`.
        fn walk(st: &Story, depth: usize, out: &mut Vec<u64>) {
            for n in &st.notes {
                out.push(n.id);
                if depth < MAX_NOTE_DEPTH {
                    walk(&n.text, depth + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, 1, &mut out);
        out
    }

    /// A footnote id no note of this story or its nested notes uses.
    pub fn next_note_id_deep(&self) -> u64 {
        crate::ids::next_local_id(self.note_ids_deep().into_iter())
    }

    /// Whether a note at the deepest level, [`MAX_NOTE_DEPTH`], holds notes of its own (a file
    /// can; editing can't make one), read without changing anything.
    pub fn has_notes_too_deep(&self) -> bool {
        self.has_notes_too_deep_from(1)
    }

    /// Write the notes nested in a note at the deepest level into that note's text, as IDML
    /// export writes nested notes ([`Footnote::flattened`], marks numbered 1, 2, … in reading
    /// order within the note), so a file can't hold notes deeper than [`MAX_NOTE_DEPTH`] that are
    /// kept but never shown. Like export, it writes at most `MAX_NOTE_DEPTH - 1` levels below
    /// that note; any deeper are left out. Returns how many notes were written out so.
    pub fn fold_deep_notes(&mut self, separator: &str) -> usize {
        /// Fold the notes under each of `st`'s notes at the depth limit into its text → how many.
        fn walk(st: &mut Story, depth: usize, separator: &str) -> usize {
            let mut folded = 0;
            for n in &mut st.notes {
                if depth >= MAX_NOTE_DEPTH && !n.text.notes.is_empty() {
                    // The notes under it numbered 1, 2, … in reading order, each id its mark:
                    // ids this deep aren't kept unique, as nothing reaches them.
                    /// Number `st`'s notes and theirs from `k` in reading order.
                    fn number(st: &mut Story, depth: usize, k: &mut u64) {
                        for n in &mut st.notes {
                            let n = Arc::make_mut(n);
                            *k += 1;
                            n.id = *k;
                            if depth < MAX_NOTE_DEPTH {
                                number(&mut n.text, depth + 1, k);
                            }
                        }
                    }
                    let mut numbered = (**n).clone();
                    let mut k = 0;
                    number(&mut numbered.text, 2, &mut k);
                    let flat = numbered.flattened(&|id| id.to_string(), separator);
                    folded += usize::try_from(k).unwrap_or(usize::MAX);
                    Arc::make_mut(n).text = flat;
                } else if depth < MAX_NOTE_DEPTH && n.text.has_notes_too_deep_from(depth + 1) {
                    folded += walk(&mut Arc::make_mut(n).text, depth + 1, separator);
                }
            }
            if folded > 0 {
                st.rev = st.rev.wrapping_add(1);
            }
            folded
        }
        walk(self, 1, separator)
    }

    /// [`Story::has_notes_too_deep`] for a story whose notes are at level `depth`.
    fn has_notes_too_deep_from(&self, depth: usize) -> bool {
        self.notes.iter().any(|n| if depth >= MAX_NOTE_DEPTH { !n.text.notes.is_empty() } else { n.text.has_notes_too_deep_from(depth + 1) })
    }

    /// Whether two footnotes of this story or its nested notes share an id, read without
    /// changing anything (so a story needing no repair isn't copied).
    pub fn has_duplicate_note_ids(&self) -> bool {
        let ids = self.note_ids_deep();
        let mut seen = std::collections::HashSet::with_capacity(ids.len());
        !ids.into_iter().all(|id| seen.insert(id))
    }

    /// Give each footnote a story-wide unique id again: a footnote pasted into a nested note
    /// gets an id from that note's own text, which another note may already use. Of two notes
    /// with one id, the later in reading order takes a new one. Returns whether any changed.
    /// A story whose ids are all different is left untouched, its notes not copied (only a
    /// repair copies them).
    pub fn fix_note_ids(&mut self) -> bool {
        /// Ids handed out by the repair: from `next` on, each one no note has and none handed out before.
        struct Fresh {
            taken: std::collections::HashSet<u64>,
            next: u64,
        }
        impl Fresh {
            fn take(&mut self) -> u64 {
                // 0 is no note's id. Not every id can be taken, so this ends.
                while self.next == 0 || self.taken.contains(&self.next) {
                    self.next = self.next.wrapping_add(1);
                }
                self.taken.insert(self.next);
                self.next
            }
        }
        /// Give each note under `st` whose id was `seen` already a new one from `fresh` → whether
        /// any changed.
        fn walk(st: &mut Story, depth: usize, seen: &mut std::collections::HashSet<u64>, fresh: &mut Fresh) -> bool {
            let mut changed = false;
            for n in &mut st.notes {
                if !seen.insert(n.id) {
                    let n = Arc::make_mut(n);
                    n.id = fresh.take();
                    seen.insert(n.id);
                    changed = true;
                }
                if depth < MAX_NOTE_DEPTH && !n.text.notes.is_empty() && walk(&mut Arc::make_mut(n).text, depth + 1, seen, fresh) {
                    changed = true;
                }
            }
            if changed {
                st.rev = st.rev.wrapping_add(1);
            }
            changed
        }
        if !self.has_duplicate_note_ids() {
            return false;
        }
        // Every id a note has, so no new one repeats one a later (or earlier) note keeps.
        let mut fresh = Fresh { taken: self.note_ids_deep().into_iter().collect(), next: self.next_note_id_deep() };
        walk(self, 1, &mut std::collections::HashSet::new(), &mut fresh)
    }

    /// Byte offset of a footnote's reference character.
    pub fn note_anchor(&self, id: u64) -> Option<usize> {
        let k = self.notes.iter().position(|n| n.id == id)?;
        self.point_pos::<FootnoteKind>(k)
    }

    /// Insert a footnote reference at `pos` with the given footnote text. Returns the footnote
    /// id, or `None` if the story has no footnote for the new reference.
    pub fn insert_note(&mut self, pos: usize, text: &str, para: ParaFormat) -> Option<u64> {
        let pos = crate::story::floor_char_boundary(&self.text, pos);
        let fmt = self.char_format_at(pos).clone();
        let text = Story::with_text(StoryId(0), text, para);
        let k = self.insert_point_with::<FootnoteKind>(pos, fmt, |blank| Footnote { id: blank.id, text });
        self.notes.get(k).map(|n| n.id)
    }

    /// Footnote ids are unique and footnote texts are sound (the counts are checked by `check_points`).
    pub(crate) fn check_notes(&self) -> Result<(), String> {
        let mut ids = std::collections::HashSet::new();
        for note in &self.notes {
            if !ids.insert(note.id) {
                return Err(format!("story {}: footnote id {} used twice", self.id.0, note.id));
            }
            note.text.check()?;
        }
        Ok(())
    }
}

impl crate::Document {
    /// [`Story::fold_deep_notes`] for every story with notes past [`MAX_NOTE_DEPTH`] (after a
    /// load), with the document's footnote separator. Returns how many notes were written out.
    pub fn fold_deep_notes(&mut self) -> usize {
        let separator = self.footnote_options.separator.clone();
        let ids: Vec<StoryId> = self.stories.iter().filter(|(_, st)| st.has_notes_too_deep()).map(|(id, _)| *id).collect();
        let mut folded = 0;
        for id in ids {
            if let Some(st) = self.stories.get_mut(&id) {
                folded += Arc::make_mut(st).fold_deep_notes(&separator);
            }
        }
        folded
    }

    /// [`Story::fix_note_ids`] for every story whose footnotes repeat an id (after an edit or a
    /// load); the others aren't copied, so their compositions stay cached.
    pub fn fix_note_ids(&mut self) {
        let ids: Vec<StoryId> = self.stories.iter().filter(|(_, st)| st.has_duplicate_note_ids()).map(|(id, _)| *id).collect();
        for id in ids {
            if let Some(st) = self.stories.get_mut(&id) {
                Arc::make_mut(st).fix_note_ids();
            }
        }
    }

    /// The numbering of list `name` after the stories before `sid` (page order), so `sid`'s
    /// numbering carries on; a fresh count for lists that don't continue across stories.
    /// Composing many stories? Build [`Document::number_starts`](crate::Document::number_starts)
    /// once instead.
    pub fn list_start(&self, sid: StoryId, name: &str) -> crate::ListCounter {
        if !self.settings.lists.iter().any(|l| l.name == name && l.continue_across_stories) {
            return crate::ListCounter::default();
        }
        self.number_starts().list(sid, name)
    }

    /// The numbers of the notes nested in story `sid`'s footnotes, by id, without layout: from
    /// [`Document::footnote_start`], each footnote then its nested notes in reading order. Exact
    /// when numbering doesn't restart; with a restart (per page, spread or section, which needs the
    /// layout) the count starts at Start at and runs through the story.
    pub fn nested_note_numbers(&self, sid: StoryId) -> std::collections::HashMap<u64, u32> {
        let mut out = std::collections::HashMap::new();
        let Some(st) = self.story(sid) else { return out };
        let mut num = self.footnote_start(sid);
        for n in &st.notes {
            num = num.saturating_add(1);
            for c in n.nested() {
                out.insert(c.id, num);
                num = num.saturating_add(1);
            }
        }
        out
    }

    /// Number of the first footnote of story `sid` when numbering runs through the document:
    /// the start number plus the footnotes of stories that start on earlier pages.
    pub fn footnote_start(&self, sid: StoryId) -> u32 {
        let o = &self.footnote_options;
        if o.restart != NoteRestart::Never {
            return o.start_at;
        }
        self.number_starts().footnote(sid)
    }

    /// Absolute page an item sits on (its center), None on parent pages / pasteboard-only spreads.
    pub fn page_of_item(&self, id: crate::ItemId) -> Option<usize> {
        let loc = self.find(id)?;
        let crate::SpreadRef::Doc(si) = loc.spread else { return None };
        let sp = self.spread(loc.spread)?;
        // A group's transform moves its members, so measure under the parent groups.
        let c = self.item_at(&loc)?.bounds_under(self.parent_xf(&loc)).unwrap_or_default().center();
        Some(self.first_page_of_spread(si) + sp.page_at_x(c.x).unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(t: &str) -> Story {
        Story::with_text(StoryId(1), t, ParaFormat::default())
    }

    #[test]
    fn references_own_notes_in_order() {
        let mut s = st("alpha beta gamma");
        let b = s.insert_note(10, "second", ParaFormat::default()).unwrap();
        let a = s.insert_note(5, "first", ParaFormat::default()).unwrap();
        s.check().unwrap();
        assert_eq!(s.notes.len(), 2);
        assert_eq!(s.notes[0].id, a);
        assert_eq!(s.notes[0].text.text, "first");
        assert_eq!(s.notes[1].text.text, "second");
        assert_eq!(s.note_anchor(b), Some(10 + FOOTNOTE_REF.len_utf8()));
        // Deleting the first reference deletes its note only.
        s.delete(5..5 + FOOTNOTE_REF.len_utf8());
        s.check().unwrap();
        assert_eq!(s.notes.len(), 1);
        assert_eq!(s.notes[0].id, b);
        // Typing a reference character (paste) creates an empty note.
        s.insert(0, &FOOTNOTE_REF.to_string());
        s.check().unwrap();
        assert_eq!(s.notes.len(), 2);
        assert_eq!(s.notes[1].id, b);
        assert!(s.notes[0].text.text.is_empty());
        // Deleting a range spanning everything clears all notes.
        let n = s.len();
        s.delete(0..n);
        s.check().unwrap();
        assert!(s.notes.is_empty());
    }

    /// A story with footnotes at "a" and "b"; the first holds a nested note at "c", which holds
    /// one at "d" (reading order: a, c, d, b).
    fn nested() -> (Story, [u64; 4]) {
        let mut s = Story::with_text(StoryId(1), "a b", ParaFormat::default());
        let a = s.insert_note(1, "c text", ParaFormat::default()).unwrap();
        let b = s.insert_note(s.len(), "b text", ParaFormat::default()).unwrap();
        let c_id = s.next_note_id_deep();
        let c = {
            let n = s.note_mut(a).unwrap();
            let local = n.text.insert_note(1, "d text", ParaFormat::default()).unwrap();
            Arc::make_mut(n.text.notes.iter_mut().find(|x| x.id == local).unwrap()).id = c_id;
            c_id
        };
        let d_id = s.next_note_id_deep();
        {
            let n = s.note_mut(c).unwrap();
            let local = n.text.insert_note(1, "deepest", ParaFormat::default()).unwrap();
            Arc::make_mut(n.text.notes.iter_mut().find(|x| x.id == local).unwrap()).id = d_id;
        }
        (s, [a, b, c, d_id])
    }

    /// Nested footnotes are found by id at any depth, with their holder, parent and depth, and
    /// listed in reading order.
    #[test]
    fn nested_notes_are_found_by_id() {
        let (s, [a, b, c, d]) = nested();
        assert_eq!(s.note(d).unwrap().text.text, "deepest");
        assert_eq!(s.note_depth(a), Some(1));
        assert_eq!(s.note_depth(c), Some(2));
        assert_eq!(s.note_depth(d), Some(3));
        assert_eq!(s.note_parent(a), None);
        assert_eq!(s.note_parent(d), Some(c));
        assert_eq!(s.note_holder(d).unwrap().text, s.note(c).unwrap().text.text);
        assert_eq!(s.nested_notes().iter().map(|n| n.id).collect::<Vec<_>>(), [c, d]);
        assert!(s.note(b).unwrap().text.notes.is_empty());
        assert_eq!(s.note(999), None);
    }

    /// Editing a nested note marks every story above it changed (copy-on-write), so the
    /// compositions that show it are made again.
    #[test]
    fn editing_a_nested_note_bumps_its_ancestors() {
        let (mut s, [a, _, c, d]) = nested();
        let before = (s.rev, s.note(a).unwrap().text.rev, s.note(c).unwrap().text.rev);
        s.note_mut(d).unwrap().text.insert(0, "x");
        assert_ne!(s.rev, before.0);
        assert_ne!(s.note(a).unwrap().text.rev, before.1);
        assert_ne!(s.note(c).unwrap().text.rev, before.2);
        assert_eq!(s.note(d).unwrap().text.text, "xdeepest");
    }

    /// Ids stay unique across nested notes: a note pasted into a nested note's text takes an id
    /// that note's text had free, which the repair replaces; the earlier note keeps its id.
    #[test]
    fn duplicate_nested_ids_are_repaired() {
        let (mut s, [a, b, c, d]) = nested();
        // Pasting a reference into note b's text gives the new note b's text's first free id: 1.
        s.note_mut(b).unwrap().text.insert(0, &FOOTNOTE_REF.to_string());
        let pasted = s.note(b).unwrap().text.notes[0].id;
        assert_eq!(pasted, 1, "the same id as note a");
        assert!(s.fix_note_ids());
        let ids: Vec<u64> = [a, b, c, d].into_iter().chain([s.note(b).unwrap().text.notes[0].id]).collect();
        let unique: std::collections::HashSet<u64> = ids.iter().copied().collect();
        assert_eq!(unique.len(), 5, "{ids:?}");
        assert_eq!(s.note(a).unwrap().text.text, "c\u{E00A} text", "the earlier note keeps its id");
        assert!(!s.fix_note_ids(), "nothing more to repair");
    }

    /// The repair's new ids are ones no note has: with an id at the top of the range, the first free one is a gap
    /// below others, and the next duplicate's new id skips the ids notes already have rather than counting on into
    /// them.
    #[test]
    fn repaired_ids_skip_ids_notes_have() {
        let mut s = st("a b c d e");
        for at in [8, 6, 4, 2, 0] {
            s.insert_note(at, "n", ParaFormat::default()).unwrap();
        }
        // Ids 1, the maximum, 3, then two more 1s: the first free id after the maximum is 2, and the next is 3, taken.
        for (n, id) in s.notes.iter_mut().zip([1, u64::MAX, 3, 1, 1]) {
            Arc::make_mut(n).id = id;
        }
        assert!(s.fix_note_ids());
        let ids: Vec<u64> = s.notes.iter().map(|n| n.id).collect();
        let unique: std::collections::HashSet<u64> = ids.iter().copied().collect();
        assert_eq!(unique.len(), ids.len(), "{ids:?}");
        assert_eq!(&ids[..3], &[1, u64::MAX, 3], "the earlier notes keep theirs");
        assert!(!s.has_duplicate_note_ids());
    }

    /// A story whose footnote ids are all different isn't copied by the id repair (nor its
    /// notes): an edit leaves its composition cached.
    #[test]
    fn stories_without_repeated_ids_are_not_copied() {
        let (s, _) = nested();
        assert!(!s.has_duplicate_note_ids());
        let mut copy = s.clone();
        assert!(!copy.fix_note_ids());
        assert!(copy.notes.iter().zip(&s.notes).all(|(a, b)| Arc::ptr_eq(a, b)), "the notes are shared still");
        let mut d = crate::Document::new(&crate::build::NewDocument::default());
        let lid = d.default_layer();
        let (_, sid) =
            d.add_text_frame(crate::SpreadRef::Doc(0), crate::geom::Rect::new(36.0, 36.0, 200.0, 100.0), lid, "a", ParaFormat::default()).unwrap();
        *d.story_mut(sid).unwrap() = Story { id: sid, frames: d.story(sid).unwrap().frames.clone(), ..s };
        let mut edited = d.clone();
        edited.fix_note_ids();
        assert!(Arc::ptr_eq(&d.stories[&sid], &edited.stories[&sid]), "the story is shared still");
    }

    /// A chain of notes `levels` deep, each note's text `level N` (N from 1).
    fn chain(levels: usize) -> Story {
        let mut inner: Option<Story> = None;
        for level in (1..=levels).rev() {
            let mut st = Story::with_text(StoryId(1), &format!("level {level}"), ParaFormat::default());
            if let Some(below) = inner.take() {
                // Its note's text is the level below; every note's id is 1, as a hand-made file may have.
                let id = st.insert_note(st.len(), "", ParaFormat::default()).unwrap();
                Arc::make_mut(st.notes.iter_mut().find(|n| n.id == id).unwrap()).text = Story { id: StoryId(1), ..below };
            }
            inner = Some(st);
        }
        let mut top = Story::with_text(StoryId(1), "body", ParaFormat::default());
        let id = top.insert_note(top.len(), "", ParaFormat::default()).unwrap();
        Arc::make_mut(top.notes.iter_mut().find(|n| n.id == id).unwrap()).text = inner.unwrap();
        top
    }

    /// Notes nested past the depth limit, which only a file can hold, are written into the
    /// deepest note's text as export writes them (marks numbered in reading order): their text
    /// stays, shown, and nothing past the limit is left as a note.
    #[test]
    fn notes_past_the_depth_limit_are_written_into_the_deepest() {
        let mut s = chain(MAX_NOTE_DEPTH + 2);
        assert!(s.has_notes_too_deep());
        assert_eq!(s.fold_deep_notes("\t"), 2);
        assert!(!s.has_notes_too_deep());
        let mut deepest = &s;
        for _ in 0..MAX_NOTE_DEPTH {
            deepest = &deepest.notes[0].text;
        }
        assert!(deepest.notes.is_empty());
        let lb = crate::story::FORCED_LINE_BREAK;
        assert_eq!(deepest.text, format!("level {MAX_NOTE_DEPTH}1{lb}1\tlevel 62{lb}2\tlevel 7"));
        deepest.check().unwrap();
        s.check().unwrap();
        // Within the limit nothing changes.
        let mut within = chain(MAX_NOTE_DEPTH);
        let before = within.clone();
        assert_eq!(within.fold_deep_notes("\t"), 0);
        assert!(within.notes.iter().zip(&before.notes).all(|(a, b)| Arc::ptr_eq(a, b)));
    }

    /// Notes nested past the depth limit are kept but not reached.
    #[test]
    fn nesting_is_bounded() {
        let mut s = Story::with_text(StoryId(1), "x", ParaFormat::default());
        let mut id = s.insert_note(1, "x", ParaFormat::default()).unwrap();
        for _ in 0..MAX_NOTE_DEPTH + 2 {
            let next = s.next_note_id_deep();
            let n = s.note_mut(id).expect("reachable");
            let local = n.text.insert_note(1, "x", ParaFormat::default()).unwrap();
            Arc::make_mut(n.text.notes.iter_mut().find(|x| x.id == local).unwrap()).id = next;
            if s.note(next).is_none() {
                break;
            }
            id = next;
        }
        assert_eq!(s.note_depth(id), Some(MAX_NOTE_DEPTH), "the deepest reachable note");
        assert_eq!(s.nested_notes().len(), MAX_NOTE_DEPTH - 1);
    }

    /// Written out for InDesign: nested references as superscript marks, each nested note after
    /// a forced line break under the note it comes from (mark, separator, text).
    #[test]
    fn nested_notes_flatten_as_marks_and_line_breaks() {
        let (s, [a, _, c, d]) = nested();
        let mark = |id: u64| {
            if id == c {
                "2".to_string()
            } else if id == d {
                "3".to_string()
            } else {
                "?".to_string()
            }
        };
        let flat = s.note(a).unwrap().flattened(&mark, "\t");
        assert_eq!(flat.text, "c2 text\u{2028}2\td3 text\u{2028}3\tdeepest");
        assert!(flat.notes.is_empty() && !flat.text.contains(FOOTNOTE_REF));
        flat.check().unwrap();
        // The format of the character at `at` (char_format_at gives the one before a position).
        let sup = |at: usize| flat.char_format_at(at + flat.text[at..].chars().next().unwrap().len_utf8()).over.position;
        let at = |needle: &str| flat.text.find(needle).unwrap();
        assert_eq!(sup(at("2 text")), Some(Position::Superscript), "the reference's mark");
        assert_eq!(sup(at("2\td")), Some(Position::Superscript), "the nested note's mark");
        assert_eq!(sup(at("\td")), None, "the separator");
        assert_eq!(sup(at("deepest")), None, "the text");
        assert_eq!(flat.paras.len(), 1, "one paragraph: forced line breaks");
    }

    /// A story's footnotes are numbered after every footnote of the stories before it, nested
    /// ones included.
    #[test]
    fn footnote_start_counts_nested_notes() {
        let mut d = crate::Document::new(&crate::build::NewDocument::default());
        let lid = d.default_layer();
        let (_, first) =
            d.add_text_frame(crate::SpreadRef::Doc(0), crate::geom::Rect::new(36.0, 36.0, 200.0, 100.0), lid, "a", ParaFormat::default()).unwrap();
        let (_, second) =
            d.add_text_frame(crate::SpreadRef::Doc(0), crate::geom::Rect::new(36.0, 300.0, 200.0, 400.0), lid, "b", ParaFormat::default()).unwrap();
        let (st, _) = nested();
        let first_story = d.story_mut(first).unwrap();
        first_story.notes = st.notes.clone();
        first_story.text = format!("a{FOOTNOTE_REF}b{FOOTNOTE_REF}");
        first_story.chars[0].len = first_story.text.len();
        assert_eq!(d.footnote_start(second), 1 + 2 + 2, "two footnotes and two nested in the first");
    }

    #[test]
    fn labels_and_symbols() {
        let mut o = FootnoteOptions::default();
        assert_eq!(o.label(3, false), "3");
        o.style = NumberStyle::Symbols;
        assert_eq!(o.label(1, false), "*");
        assert_eq!(o.label(2, false), "†");
        assert_eq!(o.label(7, false), "**");
        o.style = NumberStyle::Arabic;
        o.prefix = "[".into();
        o.suffix = "]".into();
        o.affix_in = AffixIn::Reference;
        assert_eq!(o.label(4, false), "[4]");
        assert_eq!(o.label(4, true), "4");
    }

    fn marks(texts: &[&str], after: MarksAfter) -> CustomMarks {
        CustomMarks { marks: texts.iter().map(|t| NoteMark { text: (*t).into(), ..Default::default() }).collect(), after }
    }

    /// Custom marks: the user's sequence, then what comes after its last mark.
    #[test]
    fn custom_marks_follow_the_sequence_then_their_rule() {
        let seq = ["♩", "♪", "♫"];
        let label = |after: MarksAfter, n: u32| {
            let o = FootnoteOptions { custom_marks: Some(marks(&seq, after)), ..Default::default() };
            o.label(n, false)
        };
        for after in [MarksAfter::Double, MarksAfter::Repeat, MarksAfter::Counter, MarksAfter::Numbers] {
            assert_eq!([1, 2, 3].map(|n| label(after, n)), seq.map(String::from), "{after:?}");
        }
        assert_eq!([4, 6, 7].map(|n| label(MarksAfter::Double, n)), ["♩♩", "♫♫", "♩♩♩"]);
        assert_eq!([4, 7].map(|n| label(MarksAfter::Repeat, n)), ["♩", "♩"]);
        assert_eq!([4, 7].map(|n| label(MarksAfter::Counter, n)), ["♩2", "♩3"]);
        assert_eq!([4, 5].map(|n| label(MarksAfter::Numbers, n)), ["1", "2"]);
        // Any text: several characters, emoji; prefix and suffix as for numbers.
        let mut o = FootnoteOptions { custom_marks: Some(marks(&["[a]", "🎸"], MarksAfter::Double)), ..Default::default() };
        assert_eq!([1, 2].map(|n| o.label(n, false)), ["[a]", "🎸"]);
        o.prefix = "(".into();
        o.suffix = ")".into();
        o.affix_in = AffixIn::Both;
        assert_eq!(o.label(2, true), "(🎸)");
        // No marks with text: the numbering style, as without custom marks.
        let o = FootnoteOptions { custom_marks: Some(marks(&["", ""], MarksAfter::Double)), ..Default::default() };
        assert_eq!(o.label(2, false), "2");
    }

    /// Each mark can carry a character style of its own; numbers past the marks don't.
    #[test]
    fn custom_marks_carry_their_character_style() {
        let mut c = marks(&["♪", "*"], MarksAfter::Numbers);
        c.marks[0].char_style = "Music".into();
        let o = FootnoteOptions { custom_marks: Some(c), ..Default::default() };
        assert_eq!(o.mark_style(1).as_deref(), Some("Music"));
        assert_eq!(o.mark_style(2), None, "[None]: the reference's style alone");
        assert_eq!(o.mark_style(3), None, "a number past the marks");
        assert_eq!(FootnoteOptions::default().mark_style(1), None);
    }

    /// Labels stay small whatever a file or a command holds: a huge number, a long mark, many
    /// marks.
    #[test]
    fn custom_marks_bound_their_labels() {
        let long = "x".repeat(10_000);
        let o = FootnoteOptions { custom_marks: Some(marks(&[&long], MarksAfter::Double)), ..Default::default() };
        assert_eq!(o.label(1, false).chars().count(), MAX_MARK_CHARS);
        let doubled = o.label(u32::MAX, false);
        assert!(doubled.len() <= MAX_MARK_CHARS + 10, "counted past the repeats: {}", doubled.len());
        let many: Vec<String> = (0..1000).map(|i| i.to_string()).collect();
        let refs: Vec<&str> = many.iter().map(String::as_str).collect();
        let o = FootnoteOptions { custom_marks: Some(marks(&refs, MarksAfter::Repeat)), ..Default::default() };
        assert_eq!(o.label(MAX_CUSTOM_MARKS as u32 + 1, false), "0", "only the first marks are used");
        assert_eq!(o.label(0, false), "0", "start at 0 is the first mark");
        assert_eq!(
            FootnoteOptions { custom_marks: Some(marks(&["a"], MarksAfter::Numbers)), ..Default::default() }.label(u32::MAX, false),
            (u32::MAX - 1).to_string()
        );
    }
}
