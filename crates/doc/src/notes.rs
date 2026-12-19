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

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::attrs::{NumberStyle, Position};
use crate::ids::StoryId;
use crate::item::FirstBaseline;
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
        let pos = crate::story::floor_char_boundary(&self.text, pos);
        self.text[..pos].matches(FOOTNOTE_REF).count()
    }

    pub fn note(&self, id: u64) -> Option<&Footnote> {
        self.notes.iter().find(|n| n.id == id).map(|n| &**n)
    }

    /// Mutable footnote (copy-on-write); bumps the story revision.
    pub fn note_mut(&mut self, id: u64) -> Option<&mut Footnote> {
        let n = self.notes.iter_mut().find(|n| n.id == id)?;
        self.rev = self.rev.wrapping_add(1);
        Some(Arc::make_mut(n))
    }

    /// Byte offset of a footnote's reference character.
    pub fn note_anchor(&self, id: u64) -> Option<usize> {
        let k = self.notes.iter().position(|n| n.id == id)?;
        self.text.match_indices(FOOTNOTE_REF).nth(k).map(|(i, _)| i)
    }

    /// Insert a footnote reference at `pos` with the given footnote text. Returns the footnote
    /// id, or `None` if the story has no footnote for the new reference.
    pub fn insert_note(&mut self, pos: usize, text: &str, para: ParaFormat) -> Option<u64> {
        let pos = crate::story::floor_char_boundary(&self.text, pos.min(self.len()));
        let fmt = self.char_format_at(pos).clone();
        self.insert_with(pos, &FOOTNOTE_REF.to_string(), fmt);
        // A file may hold fewer footnotes than references; give every reference one.
        self.fix_notes();
        let k = self.notes_before(pos);
        let note = Arc::make_mut(self.notes.get_mut(k)?);
        note.text = Story::with_text(StoryId(0), text, para);
        Some(note.id)
    }

    pub(crate) fn next_note_id(&self) -> u64 {
        crate::ids::next_local_id(self.notes.iter().map(|n| n.id))
    }

    /// Insert empty footnotes for `n` new reference characters before which `k` references sit.
    pub(crate) fn notes_inserted(&mut self, k: usize, n: usize) {
        // The largest id so far, kept as ids are given out (finding it again for every new note
        // was quadratic in a batch); past the largest id, the free-id search as before.
        let mut max = self.notes.iter().map(|x| x.id).max().unwrap_or(0);
        for i in 0..n {
            let id = max.checked_add(1).unwrap_or_else(|| self.next_note_id());
            max = max.max(id);
            let mut text = Story::new(StoryId(0));
            text.chars[0].format = CharFormat::default();
            self.notes.insert((k + i).min(self.notes.len()), Arc::new(Footnote { id, text }));
        }
    }

    /// Make the footnote list match the reference characters (after wholesale text changes).
    pub fn fix_notes(&mut self) {
        let n = self.text.matches(FOOTNOTE_REF).count();
        if n < self.notes.len() {
            self.notes.truncate(n);
        } else if n > self.notes.len() {
            let k = self.notes.len();
            self.notes_inserted(k, n - k);
        }
    }

    pub(crate) fn check_notes(&self) -> Result<(), String> {
        let n = self.text.matches(FOOTNOTE_REF).count();
        if n != self.notes.len() {
            return Err(format!("story {}: {n} footnote references, {} footnotes", self.id.0, self.notes.len()));
        }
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
        let c = self.item_at(&loc)?.bounds().center();
        Some(self.first_page_of_spread(si) + sp.page_at_x(c.x).unwrap_or(0))
    }

    /// [`Self::page_of_item`] for an item that prints there: not hidden or nonprinting (itself or a
    /// group around it), not on a hidden or non-printable layer (members draw on the top-level
    /// item's), and not in an inactive state of a multi-state object.
    pub fn printed_page_of_item(&self, id: crate::ItemId) -> Option<usize> {
        self.item_prints(id).then(|| self.page_of_item(id)).flatten()
    }

    /// Whether the item and its ancestors allow printing, independent of page placement.
    pub fn item_prints(&self, id: crate::ItemId) -> bool {
        let Some(loc) = self.find(id) else { return false };
        !(1..=loc.path.len()).any(|n| {
            self.item_at(&crate::ItemLoc { spread: loc.spread, path: loc.path[..n].to_vec() }).is_some_and(|it| {
                it.hidden
                    || it.nonprinting
                    || n == 1 && self.layers.iter().any(|l| (!l.visible || !l.printable) && l.id == it.layer)
                    || n < loc.path.len() && !it.states.is_empty() && loc.path[n] != it.active_state
            })
        })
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
