//! Text frames and their stories to and from craft-objects.
//!
//! Writing: each story with copied frames becomes one craft-objects story holding its whole text,
//! shown by the copied frames in thread order (a frame of the middle of a thread pastes with the
//! story's text from its start). Every run and paragraph carries its attributes resolved through
//! DesignCraft's style chain, with its style's name as the hint; the style tables give each named
//! style's attributes resolved (a character style over the defaults, as craft-objects' styles are
//! complete). Markers are written by their plain meaning: tabs to the right indent become tabs,
//! and page numbers, section markers, break characters (a paragraph separator follows each), and
//! the anchors of notes, anchored objects, cross-references and index entries are left out. A
//! table goes in the text flow as an inline table ([`story_out`]). DesignCraft frames are always
//! area or on-path frames; there is no point text.
//!
//! Only DesignCraft draws, and only its private flavour keeps: CJK and Arabic settings, the
//! composer, nested, line and GREP styles, lists, tables in table cells, footnotes, anchored
//! objects, drop caps, paragraph rules, shading and borders, skew, underline and strikethrough
//! looks, manual kerning, last-line indents, vertical stories, fixed-width columns, column rules
//! and the first baseline's minimum. Each frame carries its glyph outlines and tables as a
//! `{nodes}` fallback.
//!
//! Reading: named styles go into the clipping's styles with their attributes as their own (no
//! Based On), so a paste uses the destination's style of the same name and adopts the rest. A run
//! or paragraph with a style keeps, as local formatting, the attributes where it differs from that
//! style. One without a style links to none (DesignCraft's default paragraph style, no character
//! style) and keeps every attribute as local formatting: matching DesignCraft's own defaults is no
//! reason to take on the destination's default style. A paragraph style carries no character
//! attributes in craft-objects, so runs without a character style keep their character attributes
//! locally. Point text becomes an auto-sized frame without line breaks whose first baseline starts
//! at the origin.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::sync::Arc;

use craft_objects::model::{self as co, Feature};
use designcraft_compose::{ComposedStory, FrameText};
use designcraft_doc::{
    Align, AutoSize, Capitalization, CharAttrs, CharFormat, CharProps, CharRun, CharacterStyle, Content, FirstBaseline, Item, ItemId, Kerning,
    Leading, ParaAttrs, ParaFormat, ParaProps, ParagraphStyle, PathAlign, PathType, Position, Shape, Story, StoryId, TabAlign, TabStop, Table,
    TextDirection, TextFrame, TextFrameOptions, VerticalJustification,
};
use designcraft_geom::{Affine, BezPath, PathData, Rect, Shape as _};

use super::read::Reader;
use super::table::table_out;
use super::write::{Writer, outline, subpaths};

/// The stories, fonts and styles a payload has so far.
#[derive(Default)]
pub(super) struct Tables {
    stories: HashMap<StoryId, co::StoryId>,
    /// Each copied text frame's text node.
    frames: HashMap<ItemId, co::NodeId>,
    fonts: HashMap<(String, String), co::FontId>,
    char_styles: HashMap<String, co::CharStyleId>,
    para_styles: HashMap<String, co::ParaStyleId>,
}

/// The stories and frames a clipping has so far.
#[derive(Default)]
pub(super) struct ReadState {
    styles_read: bool,
    stories: HashMap<u32, StoryId>,
    /// Each text node's frame.
    frames: HashMap<co::NodeId, ItemId>,
    /// The inline tables a story's paragraph has taken.
    inline_tables: HashSet<co::NodeId>,
}

/// The node for text frame `it`: a text node of its story, with its outlines as a `{nodes}`
/// fallback, in the frame's inner space ([`Writer::framed`] adds the frame's own fill and
/// stroke). The writer sets the common fields (name, visibility, opacity, transform...). `None`
/// writes the frame as a plain path with its fill and stroke.
pub(super) fn write_text(w: &mut Writer, it: &Item, frame: &TextFrame) -> Option<co::Node> {
    let doc = w.doc;
    let story = doc.story(frame.story)?;
    let opts = &frame.options;
    let (path, bp) = outline(it);
    let shape = match &opts.path {
        Some(pt) => {
            // One subpath: the payload's clipping cut compound on-path frames to their first.
            let sp = it.path.subpaths.first()?;
            let length = designcraft_geom::warp::PathWarp::new(&it.path.to_bezpath(), pt.flip).length();
            let fraction = |d: f64| if length > 0.0 { (d / length).clamp(0.0, 1.0) } else { 0.0 };
            co::Frame::OnPath {
                path: subpaths(&PathData::single(sp.clone())).pop()?,
                start: fraction(pt.start),
                end: pt.end.map_or(1.0, fraction),
                flip: pt.flip,
            }
        }
        None if path.is_empty() => return None,
        None => co::Frame::Area { path: subpaths(&path) },
    };
    let sid = match w.text.stories.get(&frame.story) {
        Some(id) => *id,
        None => {
            let out = story_out(w, story, Some(frame.story), bp.bounding_box());
            let id = co::StoryId(w.payload.stories.len() as u32);
            w.payload.stories.push(out);
            w.text.stories.insert(frame.story, id);
            id
        }
    };
    let mut text = co::Text::new(sid, shape);
    text.columns = NonZeroU32::new(opts.columns).unwrap_or(NonZeroU32::MIN);
    text.gutter = opts.gutter;
    let [top, left, bottom, right] = opts.inset;
    text.insets = co::Insets { top, right, bottom, left };
    text.vertical_align = match opts.vertical_justification {
        VerticalJustification::Top => co::VerticalAlign::Top,
        VerticalJustification::Center => co::VerticalAlign::Centre,
        VerticalJustification::Bottom => co::VerticalAlign::Bottom,
        VerticalJustification::Justify => co::VerticalAlign::Justify,
    };
    text.first_baseline = match opts.first_baseline {
        FirstBaseline::CapHeight => co::FirstBaseline::CapHeight,
        FirstBaseline::Leading => co::FirstBaseline::Leading,
        FirstBaseline::XHeight => co::FirstBaseline::XHeight,
        FirstBaseline::Fixed => co::FirstBaseline::Fixed { offset: opts.first_baseline_min },
        // The em box's top is about the ascent.
        FirstBaseline::Ascent | FirstBaseline::EmboxHeight => co::FirstBaseline::Ascent,
    };
    let mut node = w.node(co::NodeKind::Text(text));
    w.text.frames.insert(it.id, node.id);
    let fallback = outlines(w, it);
    if !fallback.is_empty() {
        node.fallback = Some(co::Fallback::Nodes(fallback));
    }
    Some(w.framed(it, node))
}

/// Each story's frames in thread order, once every node is written.
pub(super) fn thread_written(w: &mut Writer) {
    for (sid, id) in &w.text.stories {
        let Some(story) = w.doc.story(*sid) else { continue };
        w.payload.stories[id.0 as usize].frames = story.frames.iter().filter_map(|f| w.text.frames.get(f).copied()).collect();
    }
}

/// Frame `it`'s tables and glyph outlines as filled (and stroked) paths in its inner space, as
/// Create Outlines makes the glyphs.
fn outlines(w: &mut Writer, it: &Item) -> Vec<co::Node> {
    let Some(tf) = it.text_frame() else { return Vec::new() };
    let cs = w.cache.get(w.doc, tf.story, None);
    let local = w.doc.text_local(it);
    match cs.frame(it.id) {
        Some(ft) if tf.options.path.is_none() => text_nodes(w, &cs, ft, local),
        _ => glyph_nodes(w, crate::cmd::paths::frame_outlines(&cs, it), local),
    }
}

/// Frame `ft` of `cs` as nodes of the format's 1.0 kinds: its tables, then its glyph outlines.
/// `xf` maps the frame's text space into the nodes' space.
pub(super) fn text_nodes(w: &mut Writer, cs: &ComposedStory, ft: &FrameText, xf: Affine) -> Vec<co::Node> {
    let mut nodes = Vec::new();
    for t in &ft.tables {
        nodes.extend(super::table::drawn(w, t, xf));
    }
    nodes.extend(glyph_nodes(w, crate::cmd::paths::line_outlines(cs, ft), xf));
    nodes
}

/// Glyph outlines in text space as filled (and stroked) paths, mapped by `xf`.
fn glyph_nodes(w: &mut Writer, runs: Vec<(crate::cmd::paths::OutlineLook, BezPath)>, xf: Affine) -> Vec<co::Node> {
    let mut nodes = Vec::new();
    for (look, bp) in runs {
        let bp = xf * bp;
        let bounds = bp.bounding_box();
        let fill = designcraft_doc::Fill { swatch: look.fill, tint: look.fill_tint, ..designcraft_doc::Fill::none() };
        let fills: Vec<co::Paint> = w.fill_paint(&fill, bounds).into_iter().collect();
        let mut strokes = Vec::new();
        if look.stroke != designcraft_color::swatch::NONE {
            let paint = designcraft_doc::Fill { swatch: look.stroke, tint: look.stroke_tint, ..designcraft_doc::Fill::none() };
            if let Some(p) = w.fill_paint(&paint, bounds) {
                let mut s = co::Stroke::new(p, look.stroke_weight);
                // A stroke behind the fill shows only outside the letters.
                if look.behind {
                    s.align = co::Align::Outside;
                }
                strokes.push(s);
            }
        }
        let path = co::Path { subpaths: subpaths(&PathData::from_bezpath(&bp)), fill_rule: co::FillRule::NonZero, fills, strokes };
        nodes.push(w.node(co::NodeKind::Path(path)));
    }
    nodes
}

/// `text` with each character `f` maps replaced, and where each byte offset of `text` (and its
/// end) lands in the result.
fn map_text(text: &str, f: impl Fn(char) -> Option<&'static str>) -> (String, Vec<usize>) {
    map_text_at(text, |_, c| f(c))
}

/// [`map_text`] with `f` also given each character's byte offset.
fn map_text_at(text: &str, f: impl Fn(usize, char) -> Option<&'static str>) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(text.len());
    let mut at = vec![0; text.len() + 1];
    for (i, c) in text.char_indices() {
        at[i..i + c.len_utf8()].fill(out.len());
        match f(i, c) {
            Some(s) => out.push_str(s),
            None => out.push(c),
        }
    }
    at[text.len()] = out.len();
    (out, at)
}

/// A DesignCraft marker character's plain meaning (`None` keeps other characters).
fn plain_marker(c: char) -> Option<&'static str> {
    match c {
        designcraft_doc::RIGHT_INDENT_TAB => Some("\t"),
        // The rest of DesignCraft's private-use characters: markers of page numbers and sections,
        // breaks (each followed by a paragraph separator), and anchors of what the side lists hold.
        '\u{E000}'..='\u{E1FF}' => Some(""),
        _ => None,
    }
}

/// The byte range of each paragraph of `text`, its separator included.
fn paragraphs(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, _) in text.match_indices('\n') {
        out.push(start..i + 1);
        start = i + 1;
    }
    out.push(start..text.len());
    out
}

/// `story` as a craft-objects story without its frames. `bounds` (the first copied frame's, in its
/// inner space) places gradient fills of the text.
///
/// `host` is the story's id when it is a document story shown by frames: each of its tables,
/// alone in its paragraph, goes in the text flow, as a `U+FFFC` paragraph naming a node of
/// [`co::Payload::inline_tables`]. A table cell's story (`host` `None`) leaves its tables' anchors
/// out, since the format holds no table in a cell. What a table loses ([`table_out`]'s flag) is
/// drawn by the frames' outline fallbacks only: readers with tables draw the table without it.
pub(super) fn story_out(w: &mut Writer, story: &Story, host: Option<StoryId>, bounds: Rect) -> co::Story {
    let styles = w.doc.styles.clone();
    let ranges = paragraphs(&story.text);
    let tables: Vec<Option<Arc<Table>>> = ranges
        .iter()
        .enumerate()
        .map(|(pi, r)| {
            host?;
            let id = story.paras.get(pi)?.table?;
            let text = &story.text[r.clone()];
            let alone = text.strip_suffix('\n').unwrap_or(text).chars().eq([designcraft_doc::TABLE_ANCHOR]);
            story.tables.get(&id).filter(|_| alone).cloned()
        })
        .collect();
    let anchors: HashSet<usize> = ranges.iter().zip(&tables).filter(|(_, t)| t.is_some()).map(|(r, _)| r.start).collect();
    let (text, at) = map_text_at(&story.text, |i, c| if anchors.contains(&i) { Some(co::Paragraph::TABLE_TEXT) } else { plain_marker(c) });
    let mut out = co::Story { text, ..Default::default() };
    let runs: Vec<_> = story.runs().collect();
    for (pi, range) in ranges.into_iter().enumerate() {
        let pf = story.paras.get(pi).cloned().unwrap_or_default();
        let (pp, pc) = styles.resolve_para(&pf);
        let style = Some(w.para_style(&pf.style));
        let mut para = co::Paragraph { style, attrs: para_attrs_out(&pp), ..Default::default() };
        if let (Some(host), Some(table)) = (host, &tables[pi]) {
            let (written, _) = table_out(w, host, table);
            table_para_attrs(&mut para.attrs, &pp, table);
            let node = w.node(co::NodeKind::Table(written));
            para.table = Some(node.id);
            w.payload.inline_tables.push(node);
        }
        out.paragraphs.push(para);
        for (r, f) in &runs {
            let (s, e) = (r.start.max(range.start), r.end.min(range.end));
            let len = at[e.max(s)] - at[s];
            if s >= e || len == 0 {
                continue;
            }
            let attrs = char_attrs_out(w, &styles.resolve_char(&pc, f), bounds);
            let style = (f.style != designcraft_doc::NO_CHAR_STYLE && styles.char_style(&f.style).is_some()).then(|| w.char_style(&f.style));
            match out.runs.last_mut() {
                Some(last) if last.style == style && last.attrs == attrs => last.len += len,
                _ => out.runs.push(co::Run { len, style, attrs }),
            }
        }
    }
    if out.runs.is_empty() {
        // Empty text keeps the format it would be typed in.
        let (_, pc) = styles.resolve_para(story.paras.first().unwrap_or(&ParaFormat::default()));
        let attrs = char_attrs_out(w, &styles.resolve_char(&pc, story.char_format_at(0)), bounds);
        out.runs.push(co::Run::new(out.text.len(), attrs));
    }
    out
}

impl Writer<'_> {
    /// The font table entry for `family` and `style`, resolved through the document's fonts when
    /// the face is there.
    fn font(&mut self, family: &str, style: &str) -> co::FontId {
        let key = (family.to_string(), style.to_string());
        if let Some(id) = self.text.fonts.get(&key) {
            return *id;
        }
        let mut font = co::Font::new(family, style);
        if let Some(face) = designcraft_fonts::FontDb::global().scoped(self.doc.font_scope).exact_face(family, style) {
            font.postscript_name = face.instance_postscript_name().or_else(|| face.postscript_name().map(str::to_string));
            font.weight = f64::from(face.weight);
            if let Some((_, wdth)) = face.coords.iter().find(|(tag, _)| tag == b"wdth") {
                font.width = f64::from(*wdth);
            }
            font.slope = match face.italic {
                false => co::Slope::Upright,
                true if face.style.to_lowercase().contains("oblique") => co::Slope::Oblique,
                true => co::Slope::Italic,
            };
        }
        let id = co::FontId(self.payload.fonts.len() as u32);
        self.payload.fonts.push(font);
        self.text.fonts.insert(key, id);
        id
    }

    /// The paragraph style table entry for `name`, resolved.
    fn para_style(&mut self, name: &str) -> co::ParaStyleId {
        if let Some(id) = self.text.para_styles.get(name) {
            return *id;
        }
        let (pp, cp) = self.doc.styles.resolve_para_style(name);
        let gives_chars = self.doc.styles.para_chain(name).iter().any(|s| !s.chars.is_empty());
        let chars = gives_chars.then(|| char_attrs_out(self, &cp, Rect::ZERO));
        let id = co::ParaStyleId(self.payload.para_styles.len() as u32);
        let mut style = co::ParaStyle::new(name, para_attrs_out(&pp));
        style.char = chars;
        self.payload.para_styles.push(style);
        self.text.para_styles.insert(name.to_string(), id);
        id
    }

    /// The character style table entry for `name`: its attributes over DesignCraft's defaults.
    fn char_style(&mut self, name: &str) -> co::CharStyleId {
        if let Some(id) = self.text.char_styles.get(name) {
            return *id;
        }
        let mut cp = CharProps::default();
        cp.apply(&self.doc.styles.char_style_attrs(name));
        let attrs = char_attrs_out(self, &cp, Rect::ZERO);
        let id = co::CharStyleId(self.payload.char_styles.len() as u32);
        self.payload.char_styles.push(co::CharStyle::new(name, attrs));
        self.text.char_styles.insert(name.to_string(), id);
        id
    }
}

/// Swatch `name` at `tint` as a text paint; `bounds` places a gradient.
fn text_paint(w: &mut Writer, name: &str, tint: f32, bounds: Rect) -> co::Paint {
    let fill = designcraft_doc::Fill { swatch: name.to_string(), tint, ..designcraft_doc::Fill::none() };
    w.fill_paint(&fill, bounds).unwrap_or(co::Paint::None)
}

fn char_attrs_out(w: &mut Writer, cp: &CharProps, bounds: Rect) -> co::CharAttrs {
    let mut a = co::CharAttrs::new(w.font(&cp.font_family, &cp.font_style), cp.size);
    a.leading = match cp.leading {
        Leading::Auto => co::Leading::Auto,
        Leading::Points(pt) => co::Leading::Points(pt),
    };
    a.tracking = cp.tracking;
    a.kerning = match cp.kerning {
        Kerning::Optical => co::Kerning::Optical,
        Kerning::None => co::Kerning::None,
        // A manual pair kern adjusts one pair; the font's pairs are the nearest.
        Kerning::Metrics | Kerning::Manual(_) => co::Kerning::Metrics,
    };
    a.baseline_shift = cp.baseline_shift;
    a.horizontal_scale = cp.h_scale;
    a.vertical_scale = cp.v_scale;
    a.fill = text_paint(w, &cp.fill, cp.fill_tint, bounds);
    a.stroke = text_paint(w, &cp.stroke, cp.stroke_tint, bounds);
    a.stroke_width = cp.stroke_weight;
    a.underline = cp.underline;
    a.strikethrough = cp.strikethrough;
    a.caps = match cp.capitalization {
        Capitalization::Normal => co::Caps::Normal,
        Capitalization::AllCaps => co::Caps::All,
        Capitalization::SmallCaps | Capitalization::OpenTypeAllSmallCaps => co::Caps::Small,
    };
    let mut features = cp.otf_features.clone();
    a.position = match cp.position {
        Position::Superscript | Position::OtSuperscript => co::Position::Superscript,
        Position::Subscript | Position::OtSubscript => co::Position::Subscript,
        Position::OtNumerator => {
            features.push("numr".into());
            co::Position::Normal
        }
        Position::OtDenominator => {
            features.push("dnom".into());
            co::Position::Normal
        }
        Position::Normal => co::Position::Normal,
    };
    if !cp.ligatures {
        features.push("-liga".into());
    }
    // DesignCraft's list: `tag` on, `-tag` off, `tag=n` an alternate.
    for f in &features {
        let (tag, value) = match (f.strip_prefix('-'), f.split_once('=')) {
            (Some(tag), _) => (tag, Some(0)),
            (None, Some((tag, n))) => (tag, n.trim().parse().ok()),
            (None, None) => (f.as_str(), Some(1)),
        };
        if let (Some(tag), Some(value)) = (co::Tag::new(tag.trim()), value) {
            a.features.insert(tag, value);
        }
    }
    a.language = designcraft_doc::language_tag(&cp.language).unwrap_or_default().to_string();
    a
}

/// The attributes of a paragraph holding `table` as DesignCraft places the table: centred or
/// right-aligned paragraphs centre it or put it at the right, any other alignment at the left,
/// between the paragraph's indents; the table's own space before and after apply.
fn table_para_attrs(attrs: &mut co::ParaAttrs, pp: &ParaProps, table: &Table) {
    let rtl = pp.direction == TextDirection::RightToLeft;
    let (left, right) = if rtl { (co::TextAlign::End, co::TextAlign::Start) } else { (co::TextAlign::Start, co::TextAlign::End) };
    attrs.align = match pp.align {
        Align::Center | Align::CenterJustified => co::TextAlign::Centre,
        Align::Right | Align::RightJustified => right,
        _ => left,
    };
    attrs.space_before = table.options.space_before;
    attrs.space_after = table.options.space_after;
}

fn para_attrs_out(pp: &ParaProps) -> co::ParaAttrs {
    let rtl = pp.direction == TextDirection::RightToLeft;
    // DesignCraft's alignments and indents are left and right; the format's follow the direction.
    let (left, right) = if rtl { (co::TextAlign::End, co::TextAlign::Start) } else { (co::TextAlign::Start, co::TextAlign::End) };
    let (left_j, right_j) =
        if rtl { (co::TextAlign::JustifyEnd, co::TextAlign::JustifyStart) } else { (co::TextAlign::JustifyStart, co::TextAlign::JustifyEnd) };
    let align = match pp.align {
        Align::Left => left,
        Align::Center => co::TextAlign::Centre,
        Align::Right => right,
        Align::LeftJustified => left_j,
        Align::CenterJustified => co::TextAlign::JustifyCentre,
        Align::RightJustified => right_j,
        Align::FullyJustified => co::TextAlign::JustifyAll,
        // The spine's side depends on the page the text lands on.
        Align::TowardsSpine | Align::AwayFromSpine => co::TextAlign::Start,
    };
    let (start_indent, end_indent) = if rtl { (pp.right_indent, pp.left_indent) } else { (pp.left_indent, pp.right_indent) };
    let tabs = pp
        .tabs
        .iter()
        .map(|t| co::TabStop {
            position: t.position,
            align: match t.align {
                TabAlign::Left => co::TabAlign::Start,
                TabAlign::Center => co::TabAlign::Centre,
                TabAlign::Right => co::TabAlign::End,
                TabAlign::Char => co::TabAlign::Decimal,
            },
            leader: Some(t.leader.clone()).filter(|l| !l.is_empty()),
            decimal: (t.align == TabAlign::Char).then(|| t.align_on.chars().next()).flatten().filter(|c| *c != '.'),
        })
        .collect();
    co::ParaAttrs {
        align,
        first_indent: pp.first_line_indent,
        start_indent,
        end_indent,
        space_before: pp.space_before,
        space_after: pp.space_after,
        tabs,
        direction: if rtl { co::Direction::Rtl } else { co::Direction::Ltr },
        hyphenation: pp.hyphenate,
    }
}

/// The text frame for text node `n`, `xf` being the node's transform into its parent's space;
/// the reader sets the common fields. `None` pastes the node's fallback, and the reader reports
/// the text as dropped.
pub(super) fn read_text(r: &mut Reader, n: &co::Node, text: &co::Text, xf: Affine) -> Option<Item> {
    let payload = r.payload;
    let story = payload.stories.get(text.story.0 as usize)?;
    read_styles(r);
    let columns = text.columns.get().min(range::MAX_FRAME_COLUMNS as u32);
    let mut options = TextFrameOptions { columns, gutter: within(text.gutter, 0.0, range::MAX_GUTTER), ..Default::default() };
    let co::Insets { top, right, bottom, left } = text.insets;
    options.inset = [top, left, bottom, right].map(|v| within(v, 0.0, range::MAX_INSET));
    options.vertical_justification = match text.vertical_align {
        co::VerticalAlign::Centre => VerticalJustification::Center,
        co::VerticalAlign::Bottom => VerticalJustification::Bottom,
        co::VerticalAlign::Justify => VerticalJustification::Justify,
        _ => VerticalJustification::Top,
    };
    options.first_baseline = match text.first_baseline {
        co::FirstBaseline::CapHeight => FirstBaseline::CapHeight,
        co::FirstBaseline::XHeight => FirstBaseline::XHeight,
        co::FirstBaseline::Leading => FirstBaseline::Leading,
        co::FirstBaseline::Fixed { offset } => {
            options.first_baseline_min = offset;
            FirstBaseline::Fixed
        }
        _ => FirstBaseline::Ascent,
    };
    let mut it = match &text.frame {
        co::Frame::Area { path } => {
            let data = super::read::path_data(path);
            if data.subpaths.is_empty() {
                return None;
            }
            r.new_item(Shape::Path, data)
        }
        co::Frame::OnPath { path, start, end, flip } => {
            let data = super::read::path_data(std::slice::from_ref(path));
            if data.subpaths.is_empty() {
                return None;
            }
            let length = designcraft_geom::warp::PathWarp::new(&data.to_bezpath(), *flip).length();
            options.path = Some(PathType {
                start: start.clamp(0.0, 1.0) * length,
                end: (*end < 1.0).then(|| end.clamp(0.0, 1.0) * length),
                flip: *flip,
                align: PathAlign::Baseline,
            });
            r.new_item(Shape::Path, data)
        }
        co::Frame::Point { origin } => {
            // An auto-sized frame that grows from the origin's side of its first line.
            let first = story.runs.first().map(|run| &run.attrs);
            let size = first.map_or(CharProps::default().size, |a| a.size);
            let (family, style) = first.map(|a| font_in(payload, a.font)).unwrap_or_default();
            let face = designcraft_fonts::FontDb::global().face(&family, &style);
            let ascent = if face.upem > 0.0 { face.typo_ascent / face.upem * size } else { size * 0.8 };
            let align = story.paragraphs.first().map_or(co::TextAlign::Start, |p| p.attrs.align);
            let rtl = story.paragraphs.first().is_some_and(|p| p.attrs.direction == co::Direction::Rtl);
            let (column, x) = match (align, rtl) {
                (co::TextAlign::Centre | co::TextAlign::JustifyCentre, _) => (1, origin.x - 0.5),
                (co::TextAlign::End | co::TextAlign::JustifyEnd, false) | (co::TextAlign::Start | co::TextAlign::JustifyStart, true) => {
                    (2, origin.x - 1.0)
                }
                _ => (0, origin.x),
            };
            options.columns = 1;
            options.inset = [0.0; 4];
            options.auto_size = AutoSize::HeightAndWidth;
            options.auto_size_ref = column;
            options.auto_size_no_line_breaks = true;
            options.first_baseline = FirstBaseline::Ascent;
            let rect = Rect::new(x, origin.y - ascent, x + 1.0, origin.y - ascent + size * 1.2);
            r.new_item(Shape::Rectangle, designcraft_geom::shapes::rectangle(rect))
        }
        _ => return None,
    };
    let sid = match r.text.stories.get(&text.story.0) {
        Some(sid) => *sid,
        None => {
            let bounds = it.path.bounds().unwrap_or(Rect::ZERO);
            let mut st = story_in(r, story, bounds);
            st.id = StoryId(r.doc.alloc());
            let sid = st.id;
            r.doc.stories.insert(sid, std::sync::Arc::new(st));
            r.text.stories.insert(text.story.0, sid);
            sid
        }
    };
    it.xf = xf;
    it.content = Content::Text(TextFrame { story: sid, options });
    r.text.frames.insert(n.id, it.id);
    Some(it)
}

/// Each story's frames in the payload's thread order, once every node is read.
pub(super) fn thread_read(r: &mut Reader) {
    let payload = r.payload;
    for (index, sid) in &r.text.stories {
        let Some(story) = payload.stories.get(*index as usize) else { continue };
        let frames = story.frames.iter().filter_map(|n| r.text.frames.get(n).copied()).collect();
        if let Some(st) = r.doc.story_mut(*sid) {
            st.frames = frames;
        }
    }
}

/// The payload's named styles in the clipping, once: each with its attributes as its own.
pub(super) fn read_styles(r: &mut Reader) {
    if std::mem::replace(&mut r.text.styles_read, true) {
        return;
    }
    let payload = r.payload;
    for s in &payload.para_styles {
        let para = para_attrs_in(&s.attrs);
        let chars = s.char.as_ref().map(|c| char_attrs_in(r, c, Rect::ZERO)).unwrap_or_default();
        let styles = r.doc.styles_mut();
        match styles.para_mut(&s.name) {
            Some(own) => {
                own.para = para;
                own.chars = chars;
                own.based_on = None;
            }
            None => {
                styles.paragraph.push(ParagraphStyle { name: s.name.clone(), based_on: None, next_style: None, para, chars, shortcut: String::new() })
            }
        }
    }
    for s in payload.char_styles.iter().filter(|s| s.name != designcraft_doc::NO_CHAR_STYLE) {
        let chars = char_attrs_in(r, &s.attrs, Rect::ZERO);
        let styles = r.doc.styles_mut();
        match styles.char_style_mut(&s.name) {
            Some(own) => {
                own.chars = chars;
                own.based_on = None;
            }
            None => styles.character.push(CharacterStyle { name: s.name.clone(), based_on: None, chars, shortcut: String::new() }),
        }
    }
}

/// `story` as a frameless DesignCraft story; `bounds` (of the first frame) is where gradient
/// fills of the text sit.
///
/// Each table in the text flow becomes a table anchor in its paragraph, which keeps the
/// paragraph's alignment, indents and spacing. A table DesignCraft can't hold leaves its paragraph
/// empty (and [`super::table::table_in`] reports it).
pub(super) fn story_in(r: &mut Reader, story: &co::Story, bounds: Rect) -> Story {
    // `designcraft_doc::TABLE_ANCHOR` as text.
    const ANCHOR: &str = "\u{E009}";
    let payload = r.payload;
    // The U+FFFC of each table paragraph, by byte offset: the paragraph and its table.
    let mut tables: HashMap<usize, (usize, Option<Table>)> = HashMap::new();
    for (pi, (p, range)) in story.paragraphs.iter().zip(paragraphs(&story.text)).enumerate() {
        let Some(id) = p.table else { continue };
        let own = &story.text[range.clone()];
        if own.strip_suffix('\n').unwrap_or(own) != co::Paragraph::TABLE_TEXT {
            continue;
        }
        let Some(co::NodeKind::Table(t)) = payload.inline_tables.iter().find(|n| n.id == id).map(|n| &n.kind) else { continue };
        // Each table once, as the format has it, so no story can take a table twice or hold itself.
        if !r.text.inline_tables.insert(id) {
            continue;
        }
        let tid = r.doc.alloc();
        tables.insert(range.start, (pi, super::table::table_in(r, t, tid)));
    }
    // DesignCraft reads its private-use characters as markers with side lists; text from
    // elsewhere has none of those.
    let (text, at) = map_text_at(&story.text, |i, c| match tables.get(&i) {
        Some((_, Some(_))) => Some(ANCHOR),
        Some((_, None)) => Some(""),
        None => ('\u{E000}'..='\u{E1FF}').contains(&c).then_some("\u{FFFD}"),
    });
    let mut st = Story::new(StoryId(0));
    st.paras = story.paragraphs.iter().map(|p| para_format_in(r, p)).collect();
    for (pi, table) in tables.into_values() {
        if let (Some(table), Some(p)) = (table, st.paras.get_mut(pi)) {
            p.table = Some(table.id);
            st.tables.insert(table.id, Arc::new(table));
        }
    }
    st.chars.clear();
    let mut offset = 0;
    // The paragraph each run starts in: the separators before it.
    let mut para = 0;
    for run in &story.runs {
        let (s, e) = (offset, (offset + run.len).min(story.text.len()));
        offset = e;
        let len = at[e] - at[s];
        let first = para;
        para += story.text.as_bytes()[s..e].iter().filter(|&&b| b == b'\n').count();
        if len == 0 {
            continue;
        }
        let format = char_format_in(r, run, story.paragraphs.get(first), bounds);
        match st.chars.last_mut() {
            Some(last) if last.format == format => last.len += len,
            _ => st.chars.push(CharRun { len, format }),
        }
    }
    if st.chars.is_empty() {
        let format = story.runs.first().map(|run| char_format_in(r, run, story.paragraphs.first(), bounds)).unwrap_or_default();
        st.chars.push(CharRun { len: 0, format });
    }
    st.text = text;
    st
}

fn para_format_in(r: &mut Reader, p: &co::Paragraph) -> ParaFormat {
    let attrs = para_attrs_in(&p.attrs);
    match p.style.and_then(|id| r.payload.para_styles.get(id.0 as usize)) {
        Some(style) => {
            let mut base = ParaProps::default();
            base.apply(&para_attrs_in(&style.attrs));
            ParaFormat { style: style.name.clone(), para: attrs.diff_from(&base), ..Default::default() }
        }
        None => ParaFormat { para: attrs, ..Default::default() },
    }
}

/// `run` as a format: its attributes that differ from its character style's, or, with none, from
/// its paragraph `para`'s style `char`, are the local overrides.
fn char_format_in(r: &mut Reader, run: &co::Run, para: Option<&co::Paragraph>, bounds: Rect) -> CharFormat {
    let attrs = char_attrs_in(r, &run.attrs, bounds);
    let payload = r.payload;
    match run.style.and_then(|id| payload.char_styles.get(id.0 as usize)).filter(|s| s.name != designcraft_doc::NO_CHAR_STYLE) {
        Some(style) => {
            let mut base = CharProps::default();
            let own = char_attrs_in(r, &style.attrs, bounds);
            base.apply(&own);
            CharFormat { style: style.name.clone(), over: attrs.diff_from(&base) }
        }
        None => {
            let mut base = CharProps::default();
            if let Some(chars) = para.and_then(|p| p.style).and_then(|id| payload.para_styles.get(id.0 as usize)).and_then(|s| s.char.as_ref()) {
                base.apply(&char_attrs_in(r, chars, bounds));
            }
            CharFormat { style: designcraft_doc::NO_CHAR_STYLE.into(), over: attrs.diff_from(&base) }
        }
    }
}

/// The family and style of font `id`: the face its PostScript name finds, else as named.
fn font_in(payload: &co::Payload, id: co::FontId) -> (String, String) {
    let Some(font) = payload.fonts.get(id.0 as usize) else { return (String::new(), String::new()) };
    font.postscript_name
        .as_deref()
        .and_then(|ps| designcraft_fonts::FontDb::global().postscript_face(ps))
        .unwrap_or_else(|| (font.family.clone(), font.style.clone()))
}

/// Text paint `p` as a swatch and tint ("[None]" for no paint).
fn text_paint_in(r: &mut Reader, p: &co::Paint, bounds: Rect) -> (String, f32) {
    match r.paint(p, bounds) {
        Some((fill, opacity)) => {
            if opacity < 1.0 {
                r.drop(Feature::Opacity);
            }
            (fill.swatch, fill.tint)
        }
        None => (designcraft_color::swatch::NONE.to_string(), 1.0),
    }
}

/// The ranges a pasted value is clamped to: DesignCraft's own (the commands' checks and the
/// Properties fields'), so a payload from elsewhere can't put a value in the document that
/// DesignCraft itself would refuse.
pub(super) mod range {
    pub(super) use crate::cmd::text::format::{MAX_CHAR_STROKE_WEIGHT, MAX_PARA_SPACE, MAX_TYPE_SIZE, MIN_TYPE_SIZE};
    /// The Leading field's.
    pub(super) const MAX_LEADING: f64 = 5000.0;
    /// The Tracking field's, in thousandths of an em.
    pub(super) const TRACKING: (f64, f64) = (-1000.0, 10000.0);
    /// The Baseline Shift field's.
    pub(super) const MAX_BASELINE_SHIFT: f64 = 5000.0;
    /// The Horizontal and Vertical Scale fields' 1% to 1000%.
    pub(super) const SCALE: (f64, f64) = (0.01, 10.0);
    pub(super) use crate::cmd::MAX_FRAME_COLUMNS;
    /// The Gutter field's.
    pub(super) const MAX_GUTTER: f64 = 1440.0;
    /// The Inset fields'.
    pub(in super::super) const MAX_INSET: f64 = 15552.0;
}

/// `v` within `lo..=hi`; NaN becomes `lo`.
pub(super) fn within(v: f64, lo: f64, hi: f64) -> f64 {
    v.max(lo).min(hi)
}

/// Every core attribute of `a`, as DesignCraft character attributes.
fn char_attrs_in(r: &mut Reader, a: &co::CharAttrs, bounds: Rect) -> CharAttrs {
    let (family, style) = font_in(r.payload, a.font);
    let (fill, fill_tint) = text_paint_in(r, &a.fill, bounds);
    let (stroke, stroke_tint) = text_paint_in(r, &a.stroke, bounds);
    if !a.variations.is_empty() {
        r.drop(Feature::VariationAxes);
    }
    let mut ligatures = true;
    let mut features = Vec::new();
    for (tag, value) in &a.features {
        match (tag.as_str(), value) {
            ("liga", 0) => ligatures = false,
            ("liga", 1) => {}
            (tag, 0) => features.push(format!("-{tag}")),
            (tag, 1) => features.push(tag.to_string()),
            (tag, n) => features.push(format!("{tag}={n}")),
        }
    }
    CharAttrs {
        font_family: Some(family),
        font_style: Some(style),
        size: Some(within(a.size, range::MIN_TYPE_SIZE, range::MAX_TYPE_SIZE)),
        leading: Some(match a.leading {
            co::Leading::Points(pt) => Leading::Points(within(pt, 0.0, range::MAX_LEADING)),
            _ => Leading::Auto,
        }),
        kerning: Some(match a.kerning {
            co::Kerning::Optical => Kerning::Optical,
            co::Kerning::None => Kerning::None,
            _ => Kerning::Metrics,
        }),
        tracking: Some(within(a.tracking, range::TRACKING.0, range::TRACKING.1)),
        h_scale: Some(within(a.horizontal_scale, range::SCALE.0, range::SCALE.1)),
        v_scale: Some(within(a.vertical_scale, range::SCALE.0, range::SCALE.1)),
        baseline_shift: Some(within(a.baseline_shift, -range::MAX_BASELINE_SHIFT, range::MAX_BASELINE_SHIFT)),
        fill: Some(fill),
        fill_tint: Some(fill_tint),
        stroke: Some(stroke),
        stroke_tint: Some(stroke_tint),
        stroke_weight: Some(within(a.stroke_width, 0.0, range::MAX_CHAR_STROKE_WEIGHT)),
        underline: Some(a.underline),
        strikethrough: Some(a.strikethrough),
        capitalization: Some(match a.caps {
            co::Caps::Small => Capitalization::SmallCaps,
            co::Caps::All => Capitalization::AllCaps,
            _ => Capitalization::Normal,
        }),
        position: Some(match a.position {
            co::Position::Superscript => Position::Superscript,
            co::Position::Subscript => Position::Subscript,
            _ => Position::Normal,
        }),
        ligatures: Some(ligatures),
        otf_features: Some(features),
        // DesignCraft takes a BCP 47 tag as a language.
        language: Some(if a.language.is_empty() { "[No Language]".to_string() } else { a.language.clone() }),
        ..Default::default()
    }
}

/// Every core attribute of `a`, as DesignCraft paragraph attributes.
fn para_attrs_in(a: &co::ParaAttrs) -> ParaAttrs {
    let rtl = a.direction == co::Direction::Rtl;
    let (start, end) = if rtl { (Align::Right, Align::Left) } else { (Align::Left, Align::Right) };
    let (start_j, end_j) = if rtl { (Align::RightJustified, Align::LeftJustified) } else { (Align::LeftJustified, Align::RightJustified) };
    let align = match a.align {
        co::TextAlign::Centre => Align::Center,
        co::TextAlign::End => end,
        co::TextAlign::JustifyStart => start_j,
        co::TextAlign::JustifyCentre => Align::CenterJustified,
        co::TextAlign::JustifyEnd => end_j,
        co::TextAlign::JustifyAll => Align::FullyJustified,
        _ => start,
    };
    let (left, right) = if rtl { (a.end_indent, a.start_indent) } else { (a.start_indent, a.end_indent) };
    let tabs = a
        .tabs
        .iter()
        .map(|t| {
            let align = match t.align {
                co::TabAlign::Centre => TabAlign::Center,
                co::TabAlign::End => TabAlign::Right,
                co::TabAlign::Decimal => TabAlign::Char,
                _ => TabAlign::Left,
            };
            let align_on = match (align, t.decimal) {
                (TabAlign::Char, Some(c)) => c.to_string(),
                (TabAlign::Char, None) => ".".to_string(),
                _ => String::new(),
            };
            TabStop { position: t.position, align, leader: t.leader.clone().unwrap_or_default(), align_on }
        })
        .collect();
    ParaAttrs {
        align: Some(align),
        direction: Some(if rtl { TextDirection::RightToLeft } else { TextDirection::LeftToRight }),
        left_indent: Some(within(left, 0.0, range::MAX_PARA_SPACE)),
        right_indent: Some(within(right, 0.0, range::MAX_PARA_SPACE)),
        first_line_indent: Some(within(a.first_indent, -range::MAX_PARA_SPACE, range::MAX_PARA_SPACE)),
        space_before: Some(within(a.space_before, 0.0, range::MAX_PARA_SPACE)),
        space_after: Some(within(a.space_after, 0.0, range::MAX_PARA_SPACE)),
        tabs: Some(TabStop::sanitized_list(tabs)),
        hyphenate: Some(a.hyphenation),
        ..Default::default()
    }
}

/// See [`super::text_from_objects`]. The stories come in the order their first frames come in the
/// node tree, then any without a frame, and the tables placed as nodes follow as paragraphs of
/// their own, in node order. Cells' stories are their tables' text.
pub(super) fn text_from_objects(payload: &co::Payload) -> Option<crate::clipboard::TextClip> {
    let mut order: Vec<usize> = Vec::new();
    let mut tables: Vec<&co::Table> = Vec::new();
    fn walk<'p>(nodes: &'p [co::Node], order: &mut Vec<usize>, tables: &mut Vec<&'p co::Table>) {
        for n in nodes {
            match &n.kind {
                co::NodeKind::Text(t) if !order.contains(&(t.story.0 as usize)) => order.push(t.story.0 as usize),
                co::NodeKind::Group(g) => walk(&g.children, order, tables),
                co::NodeKind::Table(t) => tables.push(t),
                _ => {}
            }
        }
    }
    walk(&payload.nodes, &mut order, &mut tables);
    let inline = payload.inline_tables.iter().filter_map(|n| match &n.kind {
        co::NodeKind::Table(t) => Some(t),
        _ => None,
    });
    let cells: HashSet<usize> = tables.iter().copied().chain(inline).flat_map(|t| &t.cells).filter_map(|c| c.story).map(|s| s.0 as usize).collect();
    let unreached: Vec<usize> = (0..payload.stories.len()).filter(|i| !order.contains(i) && !cells.contains(i)).collect();
    order.extend(unreached);
    let new = designcraft_doc::build::NewDocument { pages: 1, primary_text_frame: false, ..Default::default() };
    let mut r = Reader::new(designcraft_doc::Document::new(&new), payload, co::Report::default());
    read_styles(&mut r);
    let mut pieces: Vec<Story> = order.iter().filter_map(|&i| payload.stories.get(i)).map(|story| story_in(&mut r, story, Rect::ZERO)).collect();
    for t in tables {
        let id = r.doc.alloc();
        if let Some(table) = super::table::table_in(&mut r, t, id) {
            pieces.push(super::table::table_story(table));
        }
    }
    let mut slice = pieces.into_iter().reduce(|mut all, st| {
        // Stories follow each other as paragraphs.
        all.text.push('\n');
        match all.chars.last_mut() {
            Some(last) => last.len += 1,
            None => all.chars.push(CharRun { len: 1, format: CharFormat::default() }),
        }
        all.chars.retain(|c| c.len > 0);
        all.text.push_str(&st.text);
        all.paras.extend(st.paras);
        all.chars.extend(st.chars.into_iter().filter(|c| c.len > 0));
        all.tables.extend(st.tables);
        all
    })?;
    // A table paragraph shows only its table, and a caret paste merges the slice's first and last
    // paragraphs into the paragraph at the caret: a table there keeps a paragraph of its own.
    if slice.paras.first().is_some_and(|p| p.table.is_some()) {
        slice.text.insert(0, '\n');
        slice.paras.insert(0, ParaFormat::default());
        if let Some(first) = slice.chars.first_mut() {
            first.len += 1;
        }
    }
    if slice.paras.last().is_some_and(|p| p.table.is_some()) {
        slice.text.push('\n');
        slice.paras.push(ParaFormat::default());
        if let Some(last) = slice.chars.last_mut() {
            last.len += 1;
        }
    }
    // As DesignCraft's own text copies: markers (table anchors) left out.
    let plain: String =
        slice.text.chars().filter(|c| !('\u{E000}'..='\u{E1FF}').contains(c)).map(|c| if c == '\u{2028}' { '\n' } else { c }).collect();
    Some((Arc::new(slice), plain, Arc::new(r.doc)))
}
