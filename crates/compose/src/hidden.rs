//! Show Hidden Characters: which mark each character of a laid-out line shows, and where. The UI
//! draws the marks; this module decides them. [`mark_for`] is the one place a symbol is chosen.

use designcraft_doc::story::{self, is_break_char};

use crate::{FrameText, Line, shape};

/// What a hidden character shows as. Sizes and offsets are drawn in ems of the text at the mark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkKind {
    /// A middle dot centred in the advance; `tie` adds an arc under it (no break here).
    Dot { tie: bool },
    /// A bracket under the whole advance with its label inside; `tie` adds an arc under it.
    Bracket { label: Option<char>, tie: bool },
    /// An arc under the glyph, which stays as typed.
    Tie,
    /// A dotted vertical line (the line may break here); `hyphen` adds a short hyphen on top.
    DottedLine { hyphen: bool },
    /// A broken vertical bar (kept apart, not a break).
    BrokenBar,
    /// An arrow across the advance; `bar` ends it in a bar.
    Arrow { bar: bool },
    /// A tick from the x-height to below the baseline with a foot to the right.
    IndentTick,
    /// An arrow down then left.
    BentArrow,
    /// A pilcrow; `letter` puts a box with that letter right above it (the break that ends the
    /// paragraph).
    Pilcrow { letter: Option<char> },
    /// A small filled square.
    StoryEnd,
    /// A stem from the baseline to a box above the cap height listing each marker's letter.
    Pin { letters: String },
    /// A tint behind generated text (page numbers, references, variables).
    Tint,
}

/// One mark in frame inner space.
#[derive(Clone, Debug, PartialEq)]
pub struct HiddenMark {
    pub kind: MarkKind,
    /// Where the mark starts on its baseline, and the advance it spans (0 for a point).
    pub x: f64,
    pub adv: f64,
    pub baseline: f64,
    /// The em of the text at the mark.
    pub em: f64,
    /// The story byte it marks (the paragraph separator's for a paragraph end).
    pub byte: usize,
}

/// The mark story character `c` shows, if any. Generated text (a glyph with
/// [`crate::PlacedGlyph::generated_text`]) gets [`MarkKind::Tint`] before this is asked.
pub fn mark_for(c: char) -> Option<MarkKind> {
    use MarkKind::*;
    let bracket = |label: char| Some(Bracket { label: Some(label), tie: false });
    let pilcrow = |letter: char| Some(Pilcrow { letter: Some(letter) });
    let pin = |letter: char| Some(Pin { letters: letter.to_string() });
    match c {
        ' ' => Some(Dot { tie: false }),
        '\u{2003}' => bracket('M'),
        '\u{2002}' => bracket('N'),
        '\u{2004}' => bracket('3'),
        '\u{2005}' => bracket('4'),
        '\u{2006}' => bracket('6'),
        '\u{2009}' => bracket('t'),
        '\u{200A}' => bracket('h'),
        '\u{2007}' => bracket('0'),
        '\u{2008}' => bracket('.'),
        '\u{2001}' => bracket('F'),
        '\u{3000}' => bracket('I'),
        '\u{A0}' => Some(Dot { tie: true }),
        '\u{202F}' => Some(Bracket { label: None, tie: true }),
        '\u{2011}' => Some(Tie),
        '\u{200B}' => Some(DottedLine { hyphen: false }),
        shape::SOFT_HYPHEN => Some(DottedLine { hyphen: true }),
        '\u{200C}' => Some(BrokenBar),
        '\t' => Some(Arrow { bar: false }),
        story::RIGHT_INDENT_TAB => Some(Arrow { bar: true }),
        story::INDENT_HERE => Some(IndentTick),
        story::FORCED_LINE_BREAK => Some(BentArrow),
        story::COLUMN_BREAK => pilcrow('C'),
        story::FRAME_BREAK => pilcrow('F'),
        story::PAGE_BREAK => pilcrow('P'),
        story::ODD_PAGE_BREAK => pilcrow('O'),
        story::EVEN_PAGE_BREAK => pilcrow('E'),
        designcraft_doc::OBJECT_MARK => pin('A'),
        designcraft_doc::INDEX_MARK => pin('I'),
        designcraft_doc::ANCHOR_MARK => pin('B'),
        designcraft_doc::NOTE_MARK => pin('N'),
        story::TABLE_ANCHOR => pin('T'),
        shape::HIDDEN => pin('H'),
        _ => None,
    }
}

/// The marks of line `l` of a story with text `text`, in frame inner space.
pub fn line_marks(text: &str, l: &Line) -> Vec<HiddenMark> {
    let mut out: Vec<HiddenMark> = Vec::new();
    // A break character ends its paragraph: its letter goes on the paragraph's pilcrow.
    let ending_break = l
        .last_in_para
        .then(|| text.get(..l.range.end).and_then(|t| t.char_indices().next_back()))
        .flatten()
        .filter(|&(i, c)| is_break_char(c) && i >= l.range.start);
    for g in l.glyphs.iter().filter(|g| !g.list_label) {
        let em = g.sy * g.face.units_per_em();
        let baseline = l.baseline + g.y;
        if g.generated_text.is_some() {
            // One tint across all of a generated text's glyphs.
            match out.last_mut() {
                Some(last) if last.kind == MarkKind::Tint && last.byte == g.byte => last.adv = (g.x + g.adv - last.x).max(last.adv),
                _ => out.push(HiddenMark { kind: MarkKind::Tint, x: g.x, adv: g.adv, baseline, em, byte: g.byte }),
            }
            continue;
        }
        if g.len == 0 {
            continue;
        }
        let ch = if g.rendered_char == shape::HIDDEN { shape::HIDDEN } else { text.get(g.byte..).and_then(|t| t.chars().next()).unwrap_or('\0') };
        let Some(kind) = mark_for(ch) else { continue };
        if ending_break.is_some_and(|(i, _)| i == g.byte) {
            continue;
        }
        if let MarkKind::Pin { letters } = &kind {
            // Markers at one place share one pin that lists each kind once.
            if let Some(HiddenMark { kind: MarkKind::Pin { letters: all }, x, .. }) = out.last_mut()
                && (*x - g.x).abs() < 1e-6
            {
                for c in letters.chars() {
                    if !all.contains(c) {
                        all.push(c);
                    }
                }
                continue;
            }
        }
        let adv = if matches!(kind, MarkKind::Pin { .. }) { 0.0 } else { g.adv };
        out.push(HiddenMark { kind, x: g.x, adv, baseline, em, byte: g.byte });
    }
    if l.last_in_para {
        // The spaces trimmed off the line's end sit past `end_x`; the paragraph mark follows them.
        let end = l.glyphs.iter().filter(|g| g.len > 0 && !g.visible && g.x >= l.end_x - 1e-9).map(|g| g.x + g.adv).fold(l.end_x, f64::max);
        let kind = if l.range.end >= text.len() {
            MarkKind::StoryEnd
        } else {
            MarkKind::Pilcrow {
                letter: ending_break.and_then(|(_, c)| match mark_for(c) {
                    Some(MarkKind::Pilcrow { letter }) => letter,
                    _ => None,
                }),
            }
        };
        let em = l.glyphs.iter().rev().find(|g| g.len > 0 && !g.list_label).map_or(l.ascent, |g| g.sy * g.face.units_per_em());
        out.push(HiddenMark { kind, x: end + 1.0, adv: 0.0, baseline: l.baseline, em, byte: l.range.end });
    }
    out
}

/// A frame's marks in frame inner space: its lines' marks, then its tables'. Each text cell
/// shows its own marks (nested tables included) with an end-of-story square where its text
/// ends, and a table paragraph's pilcrow sits after the last row's bottom right corner. A
/// table's own glyph-less line has no marks: that pilcrow is its paragraph end.
pub fn frame_marks(text: &str, ft: &FrameText) -> Vec<HiddenMark> {
    let mut out: Vec<HiddenMark> =
        ft.lines.iter().enumerate().filter(|(i, _)| !ft.tables.iter().any(|t| t.line == *i)).flat_map(|(_, l)| line_marks(text, l)).collect();
    for t in &ft.tables {
        for c in t.cells.iter().filter(|c| c.graphic.is_none()) {
            if let Some(cf) = c.text.frames.first() {
                out.extend(frame_marks(&c.source, cf).into_iter().map(|m| HiddenMark {
                    x: m.x + c.origin.x,
                    baseline: m.baseline + c.origin.y,
                    ..m
                }));
            }
        }
        if t.last {
            let byte = text[t.anchor..].find('\n').map_or(text.len(), |i| t.anchor + i);
            out.push(HiddenMark { kind: MarkKind::Pilcrow { letter: None }, x: t.rect.x1 + 1.0, adv: 0.0, baseline: t.rect.y1, em: 12.0, byte });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use designcraft_doc::build::NewDocument;
    use designcraft_doc::{Document, SpreadRef};
    use designcraft_geom::Rect;

    use super::*;
    use crate::{ComposeOptions, compose_story};

    /// The marks of a one-frame story with `text`, in order.
    fn marks(text: &str) -> Vec<HiddenMark> {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 400.0, 400.0), lid, text, Default::default()).unwrap();
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let text = d.story(sid).unwrap().text.clone();
        cs.frames.iter().flat_map(|ft| frame_marks(&text, ft)).collect()
    }

    #[test]
    fn a_fixed_space_bracket_spans_its_advance() {
        let all = marks("a\u{2003}b\u{2009}c");
        let em = all.iter().find(|m| m.kind == MarkKind::Bracket { label: Some('M'), tie: false }).expect("em space bracket");
        let thin = all.iter().find(|m| m.kind == MarkKind::Bracket { label: Some('t'), tie: false }).expect("thin space bracket");
        assert!(em.adv > 0.0 && thin.adv > 0.0, "{all:?}");
        assert!(em.adv > 4.0 * thin.adv, "an em space is wider than a thin one: {all:?}");
        assert!(thin.x > em.x + em.adv, "each bracket spans its own space: {all:?}");
    }

    #[test]
    fn markers_at_one_place_share_one_pin() {
        let text = format!("ab{}{}{}cd", designcraft_doc::OBJECT_MARK, designcraft_doc::INDEX_MARK, designcraft_doc::ANCHOR_MARK);
        let pins: Vec<String> = marks(&text)
            .into_iter()
            .filter_map(|m| match m.kind {
                MarkKind::Pin { letters } => Some(letters),
                _ => None,
            })
            .collect();
        assert_eq!(pins.len(), 1, "{pins:?}");
        assert_eq!(pins[0].chars().count(), 3, "{pins:?}");
    }

    #[test]
    fn a_column_break_puts_its_letter_on_the_pilcrow() {
        let text = format!("ab{}\ncd", story::COLUMN_BREAK);
        let all = marks(&text);
        let ends: Vec<_> = all.iter().filter(|m| matches!(m.kind, MarkKind::Pilcrow { .. })).collect();
        assert_eq!(ends.len(), 1, "the break shows once, on its paragraph's end: {all:?}");
        assert_eq!(ends[0].kind, MarkKind::Pilcrow { letter: Some('C') });
    }

    /// Every special character shows something (designcraft#3591: U+202F showed nothing).
    #[test]
    fn every_special_character_shows_a_mark() {
        let specials = [
            '\u{20}',
            '\u{2003}',
            '\u{2002}',
            '\u{2004}',
            '\u{2005}',
            '\u{2006}',
            '\u{2009}',
            '\u{200A}',
            '\u{2007}',
            '\u{2008}',
            '\u{2001}',
            '\u{3000}',
            '\u{A0}',
            '\u{202F}',
            '\u{2011}',
            '\u{200B}',
            '\u{AD}',
            '\u{200C}',
            '\t',
            story::RIGHT_INDENT_TAB,
            story::INDENT_HERE,
            story::FORCED_LINE_BREAK,
            designcraft_doc::OBJECT_MARK,
            designcraft_doc::INDEX_MARK,
            designcraft_doc::ANCHOR_MARK,
            designcraft_doc::NOTE_MARK,
            story::TABLE_ANCHOR,
            story::PAGE_NUMBER,
            designcraft_doc::FOOTNOTE_REF,
        ];
        for c in specials {
            let text = format!("ab{c}cd");
            let all = marks(&text);
            assert!(all.iter().any(|m| m.byte == 2), "U+{:04X} shows no mark: {all:?}", c as u32);
        }
        for c in [story::COLUMN_BREAK, story::FRAME_BREAK, story::PAGE_BREAK, story::ODD_PAGE_BREAK, story::EVEN_PAGE_BREAK] {
            let all = marks(&format!("ab{c}\ncd"));
            assert!(all.iter().any(|m| matches!(m.kind, MarkKind::Pilcrow { letter: Some(_) })), "U+{:04X} shows no letter: {all:?}", c as u32);
        }
    }
}
