//! Composed text → PDF text objects with embedded (subsetted) fonts.
//!
//! Each line is split into runs of glyphs sharing face, style and scale. A run is drawn with one
//! `draw_glyphs` call: the run origin, horizontal scale and skew go into the transform, glyph
//! advances and offsets are taken from the composed positions (so justification, tracking, kerning
//! and mark positioning are exact), and every glyph carries the story text it came from so viewers
//! can select, search and copy it.
//!
//! Composed lines hold their glyphs in text order, so content streams list text in reading order
//! even where right-to-left text is drawn leftwards. Right-to-left lines and runs carry no
//! ActualText of their own: poppler orders right-to-left glyphs by itself, but it positions an
//! ActualText with the transform in force where its span ends (losing a span over several runs)
//! and reverses the characters of one in a right-to-left line.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use craft_pdf::write::backend as krilla;
use designcraft_compose::{ComposedStory, FrameText, PlacedGlyph};
use designcraft_fonts::{FontDb, FontFace};
use designcraft_geom::kurbo::Shape as _;
use designcraft_geom::{Affine, BezPath, Rect};
use krilla::geom::Point;
use krilla::num::NormalizedF32;
use krilla::paint::{Fill, FillRule, Paint, Stroke};
use krilla::surface::Surface;
use krilla::tagging::{Artifact, ArtifactType, ContentTag, SpanTag};
use krilla::text::{Font, GlyphId, KrillaGlyph};
use skrifa::raw::TableProvider as _;

use crate::export::{Exporter, ParaTag, solid_fill, tf, to_path};

/// Where a frame's text goes, and what is drawn with it: [`Exporter::frame_text`]'s parameters.
struct TextPlace {
    xf: Affine,
    objects: Option<(Option<usize>, designcraft_doc::StoryId)>,
    /// What clips the frame's tables (frame text space). A cell holding nested tables passes its own
    /// rectangle, so a nested table wider than the cell shows only the part inside it. The cell's
    /// text and objects keep their own clipping.
    table_clip: Option<Rect>,
}

impl Exporter<'_> {
    /// A text run's paint: solid, or a gradient spanning the frame's box (`area`, text space),
    /// for glyphs drawn under `origin` (text space ← run space). `overprint`: the run's
    /// overprint attribute for this paint.
    fn text_paint(&mut self, swatch: &str, tint: f32, overprint: bool, origin: Affine, area: Rect) -> Option<Paint> {
        if designcraft_color::swatch::resolve_gradient(&self.doc.swatches, swatch).is_some() && origin.determinant().abs() > 1e-12 {
            let fill = designcraft_doc::Fill { swatch: swatch.into(), tint, overprint, ..designcraft_doc::Fill::none() };
            return self.fill_paint_in(&fill, self.text_area.unwrap_or(area), origin.inverse());
        }
        self.swatch_color(swatch, tint).map(Into::into)
    }
}

/// The box a gradient on a cell's or a note's text spans: its lines, each padded by its ascent as
/// the screen renderer pads them, so both lay the gradient out alike.
fn lines_area(ft: &FrameText) -> Option<Rect> {
    ft.lines
        .iter()
        .filter_map(|l| {
            let first = l.glyphs.first()?;
            let x0 = l.glyphs.iter().map(|g| g.x).fold(first.x, f64::min);
            let x1 = l.glyphs.iter().map(|g| g.x + g.adv.max(0.0)).fold(l.end_x, f64::max);
            let pad = l.ascent.max(1.0);
            let bottom = l.drop_cap.map_or(l.baseline + l.descent.max(0.0), |dc| dc.rect.y1.max(l.baseline + l.descent.max(0.0)));
            Some(Rect::new(x0 - pad, l.baseline - l.ascent - pad, x1 + pad, bottom + pad))
        })
        .reduce(|a, b| a.union(b))
}

/// An opaque nonzero fill with `paint`.
fn paint_fill(paint: Paint) -> Fill {
    Fill { paint, opacity: NormalizedF32::ONE, rule: FillRule::NonZero }
}

/// Private-use characters DesignCraft stores for markers (page numbers, section markers, breaks).
fn is_marker(c: char) -> bool {
    designcraft_doc::is_story_marker(c)
}

/// Can `b` join the run `a` is in? A missing glyph (.notdef) is a run of its own.
fn same_run(a: &PlacedGlyph, b: &PlacedGlyph) -> bool {
    b.visible
        && a.gid != 0
        && b.gid != 0
        && a.face.id() == b.face.id()
        && a.style == b.style
        && (a.sx - b.sx).abs() < 1e-9
        && (a.sy - b.sy).abs() < 1e-9
}

fn glyph_transform(cs: &ComposedStory, ft: &FrameText, l: &designcraft_compose::Line, g: &PlacedGlyph) -> Option<Affine> {
    // Vertical type: an upright glyph turns back a quarter about its em box centre.
    // Shatai slants each glyph about its own em box centre first.
    let turn = if ft.vertical { g.vertical_xf(l.baseline) } else { None };
    let shatai = cs.styles.get(g.style as usize).and_then(|st| st.shatai_xf(g, l.baseline));

    (turn.is_some() || shatai.is_some()).then(|| turn.unwrap_or(Affine::IDENTITY) * shatai.unwrap_or(Affine::IDENTITY))
}

fn run_placement(g0: &PlacedGlyph, baseline: f64, skew_degrees: f64) -> (Affine, f64, f64, f64) {
    let size = g0.sy * g0.face.upem;
    let hs = g0.sx / g0.sy;
    let tan = if skew_degrees != 0.0 { skew_degrees.to_radians().tan() } else { 0.0 };
    let skew = if skew_degrees != 0.0 { Affine::new([1.0, 0.0, -tan, 1.0, 0.0, 0.0]) } else { Affine::IDENTITY };
    let origin = Affine::translate((g0.x, baseline + g0.y)) * skew * Affine::scale_non_uniform(hs, 1.0);

    (origin, size, hs, tan)
}

/// Use the same painted outline for path text and its heading destination.
/// A stroke-only glyph paints the band around the contour, not its interior.
pub(crate) fn path_ink(st: &designcraft_compose::RunStyle, outline: BezPath) -> Option<(designcraft_doc::Fill, BezPath)> {
    use designcraft_geom::kurbo::{Join, Stroke, stroke};
    let (swatch, tint, overprint, ink) = if st.fill != designcraft_color::swatch::NONE {
        (&st.fill, st.fill_tint, st.overprint_fill, outline)
    } else if st.stroke != designcraft_color::swatch::NONE && st.stroke_weight > 0. {
        let width = if st.stroke_behind_fill { 2. * st.stroke_weight } else { st.stroke_weight };
        let ink = stroke(outline.iter(), &Stroke::new(width).with_join(Join::Round), &Default::default(), 0.001);
        (&st.stroke, st.stroke_tint, st.overprint_stroke, ink)
    } else {
        return None;
    };
    Some((designcraft_doc::Fill { swatch: swatch.clone(), tint, overprint, ..designcraft_doc::Fill::none() }, ink))
}

/// Whether text in this style shows only the part of its stroke outside the letters
/// (see [`Exporter::run`]). Path text is not cut that way.
pub(crate) fn outside_stroke_only(st: &designcraft_compose::RunStyle) -> bool {
    let none = designcraft_color::swatch::NONE;
    st.fill == none && st.stroke != none && st.stroke_weight > 0. && st.stroke_behind_fill
}

/// A heading's glyph ink in text space. PDF text and outlined runs use the same
/// absolute glyph positions, so each glyph can be measured as a one-glyph run.
pub(crate) fn heading_ink(cs: &ComposedStory, ft: &FrameText, range: Range<usize>, mut visit: impl FnMut(BezPath)) {
    use designcraft_geom::kurbo::{Join, Stroke, stroke};
    for line in ft.lines.iter().filter(|l| l.range.start < range.end && range.start < l.range.end) {
        for g in line.glyphs.iter().filter(|g| g.visible && g.sx > 0. && g.sy > 0. && range.contains(&g.byte)) {
            let st = &cs.styles[g.style as usize];
            let (origin, size, _, tan) = run_placement(g, line.baseline, st.skew);
            let xf = glyph_transform(cs, ft, line, g).unwrap_or(Affine::IDENTITY) * origin;
            let outline = glyph_outlines(std::slice::from_ref(g), size, tan);
            if st.stroke != designcraft_color::swatch::NONE && st.stroke_weight > 0. {
                let width = if st.stroke_behind_fill { 2. * st.stroke_weight } else { st.stroke_weight };
                visit(xf * stroke(outline.iter(), &Stroke::new(width).with_join(Join::Round), &Default::default(), 0.001));
            }
            if st.fill != designcraft_color::swatch::NONE {
                visit(xf * outline);
            }
        }
    }
}

/// End of the run of `gs` that starts at `i`.
fn run_end(ft: &FrameText, gs: &[PlacedGlyph], i: usize) -> usize {
    let mut j = i + 1;
    while j < gs.len() && same_run(&gs[i], &gs[j]) && !(ft.vertical && (gs[j].upright || gs[j].tcy.is_some())) {
        j += 1;
    }
    j
}

/// End of the run `i..j` of `gs` (glyphs of `text`) while tagging: list labels stay in runs of
/// their own (for `Lbl`), and an anchored object's mark is a run of its own so the story of a
/// text frame anchored there can go between the text before and after it in the structure tree.
fn tagged_run_end(gs: &[PlacedGlyph], i: usize, j: usize, text: &str) -> usize {
    let Some(first) = gs.get(i) else { return j };
    if first.list_label {
        return (i + 1..j).find(|&k| gs.get(k).is_some_and(|g| !g.list_label)).unwrap_or(j);
    }
    let mark =
        |k: usize| gs.get(k).filter(|g| !g.list_label).and_then(|g| text.get(g.byte..)).is_some_and(|t| t.starts_with(designcraft_doc::OBJECT_MARK));
    if mark(i) { i + 1 } else { (i + 1..j).find(|&k| gs.get(k).is_some_and(|g| g.list_label) || mark(k)).unwrap_or(j) }
}

/// Clusters of several glyphs (a base and its marks, as in pointed Hebrew) map glyph by glyph
/// when every glyph stands for one of the cluster's characters, and are drawn in text order:
/// viewers that only read ToUnicode then get each character once, marks after their base. A
/// glyph stands for a character when it is the font's glyph for it, or when both are marks (a
/// mark's glyph may be a positional variant). Other clusters (ligatures, contextual forms) keep
/// one shared range, which krilla writes as ActualText. Returns the order to draw the glyphs in.
fn split_clusters(glyphs: &[PlacedGlyph], text: &str, ranges: &mut [Range<usize>]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..glyphs.len()).collect();
    let mut i = 0;
    while i < ranges.len() {
        let r = ranges[i].clone();
        let mut j = i + 1;
        while ranges.get(j).is_some_and(|n| *n == r) {
            j += 1;
        }
        if let (Some(cluster), Some(members)) = (text.get(r.clone()).filter(|_| j - i > 1), glyphs.get(i..j))
            && let Some(own) = cluster_chars(members, cluster)
        {
            for (m, (at, c)) in own.into_iter().enumerate() {
                if let Some(range) = ranges.get_mut(i + m) {
                    *range = r.start + at..r.start + at + c.len_utf8();
                }
            }
            if let Some(o) = order.get_mut(i..j) {
                o.sort_by_key(|&m| ranges.get(m).map_or(0, |r| r.start));
            }
        }
        i = j;
    }
    order
}

/// The character (byte offset in `cluster`, char) each glyph of a cluster stands for, if each
/// stands for a different one and all are covered.
fn cluster_chars(members: &[PlacedGlyph], cluster: &str) -> Option<Vec<(usize, char)>> {
    let chars: Vec<(usize, char)> = cluster.char_indices().collect();
    if chars.len() != members.len() {
        return None;
    }
    let mut own: Vec<Option<usize>> = vec![None; members.len()];
    let mut used = vec![false; chars.len()];
    for (m, g) in members.iter().enumerate() {
        if let Some(k) = (0..chars.len()).find(|&k| !used[k] && g.face.glyph_for(chars[k].1) == g.gid) {
            used[k] = true;
            own[m] = Some(k);
        }
    }
    // The remaining glyphs and characters must all be marks; they pair up in text order (a
    // right-to-left cluster lists its glyphs right to left).
    let mut rest: Vec<usize> = (0..members.len()).filter(|&m| own[m].is_none()).collect();
    if members.first().is_some_and(|g| g.rtl) {
        rest.reverse();
    }
    let marks: Vec<usize> = (0..chars.len()).filter(|&k| !used[k]).collect();
    if rest.len() != marks.len() {
        return None;
    }
    for (&m, &k) in rest.iter().zip(&marks) {
        let g = members.get(m)?;
        let c = chars.get(k)?.1;
        if !g.face.glyph_is_mark(g.gid) || !g.face.glyph_is_mark(g.face.glyph_for(c)) {
            return None;
        }
        own[m] = Some(k);
    }
    own.into_iter().map(|k| chars.get(k?).copied()).collect()
}

/// Merge bars of one paint layer; underlines and strikes must never be merged together.
pub(crate) fn text_rules(cs: &ComposedStory, ft: &FrameText, underline: bool) -> Vec<(designcraft_compose::Rule, Rect)> {
    let mut bars: Vec<(designcraft_compose::Rule, Rect)> = Vec::new();
    for line in &ft.lines {
        for g in line.glyphs.iter().filter(|g| g.spans_rules()) {
            let style = &cs.styles[g.style as usize];
            let (on, rule) = if underline { (style.underline, &style.underline_rule) } else { (style.strikethrough, &style.strike_rule) };
            if !on {
                continue;
            }
            let rect = rule.rect(g.x, g.x + g.adv, designcraft_compose::rule_baseline(style, line, g));
            match bars.last_mut() {
                Some((last_rule, last)) if last_rule == rule && (last.y0 - rect.y0).abs() < 1e-6 && (rect.x0 - last.x1).abs() < 0.5 => {
                    last.x1 = rect.x1;
                }
                _ => bars.push((rule.clone(), rect)),
            }
        }
    }
    bars
}

/// A font drawn as text, for [`PdfOptions::font_subset_percent`](crate::PdfOptions).
pub(crate) struct UsedFont {
    name: String,
    /// How many glyphs the font has.
    glyphs: u32,
    /// Whether all of them may go into the file.
    whole: bool,
    used: HashSet<u32>,
}

/// Whether the file may hold every glyph of `face`. The licence must allow embedding outlines
/// (OS/2 `fsType`). A collection holds other fonts, a variable font other instances than the one
/// drawn, and colour glyphs aren't written as a font program: those keep their subset.
fn embeds_whole(face: &FontFace) -> bool {
    let permission = face.fs_type().unwrap_or(0);
    let restricted = permission & 0x000F == 0x0002;
    let bitmap_only = permission & 0x0200 != 0;
    !restricted
        && !bitmap_only
        && !face.data().starts_with(b"ttcf")
        && matches!(face.kind().format, designcraft_fonts::FontFormat::TrueType | designcraft_fonts::FontFormat::OpenType)
}

impl Exporter<'_> {
    /// Notes `glyphs` of `face` as drawn with its `all_caps` subset, when fonts may be embedded
    /// whole.
    fn use_glyphs(&mut self, face: &FontFace, all_caps: bool, glyphs: impl Iterator<Item = u32>) {
        if self.opts.font_subset_percent >= 100.0 {
            return;
        }
        let key = (face.id(), all_caps);
        if !self.used_fonts.contains_key(&key) {
            // `complete_fonts` looks the characters up.
            self.reverse_cmap(face);
        }
        let font = self.used_fonts.entry(key).or_insert_with(|| UsedFont {
            name: format!("{} {}", face.family, face.style),
            glyphs: face.skrifa().and_then(|f| f.maxp().ok()).map_or(0, |maxp| u32::from(maxp.num_glyphs())),
            whole: embeds_whole(face),
            used: HashSet::new(),
        });
        font.used.extend(glyphs);
    }

    /// Embeds whole the fonts [`PdfOptions::font_subset_percent`](crate::PdfOptions) asks for, once
    /// the pages have drawn all their text, and returns the names of those that must keep their
    /// subset. The writer embeds the glyphs it has drawn, so the others are drawn into a stream the
    /// file doesn't take.
    pub(crate) fn complete_fonts(&mut self, s: &mut Surface) -> Vec<String> {
        let mut fonts: Vec<_> = std::mem::take(&mut self.used_fonts).into_iter().collect();
        fonts.sort_unstable_by_key(|(key, _)| *key);
        let mut complete = HashSet::new();
        let mut subset = Vec::new();
        // Its flattening writes the text anew, with the glyphs it finds drawn.
        let rewritten = self.opts.standard == crate::Standard::PdfX1a;
        for ((id, all_caps), font) in fonts {
            let share = font.used.len() as f64 * 100.0 / f64::from(font.glyphs.max(1));
            // The All Caps copy holds the same glyphs: one complete program per font is enough.
            if share <= self.opts.font_subset_percent || all_caps && complete.contains(&id) {
                continue;
            }
            if rewritten || !font.whole {
                if !subset.contains(&font.name) {
                    subset.push(font.name);
                }
                continue;
            }
            let Some(handle) = self.fonts.get(&(id, all_caps)).cloned().flatten() else { continue };
            let characters = self.reverse_cmaps.get(&id).cloned().unwrap_or_default();
            let mut text = String::new();
            let mut glyphs = Vec::new();
            // Glyph 0 is always embedded, and a file for archiving must not draw it.
            for gid in (1..font.glyphs).filter(|gid| !font.used.contains(gid)) {
                let start = text.len();
                // A file's character map must not name these three.
                text.extend(characters.get(&gid).filter(|c| !matches!(**c, '\0' | '\u{FEFF}' | '\u{FFFE}')));
                glyphs.push(KrillaGlyph::new(GlyphId::new(gid), 0.0, 0.0, 0.0, 0.0, start..text.len(), None));
            }
            if !glyphs.is_empty() {
                let black = self.swatch_color(designcraft_color::swatch::BLACK, 1.0);
                let mut stream = s.stream_builder();
                let mut unseen = stream.surface();
                unseen.set_fill(black.map(|c| solid_fill(c, 1.0)));
                unseen.draw_glyphs(Point::from_xy(0.0, 0.0), &glyphs, handle, &text, 1.0, false);
                unseen.finish();
                drop(stream.finish());
            }
            complete.insert(id);
        }
        if !subset.is_empty() {
            let why = if rewritten { "PDF/X-1a holds only the glyphs used" } else { "subset used" };
            self.warn(format!("Complete fonts not embedded: {}; {why}", subset.join(", ")));
        }
        subset
    }

    /// The subset for one spelling mode. All Caps can map a lowercase source to the same glyph
    /// an ordinary run maps to lowercase; separate subsets keep each ToUnicode map unambiguous.
    pub(crate) fn font(&mut self, face: &FontFace, all_caps: bool) -> Option<Font> {
        self.fonts
            .entry((face.id(), all_caps))
            .or_insert_with(|| {
                // Keep the existing outline fallback and warning when embedding fails.
                let variations = face.is_variable().then_some(face.coords.as_slice());
                // Krilla deduplicates Font handles by SFNT metadata, including data length.
                // Legal zero padding after the tables gives All Caps a distinct subset identity
                // without changing a glyph, metric or name.
                let padded = all_caps.then(|| {
                    let mut data = face.data().to_vec();
                    data.extend_from_slice(&[0; 4]);
                    data
                });
                let data = padded.as_deref().unwrap_or_else(|| face.data());
                craft_pdf::write::font(data, face.index(), variations)
                    .inspect_err(|error| log::warn!("PDF font `{} {}` could not be embedded: {error}", face.family, face.style))
                    .ok()
            })
            .clone()
    }

    fn reverse_cmap(&mut self, face: &FontFace) -> Arc<HashMap<u32, char>> {
        self.reverse_cmaps
            .entry(face.id())
            .or_insert_with(|| {
                let mut m = HashMap::new();
                // Sorted by code point: the lowest code point wins (`-` before U+2010).
                for (c, g) in face.chars() {
                    m.entry(g).or_insert(c);
                }
                Arc::new(m)
            })
            .clone()
    }

    /// Draw `f` as an artifact while a story is being tagged (nested text isn't tagged).
    fn as_artifact(&mut self, s: &mut Surface, f: impl FnOnce(&mut Self, &mut Surface)) {
        match self.tag_story.take() {
            Some(sid) => {
                s.start_tagged(ContentTag::Artifact(Artifact::new(ArtifactType::Other, None)));
                f(self, s);
                s.end_tagged();
                self.tag_story = Some(sid);
            }
            None => f(self, s),
        }
    }

    /// A glyph run, tagged under its paragraph while a story is being tagged.
    fn tagged_run(&mut self, s: &mut Surface, cs: &ComposedStory, gs: &[PlacedGlyph], baseline: f64, story: &str) {
        let Some(g0) = gs.first() else { return };
        match self.tag_story {
            Some(sid) => {
                let pi = self.doc.story(sid).map_or(0, |st| st.para_at(g0.byte.min(st.len())));
                let first = gs.iter().map(|g| g.byte).min().unwrap_or(0);
                let id = s.start_tagged(ContentTag::Span(SpanTag::empty()));
                self.run(s, cs, gs, baseline, story);
                s.end_tagged();
                self.para_tags.entry((sid, pi)).or_default().push(ParaTag { first, id, list_label: g0.list_label });
            }
            None => self.run(s, cs, gs, baseline, story),
        }
    }

    /// One line's glyphs as tagged runs; a glyph that is turned or slanted gets a transform of its own.
    fn line_glyphs(&mut self, s: &mut Surface, cs: &ComposedStory, ft: &FrameText, l: &designcraft_compose::Line, story: &str) {
        let gs = &l.glyphs;
        let mut i = 0;
        while i < gs.len() {
            let g = &gs[i];
            if !g.visible || g.sx <= 0.0 || g.sy <= 0.0 {
                i += 1;
                continue;
            }
            if let Some(m) = glyph_transform(cs, ft, l, g) {
                s.push_transform(&crate::export::tf(m));
                self.tagged_run(s, cs, &gs[i..i + 1], l.baseline, story);
                s.pop();
                i += 1;
                continue;
            }
            let j = run_end(ft, gs, i);
            let j = if self.tag_story.is_some() { tagged_run_end(gs, i, j, story) } else { j };
            self.tagged_run(s, cs, &gs[i..j], l.baseline, story);
            i = j;
        }
    }

    /// The frame's text. `xf` maps its space, which `s` draws in, to the page. With `objects` (the
    /// page and the frame's story), the frame's anchored objects are drawn too, over its paragraph
    /// shading and under its text; returns whether they were.
    pub(crate) fn frame_text(
        &mut self,
        s: &mut Surface,
        cs: &ComposedStory,
        ft: &FrameText,
        story: &str,
        xf: Affine,
        objects: Option<(Option<usize>, designcraft_doc::StoryId)>,
    ) -> bool {
        self.frame_text_at(s, cs, ft, story, TextPlace { xf, objects, table_clip: None })
    }

    /// [`Self::frame_text`] for text that can be a cell's.
    fn frame_text_at(&mut self, s: &mut Surface, cs: &ComposedStory, ft: &FrameText, story: &str, place: TextPlace) -> bool {
        let TextPlace { xf, objects, table_clip } = place;
        // Paragraph shading and rules under the text.
        self.as_artifact(s, |me, s| {
            for d in ft.decos.iter().filter(|d| !d.nonprinting) {
                if let Some(c) = me.swatch_color(&d.color, d.tint) {
                    let op = me.overprints(&d.color, d.tint, d.overprint);
                    let pushed = me.push_overprint(s, op, false);
                    match &d.path {
                        Some(p) => me.fill_path(s, p, c),
                        None => me.fill_rect(s, d.rect, c),
                    }
                    if pushed {
                        s.pop();
                    }
                }
            }
            if !ft.tables.is_empty() {
                let clip = table_clip.and_then(|r| to_path(&r.to_path(0.1)));
                if let Some(clip) = &clip {
                    s.push_clip_path(clip, &krilla::paint::FillRule::NonZero);
                }
                me.tables(s, ft, xf);
                if clip.is_some() {
                    s.pop();
                }
            }
        });
        // Anchored objects under the text (as InDesign draws them): a picture whose frame reaches
        // into the next line doesn't hide that line. Objects keep their page-space transforms.
        let drawn = match objects {
            Some((page, sid)) if xf.determinant().abs() > 1e-12 => {
                s.push_transform(&tf(xf.inverse()));
                self.frame_objects(s, ft, sid, xf, page);
                s.pop();
                true
            }
            _ => false,
        };
        // All underlines precede all glyph runs, including ink overlapping from another run.
        let underlines = text_rules(cs, ft, true);
        if !underlines.is_empty() {
            self.as_artifact(s, |me, s| {
                for (rule, r) in underlines {
                    if let Some(c) = me.swatch_color(&rule.color, rule.tint) {
                        let op = me.overprints(&rule.color, rule.tint, false);
                        let pushed = me.push_overprint(s, op, false);
                        me.fill_rect(s, r, c);
                        if pushed {
                            s.pop();
                        }
                    }
                }
            });
        }
        for l in &ft.lines {
            self.line_glyphs(s, cs, ft, l, story);
        }
        self.as_artifact(s, |me, s| {
            for (rule, r) in text_rules(cs, ft, false) {
                if let Some(c) = me.swatch_color(&rule.color, rule.tint) {
                    let op = me.overprints(&rule.color, rule.tint, false);
                    let pushed = me.push_overprint(s, op, false);
                    me.fill_rect(s, r, c);
                    if pushed {
                        s.pop();
                    }
                }
            }
            for n in &ft.notes {
                if let Some(nft) = n.text.frames.first() {
                    s.push_transform(&tf(Affine::translate(n.origin.to_vec2())));
                    let area = std::mem::replace(&mut me.text_area, lines_area(nft));
                    me.frame_text(s, &n.text, nft, &n.source, xf * Affine::translate(n.origin.to_vec2()), None);
                    me.text_area = area;
                    s.pop();
                }
            }
        });
        drawn
    }

    /// One table cell's graphic, or its text composed in the cell's own area. `xf` maps the table's
    /// space, which `s` draws in, to the page.
    fn table_cell(&mut self, s: &mut Surface, c: &designcraft_compose::PlacedCell, xf: Affine) {
        let clip = if c.clip_contents { to_path(&c.rect.to_path(0.1)) } else { None };
        if let Some(clip) = &clip {
            s.push_clip_path(clip, &krilla::paint::FillRule::NonZero);
        }
        if let Some(g) = &c.graphic {
            // With Clip Contents to Cell on, Fill Proportionally crops the image to its content box, as
            // graphic cells always did; off, it overhangs like any other fit.
            let crop =
                if c.clip_contents && g.auto_fit == designcraft_doc::Fitting::FillProportionally { to_path(&c.clip.to_path(0.1)) } else { None };
            if let Some(crop) = &crop {
                s.push_clip_path(crop, &krilla::paint::FillRule::NonZero);
            }
            let origin = Affine::translate((c.clip.x0, c.clip.y0));
            if self.doc.is_placeholder(g) {
                let clip = g.clip_region().map(|(region, even_odd)| (origin * region, even_odd));
                // In page space, where the lines have their weight; squeezed flat, nothing shows.
                if xf.determinant().abs() > 1e-12 {
                    s.push_transform(&tf(xf.inverse()));
                    self.crossed_frame(s, xf, &c.clip.to_path(0.1), clip);
                    s.pop();
                }
            } else {
                s.push_transform(&tf(origin));
                self.graphic(s, g, None);
                s.pop();
            }
            if crop.is_some() {
                s.pop();
            }
        } else if let Some(cft) = c.text.frames.first() {
            s.push_transform(&tf(c.text_xf()));
            let area = std::mem::replace(&mut self.text_area, lines_area(cft));
            // The cell's rectangle in its text's own space, which turned text turns: tables nested
            // in the cell show only inside it.
            let clip = c.text_xf().inverse().transform_rect_bbox(c.rect);
            self.frame_text_at(s, &c.text, cft, &c.source, TextPlace { xf: xf * c.text_xf(), objects: None, table_clip: Some(clip) });
            self.text_area = area;
            s.pop();
        }
        if clip.is_some() {
            s.pop();
        }
    }

    /// Table fragments: cell fills, cell text (real text), edges and the border. `xf` as in
    /// [`Self::frame_text`].
    fn tables(&mut self, s: &mut Surface, ft: &FrameText, xf: Affine) {
        for t in &ft.tables {
            for c in &t.cells {
                if let Some((sw, tint)) = &c.fill {
                    // The overprint flag also picks a gradient's colour space, so it goes in the paint too.
                    let fill = designcraft_doc::Fill {
                        swatch: sw.clone(),
                        tint: *tint,
                        overprint: c.fill_overprint,
                        gradient_angle: c.fill_angle,
                        ..designcraft_doc::Fill::none()
                    };
                    if let Some(paint) = self.fill_paint(&fill, t.rect)
                        && let Some(path) = to_path(&c.rect.to_path(0.1))
                    {
                        let op = self.overprints(sw, *tint, c.fill_overprint);
                        let pushed = self.push_overprint(s, op, false);
                        s.set_stroke(None);
                        s.set_fill(Some(paint_fill(paint)));
                        s.draw_path(&path);
                        s.set_fill(None);
                        if pushed {
                            s.pop();
                        }
                    }
                }
            }
            for c in &t.cells {
                if !c.diagonals_in_front {
                    self.cell_diagonals(s, c);
                }
                self.table_cell(s, c, xf);
                if c.diagonals_in_front {
                    self.cell_diagonals(s, c);
                }
            }
            for seg in &t.strokes {
                self.cell_stroke(s, seg, t.corner_capped(seg));
            }
        }
    }

    /// A cell's diagonal lines, clipped to the cell so their caps stay inside it.
    fn cell_diagonals(&mut self, s: &mut Surface, c: &designcraft_compose::PlacedCell) {
        if c.diagonals.is_empty() {
            return;
        }
        let Some(clip) = to_path(&c.rect.to_path(0.1)) else { return };
        s.push_clip_path(&clip, &krilla::paint::FillRule::NonZero);
        for seg in &c.diagonals {
            self.cell_stroke(s, seg, (seg.a, seg.b));
        }
        s.pop();
    }

    /// One cell edge or diagonal: the gap color, then the stroke type. `capped` holds the ends the
    /// butt-ended fills (stripes, wavy, hash, the gap color) run between.
    fn cell_stroke(&mut self, s: &mut Surface, seg: &designcraft_compose::StrokeSeg, capped: (designcraft_geom::Point, designcraft_geom::Point)) {
        let st = &seg.stroke;
        let Some(col) = self.swatch_color(&st.color, st.tint) else { return };
        let op = self.overprints(&st.color, st.tint, st.overprint);
        let kind = self.doc.stroke_kind(&st.kind);
        let mut bp = BezPath::new();
        bp.move_to(seg.a);
        bp.line_to(seg.b);
        let Some(p) = to_path(&bp) else { return };
        // Butt-ended fills close the table's corners the way square caps do.
        let (ca, cb) = capped;
        let mut capped = BezPath::new();
        capped.move_to(ca);
        capped.line_to(cb);
        let Some(cp) = to_path(&capped) else { return };
        // Gap colour under dashes, dots and stripes: the whole edge, solid.
        if !matches!(kind, designcraft_doc::StrokeType::Solid)
            && st.gap_color != designcraft_color::swatch::NONE
            && let Some(gap) = self.swatch_color(&st.gap_color, st.gap_tint)
        {
            let gap_op = self.overprints(&st.gap_color, st.gap_tint, st.gap_overprint);
            let pushed = self.push_overprint(s, gap_op, gap_op);
            s.set_fill(None);
            s.set_stroke(Some(Stroke { paint: gap.into(), width: st.weight as f32, line_cap: krilla::paint::LineCap::Butt, ..Default::default() }));
            s.draw_path(&cp);
            s.set_stroke(None);
            if pushed {
                s.pop();
            }
        }
        // Stripes, wavy and hash types are fills along the edge.
        if let Some(o) = kind.outline(&capped, st.weight, 0.05)
            && let Some(outline) = to_path(&o)
        {
            let pushed = self.push_overprint(s, op, op);
            s.set_stroke(None);
            s.set_fill(Some(solid_fill(col, 1.0)));
            s.draw_path(&outline);
            s.set_fill(None);
            if pushed {
                s.pop();
            }
            return;
        }
        let len = seg.a.distance(seg.b);
        let expandable = |p: &[f64]| designcraft_doc::StrokeType::expandable_dashes(p, len);
        // Through the resolved pattern, so a `Dashed` with none of its own dashes by its
        // weight here as well. Matching the raw pattern left a table edge exporting solid
        // while the renderer and the item stroke dashed it (noted in review).
        let dashed = kind.dashes(st.weight).filter(|p| expandable(p)).map(|pattern| {
            let mut pat: Vec<f32> = pattern.iter().map(|v| v.max(0.0) as f32).collect();
            if pat.len() % 2 == 1 {
                pat.extend(pat.clone());
            }
            (krilla::paint::LineCap::Butt, krilla::paint::StrokeDash { array: pat, offset: 0.0 })
        });
        let (cap, dash) = match dashed {
            Some((cap, d)) => (cap, Some(d)),
            None if matches!(kind, designcraft_doc::StrokeType::Dotted) && expandable(&[0.0, st.weight * 2.0]) => {
                (krilla::paint::LineCap::Round, Some(krilla::paint::StrokeDash { array: vec![0.0, (st.weight * 2.0) as f32], offset: 0.0 }))
            }
            None => (krilla::paint::LineCap::Square, None),
        };
        let pushed = self.push_overprint(s, op, op);
        s.set_fill(None);
        s.set_stroke(Some(Stroke { paint: col.into(), width: st.weight as f32, line_cap: cap, dash, ..Default::default() }));
        s.draw_path(&p);
        s.set_stroke(None);
        if pushed {
            s.pop();
        }
    }

    fn fill_rect(&self, s: &mut Surface, r: Rect, c: krilla::color::Color) {
        self.fill_path(s, &r.to_path(0.1), c);
    }

    fn fill_path(&self, s: &mut Surface, bp: &designcraft_geom::BezPath, c: krilla::color::Color) {
        if let Some(p) = to_path(bp) {
            s.set_stroke(None);
            s.set_fill(Some(solid_fill(c, 1.0)));
            s.draw_path(&p);
            s.set_fill(None);
        }
    }

    /// Unicode text for a run's glyphs: (text, per-glyph byte range into it).
    fn run_text(&mut self, glyphs: &[PlacedGlyph], story: &str, all_caps: bool) -> (String, Vec<Range<usize>>) {
        let cmap = self.reverse_cmap(&glyphs[0].face);
        let mut text = String::new();
        let mut ranges: Vec<Range<usize>> = Vec::with_capacity(glyphs.len());
        // Byte of the previous glyph when it came straight from the story (cluster continuation).
        let mut prev_src: Option<usize> = None;
        for g in glyphs {
            let src = story.get(g.byte..g.byte + g.len).filter(|t| !t.is_empty() && !t.chars().any(is_marker));
            let range = if let Some(t) = src {
                prev_src = Some(g.byte);
                let a = text.len();
                // All Caps uppercases the source before shaping, including before OpenType
                // substitutions. Use that displayed spelling even when a feature replaces the
                // cmap-default uppercase glyph; otherwise the alternate gets ActualText nested
                // in the structure span, which tag-aware readers such as poppler truncate.
                let mut chars = t.chars();
                let single = chars.next().filter(|_| chars.next().is_none());
                match single {
                    Some(c) => {
                        // Compose draws the first uppercase char (`ß` -> `S`), so use the same one.
                        let upper = c.to_uppercase().next().unwrap_or(c);
                        if all_caps && upper != c {
                            text.push(upper);
                        } else {
                            text.push_str(t);
                        }
                    }
                    None => text.push_str(t),
                }
                a..text.len()
            } else if g.len == 0 && prev_src == Some(g.byte) && !ranges.is_empty() {
                // Second glyph of a multi-glyph cluster: share the cluster's text.
                ranges[ranges.len() - 1].clone()
            } else if let Some(t) = g.generated_text.as_deref().filter(|t| !t.is_empty() && !t.chars().any(is_marker)) {
                // Generated text (page numbers, list labels): its own characters, which a glyph
                // the font substituted (small-cap or old-style figures) can't be mapped back to.
                prev_src = None;
                let a = text.len();
                text.push_str(t);
                a..text.len()
            } else if g.generated_text.as_deref() == Some("") && !ranges.is_empty() {
                // Later glyph of a generated cluster.
                prev_src = None;
                ranges[ranges.len() - 1].clone()
            } else if g.len == 0 && cmap.get(&g.gid) == Some(&'\u{0640}') {
                // A kashida that justification inserted: drawn, but no text of its own.
                prev_src = None;
                text.len()..text.len()
            } else {
                // Other inserted glyphs (hyphens, tab leaders, ruby): map back through the font.
                prev_src = None;
                match cmap.get(&g.gid) {
                    Some(c) => {
                        let a = text.len();
                        text.push(*c);
                        a..text.len()
                    }
                    None => match ranges.last() {
                        Some(r) => r.clone(),
                        None => {
                            text.push('\u{FFFD}');
                            0..text.len()
                        }
                    },
                }
            };
            ranges.push(range);
        }
        (text, ranges)
    }

    fn run(&mut self, s: &mut Surface, cs: &ComposedStory, glyphs: &[PlacedGlyph], baseline: f64, story: &str) {
        let g0 = &glyphs[0];
        let st = &cs.styles[g0.style as usize];
        let face = g0.face;
        let (origin, size, hs, tan) = run_placement(g0, baseline, st.skew);
        // Outside a frame (no text area), a gradient spans the run.
        let end = glyphs.last().map_or(g0.x, |g| g.x + g.adv);
        let run_area = Rect::new(g0.x, baseline - size, end.max(g0.x + 1.0), baseline + size * 0.25);
        let fill = self.text_paint(&st.fill, st.fill_tint, st.overprint_fill, origin, run_area);
        let stroke = if st.stroke != designcraft_color::swatch::NONE && st.stroke_weight > 0.0 {
            self.text_paint(&st.stroke, st.stroke_tint, st.overprint_stroke, origin, run_area)
        } else {
            None
        };
        if fill.is_none() && stroke.is_none() {
            return;
        }
        let fill_op = fill.is_some() && self.overprints(&st.fill, st.fill_tint, st.overprint_fill);
        let stroke_op = stroke.is_some() && self.overprints(&st.stroke, st.stroke_tint, st.overprint_stroke);
        let overprint = self.push_overprint(s, fill_op, stroke_op);
        // Stroke behind fill: a double-width stroke first, as outlines so the text is not
        // duplicated, then the fill over its inner half. With no fill, the stroke is clipped
        // to the outside of the glyphs instead.
        let behind = st.stroke_behind_fill && stroke.is_some();
        let weight = if behind { st.stroke_weight * 2.0 } else { st.stroke_weight };
        let mut clipped = false;
        let stroke = if behind {
            let outlines = glyph_outlines(glyphs, size, tan);
            if fill.is_some() {
                self.paint_outlines(s, &outlines, origin, None, stroke, weight);
                None
            } else {
                clipped = self.push_outside_clip(s, &outlines, origin, weight);
                stroke
            }
        } else {
            stroke
        };
        // A missing glyph is drawn as the font's .notdef outline: PDF/A and PDF/UA forbid showing
        // .notdef as text.
        if g0.gid == 0 {
            self.paint_outlines(s, &glyph_outlines(glyphs, size, tan), origin, fill, stroke, weight);
        } else if let Some(font) = self.font(&face, st.all_caps) {
            self.use_glyphs(&face, st.all_caps, glyphs.iter().map(|g| g.gid));
            self.text_run(s, glyphs, story, st.all_caps, font, origin, size, hs, tan, fill, stroke, weight);
        } else {
            self.warn(format!("font `{} {}` could not be embedded; its text was drawn as outlines", face.family, face.style));
            self.paint_outlines(s, &glyph_outlines(glyphs, size, tan), origin, fill, stroke, weight);
        }
        if clipped {
            s.pop();
        }
        if overprint {
            s.pop();
        }
    }

    /// A run as real text.
    #[allow(clippy::too_many_arguments)]
    fn text_run(
        &mut self,
        s: &mut Surface,
        glyphs: &[PlacedGlyph],
        story: &str,
        all_caps: bool,
        font: Font,
        origin: Affine,
        size: f64,
        hs: f64,
        tan: f64,
        fill: Option<Paint>,
        stroke: Option<Paint>,
        stroke_weight: f64,
    ) {
        let Some(g0) = glyphs.first() else { return };
        let (text, mut ranges) = self.run_text(glyphs, story, all_caps);
        let order = split_clusters(glyphs, &text, &mut ranges);
        let k = 1.0 / (hs * size);
        // Glyphs are placed absolutely: each advance reaches the next glyph drawn, a vertical offset
        // (a mark above or below its base) is undone by the skew so it lands where it was composed.
        let kg: Vec<KrillaGlyph> = order
            .iter()
            .enumerate()
            .filter_map(|(n, &i)| {
                let g = glyphs.get(i)?;
                let next = order.get(n + 1).and_then(|&m| glyphs.get(m)).map_or(g.x + g.adv, |m| m.x);
                let dy = g.y - g0.y;
                let r = ranges.get(i)?.clone();
                Some(KrillaGlyph::new(GlyphId::new(g.gid), ((next - g.x) * k) as f32, (tan * dy * k) as f32, (-dy / size) as f32, 0.0, r, None))
            })
            .collect();
        let start = order.first().and_then(|&i| glyphs.get(i)).map_or(0.0, |g| (g.x - g0.x) / hs);
        s.push_transform(&tf(origin));
        s.set_fill(fill.map(paint_fill));
        s.set_stroke(stroke.map(|paint| Stroke {
            paint,
            width: stroke_weight as f32,
            line_join: krilla::paint::LineJoin::Round,
            ..Default::default()
        }));
        s.draw_glyphs(Point::from_xy(start as f32, 0.0), &kg, font, &text, size as f32, false);
        s.set_fill(None);
        s.set_stroke(None);
        s.pop();
    }

    /// Glyph outlines as paths (faces krilla can't embed, missing glyphs, strokes behind fill).
    fn paint_outlines(
        &mut self,
        s: &mut Surface,
        outlines: &BezPath,
        origin: Affine,
        fill: Option<Paint>,
        stroke: Option<Paint>,
        stroke_weight: f64,
    ) {
        let Some(p) = to_path(outlines) else { return };
        s.push_transform(&tf(origin));
        s.set_fill(fill.map(paint_fill));
        s.set_stroke(stroke.map(|paint| Stroke {
            paint,
            width: stroke_weight as f32,
            line_join: krilla::paint::LineJoin::Round,
            ..Default::default()
        }));
        s.draw_path(&p);
        s.set_fill(None);
        s.set_stroke(None);
        s.pop();
    }

    /// Clip to everything outside the glyphs (a frame around them plus their outlines,
    /// even-odd). False when there was nothing to clip with.
    fn push_outside_clip(&mut self, s: &mut Surface, outlines: &BezPath, origin: Affine, weight: f64) -> bool {
        let m = weight * 2.0 + 10.0;
        let mut outside = outlines.bounding_box().inflate(m, m).to_path(0.1);
        outside.extend(outlines.iter());
        let Some(p) = to_path(&(origin * outside)) else { return false };
        s.push_clip_path(&p, &krilla::paint::FillRule::EvenOdd);
        true
    }

    /// One line of plain text in the bundled UI face (page information mark).
    pub(crate) fn plain_text(&mut self, s: &mut Surface, text: &str, at: (f64, f64), size: f64, color: krilla::color::Color) {
        let face = FontDb::global().face(designcraft_fonts::FALLBACK_FAMILY, "Regular");
        let Some(font) = self.font(&face, false) else { return };
        let shaped = designcraft_fonts::shape(&face, text, &[], |c| c);
        self.use_glyphs(&face, false, shaped.iter().map(|g| g.gid));
        let upem = face.upem as f32;
        let glyphs: Vec<KrillaGlyph> = shaped
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let end = shaped.iter().skip(i + 1).map(|n| n.cluster).find(|c| *c != g.cluster).unwrap_or(text.len());
                let end = if end > g.cluster { end } else { text.len() };
                KrillaGlyph::new(
                    GlyphId::new(g.gid),
                    g.x_advance as f32 / upem,
                    g.x_offset as f32 / upem,
                    g.y_offset as f32 / upem,
                    0.0,
                    g.cluster..end,
                    None,
                )
            })
            .collect();
        s.set_stroke(None);
        s.set_fill(Some(solid_fill(color, 1.0)));
        s.draw_glyphs(Point::from_xy(at.0 as f32, at.1 as f32), &glyphs, font, text, size as f32, false);
        s.set_fill(None);
    }
}

/// A run's glyph outlines at `size`, relative to its first glyph's origin. A vertical offset (a
/// mark above or below its base) is undone by the skew `tan` so it lands where it was composed.
fn glyph_outlines(glyphs: &[PlacedGlyph], size: f64, tan: f64) -> BezPath {
    let db = FontDb::global();
    let mut bp = BezPath::new();
    let Some(g0) = glyphs.first() else { return bp };
    let k = size / g0.face.upem;
    for g in glyphs {
        // A .notdef the font leaves empty prints as nothing, as InDesign exports it (the screen
        // shows a box, and Preflight lists the character). `missing_box` is `Some` exactly when
        // the font's .notdef is empty. Only PDF text painting calls this function: outline
        // conversion and the screen still get the box from `FontDb::outline`. The glyphs after it
        // keep their places: each is placed from its own position.
        if g.gid == 0 && db.missing_box(&g.face).is_some() {
            continue;
        }
        let dy = g.y - g0.y;
        let a = Affine::translate(((g.x - g0.x + tan * dy) / (g0.sx / g0.sy), dy)) * Affine::scale(k);
        let mut o = (*db.outline(&g.face, g.gid)).clone();
        o.apply_affine(a);
        bp.extend(o.iter());
    }
    bp
}

#[cfg(test)]
mod rule_tests {
    use super::*;
    use designcraft_compose::Cache;
    use designcraft_doc::{Document, ParaFormat, SpreadRef};
    use designcraft_geom::Rect;

    /// A tab draws nothing but advances to its stop, and the underline runs across it, as it does
    /// on screen: a form's fill-in lines are underlined tabs (#1466).
    #[test]
    fn an_underline_runs_across_a_tab() {
        let mut doc = Document::new(&Default::default());
        for style in &mut doc.styles_mut().paragraph {
            style.chars.underline = Some(true);
        }
        let layer = doc.default_layer();
        let (_, sid) =
            doc.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 400.0, 300.0), layer, "Name\tCity", ParaFormat::default()).unwrap();
        let cs = Cache::new().get(&doc, sid, None);
        let line = &cs.frames[0].lines[0];
        let tab = line.glyphs.iter().find(|g| g.rendered_char == '\t').expect("the tab is placed on the line");
        let bars = text_rules(&cs, &cs.frames[0], true);
        assert_eq!(bars.len(), 1, "one bar across the line, not one before the tab and one after: {bars:?}");
        let bar = bars[0].1;
        assert!(bar.x0 <= tab.x + 0.5 && bar.x1 >= tab.x + tab.adv - 0.5, "the bar covers the tab: {bar:?}, tab {} + {}", tab.x, tab.adv);
        // The strikethrough of the same text behaves the same way.
        for style in &mut doc.styles_mut().paragraph {
            style.chars.underline = None;
            style.chars.strikethrough = Some(true);
        }
        let cs = Cache::new().get(&doc, sid, None);
        assert!(text_rules(&cs, &cs.frames[0], true).is_empty(), "no underline now");
        assert_eq!(text_rules(&cs, &cs.frames[0], false).len(), 1, "one strike across the line");
    }
}
