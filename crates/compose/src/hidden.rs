//! Show Hidden Characters: which mark each character of a laid-out line shows, and where. The UI
//! draws the marks; this module decides them. [`mark_for`] is the one place a symbol is chosen.

use designcraft_doc::story;

use crate::{FrameText, Line, shape};

/// What a hidden character shows as. Shapes are one consistent set of symbols; sizes and
/// offsets are drawn in ems of the text at the mark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkKind {
    /// A middle dot centred in the advance (a word space).
    Dot,
    /// One of the fixed-width spaces, drawn as a pattern of bars and dots.
    FixedSpace(FixedSpace),
    /// A caret under the advance (nonbreaking space); `dot` adds a dot below it (fixed width).
    Caret { dot: bool },
    /// A heavy dash over the glyph, which stays as typed (nonbreaking hyphen).
    HyphenBar,
    /// A short dash at the x-height (discretionary hyphen).
    DiscretionaryHyphen,
    /// A dotted vertical line (zero-width space: the line may break here).
    DottedLine,
    /// A small chevron above the line (non-joiner).
    NonJoiner,
    /// A double chevron (tab).
    Tab,
    /// A bar with a chevron pointing at it (right indent tab).
    RightIndentTab,
    /// A bar with a crossbar (Indent to Here).
    IndentHere,
    /// A corner: a line with a short drop at its right end (forced line break).
    ForcedBreak,
    /// A pilcrow (end of paragraph).
    Pilcrow,
    /// A break that moves the text on: chevrons and dots tell the kinds apart.
    Break(BreakKind),
    /// A number sign (#).
    StoryEnd,
    /// A yen-like sign (anchored object).
    Anchored,
    /// A caret on a dotted stem (index marker).
    Index,
    /// Two dots (bookmark, hyperlink or cross-reference destination).
    Destination,
    /// A small square (table anchor).
    TableAnchor,
    /// A small arrow pointing right (left-to-right mark).
    LeftToRightMark,
    /// A small arrow pointing left (right-to-left mark).
    RightToLeftMark,
    /// A dotted caret (hidden conditional text).
    Hidden,
    /// A tint behind generated text (page numbers, references, variables).
    Tint,
}

/// The fixed-width spaces. Each has its own mark; the wider the space, the wider the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FixedSpace {
    Em,
    En,
    Ideographic,
    Third,
    Quarter,
    Sixth,
    Thin,
    Hair,
    Figure,
    Punctuation,
    Flush,
}

/// The characters that break text across columns, frames and pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreakKind {
    Column,
    Frame,
    Page,
    OddPage,
    EvenPage,
}

impl MarkKind {
    /// Marks of zero width that sit at one point; several at one place are drawn side by side.
    pub fn is_point(&self) -> bool {
        use MarkKind::*;
        matches!(
            self,
            NonJoiner
                | DiscretionaryHyphen
                | DottedLine
                | IndentHere
                | Break(_)
                | Anchored
                | Index
                | Destination
                | TableAnchor
                | Hidden
                | LeftToRightMark
                | RightToLeftMark
        )
    }
}

/// The distance between point marks at one place, in ems.
const POINT_SPACING: f64 = 0.3;

/// The width a point mark's ink needs from its start, in ems (the break marks' ink runs to
/// about 0.36 em).
const POINT_WIDTH: f64 = 0.4;

/// How far above its baseline the middle of a mark's ink sits, in ems (about half the x-height,
/// where the space dot is).
pub const MARK_MIDDLE_EM: f64 = 0.25;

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
    /// The direction one unit of its advance runs in frame space: [`UPRIGHT`] except for the tint
    /// of turned text, which runs along that text. Other marks stay upright in turned text.
    pub along: (f64, f64),
}

/// [`HiddenMark::along`] of a mark on an upright line.
pub const UPRIGHT: (f64, f64) = (1.0, 0.0);

impl HiddenMark {
    /// Where its advance starts and ends.
    pub fn span(&self) -> (designcraft_geom::Point, designcraft_geom::Point) {
        let (ax, ay) = self.along;
        (designcraft_geom::Point::new(self.x, self.baseline), designcraft_geom::Point::new(self.x + self.adv * ax, self.baseline + self.adv * ay))
    }
}

/// The mark story character `c` shows, if any. Generated text (a glyph with
/// [`crate::PlacedGlyph::generated_text`]) gets [`MarkKind::Tint`] before this is asked. Hidden
/// text ([`crate::PlacedGlyph::hidden_text`]) has no character of its own and is decided by
/// [`line_marks`].
pub fn mark_for(c: char) -> Option<MarkKind> {
    use self::FixedSpace as F;
    use MarkKind::*;
    let fixed = |f: F| Some(MarkKind::FixedSpace(f));
    match c {
        ' ' => Some(Dot),
        '\u{2003}' => fixed(F::Em),
        '\u{2002}' => fixed(F::En),
        '\u{3000}' => fixed(F::Ideographic),
        '\u{2004}' => fixed(F::Third),
        '\u{2005}' => fixed(F::Quarter),
        '\u{2006}' => fixed(F::Sixth),
        '\u{2009}' => fixed(F::Thin),
        '\u{200A}' => fixed(F::Hair),
        '\u{2007}' => fixed(F::Figure),
        '\u{2008}' => fixed(F::Punctuation),
        '\u{2001}' => fixed(F::Flush),
        '\u{A0}' => Some(Caret { dot: false }),
        '\u{202F}' => Some(Caret { dot: true }),
        '\u{2011}' => Some(HyphenBar),
        '\u{200B}' => Some(DottedLine),
        shape::SOFT_HYPHEN => Some(DiscretionaryHyphen),
        '\u{200C}' => Some(NonJoiner),
        '\u{200E}' => Some(LeftToRightMark),
        '\u{200F}' => Some(RightToLeftMark),
        '\t' => Some(Tab),
        story::RIGHT_INDENT_TAB => Some(RightIndentTab),
        story::INDENT_HERE => Some(IndentHere),
        story::FORCED_LINE_BREAK => Some(ForcedBreak),
        story::COLUMN_BREAK => Some(Break(BreakKind::Column)),
        story::FRAME_BREAK => Some(Break(BreakKind::Frame)),
        story::PAGE_BREAK => Some(Break(BreakKind::Page)),
        story::ODD_PAGE_BREAK => Some(Break(BreakKind::OddPage)),
        story::EVEN_PAGE_BREAK => Some(Break(BreakKind::EvenPage)),
        designcraft_doc::OBJECT_MARK => Some(Anchored),
        designcraft_doc::INDEX_MARK => Some(Index),
        designcraft_doc::ANCHOR_MARK => Some(Destination),
        story::TABLE_ANCHOR => Some(TableAnchor),
        // Generated text with nothing to show (an empty or undefined variable, a cross-reference
        // without a target, a section marker without text): a tint a little wider than nothing.
        story::SECTION_MARKER | designcraft_doc::XREF_MARK => Some(Tint),
        c if designcraft_doc::vars::var_index(c).is_some() => Some(Tint),
        _ => None,
    }
}

/// The marks of line `l` of a story with text `text`, in frame inner space.
pub fn line_marks(text: &str, l: &Line) -> Vec<HiddenMark> {
    let mut out: Vec<HiddenMark> = Vec::new();
    // The point marks at one place sit side by side: the position and how many came before.
    let mut stack = (f64::NAN, 0u32);
    // Whether the glyph before was a stand-in of hidden text: a run of them is one mark.
    let mut in_hidden = false;
    for g in l.glyphs.iter().filter(|g| !g.list_label) {
        let em = g.sy * g.face.units_per_em();
        let baseline = l.baseline + g.y;
        if g.generated_text.is_some() {
            // One tint across all of a generated text's glyphs.
            match out.last_mut() {
                Some(last) if last.kind == MarkKind::Tint && last.byte == g.byte => last.adv = (g.x + g.adv - last.x).max(last.adv),
                _ => out.push(HiddenMark { kind: MarkKind::Tint, x: g.x, adv: g.adv, baseline, em, byte: g.byte, along: UPRIGHT }),
            }
            in_hidden = false;
            continue;
        }
        if g.len == 0 {
            in_hidden = false;
            continue;
        }
        let was_hidden = std::mem::replace(&mut in_hidden, g.hidden_text);
        if g.hidden_text && was_hidden {
            continue;
        }
        let kind = if g.hidden_text { Some(MarkKind::Hidden) } else { mark_for(text.get(g.byte..).and_then(|t| t.chars().next()).unwrap_or('\0')) };
        let Some(kind) = kind else { continue };
        let adv = if kind.is_point() { 0.0 } else { g.adv };
        let mut x = g.x;
        if kind.is_point() {
            stack = if (stack.0 - g.x).abs() < 1e-6 { (g.x, stack.1 + 1) } else { (g.x, 0) };
            x += f64::from(stack.1) * POINT_SPACING * em;
        }
        out.push(HiddenMark { kind, x, adv, baseline, em, byte: g.byte, along: UPRIGHT });
    }
    if l.last_in_para {
        // The spaces trimmed off the line's end sit past `end_x`; the paragraph mark follows them.
        let end = l.glyphs.iter().filter(|g| g.len > 0 && !g.visible && g.x >= l.end_x - 1e-9).map(|g| g.x + g.adv).fold(l.end_x, f64::max);
        let kind = if l.range.end >= text.len() { MarkKind::StoryEnd } else { MarkKind::Pilcrow };
        let em = l.glyphs.iter().rev().find(|g| g.len > 0 && !g.list_label).map_or(l.ascent, |g| g.sy * g.face.units_per_em());
        // Point marks at the line's end (breaks, markers, anchors) have no advance, so they sit
        // where the paragraph mark would; it starts after the last of them.
        let after_points =
            out.iter().filter(|m| m.kind.is_point() && m.x >= l.end_x - 1e-6).map(|m| m.x + POINT_WIDTH * m.em + 1.0).fold(f64::MIN, f64::max);
        out.push(HiddenMark { kind, x: (end + 1.0).max(after_points), adv: 0.0, baseline: l.baseline, em, byte: l.range.end, along: UPRIGHT });
    }
    out
}

/// A frame's marks in frame inner space: its lines' marks, then its tables'. Each text cell
/// shows its own marks (nested tables included) with an end-of-story mark where its text
/// ends, and a table paragraph's pilcrow sits after the last row's bottom right corner. A
/// table's own glyph-less line has no marks: that pilcrow is its paragraph end.
pub fn frame_marks(text: &str, ft: &FrameText) -> Vec<HiddenMark> {
    let mut out: Vec<HiddenMark> =
        ft.lines.iter().enumerate().filter(|(i, _)| !ft.tables.iter().any(|t| t.line == *i)).flat_map(|(_, l)| line_marks(text, l)).collect();
    for t in &ft.tables {
        for c in t.cells.iter().filter(|c| c.graphic.is_none()) {
            if let Some(cf) = c.text.frames.first() {
                // Through the cell's text transform, so turned text keeps its marks. A tint runs along the turned
                // text. The mark glyphs stay upright, each centred on where the middle of the turned mark lands:
                // half way along its advance, MARK_MIDDLE_EM up from its baseline.
                let xf = c.text_xf();
                out.extend(frame_marks(&c.source, cf).into_iter().map(|m| {
                    if m.kind == MarkKind::Tint {
                        let (start, end) = m.span();
                        let (p, q) = (xf * start, xf * end);
                        let unit = (xf * designcraft_geom::Point::new(m.along.0, m.along.1)) - (xf * designcraft_geom::Point::ORIGIN);
                        let along = if m.adv.abs() > 1e-9 { (q - p) / m.adv } else { unit };
                        return HiddenMark { x: p.x, baseline: p.y, along: (along.x, along.y), ..m };
                    }
                    let rise = MARK_MIDDLE_EM * m.em;
                    let p = xf * designcraft_geom::Point::new(m.x + m.adv / 2.0, m.baseline - rise);
                    HiddenMark { x: p.x - m.adv / 2.0, baseline: p.y + rise, ..m }
                }));
            }
        }
        if t.last {
            let byte = text[t.anchor..].find('\n').map_or(text.len(), |i| t.anchor + i);
            out.push(HiddenMark { kind: MarkKind::Pilcrow, x: t.rect.x1 + 1.0, adv: 0.0, baseline: t.rect.y1, em: 12.0, byte, along: UPRIGHT });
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
    fn a_fixed_space_mark_spans_its_advance() {
        let all = marks("a\u{2003}b\u{2009}c");
        let em = all.iter().find(|m| m.kind == MarkKind::FixedSpace(FixedSpace::Em)).expect("em space mark");
        let thin = all.iter().find(|m| m.kind == MarkKind::FixedSpace(FixedSpace::Thin)).expect("thin space mark");
        assert!(em.adv > 0.0 && thin.adv > 0.0, "{all:?}");
        assert!(em.adv > 4.0 * thin.adv, "an em space is wider than a thin one: {all:?}");
        assert!(thin.x > em.x + em.adv, "each mark spans its own space: {all:?}");
    }

    #[test]
    fn markers_at_one_place_sit_side_by_side() {
        let text = format!("ab{}{}{}cd", designcraft_doc::OBJECT_MARK, designcraft_doc::INDEX_MARK, designcraft_doc::ANCHOR_MARK);
        let points: Vec<HiddenMark> = marks(&text).into_iter().filter(|m| m.kind.is_point()).collect();
        assert_eq!(points.len(), 3, "{points:?}");
        assert!(points.windows(2).all(|w| w[1].x > w[0].x + 0.1 * w[0].em), "each marker has its own place: {points:?}");
    }

    #[test]
    fn a_note_anchor_has_no_hidden_character_mark() {
        // The note indicator (render's `note_indicators`) is the anchor's only mark.
        let text = format!("ab{}cd", designcraft_doc::NOTE_MARK);
        let all = marks(&text);
        assert!(all.iter().all(|m| m.byte != 2), "{all:?}");
    }

    #[test]
    fn a_column_break_shows_its_own_mark_and_the_paragraph_end() {
        let text = format!("ab{}\ncd", story::COLUMN_BREAK);
        let all = marks(&text);
        assert!(all.iter().any(|m| m.kind == MarkKind::Break(BreakKind::Column) && m.byte == 2), "{all:?}");
        assert_eq!(all.iter().filter(|m| m.kind == MarkKind::Pilcrow).count(), 1, "the paragraph still ends with a pilcrow: {all:?}");
    }

    #[test]
    fn the_paragraph_mark_starts_after_the_point_marks_at_the_line_end() {
        let breaks = [story::COLUMN_BREAK, story::FRAME_BREAK, story::PAGE_BREAK, story::ODD_PAGE_BREAK, story::EVEN_PAGE_BREAK];
        let markers = [designcraft_doc::INDEX_MARK, designcraft_doc::ANCHOR_MARK, designcraft_doc::OBJECT_MARK];
        let texts = breaks.iter().chain(&markers).map(|c| format!("ab{c}\ncd")).chain([format!("ab{}{}\ncd", markers[0], markers[1])]);
        for text in texts {
            let all = marks(&text);
            let pilcrow = all.iter().find(|m| m.kind == MarkKind::Pilcrow && m.byte == text.find('\n').unwrap()).expect("pilcrow");
            for p in all.iter().filter(|m| m.kind.is_point()) {
                assert!(pilcrow.x >= p.x + 0.36 * p.em, "the pilcrow covers a point mark: {all:?}");
            }
        }
    }

    #[test]
    fn hidden_text_shows_one_mark_for_the_whole_run() {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 400.0, 400.0), lid, "ab cdefg hi", Default::default()).unwrap();
        d.story_mut(sid).unwrap().format_chars(3..8, |f| f.over.change = Some(designcraft_doc::ChangeMark::Deleted));
        let cs = compose_story(&d, sid, &ComposeOptions::default());
        let text = d.story(sid).unwrap().text.clone();
        let all: Vec<HiddenMark> = cs.frames.iter().flat_map(|ft| frame_marks(&text, ft)).collect();
        let hidden: Vec<_> = all.iter().filter(|m| m.kind == MarkKind::Hidden).collect();
        assert_eq!(hidden.len(), 1, "{all:?}");
        assert_eq!(hidden[0].byte, 3, "{all:?}");
    }

    #[test]
    fn a_typed_word_joiner_is_not_hidden_text() {
        let all = marks("ab\u{2060}cd");
        assert!(all.iter().all(|m| m.kind != MarkKind::Hidden), "{all:?}");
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
            '\u{200E}',
            '\u{200F}',
            '\t',
            story::RIGHT_INDENT_TAB,
            story::INDENT_HERE,
            story::FORCED_LINE_BREAK,
            designcraft_doc::OBJECT_MARK,
            designcraft_doc::INDEX_MARK,
            designcraft_doc::ANCHOR_MARK,
            story::TABLE_ANCHOR,
            story::PAGE_NUMBER,
            designcraft_doc::FOOTNOTE_REF,
            // Generated text that is empty: no variable defined, no cross-reference target.
            designcraft_doc::vars::var_char(0).unwrap(),
            designcraft_doc::XREF_MARK,
            story::SECTION_MARKER,
        ];
        for c in specials {
            let text = format!("ab{c}cd");
            let all = marks(&text);
            assert!(all.iter().any(|m| m.byte == 2), "U+{:04X} shows no mark: {all:?}", c as u32);
        }
        for c in [story::COLUMN_BREAK, story::FRAME_BREAK, story::PAGE_BREAK, story::ODD_PAGE_BREAK, story::EVEN_PAGE_BREAK] {
            let all = marks(&format!("ab{c}\ncd"));
            assert!(all.iter().any(|m| matches!(m.kind, MarkKind::Break(_)) && m.byte == 2), "U+{:04X} shows no break mark: {all:?}", c as u32);
        }
    }
}
