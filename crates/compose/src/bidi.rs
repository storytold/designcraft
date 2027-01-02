//! Paragraph-wide Unicode bidi input, retaining cluster offsets through line breaking.
use super::shape::Glyph;
use designcraft_doc::arabic::CharacterDirection as D;

/// `explicit_controls`: the text's own explicit bidi controls (embeddings, overrides, isolates)
/// take effect; otherwise each is replaced by a WORD JOINER (U+2060, as long in UTF-8), which
/// doesn't change levels.
pub fn paragraph_text(glyphs: &mut [Glyph], source: &str, explicit_controls: bool) -> String {
    use unicode_bidi::BidiClass::{FSI, LRE, LRI, LRO, PDF, PDI, RLE, RLI, RLO};
    let neutral = |c: char| match unicode_bidi::bidi_class(c) {
        LRE | RLE | LRO | RLO | PDF | LRI | RLI | FSI | PDI if !explicit_controls => '\u{2060}',
        _ => c,
    };
    let mut text = String::new();
    let mut direction = D::Default;
    let mut previous: Option<(usize, usize, usize)> = None;
    for g in glyphs {
        if g.len == 0
            && let Some((byte, start, end)) = previous
            && byte == g.byte
        {
            g.bidi_offset = start;
            g.bidi_end = end;
            continue;
        }
        if g.character_direction != direction {
            if direction != D::Default {
                text.push('\u{202C}');
            }
            direction = g.character_direction;
            match direction {
                D::Default => {}
                D::LeftToRight => text.push('\u{202D}'),
                D::RightToLeft => text.push('\u{202E}'),
            }
        }
        g.bidi_offset = text.len();
        if g.len > 0 && g.display_char == g.ch {
            match source.get(g.byte..g.byte.saturating_add(g.len)) {
                Some(s) => text.extend(s.chars().map(neutral)),
                None => text.push(neutral(g.display_char)),
            }
        } else {
            text.push(neutral(g.display_char));
        }
        g.bidi_end = text.len();
        previous = (g.len > 0).then_some((g.byte, g.bidi_offset, g.bidi_end));
    }
    if direction != D::Default {
        text.push('\u{202C}');
    }
    text
}

/// Correct single-character mirrored clusters when their paragraph direction differs
/// from the independently shaped run. Keep kerning/tracking in the advance delta.
pub fn resolve_mirroring(glyphs: &mut [Glyph], info: &unicode_bidi::BidiInfo<'_>) {
    for i in 0..glyphs.len() {
        let g = &glyphs[i];
        let single = g.len == g.display_char.len_utf8() && glyphs.get(i + 1).is_none_or(|next| next.byte != g.byte);
        // A generated glyph of its own character, such as a bracket of a footnote's number: the
        // label's glyphs share one source offset, so they were skipped and `(1)` read `)1(` in a
        // right-to-left footnote (#2964).
        let generated = g.len == 0 && g.generated_text.as_deref().is_some_and(|t| t.chars().eq(std::iter::once(g.display_char)));
        if !single && !generated {
            mirror_under_marks(glyphs, i, info);
            continue;
        }
        let rtl = info.levels.get(g.bidi_offset).is_some_and(|l| l.is_rtl());
        if rtl == g.shaping_rtl {
            continue;
        }
        let Some(mirror) = unicode_bidi_mirroring::get_mirrored(g.display_char) else { continue };
        let gid = g.face.glyph_for(if rtl { mirror } else { g.display_char });
        if gid != 0 {
            let g = &mut glyphs[i];
            g.adv += (g.face.advance(gid) - g.face.advance(g.gid)) * g.sx;
            g.gid = gid;
            g.shaping_rtl = rtl;
        }
    }
}

/// [`resolve_mirroring`] for a mirrored character with combining marks on it, which is one
/// cluster of several glyphs: its own glyph is corrected as a character alone is. Done from the
/// glyph that holds the cluster's text.
fn mirror_under_marks(glyphs: &mut [Glyph], i: usize, info: &unicode_bidi::BidiInfo<'_>) {
    let g = &glyphs[i];
    if g.len == 0 || g.generated_text.is_some() {
        return;
    }
    let mut chars = info.text.get(g.bidi_offset..g.bidi_end).unwrap_or("").chars();
    let Some(base) = chars.next() else { return };
    let marked = chars.clone().next().is_some() && chars.all(|c| super::shape::is_mark(c) || super::shape::is_spacing_mark(c));
    let rtl = info.levels.get(g.bidi_offset).is_some_and(|l| l.is_rtl());
    if !marked || rtl == g.shaping_rtl {
        return;
    }
    let Some(mirror) = unicode_bidi_mirroring::get_mirrored(base) else { return };
    let (shaped, wanted) = if rtl { (base, mirror) } else { (mirror, base) };
    let (shaped, wanted) = (g.face.glyph_for(shaped), g.face.glyph_for(wanted));
    if shaped == 0 || wanted == 0 {
        return;
    }
    let byte = g.byte;
    let start = glyphs[..i].iter().rposition(|x| x.byte != byte).map_or(0, |j| j + 1);
    let end = glyphs[i..].iter().position(|x| x.byte != byte).map_or(glyphs.len(), |j| i + j);
    for x in &mut glyphs[start..end] {
        if x.gid == shaped {
            x.adv += (x.face.advance(wanted) - x.face.advance(shaped)) * x.sx;
            x.gid = wanted;
        }
        x.shaping_rtl = rtl;
    }
}
