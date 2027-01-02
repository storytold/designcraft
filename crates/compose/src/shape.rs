//! Paragraph → styled, positioned glyphs (before line breaking).

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use designcraft_doc::{Capitalization, CharProps, Kerning, Leading, Position, Story, Styles, story};
use designcraft_fonts::{FaceRef, Feature, FontFace, ScopedFonts, ShapedGlyph, feature};

use crate::RunStyle;

/// One glyph with every character attribute applied, in points.
#[derive(Clone, Debug)]
pub struct Glyph {
    pub face: FaceRef,
    pub gid: u32,
    /// Story byte offset of the cluster and its byte length (0 for generated glyphs).
    pub byte: usize,
    pub len: usize,
    /// First source character of the cluster (special characters keep their code).
    pub ch: char,
    /// What a generated glyph (page number, list label) reads as in exported text, since its
    /// `byte..byte + len` holds a marker or nothing: the cluster's text on its first glyph, empty
    /// on the others. `None` for story text, which reads as its source bytes.
    pub generated_text: Option<Box<str>>,
    /// Advance in points (tracking and horizontal scale applied).
    pub adv: f64,
    pub dx: f64,
    pub dy: f64,
    /// Font units → points (incl. horizontal / vertical scale).
    pub sx: f64,
    pub sy: f64,
    /// Baseline shift (positive = up), including super/subscript.
    pub shift: f64,
    pub ascent: f64,
    /// The font's typographic ascender at the point size (vertical scale doesn't apply): the Ascent
    /// first baseline offset.
    pub typo_ascent: f64,
    pub descent: f64,
    /// The leading this character asks for (absolute, or auto = size × auto %).
    pub leading: f64,
    /// Cap height and x height, scaled like `ascent`: the Cap Height and x Height first baseline
    /// offsets.
    pub cap: f64,
    pub xh: f64,
    pub size: f64,
    /// Index into the composed story's [`RunStyle`] table.
    pub style: u32,
    /// Unbreakable (No Break).
    pub no_break: bool,
    pub locked_advance: bool,
    /// Tate-chu-yoko in a vertical frame: [centre of the group's em along the line from `x`,
    /// this glyph's left edge across the line from that centre, the em] (see [`collapse_tcy`]).
    pub tcy: Option<[f64; 3]>,
    pub tcy_offset: [f64; 2],
    /// Width of a word space (U+0020) in this glyph's font, size and horizontal scale: the unit of
    /// word and letter spacing in justification.
    pub space: f64,
    /// Resolved CJK boundary constraint, independent of glyph outlines.
    pub break_after: Option<bool>,
    pub cjk_hang: f64,
    /// The tracking after this glyph, which hangs past the measure when the glyph ends a line (as in
    /// InDesign, where a line that fits but for its last glyph's tracking is not overset).
    pub track_hang: f64,
    pub moji: crate::mojikumi::Metrics,
    pub ideographic_space_elastic: bool,
    pub character_alignment: designcraft_doc::cjk::CharacterAlignment,
    pub leading_model: designcraft_doc::cjk::LeadingModel,
    pub character_direction: designcraft_doc::arabic::CharacterDirection,
    pub display_char: char,
    /// Actual shaped character, including generated labels, for glyph diagnostics.
    pub rendered_char: char,
    pub bidi_offset: usize,
    pub bidi_end: usize,
    pub allow_kashidas: bool,
    pub safe_tatweel_before: bool,
    pub shaping_rtl: bool,
    /// Tracking and manual kerning included in `adv`, the space after the character in reading
    /// order. Right-to-left, that is at the glyph's left (see `reorder_visual`).
    pub track: f64,
    /// The character's language as a BCP 47 tag ([`designcraft_doc::language_tag`]).
    pub lang: Option<&'static str>,
    /// Upright in a vertical frame: shaped top to bottom (`adv` is its vertical advance) and hung
    /// from its vertical origin on the line's centre (see [`crate::PlacedGlyph::vertical_xf`]).
    pub upright: bool,
    /// Part of the bullet or number the paragraph's list adds: not the line's own text, so it
    /// doesn't raise the Ascent first baseline.
    pub list_label: bool,
    /// The zero-width stand-in of one character of hidden conditional text or a tracked
    /// deletion (see [`HIDDEN`]); a typed U+2060 is not one.
    pub hidden_text: bool,
}

impl Glyph {
    pub fn is_space(&self) -> bool {
        matches!(self.ch, ' ' | '\u{2002}'..='\u{200A}') || (self.ch == '\u{3000}' && self.ideographic_space_elastic)
    }
    /// A space whose width justification and word spacing vary: U+0020, the nonbreaking space
    /// U+00A0 and an elastic ideographic space. Fixed-width spaces (U+2002–U+200A, U+202F) get no
    /// word-space stretch or shrink.
    pub fn is_word_space(&self) -> bool {
        matches!(self.ch, ' ' | NBSP) || (self.ch == '\u{3000}' && self.ideographic_space_elastic)
    }
    /// A space that justification treats as a word space rather than a letter: [`Self::is_space`]
    /// plus U+00A0, which is never a break opportunity.
    pub fn is_justify_space(&self) -> bool {
        self.is_space() || self.ch == NBSP
    }
    pub fn is_letter(&self) -> bool {
        crate::hyphen::is_letter(self.ch)
    }
}

pub const SOFT_HYPHEN: char = '\u{AD}';
pub const NBSP: char = '\u{A0}';

/// Shaped paragraph.
pub struct ShapedPara {
    pub glyphs: Vec<Glyph>,
    /// Byte range of the paragraph text (without its `\n`).
    pub range: std::ops::Range<usize>,
}

/// A resolved piece of a paragraph: one character format (and overlay) over `range`.
struct Piece {
    range: std::ops::Range<usize>,
    props: CharProps,
    style: u32,
    /// Shaping settings for the style (a missing font turns glyph fallback on).
    env: TypeEnv,
    /// Hidden conditional text or tracked deletions: laid out as zero-width place-holders.
    hidden: bool,
    /// A note reference set in a composite font: its label is shaped alone, each part in the
    /// composite entry's font.
    composite_note: bool,
}

/// How a run shaped as one spans its pieces: the style of each byte (`(first byte, style)` in
/// story order) and, when the pieces differ in feature switches, each piece's switches over its
/// story bytes ([`switch_features`]).
struct StyleRuns<'a> {
    styles: &'a [(usize, u32)],
    switches: &'a [(std::ops::Range<usize>, Feature)],
}

impl<'a> StyleRuns<'a> {
    /// A run in `styles` whose pieces share their feature switches (those of its properties).
    fn of(styles: &'a [(usize, u32)]) -> Self {
        StyleRuns { styles, switches: &[] }
    }

    fn at(&self, byte: usize) -> u32 {
        let k = self.styles.partition_point(|&(start, _)| start <= byte);
        self.styles.get(k.saturating_sub(1)).map_or(0, |&(_, s)| s)
    }
}

/// The attributes that decide how text is shaped: `p` with everything that only paints the
/// glyphs (colour, stroke, underline and strikethrough, skew, markers) reset, so two pieces with
/// equal keys can be shaped as one. Feature switches (Ligatures, OpenType features) are reset too:
/// a run shaped as one applies each piece's over its own text. Attributes not listed here keep
/// pieces apart.
fn shaping_key(p: &CharProps) -> CharProps {
    let d = CharProps::default();
    CharProps {
        skew: d.skew,
        fill: d.fill,
        fill_tint: d.fill_tint,
        stroke: d.stroke,
        stroke_tint: d.stroke_tint,
        stroke_weight: d.stroke_weight,
        underline: d.underline,
        strikethrough: d.strikethrough,
        underline_weight: d.underline_weight,
        underline_offset: d.underline_offset,
        underline_color: d.underline_color,
        underline_tint: d.underline_tint,
        strikethrough_weight: d.strikethrough_weight,
        strikethrough_offset: d.strikethrough_offset,
        strikethrough_color: d.strikethrough_color,
        strikethrough_tint: d.strikethrough_tint,
        ruby: d.ruby,
        kenten: d.kenten,
        kenten_character: d.kenten_character,
        conditions: d.conditions,
        change: d.change,
        xml_tag: d.xml_tag,
        ligatures: d.ligatures,
        // Horizontal Kana also picks the vertical kana of upright text: it keeps pieces apart.
        otf_features: if designcraft_doc::otf::is_on(&p.otf_features, "hkna") { vec!["hkna".into()] } else { d.otf_features },
        ..p.clone()
    }
}

/// Context for substitutions (page number markers).
#[derive(Clone, Debug, Default)]
pub struct SubstCtx {
    pub page_name: Option<String>,
    /// The page names that replace `page_name` from a story byte on, in byte order: the lines of
    /// a paragraph that runs on into a frame on another page show that page's number.
    pub page_names_from: Vec<(usize, Option<String>)>,
    /// The section marker text of the page being composed (`None` on parent pages: "Section").
    pub section_marker: Option<String>,
    /// Text variable values by index (on the page being composed).
    pub vars: Arc<Vec<String>>,
    /// Footnote reference labels by story byte of the reference character.
    pub notes: HashMap<usize, String>,
    /// Footnote reference formatting: position and character style (`None` = the text's).
    pub note_position: designcraft_doc::Position,
    pub note_style: Option<String>,
    /// The character style a reference's own mark adds on top of [`SubstCtx::note_style`]
    /// (custom footnote marks), by story byte of the reference character.
    pub note_mark_styles: HashMap<usize, String>,
    /// Cross-reference texts by story byte of the cross-reference mark.
    pub xrefs: HashMap<usize, String>,
    /// Anchored objects by story byte of their mark.
    pub objects: HashMap<usize, ObjectSpec>,
    /// Conditions currently hidden (conditional text with only these isn't shown).
    pub hidden_conditions: Vec<String>,
    /// Set in a Vertical Type frame: upright runs are shaped top to bottom (vertical forms and
    /// metrics), the rest horizontally to be turned as a whole.
    pub vertical: bool,
    /// Auto tate-chu-yoko in vertical text: runs of up to this many half-width digits (with
    /// `auto_tcy_roman`, also roman letters) are set across one em (0 = off).
    pub auto_tcy: u32,
    pub auto_tcy_roman: bool,
    /// Half-width characters stand upright in vertical text (Rotate Roman Characters).
    pub rotate_roman: bool,
}

impl SubstCtx {
    fn upright(&self) -> Upright {
        Upright { vertical: self.vertical, rotate_roman: self.rotate_roman }
    }

    /// The page name a page number marker at story byte `byte` shows.
    pub fn page_name_at(&self, byte: usize) -> Option<&str> {
        match self.page_names_from.iter().rev().find(|(from, _)| *from <= byte) {
            Some((_, name)) => name.as_deref(),
            None => self.page_name.as_deref(),
        }
    }
}

/// How a frame sets characters upright: in vertical text only, and with Rotate Roman also the
/// half-width ones (see [`upright_runs`]).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Upright {
    pub vertical: bool,
    pub rotate_roman: bool,
}

/// Most characters auto tate-chu-yoko sets across one em (input-derived).
pub const AUTO_TCY_MAX: u32 = 10;

/// The stand-in character of hidden conditional text: no width, no break, not drawn.
pub const HIDDEN: char = '\u{2060}';

/// Size and placement of an anchored object for line layout.
#[derive(Clone, Copy, Debug, Default)]
pub struct ObjectSpec {
    pub index: usize,
    pub w: f64,
    pub h: f64,
    /// Inline: raise above the baseline. Above line: None.
    pub y_offset: Option<f64>,
    /// Above line: space before + after.
    pub space: f64,
    /// Custom position: takes no space in the text.
    pub custom: bool,
}

pub(crate) struct StyleTable<'a> {
    pub styles: &'a mut Vec<RunStyle>,
    /// Font availability by family (looked up once per composition).
    pub missing: &'a mut HashMap<String, bool>,
}

impl StyleTable<'_> {
    fn intern(&mut self, db: &ScopedFonts<'_>, p: &CharProps) -> u32 {
        // Kenten are drawn in a run style of their own (Kenten Color); it has no kenten itself.
        let kenten_mark = if p.kenten {
            use designcraft_doc::cjk_settings::AdornmentOverprint as O;
            let mut style = self.intern(db, &crate::kenten::mark_props(p));
            // Text has no overprint of its own, so `Auto` is off.
            let (fill, stroke) = (p.kenten_overprint_fill == O::On, p.kenten_overprint_stroke == O::On);
            if (fill || stroke)
                && let Some(base) = self.styles.get(style as usize)
            {
                style = self.push_unique(RunStyle { overprint_fill: fill, overprint_stroke: stroke, ..base.clone() });
            }
            Some(crate::kenten::KentenMark::of(p, style))
        } else {
            None
        };
        let rs = RunStyle {
            fill: p.fill.clone(),
            fill_tint: p.fill_tint,
            stroke: p.stroke.clone(),
            stroke_tint: p.stroke_tint,
            stroke_weight: p.stroke_weight,
            stroke_behind_fill: p.stroke_behind_fill,
            underline: p.underline,
            strikethrough: p.strikethrough,
            underline_rule: crate::Rule {
                offset: p.underline_offset.unwrap_or(p.size * 0.12),
                weight: p.underline_weight.unwrap_or(p.size / 14.0),
                color: if p.underline_color.is_empty() { p.fill.clone() } else { p.underline_color.clone() },
                tint: if p.underline_color.is_empty() { p.fill_tint } else { p.underline_tint },
            },
            strike_rule: crate::Rule {
                offset: -p.strikethrough_offset.unwrap_or(p.size * 0.3),
                weight: p.strikethrough_weight.unwrap_or(p.size / 14.0),
                color: if p.strikethrough_color.is_empty() { p.fill.clone() } else { p.strikethrough_color.clone() },
                tint: if p.strikethrough_color.is_empty() { p.fill_tint } else { p.strikethrough_tint },
            },
            skew: p.skew,
            size: p.size,
            all_caps: p.capitalization == Capitalization::AllCaps,
            missing_font: *self.missing.entry(p.font_family.clone()).or_insert_with(|| !p.font_family.is_empty() && !db.has_family(&p.font_family)),
            custom_tracking: p.tracking.abs() > 1e-9 || matches!(p.kerning, designcraft_doc::Kerning::Manual(_)),
            condition: p.conditions.first().cloned(),
            inserted: p.change == designcraft_doc::ChangeMark::Inserted,
            xml_tag: (!p.xml_tag.is_empty()).then(|| p.xml_tag.clone()),
            ruby: (!p.ruby.is_empty()).then(|| crate::ruby::capped(&p.ruby).to_string()),
            ruby_spec: (!p.ruby.is_empty()).then(|| designcraft_doc::ruby::RubySpec::of(p)),
            ruby_unit: None,
            overprint_fill: false,
            overprint_stroke: false,
            warichu: p.warichu,
            warichu_lines: p.warichu_lines,
            warichu_size: p.warichu_size,
            warichu_line_spacing: p.warichu_line_spacing,
            warichu_align: p.warichu_alignment,
            warichu_chars_before: p.warichu_chars_before_break,
            warichu_chars_after: p.warichu_chars_after_break,
            kenten_mark,
            shatai: crate::shatai::Shatai::of(p),
        };
        self.push_unique(rs)
    }

    /// The index of `rs` in the table, added if it isn't there yet.
    fn push_unique(&mut self, rs: RunStyle) -> u32 {
        if let Some(i) = self.styles.iter().rposition(|s| *s == rs) {
            return i as u32;
        }
        self.styles.push(rs);
        (self.styles.len() - 1) as u32
    }

    /// `env` for text in run style `style`: a missing font's substitute draws the characters it
    /// lacks from fallback fonts whatever the document's setting.
    fn env_for(&self, env: TypeEnv, style: u32) -> TypeEnv {
        let missing = self.styles.get(style as usize).is_some_and(|s| s.missing_font);
        TypeEnv { glyph_fallback: env.glyph_fallback || missing, ..env }
    }
}

/// What a substitute face's own name says about its style, for choosing a CJK fallback chain.
///
/// `None` for the bundled default and last-resort families: they stand in for a font that could
/// not be resolved at all, so their names say nothing about what the document asked for. Without
/// this, "Source Sans 3" made every unresolved family look like a sans one (#1692, noted in
/// review).
fn style_of_substitute(family: &str) -> Option<bool> {
    let standin = [designcraft_fonts::DEFAULT_FAMILY, designcraft_fonts::FALLBACK_FAMILY];
    if standin.iter().any(|s| s.eq_ignore_ascii_case(family)) {
        return None;
    }
    designcraft_fonts::sans_by_name(family)
}

/// Resolve and shape one paragraph. Its drop cap ends at byte `drop.0` (`range.start` without
/// one) and takes the character style `drop.1` ("" = none).
pub(crate) struct ShapeInput<'a, 'font> {
    pub(crate) db: &'a ScopedFonts<'font>,
    pub(crate) styles: &'a Styles,
    pub(crate) story: &'a Story,
    pub(crate) range: std::ops::Range<usize>,
    pub(crate) para_chars: &'a CharProps,
    pub(crate) auto_leading: TypeEnv,
    pub(crate) sub: &'a SubstCtx,
    pub(crate) nested: &'a [designcraft_doc::NestedStyle],
    pub(crate) grep: &'a [designcraft_doc::GrepStyle],
    pub(crate) lines: &'a [(std::ops::Range<usize>, String)],
    pub(crate) drop_cap: (usize, &'a str),
}

pub(crate) fn shape_para(input: ShapeInput<'_, '_>, table: &mut StyleTable<'_>) -> ShapedPara {
    let db = input.db;
    let sub = input.sub;
    let range = input.range.clone();
    let auto_leading = input.auto_leading;
    let (pieces, auto_tcy) = resolve_pieces(&input, table);
    let mut glyphs = shape_pieces(&input, table, pieces);
    fit_auto_tcy(&mut glyphs, &auto_tcy);
    collapse_tcy(&mut glyphs, sub.vertical);
    crate::ruby::reserve(db, table.styles, &mut glyphs, auto_leading.glyph_fallback, sub.vertical);
    ShapedPara { glyphs, range }
}

/// The drop cap, nested and GREP character-style ranges of the paragraph `text[range]`, in
/// application order (later wins); `drop_cap` is where the drop cap ends and its style.
pub(crate) fn style_overlays(
    text: &str,
    range: std::ops::Range<usize>,
    nested: &[designcraft_doc::NestedStyle],
    grep: &[designcraft_doc::GrepStyle],
    drop_cap: (usize, &str),
) -> Vec<(std::ops::Range<usize>, String)> {
    let mut overlays = Vec::new();
    // The drop cap's style is the nested styles' leading "through 1 Dropcap" entry (the form IDML
    // stores it in). Set (`[None]` included), it restyles that entry; a real one stands in for a
    // missing entry. Either way the nested styles after it start after the drop cap.
    let set = Some(drop_cap.1).filter(|s| !s.is_empty());
    let cap_style = set.filter(|s| *s != designcraft_doc::NO_CHAR_STYLE);
    let with_cap: Vec<designcraft_doc::NestedStyle>;
    let nested = match set {
        Some(s) if nested.first().is_some_and(designcraft_doc::NestedStyle::is_drop_cap) => {
            with_cap = std::iter::once(designcraft_doc::NestedStyle::drop_cap(s)).chain(nested.iter().skip(1).cloned()).collect();
            &with_cap[..]
        }
        Some(s) if cap_style.is_some() && !nested.is_empty() => {
            with_cap = std::iter::once(designcraft_doc::NestedStyle::drop_cap(s)).chain(nested.iter().cloned()).collect();
            &with_cap[..]
        }
        _ => nested,
    };
    if !nested.is_empty() || !grep.is_empty() {
        overlays.extend(crate::overlay::overlays(text, range.clone(), nested, grep, drop_cap.0));
    }
    if let Some(s) = cap_style
        && drop_cap.0 > range.start
    {
        overlays.push((range.start..drop_cap.0, s.to_string()));
    }
    overlays
}

/// The pieces of a paragraph's text with their resolved styles (a footnote reference's custom
/// mark in its own character style), and the ranges they cover.
fn resolve_pieces(input: &ShapeInput<'_, '_>, table: &mut StyleTable<'_>) -> (Vec<Piece>, Vec<std::ops::Range<usize>>) {
    let db = input.db;
    let styles = input.styles;
    let story = input.story;
    let range = input.range.clone();
    let para_chars = input.para_chars;
    let auto_leading = input.auto_leading;
    let sub = input.sub;
    let nested = input.nested;
    let grep = input.grep;
    let lines = input.lines;
    let drop_cap = input.drop_cap;
    let mut overlays: Vec<(std::ops::Range<usize>, String)> = lines.to_vec();
    overlays.extend(style_overlays(&story.text, range.clone(), nested, grep, drop_cap));
    // Each run, cut where nested / GREP styles start and end.
    let bands = overlay_bands(&overlays);
    let mut segments: Vec<(usize, usize, &[usize], &designcraft_doc::CharFormat)> = Vec::new();
    for (rr, fmt) in story.runs() {
        let a = rr.start.max(range.start);
        let b = rr.end.min(range.end);
        if a >= b {
            continue;
        }
        if overlays.is_empty() {
            segments.push((a, b, &[], fmt));
            continue;
        }
        // The band holding `a`, then each following band up to `b`. Bands start at 0, so one
        // holds `a`, and each ends where the next starts (the last one at `b`).
        let mut k = bands.partition_point(|(at, _)| *at <= a).saturating_sub(1);
        let mut at = a;
        while at < b {
            let to = bands.get(k + 1).map_or(b, |(next, _)| (*next).min(b));
            let covering = bands.get(k).map_or(&[][..], |(_, c)| &c[..]);
            segments.push((at, to, covering, fmt));
            at = to;
            k += 1;
        }
    }
    // Resolve every segment, then shape runs of segments that differ only in how they are
    // painted as one piece, so kerning, ligatures and joining work across a colour change.
    let mut resolved = Vec::new();
    for (a, b, covering, fmt) in segments {
        // Nested / GREP character styles sit under the run's own style and overrides, each on
        // top of the ones before it: where two set the same attribute, the later one wins.
        let base;
        let para_chars = if covering.is_empty() {
            para_chars
        } else {
            base = covering.iter().filter_map(|&i| overlays.get(i)).fold(para_chars.clone(), |cp, (_, st)| {
                styles.resolve_char(&cp, &designcraft_doc::CharFormat { style: st.clone(), over: Default::default() })
            });
            &base
        };
        let props = styles.resolve_char(para_chars, fmt);
        if let Some(font) = styles.composite_font(&props.font_family) {
            let mut start = a;
            let mut selected = None;
            for (offset, c) in story.text.get(a..b).unwrap_or("").char_indices() {
                let entry = font.entry(c);
                if entry != selected && a + offset > start {
                    resolved.push((start, a + offset, composite_props(db, &props, selected), fmt, para_chars.clone()));
                    start = a + offset;
                }
                selected = entry;
            }
            resolved.push((start, b, composite_props(db, &props, selected), fmt, para_chars.clone()));
        } else {
            resolved.push((a, b, props, fmt, para_chars.clone()));
        }
    }
    let auto_tcy =
        if sub.vertical && sub.auto_tcy > 0 { auto_tcy_ranges(&story.text, range.clone(), sub.auto_tcy, sub.auto_tcy_roman) } else { Vec::new() };
    let resolved = marks_join_their_base(&story.text, resolved);
    let resolved = split_auto_tcy(resolved, &auto_tcy);
    let mut pieces: Vec<Piece> = Vec::with_capacity(resolved.len());
    for (a, b, props, fmt, resolved_base) in resolved {
        let style = table.intern(db, &props);
        // A missing font's substitute stands in for the whole font: fallback fonts help it.
        let auto_leading = table.env_for(auto_leading, style);
        let deleted = props.change == designcraft_doc::ChangeMark::Deleted;
        if deleted || (!props.conditions.is_empty() && props.conditions.iter().all(|c| sub.hidden_conditions.contains(c))) {
            pieces.push(Piece { range: a..b, props, style, env: auto_leading, hidden: true, composite_note: false });
            continue;
        }
        let is_ref = |c: char| c == designcraft_doc::FOOTNOTE_REF || c == designcraft_doc::ENDNOTE_REF;
        if !story.text[a..b].contains(is_ref) {
            pieces.push(Piece { range: a..b, props, style, env: auto_leading, hidden: false, composite_note: false });
            continue;
        }
        // Footnote references take the reference position / character style; endnote references
        // are superscript.
        let mut rf = fmt.clone();
        if let Some(cs) = &sub.note_style {
            rf.style = cs.clone();
        }
        rf.over.position = Some(sub.note_position);
        let rprops = styles.resolve_char(&resolved_base, &rf);
        let rstyle = table.intern(db, &rprops);
        let renv = table.env_for(auto_leading, rstyle);
        let mut ef = fmt.clone();
        ef.over.position = Some(designcraft_doc::Position::Superscript);
        let eprops = styles.resolve_char(&resolved_base, &ef);
        let estyle = table.intern(db, &eprops);
        let eenv = table.env_for(auto_leading, estyle);
        let mut k = a;
        for (i, m) in story.text[a..b].match_indices(is_ref) {
            let i = a + i;
            if k < i {
                pieces.push(Piece { range: k..i, props: props.clone(), style, env: auto_leading, hidden: false, composite_note: false });
            }
            let e = i + m.len();
            if m.starts_with(designcraft_doc::ENDNOTE_REF) {
                pieces.push(Piece { range: i..e, props: eprops.clone(), style: estyle, env: eenv, hidden: false, composite_note: false });
            } else {
                // A custom mark's own character style, on top of the reference's.
                let marked = sub.note_mark_styles.get(&i).map(|ms| {
                    let mf = designcraft_doc::CharFormat {
                        style: ms.clone(),
                        over: designcraft_doc::CharAttrs { position: Some(sub.note_position), ..Default::default() },
                    };
                    let mprops = styles.resolve_char(&rprops, &mf);
                    let mstyle = table.intern(db, &mprops);
                    (mprops, mstyle)
                });
                let (rprops, rstyle, renv) = match marked {
                    Some((mprops, mstyle)) => {
                        let menv = table.env_for(auto_leading, mstyle);
                        (mprops, mstyle, menv)
                    }
                    None => (rprops.clone(), rstyle, renv),
                };
                if styles.composite_font(&rprops.font_family).is_some() {
                    // Shaped entry by entry below, from the run's env: the composite font's own
                    // name is never an installed family, so `renv` would force glyph fallback.
                    pieces.push(Piece { range: i..e, props: rprops.clone(), style: rstyle, env: auto_leading, hidden: false, composite_note: true });
                } else {
                    pieces.push(Piece { range: i..e, props: rprops.clone(), style: rstyle, env: renv, hidden: false, composite_note: false });
                }
            }
            k = e;
        }
        if k < b {
            pieces.push(Piece { range: k..b, props, style, env: auto_leading, hidden: false, composite_note: false });
        }
    }
    (pieces, auto_tcy)
}

fn shape_pieces(input: &ShapeInput<'_, '_>, table: &mut StyleTable<'_>, pieces: Vec<Piece>) -> Vec<Glyph> {
    let db = input.db;
    let styles = input.styles;
    let story = input.story;
    let sub = input.sub;
    let mut glyphs = Vec::new();
    let mut i = 0;
    while i < pieces.len() {
        let first = &pieces[i];
        if first.hidden {
            // Hidden conditional text: zero-width, unbreakable, undrawn place-holders keep every
            // byte addressable (caret, selection) without taking space.
            let face = db.face(&first.props.font_family, &first.props.font_style);
            for (k, c) in story.text[first.range.clone()].char_indices() {
                if c == '\n' {
                    continue;
                }
                let mut g = control_glyph(&face, &first.props, first.env, first.style, first.range.start + k, c);
                g.ch = HIDDEN;
                g.hidden_text = true;
                (g.ascent, g.typo_ascent, g.descent, g.leading, g.cap, g.xh) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
                glyphs.push(g);
            }
            i += 1;
            continue;
        }
        if first.composite_note {
            if let Some(composite) = styles.composite_font(&first.props.font_family) {
                let at = first.range.start;
                let strong = |c| match unicode_bidi::bidi_class(c) {
                    unicode_bidi::BidiClass::AL => Some(true),
                    unicode_bidi::BidiClass::L | unicode_bidi::BidiClass::R => Some(false),
                    _ => None,
                };
                // The reference's Digits apply as in shape_run_raw (#1510), from the last strong character up to and including the reference.
                let context =
                    story.text.get(..first.range.end).unwrap_or("").chars().rev().take_while(|c| !matches!(c, '\n' | '\r')).find_map(strong);
                let mode = digit_mode(&first.props, context);
                let label: String = sub.notes.get(&at).map_or("#", String::as_str).chars().map(|ch| mode.map(ch, &first.props.language)).collect();
                let begin = glyphs.len();
                let mut segments: Vec<(usize, usize, Option<&designcraft_doc::cjk::CompositeFontEntry>)> = Vec::new();
                for (at, c) in label.char_indices() {
                    let entry = composite.entry(c);
                    if let Some((_, end, _)) = segments.last_mut().filter(|(_, _, previous)| *previous == entry) {
                        *end = at + c.len_utf8();
                    } else {
                        segments.push((at, at + c.len_utf8(), entry));
                    }
                }
                for (a, b, entry) in segments {
                    let props = composite_props(db, &first.props, entry);
                    let style = table.intern(db, &props);
                    let env = table.env_for(first.env, style);
                    let face = db.face(&props.font_family, &props.font_style);
                    shape_segment(
                        db,
                        &story.text,
                        first.range.clone(),
                        label.get(a..b),
                        &props,
                        &face,
                        env,
                        &StyleRuns::of(&[(at, style)]),
                        &mut glyphs,
                        sub.upright(),
                    );
                }
                for (index, glyph) in glyphs[begin..].iter_mut().enumerate() {
                    glyph.len = if index == 0 { first.range.len() } else { 0 };
                    glyph.no_break = true;
                }
            }
            i += 1;
            continue;
        }
        let key = shaping_key(&first.props);
        let mut j = i + 1;
        // Jidori fits its own run into whole ems: such pieces stay apart.
        while j < pieces.len()
            && first.props.jidori == 0
            && !pieces[j].hidden
            && !pieces[j].composite_note
            && pieces[j].range.start == pieces[j - 1].range.end
            && pieces[j].env.glyph_fallback == first.env.glyph_fallback
            && shaping_key(&pieces[j].props) == key
        {
            j += 1;
        }
        let group = &pieces[i..j];
        let range = group[0].range.start..group[j - i - 1].range.end;
        let runs: Vec<(usize, u32)> = group.iter().map(|p| (p.range.start, p.style)).collect();
        // Pieces that differ in feature switches each take their own, over their own bytes.
        let switches: Vec<(std::ops::Range<usize>, Feature)> =
            if group.iter().any(|p| p.props.ligatures != first.props.ligatures || p.props.otf_features != first.props.otf_features) {
                group.iter().flat_map(|p| switch_features(&p.props).into_iter().map(move |f| (p.range.clone(), f))).collect()
            } else {
                Vec::new()
            };
        let spans = StyleRuns { styles: &runs, switches: &switches };
        let start = glyphs.len();
        shape_run(db, &story.text, range, &first.props, first.env, &spans, sub, &mut glyphs);
        // A cluster (a ligature, a letter with its marks) that spans two styles would paint one
        // of them in the other's colour: shape those pieces apart instead.
        // The exception is a base with its marks where every style that starts inside the cluster
        // is painted by a glyph of the cluster, as a mark drawn by a glyph of its own is: it keeps
        // its shaping. A mark the shaper composed into its base's glyph (e and an acute into é)
        // has no glyph to paint, so the pieces are shaped apart and the mark keeps its own style.
        let run = &glyphs[start..];
        let spans_cut = |k: usize| {
            let g = &run[k];
            let mut cuts = runs[1..].iter().filter(|&&(cut, _)| g.byte < cut && cut < g.byte + g.len).peekable();
            if cuts.peek().is_none() {
                return false;
            }
            let marks_only_after_first = story.text.get(g.byte..g.byte + g.len).is_some_and(|s| s.chars().skip(1).all(is_mark));
            // The cluster's glyphs follow its first one, which owns its bytes.
            let cluster = &run[k..k + run[k..].iter().take_while(|o| o.byte == g.byte).count()];
            !(marks_only_after_first && cuts.all(|&(_, style)| cluster.iter().any(|o| o.style == style)))
        };
        // A ligature between Arabic characters (lam-alif) stays all the same, in its first
        // character's style, as in InDesign.
        let cuts = runs.get(1..).unwrap_or_default();
        let shaped_apart = |k: usize| {
            let g = &run[k];
            spans_cut(k)
                && (story.text.get(g.byte..g.byte + g.len).is_some_and(|s| s.chars().skip(1).all(is_mark))
                    || cuts_inside(cuts, g.byte, g.len).any(|cut| !between_arabic_characters(&story.text, cut)))
        };
        if group.len() > 1 && (0..run.len()).any(shaped_apart) {
            glyphs.truncate(start);
            for p in group {
                shape_run(db, &story.text, p.range.clone(), &p.props, p.env, &StyleRuns::of(&[(p.range.start, p.style)]), sub, &mut glyphs);
            }
        }
        i = j;
    }
    glyphs
}

/// The style cuts strictly inside a glyph's cluster, found by binary search: `cuts` is sorted by
/// story byte (the pieces of a group are contiguous). A ligature can span several cuts.
fn cuts_inside(cuts: &[(usize, u32)], byte: usize, len: usize) -> impl Iterator<Item = usize> + '_ {
    let end = byte.saturating_add(len);
    let from = cuts.partition_point(|&(cut, _)| cut <= byte);
    cuts.get(from..).unwrap_or_default().iter().map(|&(cut, _)| cut).take_while(move |&cut| cut < end)
}

/// Combining marks that start a run are shaped with the letter before them when the two runs
/// differ only in OpenType features (ligatures, kerning, `otf_features`): the shaper attaches each
/// mark to its base, in its base's face. A run in another font, size or colour keeps its marks.
fn marks_join_their_base<'f>(
    text: &str,
    resolved: Vec<(usize, usize, CharProps, &'f designcraft_doc::CharFormat, CharProps)>,
) -> Vec<(usize, usize, CharProps, &'f designcraft_doc::CharFormat, CharProps)> {
    let same_but_features = |a: &CharProps, b: &CharProps| {
        *b == CharProps { ligatures: b.ligatures, kerning: b.kerning, otf_features: b.otf_features.clone(), ..a.clone() }
    };
    let is_base = |c: char| !c.is_whitespace() && !c.is_control() && !matches!(c, designcraft_doc::FOOTNOTE_REF | designcraft_doc::ENDNOTE_REF);
    let mut out: Vec<(usize, usize, CharProps, &designcraft_doc::CharFormat, CharProps)> = Vec::with_capacity(resolved.len());
    for (a, b, props, fmt, base) in resolved {
        let run = text.get(a..b).unwrap_or("");
        let marks = run.char_indices().find(|(_, c)| !is_mark(*c)).map_or(run.len(), |(i, _)| i);
        if let Some(prev) = out.last_mut()
            && marks > 0
            && prev.1 == a
            && text.get(prev.0..prev.1).and_then(|s| s.chars().next_back()).is_some_and(is_base)
            && same_but_features(&prev.2, &props)
        {
            prev.1 = a + marks;
            if a + marks < b {
                out.push((a + marks, b, props, fmt, base));
            }
            continue;
        }
        out.push((a, b, props, fmt, base));
    }
    out
}

/// Tate-chu-yoko: in vertical text each run of marked glyphs takes one em along the line, its
/// glyphs set side by side across it; elsewhere the mark is dropped.
pub(crate) fn collapse_tcy(glyphs: &mut [Glyph], vertical: bool) {
    let mut i = 0;
    while i < glyphs.len() {
        if glyphs[i].tcy.is_none() {
            i += 1;
            continue;
        }
        let j = i + glyphs[i..].iter().position(|g| g.tcy.is_none()).unwrap_or(glyphs.len() - i);
        if !vertical {
            glyphs[i..j].iter_mut().for_each(|g| g.tcy = None);
            i = j;
            continue;
        }
        let run = &mut glyphs[i..j];
        let width: f64 = run.iter().map(|g| g.adv).sum();
        let em = run.iter().map(|g| g.size).fold(0.0, f64::max);
        let step = em / run.len() as f64;
        let mut across = -width / 2.0;
        for (k, g) in run.iter_mut().enumerate() {
            g.tcy = Some([em / 2.0 - k as f64 * step + g.tcy_offset[1], across + g.dx + g.tcy_offset[0], em]);
            across += g.adv;
            g.adv = step;
            g.dx = 0.0;
            // The glyph's advance is the em step now, with no tracking in it to hang.
            g.track_hang = 0.0;
        }
        i = j;
    }
}

/// A character the "Roman Only" kerning methods leave alone: what is set upright in vertical
/// text (ideographs, kana, Hangul, CJK symbols and punctuation, full-width forms), the half-width
/// forms, the kana of the supplementary plane (U+1AFF0..U+1B16F) and the reference mark U+203B.
pub(crate) fn is_cjk_char(c: char) -> bool {
    crate::upright_in_vertical(c) || matches!(c as u32, 0xFF61..=0xFFEF | 0x1AFF0..=0x1B16F) || c == '\u{203B}'
}

/// `run` of `src` split where it passes between CJK and other characters, each part with whether
/// it is CJK; the whole run, not CJK, when `split` is off. A combining mark or variation selector
/// stays with the character it follows, so an ideographic variation sequence is shaped whole and
/// a mark is positioned on its base.
pub(crate) fn kerning_runs(src: &str, run: std::ops::Range<usize>, split: bool) -> Vec<(std::ops::Range<usize>, bool)> {
    let Some(text) = src.get(run.clone()).filter(|_| split) else { return vec![(run, false)] };
    let mut out: Vec<(std::ops::Range<usize>, bool)> = Vec::new();
    for (i, c) in text.char_indices() {
        let (start, end, cjk) = (run.start + i, run.start + i + c.len_utf8(), is_cjk_char(c));
        match out.last_mut() {
            Some((r, k)) if *k == cjk || is_mark(c) || is_variation_selector(c) || is_spacing_mark(c) => r.end = end,
            _ => out.push((start..end, cjk)),
        }
    }
    if out.is_empty() {
        out.push((run, false));
    }
    out
}

/// A spacing combining mark (a vowel sign, U+093E): [`is_mark`] takes only the non-spacing ones.
pub(crate) fn is_spacing_mark(c: char) -> bool {
    use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
    c.general_category() == GeneralCategory::SpacingMark
}

/// A variation selector (U+FE00..FE0F, U+E0100..E01EF): shaped with the character before it.
fn is_variation_selector(c: char) -> bool {
    matches!(c as u32, 0xFE00..=0xFE0F | 0xE0100..=0xE01EF)
}

/// The features of the horizontal and the upright runs, and the same with pair kerning off for the CJK
/// characters of a "Metrics - Roman Only" run.
struct RunFeatures {
    flat: Vec<Feature>,
    upright: Vec<Feature>,
    unkerned_flat: Vec<Feature>,
    unkerned_upright: Vec<Feature>,
}

impl RunFeatures {
    fn new(roman_only: bool, flat: &[Feature], upright: &[Feature]) -> Self {
        let (mut unkerned_flat, mut unkerned_upright) = (flat.to_vec(), upright.to_vec());
        if roman_only {
            unkerned_flat.extend(feature("-kern"));
            // An upright run is kerned by `vkrn`: it is off for the CJK characters too.
            unkerned_upright.extend(feature("-kern"));
            unkerned_upright.extend(feature("-vkrn"));
        }
        RunFeatures { flat: flat.to_vec(), upright: upright.to_vec(), unkerned_flat, unkerned_upright }
    }

    fn pick(&self, upright: bool, cjk: bool) -> &[Feature] {
        match (upright, cjk) {
            (true, true) => &self.unkerned_upright,
            (true, false) => &self.upright,
            (false, true) => &self.unkerned_flat,
            (false, false) => &self.flat,
        }
    }
}

/// The feature switches a piece sets on its own text: Ligatures off and its OpenType features.
/// Pieces that differ only in these (and paint) are shaped as one, each switch over its piece's
/// bytes.
fn switch_features(p: &CharProps) -> Vec<Feature> {
    let mut v = Vec::new();
    if !p.ligatures {
        v.extend(feature("-liga"));
        v.extend(feature("-clig"));
    }
    for f in &p.otf_features {
        v.extend(feature(f));
    }
    v
}

/// The features from the rest of `p` (kerning, tracking, capitalization, position, glyph and
/// positional forms): the same over a run shaped as one.
fn common_features(p: &CharProps) -> Vec<Feature> {
    let mut v = Vec::new();
    // Optical kerning replaces the font's pairs with measured ones (`crate::optical`).
    if !matches!(p.kerning, Kerning::Metrics | Kerning::MetricsRomanOnly) {
        v.extend(feature("-kern"));
    }
    if p.tracking.abs() > 1e-9 {
        v.extend(feature("-liga"));
        v.extend(feature("-clig"));
    }
    if p.capitalization == Capitalization::AllCaps {
        v.extend(feature("case"));
    }
    if matches!(p.capitalization, Capitalization::SmallCaps | Capitalization::OpenTypeAllSmallCaps) {
        v.extend(feature("smcp"));
    }
    if p.capitalization == Capitalization::OpenTypeAllSmallCaps {
        v.extend(feature("c2sc"));
    }
    match p.position {
        Position::OtSuperscript => v.extend(feature("sups")),
        Position::OtSubscript => v.extend(feature("subs")),
        Position::OtNumerator => v.extend(feature("numr")),
        Position::OtDenominator => v.extend(feature("dnom")),
        _ => {}
    }
    let form = match p.glyph_form.as_str() {
        "ExpertForm" => "expt",
        "TraditionalForm" => "trad",
        "SimplifiedForm" => "smpl",
        "JIS78Form" => "jp78",
        "JIS83Form" => "jp83",
        "JIS90Form" => "jp90",
        "JIS04Form" => "jp04",
        _ => "",
    };
    if !form.is_empty() {
        v.extend(feature(form));
    }
    v
}

/// The Positional Form switches: they come after the OpenType list, so a matching tag in the list
/// does not override the form the paragraph asks for.
fn positional_features(p: &CharProps) -> Vec<Feature> {
    let mut v = Vec::new();
    let positional = match p.positional_form.as_str() {
        "Initial" => Some("init"),
        "Medial" => Some("medi"),
        "Final" => Some("fina"),
        "Isolated" => Some("isol"),
        _ => None,
    };
    if let Some(tag) = positional {
        for form in ["isol", "init", "medi", "fina"] {
            v.extend(feature(&format!("{}{}", if form == tag { "" } else { "-" }, form)));
        }
    }
    v
}

/// The features to shape story bytes `range` with (`p` its properties). A run shaped across
/// pieces that differ in feature switches takes each piece's over its own bytes; generated text
/// (`generated`: a page number, a variable) those of the piece it stands in.
fn segment_features(p: &CharProps, styles: &StyleRuns<'_>, range: std::ops::Range<usize>, generated: bool) -> Vec<Feature> {
    let mut feats = common_features(p);
    if styles.switches.is_empty() {
        feats.extend(switch_features(p));
    } else if generated {
        feats.extend(styles.switches.iter().filter(|(r, _)| r.contains(&range.start)).map(|(_, f)| *f));
    } else {
        let at = |b: usize| u32::try_from(b).unwrap_or(u32::MAX);
        let ranged: Vec<Feature> = styles.switches.iter().map(|(r, f)| Feature { start: at(r.start), end: at(r.end), ..*f }).collect();
        feats.extend(designcraft_fonts::features_in(&ranged, range));
    }
    feats.extend(positional_features(p));
    feats
}

/// The features of upright glyphs in vertical text: with Horizontal Kana on they take the vertical
/// kana alternates instead. A group whose pieces differ in another switch carries hkna per piece
/// (ranged): every hkna entry goes, or a ranged one would still apply over its piece.
fn upright_features(feats: &[Feature], horizontal_kana: bool) -> Vec<Feature> {
    let mut out = feats.to_vec();
    if horizontal_kana {
        let hkna = feature("hkna").map(|h| h.tag);
        out.retain(|f| Some(f.tag) != hkna);
        out.extend(feature("-hkna"));
        out.extend(feature("vkna"));
    }
    out
}

/// Whether the style change at story byte `cut` falls between two characters of the Arabic
/// blocks (letters, marks, and also the Arabic digits and punctuation in them), which a ligature
/// such as lam-alif may join across it.
pub(crate) fn between_arabic_characters(text: &str, cut: usize) -> bool {
    let arabic = |c: Option<char>| {
        c.is_some_and(|c| matches!(c, '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}' | '\u{0870}'..='\u{08FF}' | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}'))
    };
    arabic(text.get(..cut).and_then(|s| s.chars().next_back())) && arabic(text.get(cut..).and_then(|s| s.chars().next()))
}

pub(crate) fn is_mark(c: char) -> bool {
    unicode_bidi::bidi_class(c) == unicode_bidi::BidiClass::NSM || matches!(c, '\u{200C}' | '\u{200D}')
}

fn composite_props(db: &ScopedFonts<'_>, base: &CharProps, entry: Option<&designcraft_doc::cjk::CompositeFontEntry>) -> CharProps {
    let mut p = base.clone();
    if let Some(e) = entry {
        p.font_family.clone_from(&e.family);
        p.font_style.clone_from(&e.style);
        p.size *= e.relative_size.clamp(0.01, 100.0);
        p.h_scale *= e.horizontal_scale.clamp(0.01, 100.0);
        p.v_scale *= e.vertical_scale.clamp(0.01, 100.0);
        p.baseline_shift += base.size * e.baseline_shift;
        if e.scale_option {
            let face = db.face(&p.font_family, &p.font_style);
            let (asc, desc) = face.vertical_metrics();
            let center = (asc - desc) / (2.0 * (asc + desc).max(1e-9));
            p.baseline_shift += (base.size * base.v_scale - p.size * p.v_scale) * center;
        }
    }
    p
}

#[allow(clippy::too_many_arguments)]
fn shape_run(
    db: &ScopedFonts<'_>,
    text: &str,
    range: std::ops::Range<usize>,
    p: &CharProps,
    env: TypeEnv,
    styles: &StyleRuns<'_>,
    sub: &SubstCtx,
    out: &mut Vec<Glyph>,
) {
    let start = out.len();
    shape_run_raw(db, text, range, p, env, styles, sub, out);
    let run = &mut out[start..];
    if p.kerning == Kerning::Optical {
        crate::optical::kern_run(db, run, p.tracking / 1000.0 * p.size);
    }
    let em = p.size * p.h_scale;
    for g in run.iter_mut().filter(|g| g.adv > 0.0 && !g.ch.is_control()) {
        let (mut left, mut right) = (0.0, 0.0);
        if p.tsume > 0.0 && !g.ch.is_whitespace() {
            let outline = db.outline(&g.face, g.gid);
            if !outline.elements().is_empty() {
                let bounds = designcraft_geom::Shape::bounding_box(&*outline);
                left = (g.dx + bounds.x0 * g.sx).clamp(0.0, g.adv);
                right = (g.adv - g.dx - bounds.x1 * g.sx).clamp(0.0, g.adv - left);
            }
        }
        let tsume = p.tsume.clamp(0.0, 1.0);
        let before = p.leading_aki.unwrap_or(0.0).clamp(0.0, 100.0) * em;
        let after = p.trailing_aki.unwrap_or(0.0).clamp(0.0, 100.0) * em;
        g.dx += before - left * tsume;
        g.adv += before + after - (left + right) * tsume;
        // Tsume takes the room beside the outline, tracking included; only what is left hangs.
        g.track_hang = (g.track_hang - right * tsume).max(0.0).min(g.adv);
    }
    crate::shatai::fit_advances(run, p);
    if p.jidori > 0 && !run.is_empty() && !run.iter().any(|g| g.ch.is_control()) {
        let clusters: Vec<usize> = run.iter().enumerate().filter(|(_, g)| g.len > 0).map(|(i, _)| i).collect();
        let natural: f64 = run.iter().map(|g| g.adv).sum();
        let target = f64::from(p.jidori.min(10000)) * em;
        // The grid sets each cell's width: no tracking hangs past it.
        run.iter_mut().for_each(|g| g.track_hang = 0.0);
        if clusters.len() == 1 {
            if let Some(g) = run.first_mut() {
                g.dx += (target - natural) * 0.5;
                g.adv += target - natural;
            }
        } else if clusters.len() > 1 {
            let gap = (target - natural) / (clusters.len() - 1) as f64;
            for &i in clusters.iter().skip(1) {
                if let Some(g) = run.get_mut(i.saturating_sub(1)) {
                    g.adv += gap;
                }
            }
        }
        let end = run.len().saturating_sub(1);
        for g in run.iter_mut().take(end) {
            g.break_after = Some(false);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn shape_run_raw(
    db: &ScopedFonts<'_>,
    text: &str,
    range: std::ops::Range<usize>,
    p: &CharProps,
    auto_leading: TypeEnv,
    styles: &StyleRuns<'_>,
    sub: &SubstCtx,
    out: &mut Vec<Glyph>,
) {
    let primary = db.face(&p.font_family, &p.font_style);
    // The language picks the fallback for CJK characters the primary font lacks. Without
    // fallback, the primary font sets them: the shaper gives its .notdef (glyph 0).
    let lang = designcraft_doc::language_tag(&p.language);
    // A missing Korean face is replaced by one of its own style: the requested name says whether
    // it was Dotum/Gothic or Batang/Myungjo, and if it does not, the substitute's own name does,
    // which keeps today's chain (#1692).
    // The substitute's own name is consulted only when it is a real substitute: a requested
    // family that resolves to nothing comes back as the bundled default, whose name holds "Sans",
    // and every unclassified missing font would then have taken the sans chain (noted in review).
    let prefer_sans = designcraft_fonts::sans_by_name(&p.font_family).or_else(|| style_of_substitute(&primary.family));
    let fallback = |c: char| {
        if auto_leading.glyph_fallback {
            db.fallback_for_styled(c, primary.id(), lang, prefer_sans).unwrap_or_else(|| primary.clone())
        } else {
            primary.clone()
        }
    };
    let strong = |c| match unicode_bidi::bidi_class(c) {
        unicode_bidi::BidiClass::AL => Some(true),
        unicode_bidi::BidiClass::L | unicode_bidi::BidiClass::R => Some(false),
        _ => None,
    };
    let mut arabic_context = text.get(..range.start).unwrap_or("").chars().rev().take_while(|c| !matches!(c, '\n' | '\r')).find_map(strong);
    // Split into segments: font coverage changes and special characters (markers, tabs, breaks).
    let mut seg_start = range.start;
    let mut seg_face = primary.clone();
    let flush = |a: usize, b: usize, face: &Arc<FontFace>, out: &mut Vec<Glyph>| {
        if a < b {
            shape_segment(db, text, a..b, None, p, face, auto_leading, styles, out, sub.upright());
        }
    };
    for (i, c) in text[range.clone()].char_indices() {
        let i = range.start + i;
        if let Some(context) = strong(c) {
            arabic_context = Some(context);
        }
        // Digits drawn in another script (World-Ready Digits): each is set as its substitute.
        {
            let d = digit_mode(p, arabic_context).map(c, &p.language);
            if d != c {
                flush(seg_start, i, &seg_face, out);
                seg_start = i + c.len_utf8();
                let face = if primary.covers(d) { primary.clone() } else { fallback(d) };
                shape_segment(db, text, i..i + c.len_utf8(), Some(d.encode_utf8(&mut [0; 4])), p, &face, auto_leading, styles, out, sub.upright());
                continue;
            }
        }
        let special = matches!(
            c,
            '\t' | story::FORCED_LINE_BREAK
                | story::PAGE_NUMBER
                | story::NEXT_PAGE_NUMBER
                | story::PREV_PAGE_NUMBER
                | story::SECTION_MARKER
                | story::COLUMN_BREAK
                | story::FRAME_BREAK
                | story::PAGE_BREAK
                | story::ODD_PAGE_BREAK
                | story::EVEN_PAGE_BREAK
                | story::INDENT_HERE
                | story::RIGHT_INDENT_TAB
                | story::TABLE_ANCHOR
                | designcraft_doc::FOOTNOTE_REF
                | designcraft_doc::ENDNOTE_REF
                | designcraft_doc::NOTE_MARK
                | designcraft_doc::XREF_MARK
                | designcraft_doc::ANCHOR_MARK
                | designcraft_doc::INDEX_MARK
                | designcraft_doc::OBJECT_MARK
        ) || designcraft_doc::vars::var_index(c).is_some();
        if special {
            flush(seg_start, i, &seg_face, out);
            seg_start = i + c.len_utf8();
            if let Some(vi) = designcraft_doc::vars::var_index(c) {
                match sub.vars.get(vi).filter(|v| !v.is_empty()) {
                    Some(v) => shape_segment(db, text, i..i + c.len_utf8(), Some(v), p, &primary, auto_leading, styles, out, sub.upright()),
                    None => {
                        let mut g = control_glyph(&primary, p, auto_leading, styles.at(i), i, c);
                        g.adv = 0.0;
                        out.push(g);
                    }
                }
                continue;
            }
            match c {
                story::PAGE_NUMBER | story::NEXT_PAGE_NUMBER | story::PREV_PAGE_NUMBER | story::SECTION_MARKER => {
                    let s = if c == story::SECTION_MARKER {
                        sub.section_marker.clone().unwrap_or_else(|| "Section".into())
                    } else {
                        sub.page_name_at(i).unwrap_or("#").to_owned()
                    };
                    // Page numbers follow the text's Digits setting like typed figures do.
                    let mode = digit_mode(p, arabic_context);
                    let s: String = s.chars().map(|ch| mode.map(ch, &p.language)).collect();
                    if s.is_empty() {
                        // A section without marker text: the character takes no space.
                        let mut g = control_glyph(&primary, p, auto_leading, styles.at(i), i, c);
                        g.adv = 0.0;
                        out.push(g);
                    } else {
                        shape_segment(db, text, i..i + c.len_utf8(), Some(&s), p, &primary, auto_leading, styles, out, sub.upright());
                    }
                }
                designcraft_doc::OBJECT_MARK => {
                    let mut g = control_glyph(&primary, p, auto_leading, styles.at(i), i, c);
                    // Bidi-neutral like U+FFFC (the object replacement character), not a strong
                    // left-to-right character as its private-use mark is: an inline object in
                    // right-to-left text keeps its place in the reading order.
                    g.display_char = '\u{FFFC}';
                    if let Some(o) = sub.objects.get(&i).filter(|o| !o.custom) {
                        let auto = matches!(p.leading, Leading::Auto);
                        match o.y_offset {
                            // Sits on the baseline like a (big) character.
                            Some(y) => {
                                g.adv = o.w;
                                // The replacement character has no font ink. Its box alone
                                // supplies extents; adjacent text supplies its own font metrics.
                                let top = (o.h + y).max(0.0);
                                (g.ascent, g.typo_ascent, g.cap, g.xh) = (top, top, top, top);
                                g.descent = (-y).max(0.0);
                            }
                            // Pushes its line down by its height and spacing.
                            None => {
                                g.ascent += o.h + o.space;
                                g.typo_ascent += o.h + o.space;
                                g.cap += o.h + o.space;
                                g.xh += o.h + o.space;
                            }
                        }
                        if auto || o.y_offset.is_none() {
                            g.leading = g.leading.max(g.ascent + g.descent);
                        }
                    }
                    out.push(g);
                }
                designcraft_doc::XREF_MARK => match sub.xrefs.get(&i).filter(|t| !t.is_empty()) {
                    Some(t) => shape_segment(db, text, i..i + c.len_utf8(), Some(t), p, &primary, auto_leading, styles, out, sub.upright()),
                    None => {
                        let mut g = control_glyph(&primary, p, auto_leading, styles.at(i), i, c);
                        g.adv = 0.0;
                        out.push(g);
                    }
                },
                designcraft_doc::FOOTNOTE_REF | designcraft_doc::ENDNOTE_REF => {
                    // Like page numbers, a note's number follows the Digits of its reference's
                    // character style; it was always drawn in Western digits (#1510).
                    let mode = digit_mode(p, arabic_context);
                    let s: String = sub.notes.get(&i).map_or("#", String::as_str).chars().map(|ch| mode.map(ch, &p.language)).collect();
                    shape_segment(db, text, i..i + c.len_utf8(), Some(&s), p, &primary, auto_leading, styles, out, sub.upright());
                }
                _ => {
                    // Zero-width control glyph carrying metrics (tabs get their width at line layout).
                    let mut g = control_glyph(&primary, p, auto_leading, styles.at(i), i, c);
                    if c == '\t'
                        || c == story::RIGHT_INDENT_TAB
                        || c == story::TABLE_ANCHOR
                        || c == designcraft_doc::ANCHOR_MARK
                        || c == designcraft_doc::INDEX_MARK
                    {
                        g.adv = 0.0;
                    }
                    out.push(g);
                }
            }
            continue;
        }
        let covered = c.is_whitespace() || c.is_control() || c == SOFT_HYPHEN || primary.covers(c) || hyphen_stand_in(&primary, c);
        let face = if covered || is_mark(c) { if is_mark(c) { seg_face.clone() } else { primary.clone() } } else { fallback(c) };
        if face.id() != seg_face.id() {
            flush(seg_start, i, &seg_face, out);
            seg_start = i;
            seg_face = face;
        }
    }
    flush(seg_start, range.end, &seg_face, out);
}

type WordMap = HashMap<Box<str>, Arc<[ShapedGlyph]>>;
type WordKey = (u32, bool, bool, String, Option<&'static str>, bool);

/// Shaped words (font units) by (face, vertical, caps, features, language, unjoined), then text.
/// Lookups take read locks and misses are shaped outside any lock, so parallel composition doesn't
/// serialize here.
static WORD_CACHE: RwLock<Vec<(WordKey, Arc<RwLock<WordMap>>)>> = RwLock::new(Vec::new());
const WORD_CACHE_MAX: usize = 50_000;

fn word_map(key: WordKey) -> Arc<RwLock<WordMap>> {
    if let Some((_, m)) = WORD_CACHE.read().unwrap_or_else(std::sync::PoisonError::into_inner).iter().find(|e| e.0 == key) {
        return m.clone();
    }
    let mut w = WORD_CACHE.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, m)) = w.iter().find(|e| e.0 == key) {
        return m.clone();
    }
    if w.len() > 64 {
        w.clear();
    }
    let m = Arc::new(RwLock::new(HashMap::new()));
    w.push((key, m.clone()));
    m
}

/// What the pair of a word space and the first letter of the word after it does to the two glyphs
/// beyond what each has shaped alone: the space's advance, the letter's advance and vertical offset.
#[derive(Clone, Copy)]
struct SpaceKern {
    space_gid: u32,
    letter_gid: u32,
    space_advance: i32,
    letter_advance: i32,
    letter_y_offset: i32,
}

/// What kerning the space (`space`, `pair[0]`) and the letter (`letter`, `pair[1]`) shaped together
/// adds to what each has shaped alone, None when shaping them together changes the glyphs. The
/// letter's horizontal offset is moved into the two advances: a `kern` table gives the second glyph
/// of a pair the offset along with its share of the advance, which draws the letter that far left
/// when the space before it is not there (the line broke at it), outside the line. With the offset
/// in the space's advance, the letter sits where it did within a line and at the line's start when
/// the space is gone, and the glyphs after it are where they were.
fn space_kern(pair: [&ShapedGlyph; 2], space: &ShapedGlyph, letter: &ShapedGlyph) -> Option<SpaceKern> {
    let [ps, pl] = pair;
    if (ps.gid, pl.gid) != (space.gid, letter.gid) {
        return None;
    }
    let dx = pl.x_offset - letter.x_offset;
    Some(SpaceKern {
        space_gid: space.gid,
        letter_gid: letter.gid,
        space_advance: ps.x_advance - space.x_advance + dx,
        letter_advance: pl.x_advance - letter.x_advance - dx,
        letter_y_offset: pl.y_offset - letter.y_offset,
    })
}

/// Each glyph's own character (a byte of `src`), which picks its style, when a style changes
/// inside a segment. `layout` is `src` shaped as in one style: its clusters stay the units that
/// tracking, kashida sites and mojikumi see. `split` is the same text shaped with a cluster per
/// character. Within each layout unit a glyph takes the character of the split glyph with the
/// same id. A split cluster that still holds several characters (the shaper merges marks it
/// reorders, such as fatha typed before shadda) is resolved by the glyph each character maps to,
/// or else by the glyph `forms` shapes for the unit's base with that character alone (a mark the
/// font substitutes, such as an accent above a capital). Glyphs with no match keep their unit's
/// first character.
fn paint_bytes(
    src: &str,
    layout: &[ShapedGlyph],
    split: &[ShapedGlyph],
    glyph_for: impl Fn(char) -> u32,
    forms: impl Fn(usize, &str) -> Vec<u32>,
) -> Vec<usize> {
    use std::collections::{HashMap, HashSet, VecDeque};
    let starts = |g: &[ShapedGlyph]| {
        let mut s: Vec<usize> = g.iter().map(|g| g.cluster).collect();
        s.sort_unstable();
        s.dedup();
        s
    };
    // A cluster ends where the next one starts (found by binary search in the sorted starts).
    let end_of = |starts: &[usize], at: usize| starts.get(starts.partition_point(|&s| s <= at)).copied().unwrap_or(src.len());
    // The layout unit that holds byte `at`.
    let layout_starts = starts(layout);
    let unit_of = |at: usize| layout_starts[..layout_starts.partition_point(|&s| s <= at)].last().copied();
    let split_starts = starts(split);
    let mut claimed: HashSet<usize> = HashSet::new();
    let own: Vec<usize> = split
        .iter()
        .map(|g| {
            let chars = src.get(g.cluster..end_of(&split_starts, g.cluster)).unwrap_or("");
            if chars.chars().nth(1).is_none() {
                return g.cluster;
            }
            let base = unit_of(g.cluster).filter(|&u| u < g.cluster).and_then(|u| src.get(u..)).and_then(|t| t.chars().next());
            let draws = |at: usize, c: char| {
                glyph_for(c) == g.gid
                    || base.is_some_and(|b| {
                        let alone: String = [b, c].iter().collect();
                        forms(at, &alone).contains(&g.gid)
                    })
            };
            let at = chars.char_indices().map(|(i, c)| (g.cluster + i, c)).find(|&(at, c)| !claimed.contains(&at) && draws(at, c));
            at.map_or(g.cluster, |(at, _)| {
                claimed.insert(at);
                at
            })
        })
        .collect();
    // The split glyphs of each layout unit, in order: a layout glyph only looks in its own unit.
    // Keyed by glyph id too, so a layout glyph takes the first split glyph with its id at once.
    let mut pools: HashMap<(usize, u32), VecDeque<usize>> = HashMap::new();
    for (j, g) in split.iter().enumerate() {
        if let Some(unit) = unit_of(g.cluster) {
            pools.entry((unit, g.gid)).or_default().push_back(j);
        }
    }
    layout
        .iter()
        .map(|g| {
            let unit = g.cluster..end_of(&layout_starts, g.cluster);
            let found = pools.get_mut(&(g.cluster, g.gid)).and_then(|pool| pool.pop_front());
            found.map_or(g.cluster, |j| own[j].clamp(unit.start, unit.end.saturating_sub(1).max(unit.start)))
        })
        .collect()
}

/// Shape `src` word by word through a cache (like a browser's word cache): the text is split
/// after each U+0020 so repeated words are shaped once. Shaping does not cross word spaces in the
/// scripts we lay out, and clusters stay byte offsets into `src`. Text with features over part of
/// it, or with every character in a cluster of its own, is shaped whole.
#[allow(clippy::too_many_arguments)]
fn shape_cached(
    face: &FontFace,
    src: &str,
    feats: &[Feature],
    lang: Option<&'static str>,
    caps: bool,
    vertical: bool,
    context: designcraft_fonts::ShapeContext<'_>,
) -> Vec<ShapedGlyph> {
    use designcraft_fonts::ShapeContext;
    let map = |c: char| if caps { c.to_uppercase().next().unwrap_or(c) } else { c };
    let shape = |s: &str, context: ShapeContext<'_>| {
        if vertical {
            designcraft_fonts::shape_vertical(face, s, feats, map, context)
        } else {
            designcraft_fonts::shape_with_context(face, s, feats, map, context)
        }
    };
    let ranged = feats.iter().any(|f| f.start != 0 || f.end != u32::MAX);
    if context.split_marks || ranged || src.len() < 2 || !src.contains(' ') || src.chars().any(designcraft_fonts::is_rtl) {
        return shape(src, context);
    }
    let unjoined = context.unjoined;
    let words = word_map((face.id(), vertical, caps, format!("{feats:?}"), lang, unjoined));
    let pieces: Vec<&str> = src.split_inclusive(' ').collect();
    let mut found: Vec<Option<Arc<[ShapedGlyph]>>> = {
        let r = words.read().unwrap_or_else(|e| e.into_inner());
        pieces.iter().map(|p| r.get(*p).cloned()).collect()
    };
    let mut fresh: Vec<(Box<str>, Arc<[ShapedGlyph]>)> = Vec::new();
    for (k, f) in found.iter_mut().enumerate() {
        if f.is_none() {
            let g: Arc<[ShapedGlyph]> = shape(pieces[k], ShapeContext { language: lang, unjoined, ..Default::default() }).into();
            fresh.push((pieces[k].into(), g.clone()));
            *f = Some(g);
        }
    }
    if !fresh.is_empty() {
        let mut w = words.write().unwrap_or_else(|e| e.into_inner());
        if w.len() + fresh.len() > WORD_CACHE_MAX {
            w.clear();
        }
        w.extend(fresh);
    }
    // Shaping does not cross the space, so a word's first letter is not kerned against the space
    // before it, a pair many fonts kern (space and T, V, W, Y) and InDesign does: it comes from the
    // two characters shaped alone, through the same cache, less the same two characters each
    // shaped alone: what the pair adds to the glyphs, whatever the features did to them already.
    // Horizontal text only: an upright run advances down the line and is kerned by `vkrn`.
    let alone = |key: String| -> Arc<[ShapedGlyph]> {
        let cached = words.read().unwrap_or_else(|e| e.into_inner()).get(key.as_str()).cloned();
        cached.unwrap_or_else(|| {
            let g: Arc<[ShapedGlyph]> = shape(&key, ShapeContext { language: lang, ..Default::default() }).into();
            let mut w = words.write().unwrap_or_else(|e| e.into_inner());
            if w.len() >= WORD_CACHE_MAX {
                w.clear();
            }
            w.insert(key.into(), g.clone());
            g
        })
    };
    // The plain space is the same at every boundary and a letter's pair is the same each time it
    // comes back, so each is looked up once per call.
    let mut after_space: Vec<Option<SpaceKern>> = vec![None; pieces.len()];
    let mut space_alone: Option<Arc<[ShapedGlyph]>> = None;
    let mut by_letter: HashMap<char, Option<SpaceKern>> = HashMap::new();
    for k in (1..pieces.len()).filter(|_| !vertical) {
        let Some(c) = pieces[k].chars().next().filter(|&c| c != ' ' && pieces[k - 1].ends_with(' ')) else { continue };
        after_space[k] = *by_letter.entry(c).or_insert_with(|| {
            let space = space_alone.get_or_insert_with(|| alone(" ".into())).clone();
            let (pair, letter) = (alone(format!(" {c}")), alone(c.to_string()));
            if let ([ps, pl], [s], [l]) = (&*pair, &*space, &*letter) { space_kern([ps, pl], s, l) } else { None }
        });
    }
    let mut out: Vec<ShapedGlyph> = Vec::with_capacity(src.len());
    let mut start = 0;
    for (k, (piece, glyphs)) in pieces.iter().zip(found).enumerate() {
        let glyphs = glyphs.unwrap_or_else(|| Arc::from(Vec::new()));
        // The space that ended the word before is kerned against this word's first letter. What
        // the pair adds to the two glyphs, as `space_kern` sets it down, is added here: the space's
        // advance (with the letter's horizontal offset folded in), the letter's advance and its
        // vertical offset. The letter's own horizontal offset and the space's offsets are left as
        // shaped, so the letter keeps its place at a line start when the space is trimmed.
        let mut letter_kern = None;
        if let (Some(kern), Some(space), Some(letter)) = (after_space[k], out.last_mut(), glyphs.first())
            && space.gid == kern.space_gid
            && space.cluster + 1 == start
            && letter.gid == kern.letter_gid
        {
            space.x_advance += kern.space_advance;
            letter_kern = Some(kern);
        }
        out.extend(glyphs.iter().enumerate().map(|(n, g)| {
            let mut g = ShapedGlyph { cluster: g.cluster + start, ..*g };
            if let (0, Some(kern)) = (n, letter_kern) {
                g.x_advance += kern.letter_advance;
                g.y_offset += kern.letter_y_offset;
            }
            g
        }));
        start += piece.len();
    }
    out
}

/// Size of a small capital drawn by us, as a fraction of the type size, close to InDesign's own.
const SMALL_CAPS_SIZE: f64 = 0.7;

/// Faces whose small caps we must draw, by face id. Reading a font's feature list parses its GSUB,
/// which is not something to do once per run per line.
static SMALL_CAPS_MISSING: RwLock<Vec<(u32, bool)>> = RwLock::new(Vec::new());

/// How much a glyph shrinks when we draw its small caps: the lowercase letters of a Small Caps run,
/// and nothing else. Only the glyph and its advance change — the
/// line box is measured from the unscaled size, so turning it on never moves the leading.
fn small_caps_shrink(small: bool, ch: char) -> f64 {
    if small && ch.is_lowercase() { SMALL_CAPS_SIZE } else { 1.0 }
}

/// Whether this run's Small Caps have to be drawn instead of taken from the font: the font's own
/// `smcp` is used whenever it has one. OpenType All Small Caps only applies a font's own small caps.
fn small_caps_drawn_by_us(face: &FontFace, p: &CharProps) -> bool {
    if p.capitalization != Capitalization::SmallCaps {
        return false;
    }
    let id = face.id();
    if let Some((_, missing)) = SMALL_CAPS_MISSING.read().unwrap_or_else(std::sync::PoisonError::into_inner).iter().find(|e| e.0 == id) {
        return *missing;
    }
    let missing = !designcraft_fonts::font_features(face).tags.contains("smcp");
    SMALL_CAPS_MISSING.write().unwrap_or_else(std::sync::PoisonError::into_inner).push((id, missing));
    missing
}

fn metrics(face: &FontFace, p: &CharProps, auto_leading: TypeEnv) -> (f64, f64, f64, f64, f64, f64, f64, f64) {
    let (size, shift) = effective_size(p, &auto_leading.adv);
    let k = size / face.upem;
    let vs = p.v_scale;
    let leading = match p.leading {
        Leading::Auto => p.size * auto_leading.auto_leading,
        Leading::Points(v) => v,
    };
    (size, k, face.ascent * k * vs, face.descent * k * vs, leading, face.cap_height * k * vs, face.x_height * k * vs, shift)
}

/// Auto leading and the document's Advanced Type settings, for shaping.
#[derive(Clone, Copy, Debug)]
pub struct TypeEnv {
    pub auto_leading: f64,
    pub adv: designcraft_doc::AdvancedType,
    /// Characters the font lacks are drawn from fallback fonts (else as its .notdef glyph).
    pub glyph_fallback: bool,
    /// The paragraph isn't World-Ready: Arabic letters stand unjoined
    /// ([`designcraft_fonts::ShapeContext::unjoined`]).
    pub unjoined: bool,
}

/// The face and em box height a character `c` with `p` is shaped with: a composite font
/// resolved to its entry for `c` (font, size and vertical scale), and a superscript or subscript
/// at its Advanced Type size, as [`shape_para`] shapes it. A shaped glyph's em box is
/// `units_per_em * sy`, which is this height.
pub(crate) fn em_face(db: &ScopedFonts<'_>, styles: &Styles, p: &CharProps, c: char, adv: &designcraft_doc::AdvancedType) -> (Arc<FontFace>, f64) {
    let resolved;
    let p = match styles.composite_font(&p.font_family) {
        Some(font) => {
            resolved = composite_props(db, p, font.entry(c));
            &resolved
        }
        None => p,
    };
    let (size, _) = effective_size(p, adv);
    (db.face(&p.font_family, &p.font_style), size * p.v_scale)
}

/// Synthesised super/subscript: size and shift from Advanced Type (percent of the font size).
fn effective_size(p: &CharProps, adv: &designcraft_doc::AdvancedType) -> (f64, f64) {
    match p.position {
        Position::Superscript => (p.size * adv.superscript_size / 100.0, p.baseline_shift + p.size * adv.superscript_position / 100.0),
        Position::Subscript => (p.size * adv.subscript_size / 100.0, p.baseline_shift - p.size * adv.subscript_position / 100.0),
        _ => (p.size, p.baseline_shift),
    }
}

fn control_glyph(face: &Arc<FontFace>, p: &CharProps, auto_leading: TypeEnv, style: u32, byte: usize, ch: char) -> Glyph {
    let (size, k, ascent, descent, leading, cap, xh, shift) = metrics(face, p, auto_leading);
    Glyph {
        face: FaceRef::of(face),
        gid: face.glyph_for(' '),
        byte,
        len: ch.len_utf8(),
        ch,
        generated_text: None,
        adv: 0.0,
        dx: 0.0,
        dy: 0.0,
        sx: k * p.h_scale,
        sy: k * p.v_scale,
        shift,
        ascent,
        typo_ascent: face.typo_ascent * p.size / face.upem,
        descent,
        leading,
        cap,
        xh,
        size,
        style,
        no_break: p.no_break,
        locked_advance: p.jidori > 0,
        tcy: p.tate_chu_yoko.then_some([0.0; 3]),
        tcy_offset: [p.tate_chu_yoko_x_offset, p.tate_chu_yoko_y_offset],
        space: face.advance(face.glyph_for(' ')) * k * p.h_scale,
        break_after: None,
        cjk_hang: 0.0,
        track_hang: 0.0,
        moji: crate::mojikumi::Metrics { explicit_before: p.leading_aki.is_some(), explicit_after: p.trailing_aki.is_some(), ..Default::default() },
        ideographic_space_elastic: false,
        character_alignment: p.character_alignment,
        leading_model: p.leading_model,
        character_direction: p.character_direction,
        rendered_char: ch,
        display_char: ch,
        bidi_offset: 0,
        bidi_end: 0,
        allow_kashidas: p.allow_kashidas,
        safe_tatweel_before: false,
        shaping_rtl: false,
        track: 0.0,
        lang: designcraft_doc::language_tag(&p.language),
        upright: false,
        list_label: false,
        hidden_text: false,
    }
}

/// A hyphen the face has no glyph of its own for (the non-breaking U+2011, U+2010) that it can draw
/// as its hyphen-minus, as InDesign does.
fn hyphen_stand_in(face: &FontFace, c: char) -> bool {
    matches!(c, '\u{2010}' | '\u{2011}') && !face.covers(c) && face.covers('-')
}

/// `src` with the hyphens [`hyphen_stand_in`] draws as hyphen-minus replaced by it (one character for
/// one, so a run keeps its kerning and spaces), and each character's start in `src` and in the result.
fn with_stand_in_hyphens(face: &FontFace, src: &str) -> Option<(String, Vec<(usize, usize)>)> {
    if !src.chars().any(|c| hyphen_stand_in(face, c)) {
        return None;
    }
    let mut out = String::with_capacity(src.len());
    let mut starts = Vec::with_capacity(src.len() + 1);
    for (at, c) in src.char_indices() {
        starts.push((at, out.len()));
        out.push(if hyphen_stand_in(face, c) { '-' } else { c });
    }
    starts.push((src.len(), out.len()));
    Some((out, starts))
}

/// A character start in `src` as its start in the stand-in text (`to_shaped`), or back.
pub(crate) fn stand_in_offset(starts: Option<&[(usize, usize)]>, at: usize, to_shaped: bool) -> usize {
    let Some(starts) = starts else { return at };
    // Both columns rise strictly (one entry per character), so either can be searched.
    let found = if to_shaped { starts.binary_search_by_key(&at, |(s, _)| *s) } else { starts.binary_search_by_key(&at, |(_, d)| *d) };
    found.ok().map_or(at, |i| if to_shaped { starts[i].1 } else { starts[i].0 })
}

/// Shapes `range` of `text` in `face` into `out`: the story text, or `replacement` drawn in its place
/// (generated text: a page number, a variable's value, a cross-reference). Hyphens the face lacks are
/// shaped as its hyphen-minus ([`with_stand_in_hyphens`]); glyphs keep the original text and bytes.
#[allow(clippy::too_many_arguments)]
fn shape_segment(
    db: &ScopedFonts<'_>,
    text: &str,
    range: std::ops::Range<usize>,
    replacement: Option<&str>,
    p: &CharProps,
    face: &Arc<FontFace>,
    auto_leading: TypeEnv,
    styles: &StyleRuns<'_>,
    out: &mut Vec<Glyph>,
    mode: Upright,
) {
    // Generated labels need the same coverage fallback as ordinary text. Keep the
    // original marker address and one carrier even when several faces draw the label.
    if let Some(label) = replacement.filter(|_| auto_leading.glyph_fallback) {
        let lang = designcraft_doc::language_tag(&p.language);
        let mut segments: Vec<(usize, usize, Arc<FontFace>)> = Vec::new();
        // The same for every character of the label: worked out once, not per character.
        let prefer_sans = designcraft_fonts::sans_by_name(&p.font_family).or_else(|| style_of_substitute(&face.family));
        for (at, c) in label.char_indices() {
            let selected = if face.covers(c) || hyphen_stand_in(face, c) {
                face.clone()
            } else {
                db.fallback_for_styled(c, face.id(), lang, prefer_sans).unwrap_or_else(|| face.clone())
            };
            if let Some((_, end, previous)) = segments.last_mut().filter(|(_, _, previous)| previous.id() == selected.id()) {
                *end = at + c.len_utf8();
                let _ = previous;
            } else {
                segments.push((at, at + c.len_utf8(), selected));
            }
        }
        if segments.iter().any(|(_, _, selected)| selected.id() != face.id()) {
            let begin = out.len();
            for (a, b, selected) in segments {
                shape_segment(db, text, range.clone(), label.get(a..b), p, &selected, auto_leading, styles, out, mode);
            }
            for (i, glyph) in out[begin..].iter_mut().enumerate() {
                glyph.len = if i == 0 { range.len() } else { 0 };
                glyph.no_break = true;
            }
            return;
        }
    }
    let vertical = mode.vertical;
    let (size, k, ascent, descent, leading, cap, xh, shift) = metrics(face, p, auto_leading);
    let hs = p.h_scale;
    let tracking = p.tracking / 1000.0 * p.size;
    let manual = if let Kerning::Manual(v) = p.kerning { v / 1000.0 * p.size } else { 0.0 };
    let src = replacement.unwrap_or(&text[range.clone()]);
    // A font with no small caps of its own gets them drawn: the letter is uppercased and set
    // smaller, the way InDesign does it, which is why All Caps worked on such a font and Small
    // Caps looked like nothing happened (#2438).
    let small = small_caps_drawn_by_us(face, p);
    let caps = p.capitalization == Capitalization::AllCaps || small;
    let feats = segment_features(p, styles, range.clone(), replacement.is_some());
    let upright_feats = upright_features(&feats, vertical && designcraft_doc::otf::is_on(&p.otf_features, "hkna"));
    let space = face.advance(face.glyph_for(' ')) * k * hs;
    // The language picks the font's localized forms (`locl`); the text around the run lets
    // letters join across a change of style.
    let lang = designcraft_doc::language_tag(&p.language);
    // Vertical frames: upright runs top to bottom, the rest (turned as a whole) horizontally.
    // Tate-chu-yoko is set across the line, so it stays horizontal.
    let mut shaped: Vec<ShapedGlyph> = Vec::new();
    let mut upright: Vec<bool> = Vec::new();
    // A style that changes on a mark inside the segment (a coloured haraka): the segment is laid
    // out as in one style, and each glyph takes the style of its own character. Other style
    // changes fall between clusters, and each glyph takes its cluster's style.
    let split_marks = replacement.is_none()
        && styles.styles.iter().any(|&(cut, style)| {
            range.start < cut && cut < range.end && text.get(cut..).and_then(|t| t.chars().next()).is_some_and(is_mark) && styles.at(cut - 1) != style
        });
    let mut paint: Vec<usize> = Vec::new();
    // Hyphens the face lacks are shaped as its hyphen-minus, in the run (kerning, spaces); orientation,
    // clusters and so the glyphs' text stay the original characters'.
    let stand_in = with_stand_in_hyphens(face, src);
    let starts = stand_in.as_ref().map(|(_, s)| s.as_slice());
    let shaping = stand_in.as_ref().map_or(src, |(s, _)| s.as_str());
    // "Metrics - Roman Only": the CJK characters of the run are shaped without pair kerning.
    let roman_only = p.kerning == Kerning::MetricsRomanOnly;
    let run_features = RunFeatures::new(roman_only, &feats, &upright_feats);
    // A mark that opens this segment stands as its base does: the glyph shaped just before it, which
    // carries the orientation on from segment to segment. In a generated label that is a glyph of the
    // same label; in the story, the character before must be one that can take a mark.
    let base = out.last().filter(|g| match replacement {
        Some(_) => g.byte == range.start,
        None => !g.hidden_text && text.get(..range.start).and_then(|t| t.chars().next_back()).is_some_and(takes_marks),
    });
    let pieces = upright_runs(base.map(|g| g.upright), src, vertical && !p.tate_chu_yoko, mode.rotate_roman)
        .into_iter()
        .flat_map(|(run, up)| kerning_runs(src, run, roman_only).into_iter().map(move |(r, cjk)| (r, up, cjk)));
    for (r, up, cjk) in pieces {
        let around = match replacement {
            None => (text.get(..range.start + r.start).unwrap_or(""), text.get(range.start + r.end..).unwrap_or("")),
            Some(_) => ("", ""),
        };
        let sr = stand_in_offset(starts, r.start, true)..stand_in_offset(starts, r.end, true);
        let context = designcraft_fonts::ShapeContext {
            before: around.0,
            after: around.1,
            language: lang,
            split_marks: false,
            unjoined: auto_leading.unjoined,
        };
        let run_feats = &piece_features(run_features.pick(up, cjk), r.clone(), starts, sr.start);
        let g = shape_cached(face, &shaping[sr.clone()], run_feats, lang, caps, up, context);
        if split_marks {
            let split =
                shape_cached(face, &shaping[sr.clone()], run_feats, lang, caps, up, designcraft_fonts::ShapeContext { split_marks: true, ..context });
            let map = |c: char| if caps { c.to_uppercase().next().unwrap_or(c) } else { c };
            let glyph_for = |c: char| face.glyph_for(map(c));
            let forms = |at: usize, s: &str| {
                // The switches over the mark's own bytes, over all of `s`.
                let at = u32::try_from(at).unwrap_or(u32::MAX);
                let feats: Vec<Feature> =
                    run_feats.iter().filter(|f| f.start <= at && at < f.end).map(|f| Feature { start: 0, end: u32::MAX, ..*f }).collect();
                let alone = designcraft_fonts::ShapeContext { language: lang, unjoined: auto_leading.unjoined, ..Default::default() };
                let g = if up {
                    designcraft_fonts::shape_vertical(face, s, &feats, map, alone)
                } else {
                    designcraft_fonts::shape_with_context(face, s, &feats, map, alone)
                };
                g.into_iter().map(|g| g.gid).collect::<Vec<u32>>()
            };
            paint.extend(
                paint_bytes(&shaping[sr.clone()], &g, &split, glyph_for, forms).into_iter().map(|b| stand_in_offset(starts, b + sr.start, false)),
            );
        }
        upright.extend(std::iter::repeat_n(up, g.len()));
        shaped.extend(g.into_iter().map(|g| ShapedGlyph { cluster: stand_in_offset(starts, g.cluster + sr.start, false), ..g }));
    }
    // Upright glyphs fill the ideographic em box across the line.
    let (em_top, em_bottom) = face.em_box();
    let k_v = k * p.v_scale;
    let n = shaped.len();
    let fref = FaceRef::of(face);
    let track_delta = tracking + manual;
    let check_joins = track_delta != 0.0 && replacement.is_none() && p.positional_form != "Isolated";
    // Cluster starts (story bytes) in logical order: a cluster ends where the next one starts.
    let starts: Vec<usize> = if check_joins {
        let mut starts: Vec<usize> = shaped.iter().map(|g| range.start + g.cluster).collect();
        starts.sort_unstable();
        starts.dedup();
        starts
    } else {
        Vec::new()
    };
    // The next cluster offset greater than each glyph's, for all glyphs at once (a scan of the later
    // glyphs per glyph made a long cluster of many marks quadratic).
    let next_cluster = next_greater(&shaped.iter().map(|g| g.cluster).collect::<Vec<_>>());
    for (gi, sg) in shaped.iter().enumerate() {
        let up = upright.get(gi).copied().unwrap_or(false);
        let (byte, len, ch) = if replacement.is_some() {
            let marker = text[range.start..].chars().next().unwrap_or(' ');
            // A cross-reference's text is real text in InDesign: its spaces are word spaces the
            // line may break at (text variables and page numbers stay whole). The first glyph
            // keeps the marker, as it owns the marker's bytes.
            let space = gi > 0 && marker == designcraft_doc::XREF_MARK && src.get(sg.cluster..).is_some_and(|t| t.starts_with(' '));
            (range.start, if gi == 0 { range.len() } else { 0 }, if space { ' ' } else { marker })
        } else {
            let cl = range.start + sg.cluster;
            let end = next_cluster.get(gi).copied().flatten().map_or(range.end, |c| range.start + c);
            (cl, end.saturating_sub(cl), text[cl..].chars().next().unwrap_or(' '))
        };
        let last_in_cluster = gi + 1 == n || shaped[gi + 1].cluster != sg.cluster;
        // Only the first glyph of a cluster owns the bytes (so ranges partition the text).
        let first_in_cluster = gi == 0 || shaped[gi - 1].cluster != sg.cluster;
        let generated_text = replacement.map(|src| {
            if !first_in_cluster {
                return Box::from("");
            }
            let end = next_cluster.get(gi).copied().flatten().unwrap_or(src.len());
            Box::from(src.get(sg.cluster..end).unwrap_or(""))
        });
        let shrink = small_caps_shrink(small, src.get(sg.cluster..).and_then(|s| s.chars().next()).unwrap_or(ch));
        // Upright: down the line is the shaper's -y, across it (text space -y) its x.
        let mut adv = if up { -(sg.y_advance as f64) * k_v * shrink } else { sg.x_advance as f64 * k * hs * shrink };
        let (dx, dy) = if up {
            (-(sg.y_offset as f64) * k_v * shrink, -(sg.x_offset as f64) * k * hs * shrink)
        } else {
            (sg.x_offset as f64 * k * hs * shrink, -(sg.y_offset as f64) * k * p.v_scale * shrink)
        };
        let (ascent, descent) = if up { (em_top * k_v, -em_bottom * k_v) } else { (ascent, descent) };
        let body = adv;
        // Tracking follows a letter with its marks, on the glyph laid out last of them, so it never
        // moves a mark off its letter. A mark may be in a cluster of its own: left to right it
        // follows its letter (the mark takes the tracking, not the letter before it); right to
        // left the shaper sets it before its letter, which is laid out last and takes it (a mark,
        // never). Left to right the mark may also start the next segment (a piece shaped apart, a
        // face of its own): the source text after this one says so. A generated label never
        // looks past itself.
        let with_its_letter = tracks_with_its_letter(&shaped, gi, ch, src, text.get(range.end..).filter(|_| replacement.is_none()));
        let mut track = 0.0;
        // The tracking after this glyph that hangs when it ends a line: none where none is applied.
        let mut track_hang = 0.0;
        if ch == SOFT_HYPHEN {
            adv = 0.0;
        } else if track_delta != 0.0
            && last_in_cluster
            && with_its_letter
            // No tracking between two Arabic letters that join: InDesign keeps a joined word together.
            && !(check_joins && joins_after_cluster(text, &starts, range.start + sg.cluster, range.end))
        {
            track = track_delta;
            track_hang = tracking.max(0.0);
            adv += track;
        }
        let mark = face.glyph_is_mark(sg.gid);
        let mark_x = if mark { p.diacritic_x_offset.clamp(-1000.0, 1000.0) / 1000.0 * p.size * hs } else { 0.0 };
        let mark_y = if mark { p.diacritic_y_offset.clamp(-1000.0, 1000.0) / 1000.0 * p.size * p.v_scale } else { 0.0 };
        out.push(Glyph {
            face: fref,
            gid: sg.gid,
            byte,
            len: if first_in_cluster || replacement.is_some() { len } else { 0 },
            ch,
            generated_text,
            adv,
            dx: dx + mark_x,
            dy: dy - mark_y,
            sx: k * hs * shrink,
            sy: k * p.v_scale * shrink,
            shift,
            ascent,
            typo_ascent: face.typo_ascent * p.size / face.upem,
            descent,
            leading,
            cap,
            xh,
            size,
            style: styles.at(paint.get(gi).map_or(byte, |p| range.start + p)),
            no_break: p.no_break,
            locked_advance: p.jidori > 0,
            tcy: p.tate_chu_yoko.then_some([0.0; 3]),
            tcy_offset: [p.tate_chu_yoko_x_offset, p.tate_chu_yoko_y_offset],
            space,
            break_after: None,
            cjk_hang: 0.0,
            track_hang,
            moji: crate::mojikumi::Metrics {
                body,
                explicit_before: p.leading_aki.is_some(),
                explicit_after: p.trailing_aki.is_some(),
                ..Default::default()
            },
            ideographic_space_elastic: false,
            character_alignment: p.character_alignment,
            leading_model: p.leading_model,
            character_direction: p.character_direction,
            rendered_char: src.get(sg.cluster..).and_then(|s| s.chars().next()).unwrap_or(ch),
            display_char: if replacement.is_some() && matches!(ch, '0'..='9' | '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}') {
                src.chars().next().unwrap_or(ch)
            } else {
                ch
            },
            bidi_offset: 0,
            bidi_end: 0,
            allow_kashidas: p.allow_kashidas,
            safe_tatweel_before: sg.safe_tatweel_before,
            shaping_rtl: sg.rtl,
            track,
            lang,
            upright: up,
            list_label: false,
            hidden_text: false,
        });
    }
}

/// `feats` for the piece `r` of a segment's source text, as the text shaped takes them. A switch
/// over a piece's bytes counts the source's: past a stand-in hyphen, which is shorter than the
/// hyphen it stands for, it follows the text into the one shaped (`starts`, from `shaped_start`).
fn piece_features(feats: &[Feature], r: std::ops::Range<usize>, starts: Option<&[(usize, usize)]>, shaped_start: usize) -> Vec<Feature> {
    let mut piece = designcraft_fonts::features_in(feats, r.clone());
    if starts.is_some() {
        let at = |b: u32| u32::try_from(stand_in_offset(starts, r.start + b as usize, true).saturating_sub(shaped_start)).unwrap_or(u32::MAX);
        for f in piece.iter_mut().filter(|f| !(f.start == 0 && f.end == u32::MAX)) {
            (f.start, f.end) = (at(f.start), at(f.end));
        }
    }
    piece
}

/// Whether glyph `gi` of `shaped` (drawing `ch`) takes its cluster's tracking: the glyph laid out
/// last of a letter and its marks. Right to left that is the letter; left to right the glyph no
/// mark follows, in `src` or, at the segment's end, in the text `after` it.
fn tracks_with_its_letter(shaped: &[ShapedGlyph], gi: usize, ch: char, src: &str, after: Option<&str>) -> bool {
    if shaped.get(gi).is_some_and(|sg| sg.rtl) {
        return !is_mark(ch);
    }
    !starts_with_mark(match shaped.get(gi + 1) {
        Some(next) => src.get(next.cluster..),
        None => after,
    })
}

/// Whether `text` starts with a combining mark.
fn starts_with_mark(text: Option<&str>) -> bool {
    text.and_then(|t| t.chars().next()).is_some_and(is_mark)
}

#[cfg(test)]
std::thread_local! {
    static JOIN_LOOKUP_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn take_join_lookup_steps() -> usize {
    JOIN_LOOKUP_STEPS.with(|n| n.replace(0))
}

/// Whether the cluster starting at byte `cl` of `text` (ending at the next of `starts`, or at
/// `end`) ends in an Arabic letter that joins the letter after it (marks skipped). `starts` must
/// be sorted ascending.
fn joins_after_cluster(text: &str, starts: &[usize], cl: usize, end: usize) -> bool {
    let i = starts.partition_point(|&s| {
        #[cfg(test)]
        JOIN_LOOKUP_STEPS.with(|n| n.set(n.get() + 1));
        s <= cl
    });
    let to = starts.get(i).copied().unwrap_or(end);
    let Some(last) = text.get(..to).and_then(|t| t.chars().rev().find(|c| !is_mark(*c))) else { return false };
    if !(last == '\u{0640}' || crate::joins_next(last)) {
        return false;
    }
    text.get(to..).and_then(|t| t.chars().find(|c| !is_mark(*c))).is_some_and(|c| c == '\u{0640}' || crate::joins_prev(c))
}

/// `src` cut into runs set upright in vertical text (CJK, and with `rotate_roman` half-width
/// characters too) and runs that turn with the line, as (byte range, upright); combining marks
/// stay with the run they follow. One horizontal run when `vertical` is false.
///
/// `base` is whether the base before `src` stands upright, `None` when there is no base there. A
/// mark that opens `src` (it is drawn from another face than its base) stands as that base does; with
/// no base it stands as its own character does.
pub(crate) fn upright_runs(base: Option<bool>, src: &str, vertical: bool, rotate_roman: bool) -> Vec<(std::ops::Range<usize>, bool)> {
    let mut runs: Vec<(std::ops::Range<usize>, bool)> = Vec::new();
    for (i, c) in src.char_indices() {
        let up = vertical && (crate::upright_in_vertical(c) || (rotate_roman && half_width_roman(c)));
        let mark = is_mark(c) || is_spacing_mark(c);
        match runs.last_mut() {
            Some((r, u)) if *u == up || mark => r.end = i + c.len_utf8(),
            None if mark => runs.push((i..i + c.len_utf8(), base.map_or(up, |base| vertical && base))),
            _ => runs.push((i..i + c.len_utf8(), up)),
        }
    }
    runs
}

/// Whether a combining mark after `c` has it as its base: not after a tab or a break, nor after one
/// of the story's markers.
fn takes_marks(c: char) -> bool {
    !c.is_control() && c != story::FORCED_LINE_BREAK && !designcraft_doc::is_story_marker(c)
}

/// Half-width (single-byte) roman characters: what Rotate Roman Characters stands upright.
fn half_width_roman(c: char) -> bool {
    matches!(c, '!'..='~') || (matches!(c as u32, 0xC0..=0x24F) && c.is_alphabetic())
}

/// Auto tate-chu-yoko: the byte ranges in `range` of `text` that are runs of at most `max`
/// half-width digits (with `roman`, digits and roman letters), each delimited by other characters.
pub(crate) fn auto_tcy_ranges(text: &str, range: std::ops::Range<usize>, max: u32, roman: bool) -> Vec<std::ops::Range<usize>> {
    let max = max.min(AUTO_TCY_MAX) as usize;
    let takes = |c: char| c.is_ascii_digit() || (roman && c.is_ascii_alphabetic());
    let mut out = Vec::new();
    let Some(src) = text.get(range.clone()) else { return out };
    let mut run: Option<(usize, usize)> = None; // (start byte, characters)
    let close = |run: &mut Option<(usize, usize)>, end: usize, out: &mut Vec<std::ops::Range<usize>>| {
        if let Some((start, n)) = run.take()
            && n <= max
        {
            out.push(range.start + start..range.start + end);
        }
    };
    for (i, c) in src.char_indices() {
        if takes(c) {
            run = Some(match run {
                Some((start, n)) => (start, n + 1),
                None => (i, 1),
            });
        } else {
            close(&mut run, i, &mut out);
        }
    }
    close(&mut run, src.len(), &mut out);
    out
}

/// The resolved runs of a paragraph with auto tate-chu-yoko runs cut out and marked tate-chu-yoko
/// (runs already tate-chu-yoko keep theirs).
fn split_auto_tcy<'f>(
    resolved: Vec<(usize, usize, CharProps, &'f designcraft_doc::CharFormat, CharProps)>,
    auto: &[std::ops::Range<usize>],
) -> Vec<(usize, usize, CharProps, &'f designcraft_doc::CharFormat, CharProps)> {
    if auto.is_empty() {
        return resolved;
    }
    let mut out = Vec::with_capacity(resolved.len() + 2 * auto.len());
    for (a, b, props, fmt, base) in resolved {
        if props.tate_chu_yoko {
            out.push((a, b, props, fmt, base));
            continue;
        }
        let mut at = a;
        // `auto` ascends and doesn't overlap: the first range reaching into this run is a search away.
        for r in auto[auto.partition_point(|r| r.end <= a)..].iter().take_while(|r| r.start < b) {
            let (s, e) = (r.start.max(a), r.end.min(b));
            if at < s {
                out.push((at, s, props.clone(), fmt, base.clone()));
            }
            let mut tcy = props.clone();
            tcy.tate_chu_yoko = true;
            out.push((s, e, tcy, fmt, base.clone()));
            at = e;
        }
        if at < b {
            out.push((at, b, props, fmt, base));
        }
    }
    out
}

/// For each value, the first later value that is greater than it (a monotonic stack: one pass).
fn next_greater(values: &[usize]) -> Vec<Option<usize>> {
    let mut out = vec![None; values.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (i, v) in values.iter().enumerate() {
        while let Some(&top) = stack.last()
            && values.get(top).is_some_and(|t| t < v)
        {
            if let Some(slot) = out.get_mut(top) {
                *slot = Some(*v);
            }
            stack.pop();
        }
        stack.push(i);
    }
    out
}

/// Auto tate-chu-yoko groups wider than their em are scaled across to fit it.
fn fit_auto_tcy(glyphs: &mut [Glyph], auto: &[std::ops::Range<usize>]) {
    // The glyphs of each group, in one pass (a scan of every glyph per group made many groups
    // quadratic). `auto` ascends and doesn't overlap, so a glyph's group is a search.
    let mut groups: Vec<Vec<usize>> = vec![Vec::new(); auto.len()];
    for (i, g) in glyphs.iter().enumerate() {
        if g.tcy.is_none() {
            continue;
        }
        let at = auto.partition_point(|r| r.end <= g.byte);
        if let (Some(r), Some(group)) = (auto.get(at), groups.get_mut(at))
            && r.contains(&g.byte)
        {
            group.push(i);
        }
    }
    for group in groups {
        let width: f64 = group.iter().filter_map(|&i| glyphs.get(i)).map(|g| g.adv).sum();
        let em = group.iter().filter_map(|&i| glyphs.get(i)).map(|g| g.size).fold(0.0, f64::max);
        let k = if width > 0.0 { em / width } else { 1.0 };
        if k > 0.0 && k < 1.0 {
            for &i in &group {
                if let Some(g) = glyphs.get_mut(i) {
                    g.adv *= k;
                    g.sx *= k;
                    g.dx *= k;
                }
            }
        }
    }
}

/// Whether a word broken after `g` takes no hyphen mark: Indian scripts (Devanagari, Bengali,
/// Gurmukhi, Gujarati, Odia, Tamil, Telugu, Kannada and Malayalam). Their words split between
/// syllables at a line end without a hyphen, so nothing is drawn there and no room is kept for
/// one. Latin and other scripts keep the hyphen.
pub(crate) fn breaks_without_hyphen(g: &Glyph) -> bool {
    matches!(g.ch as u32, 0x0900..=0x0D7F)
}

/// A hyphen glyph in the face/size of `g`, placed after it (zero source length).
pub(crate) fn hyphen_after(g: &Glyph) -> Glyph {
    let gid = designcraft_fonts::first_glyph(&g.face, &['-', '\u{2010}']);
    let mut h = g.clone();
    h.gid = gid;
    h.adv = g.face.advance(gid) * g.sx;
    h.track = 0.0;
    h.dx = 0.0;
    h.dy = 0.0;
    h.byte = g.byte + g.len;
    h.len = 0;
    h.ch = '-';
    h.rendered_char = '-';
    h.moji = Default::default();
    h.generated_text = None;
    // The generated hyphen has no tracking after it, whatever the glyph before it had.
    h.track_hang = 0.0;
    h
}

/// How figures 0–9 are drawn for text with these properties: the Digits setting, or, when it is
/// Default, by the preceding strong script (`Some(true)` Arabic-script, `Some(false)` other).
fn digit_mode(p: &designcraft_doc::CharProps, arabic_context: Option<bool>) -> designcraft_doc::Digits {
    use designcraft_doc::Digits;
    if p.digits != Digits::Default {
        return p.digits;
    }
    match arabic_context {
        Some(false) => Digits::Arabic,
        Some(true) if Digits::Native.map('0', &p.language) == '0' => Digits::Hindi,
        _ => Digits::Native,
    }
}

/// The stretches between `overlays`' boundaries, as `(start, overlays covering it)` sorted by
/// start: a stretch runs to the next one's start, and its overlays are in application order
/// (each applies on top of the ones before, #3761). One sweep over the boundaries; scanning every
/// overlay for each stretch was quadratic when a GREP style matched every character.
fn overlay_bands(overlays: &[(std::ops::Range<usize>, String)]) -> Vec<(usize, Vec<usize>)> {
    let mut starts: Vec<(usize, usize)> = Vec::new();
    let mut ends: Vec<(usize, usize)> = Vec::new();
    for (i, (r, _)) in overlays.iter().enumerate().filter(|(_, (r, _))| r.start < r.end) {
        starts.push((r.start, i));
        ends.push((r.end, i));
    }
    starts.sort_unstable();
    ends.sort_unstable();
    let mut cuts: Vec<usize> = starts.iter().chain(&ends).map(|x| x.0).collect();
    cuts.push(0);
    cuts.sort_unstable();
    cuts.dedup();
    let mut active = std::collections::BTreeSet::new();
    let (mut s, mut e) = (0, 0);
    let mut out = Vec::with_capacity(cuts.len());
    for at in cuts {
        while e < ends.len() && ends[e].0 <= at {
            active.remove(&ends[e].1);
            e += 1;
        }
        while s < starts.len() && starts[s].0 <= at {
            active.insert(starts[s].1);
            s += 1;
        }
        out.push((at, active.iter().copied().collect()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{cuts_inside, joins_after_cluster, next_greater, overlay_bands, upright_features};
    use designcraft_fonts::{Feature, feature};

    /// Upright with Horizontal Kana on, no hkna stays on, not even one over a piece's bytes (two
    /// hkna pieces that differ in another switch shape as one, each switch ranged): vkna takes over.
    #[test]
    fn upright_kana_drops_a_ranged_horizontal_kana() {
        let (Some(hkna), Some(vkna)) = (feature("hkna"), feature("vkna")) else { panic!("valid tags") };
        let feats = [Feature { start: 0, end: 3, ..hkna }, Feature { start: 3, end: 6, ..hkna }];
        let up = upright_features(&feats, true);
        assert!(up.iter().all(|f| f.tag != hkna.tag || f.value == 0), "{up:?}");
        assert!(up.iter().any(|f| f.tag == vkna.tag && f.value == 1 && f.start == 0 && f.end == u32::MAX));
        assert_eq!(upright_features(&feats, false), feats.to_vec());
    }

    /// The binary search finds the same cuts inside a cluster as checking every cut.
    #[test]
    fn cuts_inside_match_a_scan_of_every_cut() {
        let cuts: Vec<(usize, u32)> = [3, 4, 7, 10, 11, 12, 20].into_iter().map(|c| (c, 0)).collect();
        for byte in 0..24 {
            for len in 0..12 {
                let want: Vec<usize> = cuts.iter().map(|c| c.0).filter(|&c| byte < c && c < byte + len).collect();
                assert_eq!(cuts_inside(&cuts, byte, len).collect::<Vec<_>>(), want, "{byte}+{len}");
            }
        }
        assert_eq!(cuts_inside(&cuts, usize::MAX - 1, 5).count(), 0);
    }

    /// The band sweep finds the same overlays, in the same order, as checking every overlay at
    /// each boundary.
    #[test]
    fn overlay_bands_match_every_covering_overlay() {
        let overlays: Vec<(std::ops::Range<usize>, String)> = [(2..9, "a"), (0..4, "b"), (4..4, "empty"), (3..6, "c"), (8..12, "d"), (5..7, "e")]
            .into_iter()
            .map(|(r, s)| (r, s.to_string()))
            .collect();
        let bands = overlay_bands(&overlays);
        for at in 0..14 {
            let k = bands.partition_point(|(start, _)| *start <= at) - 1;
            let want: Vec<usize> = (0..overlays.len()).filter(|&i| overlays[i].0.contains(&at)).collect();
            assert_eq!(bands[k].1, want, "at {at}");
        }
    }

    /// One overlay per character (a GREP style matching every character) sweeps in one pass.
    #[test]
    fn many_overlays_are_banded_quickly() {
        let n = 200_000;
        let overlays: Vec<(std::ops::Range<usize>, String)> = (0..n).map(|i| (i..i + 1, "s".to_string())).collect();
        let t = std::time::Instant::now();
        let bands = overlay_bands(&overlays);
        assert_eq!(bands.len(), n + 1);
        assert_eq!(bands[n / 2], (n / 2, vec![n / 2]));
        assert!(t.elapsed().as_secs() < 5);
    }

    #[test]
    fn joins_after_cluster_finds_the_cluster_end_across_marks_and_boundaries() {
        // beh + fatha, beh, dal, space, beh
        let text = "ب\u{064E}بد ب";
        let starts = [0, 4, 6, 8, 9];
        assert!(joins_after_cluster(text, &starts, 0, text.len()));
        assert!(joins_after_cluster(text, &starts, 4, text.len()));
        assert!(!joins_after_cluster(text, &starts, 6, text.len()));
        assert!(!joins_after_cluster(text, &starts, 8, text.len()));
        assert!(!joins_after_cluster(text, &starts, 9, text.len()));

        // Sub-segment ending before the next cluster still joins across the segment boundary.
        let sub = "ب\u{064E}ب";
        assert!(joins_after_cluster(sub, &[0], 0, 4));

        // Tatweel joins on both sides.
        let tatweel = "ب\u{0640}د";
        let tatweel_starts = [0, 2, 4];
        assert!(joins_after_cluster(tatweel, &tatweel_starts, 0, tatweel.len()));
        assert!(joins_after_cluster(tatweel, &tatweel_starts, 2, tatweel.len()));
        assert!(!joins_after_cluster(tatweel, &tatweel_starts, 4, tatweel.len()));

        // Latin text does not join.
        assert!(!joins_after_cluster("abc", &[0, 1, 2], 0, 3));
    }

    #[test]
    fn next_greater_handles_equal_and_falling_clusters() {
        assert_eq!(next_greater(&[]), vec![]);
        assert_eq!(next_greater(&[0, 0, 0, 4, 4, 2, 5, 5]), vec![Some(4), Some(4), Some(4), Some(5), Some(5), Some(5), None, None]);
    }
}

#[cfg(test)]
mod style_of_substitute_tests {
    use super::style_of_substitute;

    /// A face that stands in for a font that could not be resolved says nothing about the style
    /// the document asked for. `FALLBACK_FAMILY` is "Source Sans 3" and `DEFAULT_FAMILY` is
    /// "Source Serif 4", so reading their names would have forced the sans chain on every
    /// unresolved family -- and the serif one on the other (#1692, noted in review).
    #[test]
    fn a_stand_in_face_says_nothing_about_the_requested_style() {
        assert_eq!(style_of_substitute(designcraft_fonts::FALLBACK_FAMILY), None);
        assert_eq!(style_of_substitute(designcraft_fonts::DEFAULT_FAMILY), None);
        assert_eq!(style_of_substitute("source sans 3"), None, "however it is spelled");
        // A real substitute still speaks for itself.
        assert_eq!(style_of_substitute("Malgun Gothic"), Some(true));
        assert_eq!(style_of_substitute("Batang"), Some(false));
        assert_eq!(style_of_substitute("Helvetica"), None, "a name that says neither");
    }
}

#[cfg(test)]
mod space_kern_tests {
    use super::{ShapedGlyph, space_kern};

    fn glyph(gid: u32, x_advance: i32, x_offset: i32) -> ShapedGlyph {
        ShapedGlyph { gid, cluster: 0, x_advance, y_advance: 0, x_offset, y_offset: 0, safe_tatweel_before: false, rtl: false }
    }

    /// A `kern` table shares a pair's value between the two glyphs: the first's advance takes half,
    /// the second's advance and offset the rest. When the line breaks at the space, the space is gone
    /// and the letter must start the line where an unkerned letter does, not left of it by its
    /// share; within a line it sits, and the glyphs after it sit, where the pair put them.
    #[test]
    fn a_kern_tables_shared_pair_leaves_the_letter_at_the_line_start_when_the_space_is_gone() {
        let (space, letter) = (glyph(3, 250, 0), glyph(7, 600, 0));
        // A pair value of -30 units as a `kern` table gives it: -15 to the space, -15 to the letter's advance and offset.
        let pair = [glyph(3, 250 - 15, 0), glyph(7, 600 - 15, -15)];
        let kern = space_kern([&pair[0], &pair[1]], &space, &letter).expect("the same glyphs");
        // Within a line: where the pair put the letter and what follows it.
        let letter_at = 250 + kern.space_advance;
        let next_at = letter_at + 600 + kern.letter_advance;
        assert_eq!(letter_at, pair[0].x_advance + pair[1].x_offset, "the letter is drawn where the pair draws it");
        assert_eq!(next_at, pair[0].x_advance + pair[1].x_advance, "what follows is where the pair puts it");
        // With the space trimmed at a line's start the letter keeps no offset (it is drawn at the start)
        // and no advance of the pair's (what follows it is where an unkerned letter puts it).
        assert_eq!(kern.letter_advance, 0);
        assert_eq!(kern.letter_y_offset, 0);
    }
}
