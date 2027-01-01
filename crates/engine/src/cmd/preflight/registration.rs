//! [Registration] on objects of the page. It prints at full strength on every plate, which is
//! meant for printer's marks.
//!
//! What counts is what the PDF export paints with it: the objects of [`drawn::walk_where`] that reach
//! a page that shows them or its bleed, each with what the export draws of it. Text is looked at as composed: its
//! runs have the colours of the nested, GREP, bullet and table styles that apply, its rules,
//! shading, borders and separators are there as drawn, and text no page shows is not there. The
//! places a document names a swatch are those `Document::rename_swatch_refs` visits, and the
//! effects of an object's fill, stroke, text and graphic levels.

use std::collections::{BTreeSet, HashMap, HashSet};

use designcraft_color::{Swatch, SwatchValue};
use designcraft_compose::{Cache, ComposedStory, FrameText, PlacedGlyph, RunStyle};
use designcraft_doc::{CellStroke, Content, Document, Effects, Graphic, Item, ItemId, Level, StrokeType};
use designcraft_geom::Rect;

use super::{Issue, drawn, rules, scope, white_overprint};
use crate::preflight_profile::{PreflightProfile, Rule};

pub(super) const KIND: &str = "registrationUsed";
/// Tables and notes in one another, followed before giving up.
const MAX_TEXT_DEPTH: usize = 16;

/// What of an object is in [Registration], in the order a message names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Fill,
    Stroke,
    Gap,
    Image,
    Effect,
    Text,
    Bar,
    Ruby,
    Kenten,
    Rule,
    CellFill,
    CellStroke,
}

impl Part {
    fn name(self) -> &'static str {
        match self {
            Part::Fill => "fill",
            Part::Stroke => "stroke",
            Part::Gap => "stroke gap",
            Part::Image => "image color",
            Part::Effect => "effect color",
            Part::Text => "text color",
            Part::Bar => "underline or strikethrough",
            Part::Ruby => "ruby color",
            Part::Kenten => "kenten color",
            Part::Rule => "rule, shading or border",
            Part::CellFill => "table cell fill",
            Part::CellStroke => "table stroke",
        }
    }
}

type Parts = BTreeSet<Part>;

/// Which bars across the text of a style are in [Registration].
#[derive(Clone, Copy, Default)]
struct Bars {
    /// One in a swatch or tint of its own.
    own: bool,
    /// One in the text's. It is not named beside the text, only where that has no letters.
    as_text: bool,
}

/// Whether a paint at `tint` lays down ink: one at 0% does not. A tint that is no number counts.
fn inks(tint: f32) -> bool {
    tint > 0.0 || tint.is_nan()
}

/// The character the glyphs of a tab's leader carry.
const LEADER: char = '\t';

/// The glyphs `frame` draws, those of tab leaders included. A glyph's `style` is its style's place in the
/// story's styles.
fn drawn_glyphs(frame: &FrameText) -> impl Iterator<Item = &PlacedGlyph> {
    frame.lines.iter().flat_map(|l| &l.glyphs).filter(|g| g.visible && (g.rendered_char == LEADER || !g.rendered_char.is_whitespace()))
}

/// Whether `g` is a ruby character: set for no text of its own, in a style made for it. The text it
/// stands over has the ruby's paint in its style, and is what names it.
fn is_ruby(g: &PlacedGlyph) -> bool {
    g.len == 0 && !g.list_label && g.generated_text.is_none() && g.rendered_char != LEADER
}

/// The names of the swatches that print on every plate: [Registration], its tints, and gradients
/// with a stop of any of these. Each swatch and each reference between two is followed once,
/// whatever the file says they are made of.
fn on_every_plate(swatches: &[Swatch]) -> HashSet<&str> {
    // A name means the first swatch that has it.
    let mut values: HashMap<&str, &SwatchValue> = HashMap::new();
    for s in swatches {
        values.entry(&s.name).or_insert(&s.value);
    }
    let mut pending = Vec::new();
    // The swatches made of each swatch.
    let mut users: HashMap<&str, Vec<&str>> = HashMap::new();
    for (name, value) in values {
        match value {
            SwatchValue::Registration => pending.push(name),
            SwatchValue::Tint { base, tint } if inks(*tint) => users.entry(base).or_default().push(name),
            SwatchValue::Gradient { gradient } => {
                for stop in gradient.stops.iter().filter_map(|stop| stop.swatch.as_deref()) {
                    users.entry(stop).or_default().push(name);
                }
            }
            _ => {}
        }
    }
    let mut out = HashSet::new();
    while let Some(name) = pending.pop() {
        if out.insert(name) {
            pending.extend(users.remove(name).into_iter().flatten());
        }
    }
    out
}

struct Finder<'a> {
    d: &'a Document,
    /// The names of the swatches that print on every plate.
    swatches: HashSet<&'a str>,
    /// Strokes and rules up to this weight are fine: marks drawn by hand.
    lines_up_to: f64,
}

/// One issue for each object that uses it. An object of a parent page has no page; text in a table
/// or a note counts for the frame that shows it.
pub(super) fn check(d: &Document, cache: &Cache, profile: &PreflightProfile, out: &mut Vec<Issue>) {
    let swatches = on_every_plate(&d.swatches);
    if swatches.is_empty() {
        return;
    }
    let finder = Finder { d, swatches, lines_up_to: profile.number(Rule::Registration, "strokeAllowedUpTo") };
    // The export draws no more of a spread than its pages with their bleed.
    let reaches =
        |place: &drawn::Place, bounds: Rect| place.sheet.and_then(|si| d.spreads.get(si)).is_none_or(|sp| scope::reaches_output(d, sp, bounds));
    drawn::walk_where(d, cache, &|it, place| reaches(place, scope::painted(it, place.parent)), &mut |it, place| {
        // Under uneven scaling, the thickest lines count.
        let scale = rules::scales(place.parent * it.xf).1;
        let mut parts = finder.item(it, scale);
        if let Content::Text(tf) = &it.content {
            let story = cache.get(d, tf.story, place.composed);
            match story.frame(it.id) {
                // Of text on a path the export draws the letters' fill only.
                Some(frame) if tf.options.path.is_some() => {
                    if drawn_glyphs(frame).any(|g| story.styles.get(g.style as usize).is_some_and(|s| finder.is(&s.fill, s.fill_tint))) {
                        parts.insert(Part::Text);
                    }
                }
                Some(frame) => finder.frame(&story, frame, scale, 0, &mut parts),
                None => {}
            }
        }
        // Of an object beside the page, the colors of its shadow or glow are all that prints.
        if !reaches(place, scope::body(it, place.parent)) {
            parts.retain(|part| *part == Part::Effect);
        }
        if !parts.is_empty() {
            out.push(issue(&parts, it.id, place.page.filter(|_| !place.on_parent)));
        }
    });
}

fn issue(parts: &Parts, item: ItemId, page: Option<usize>) -> Issue {
    let names: Vec<&str> = parts.iter().map(|p| p.name()).collect();
    let message = format!("[Registration] is used as the {} of this object; it prints on every plate", white_overprint::list(&names));
    Issue::new(Rule::Registration, KIND, message, Some(item), page)
}

/// The effects of one level of `it`, `None` where they have nothing to draw on: `it` has no such
/// level ([`Item::transparency`]), or no fill or stroke for it.
fn effects(it: &Item, level: Level) -> Option<&Effects> {
    match level {
        Level::Object => Some(&it.effects),
        Level::Fill => (!it.is_group() && !it.fill.is_none()).then_some(&it.levels.fill.effects),
        Level::Stroke => (!it.is_group() && !it.stroke.is_none()).then_some(&it.levels.stroke.effects),
        Level::Text => it.is_text_frame().then_some(&it.levels.text.effects),
        Level::Graphic => it.graphic().map(|g| &g.transparency.effects),
    }
}

impl Finder<'_> {
    /// Whether `swatch`, at `tint`, prints on every plate.
    fn is(&self, swatch: &str, tint: f32) -> bool {
        inks(tint) && self.swatches.contains(swatch)
    }

    /// Whether a line of `weight`, scaled by `scale` on the page, is one to report.
    fn heavy(&self, weight: f64, scale: f64) -> bool {
        weight > 0.0 && (self.lines_up_to <= 0.0 || weight * scale > self.lines_up_to)
    }

    /// What the export draws of `it` itself in it, its text aside; `scale` is the item's on the page.
    fn item(&self, it: &Item, scale: f64) -> Parts {
        let mut parts = Parts::new();
        if drawn::paints_itself(it) {
            if self.is(&it.fill.swatch, it.fill.tint) {
                parts.insert(Part::Fill);
            }
            let stroke = &it.stroke;
            if !stroke.is_none() && self.heavy(stroke.weight, scale) {
                if self.is(&stroke.swatch, stroke.tint) {
                    parts.insert(Part::Stroke);
                }
                if self.is(&stroke.gap_swatch, stroke.gap_tint) && self.has_gaps(&stroke.kind) {
                    parts.insert(Part::Gap);
                }
            }
        }
        if let Content::Graphic(g) = &it.content
            && self.colors_image(g)
        {
            parts.insert(Part::Image);
        }
        if Level::ALL.into_iter().filter_map(|level| effects(it, level)).any(|e| self.colors_effects(e)) {
            parts.insert(Part::Effect);
        }
        parts
    }

    /// Whether an effect of `e` that is on has a colour in it.
    fn colors_effects(&self, e: &Effects) -> bool {
        let colors = [
            (e.drop_shadow.on, &e.drop_shadow.color, e.drop_shadow.opacity),
            (e.inner_shadow.on, &e.inner_shadow.color, e.inner_shadow.opacity),
            (e.outer_glow.on, &e.outer_glow.color, e.outer_glow.opacity),
            (e.inner_glow.on, &e.inner_glow.color, e.inner_glow.opacity),
            (e.satin.on, &e.satin.color, e.satin.opacity),
            (e.bevel.on, &e.bevel.highlight, e.bevel.highlight_opacity),
            (e.bevel.on, &e.bevel.shadow, e.bevel.shadow_opacity),
        ];
        colors.into_iter().any(|(on, color, opacity)| on && self.is(color, opacity))
    }

    /// The gap colour shows between dashes, dots and stripes only.
    fn has_gaps(&self, kind: &StrokeType) -> bool {
        !matches!(self.d.stroke_kind(kind), StrokeType::Solid)
    }

    /// Whether `g` is an image that takes the swatch applied to it: greyscale and bitmap images do.
    /// An image that can't be read counts as one.
    fn colors_image(&self, g: &Graphic) -> bool {
        if !self.is(&g.fill.swatch, g.fill.tint) {
            return false;
        }
        let bytes = self.d.assets.get(&g.asset).and_then(|a| a.data.load().ok());
        bytes.is_none_or(|b| designcraft_images::tone(&b).is_some())
    }

    /// The text `frame` of `story` shows, its tables and its notes.
    fn frame(&self, story: &ComposedStory, frame: &FrameText, scale: f64, depth: usize, parts: &mut Parts) {
        if depth > MAX_TEXT_DEPTH {
            return;
        }
        // What a glyph of each style draws, and the bars across it. Most text uses none of it.
        let styles: Vec<(Parts, Bars)> = story.styles.iter().map(|s| (self.glyph(s, &story.styles, scale), self.bars(s, scale))).collect();
        if styles.iter().any(|(glyph, bars)| bars.own || bars.as_text || !glyph.is_empty()) {
            for g in drawn_glyphs(frame).filter(|g| !is_ruby(g)) {
                parts.extend(styles.get(g.style as usize).into_iter().flat_map(|(glyph, _)| glyph));
            }
            let ruled = frame.lines.iter().flat_map(|l| &l.glyphs).filter(|g| g.spans_rules());
            let named = parts.contains(&Part::Text);
            if ruled.filter_map(|g| styles.get(g.style as usize)).any(|(_, bars)| bars.own || (bars.as_text && !named)) {
                parts.insert(Part::Bar);
            }
        }
        for deco in frame.decos.iter().filter(|deco| !deco.nonprinting && self.is(&deco.color, deco.tint)) {
            // An area as thin as an allowed line is one. A shape with corners has no one weight.
            let weight = if deco.path.is_some() { f64::INFINITY } else { deco.rect.width().min(deco.rect.height()) };
            if self.heavy(weight, scale) {
                parts.insert(Part::Rule);
            }
        }
        for table in &frame.tables {
            for cell in &table.cells {
                if cell.fill.as_ref().is_some_and(|(fill, tint)| self.is(fill, *tint)) {
                    parts.insert(Part::CellFill);
                }
                if cell.graphic.as_ref().is_some_and(|g| self.colors_image(g)) {
                    parts.insert(Part::Image);
                }
                for inner in &cell.text.frames {
                    self.frame(&cell.text, inner, scale, depth + 1, parts);
                }
            }
            let mut strokes = table.strokes.iter().chain(table.cells.iter().flat_map(|c| &c.diagonals));
            if strokes.any(|s| self.cell_stroke(&s.stroke, scale)) {
                parts.insert(Part::CellStroke);
            }
        }
        for note in &frame.notes {
            for inner in &note.text.frames {
                self.frame(&note.text, inner, scale, depth + 1, parts);
            }
        }
    }

    fn cell_stroke(&self, s: &CellStroke, scale: f64) -> bool {
        let used = self.is(&s.color, s.tint) || (self.is(&s.gap_color, s.gap_tint) && self.has_gaps(&s.kind));
        used && self.heavy(s.weight, scale)
    }

    /// What a glyph set in `s` draws, with its ruby and kenten; `styles` are its story's. Ruby and
    /// kenten that take the text's own colour are not named beside it, only where the text itself
    /// lays down no ink.
    fn glyph(&self, s: &RunStyle, styles: &[RunStyle], scale: f64) -> Parts {
        let mut parts = Parts::new();
        let paints = |fill: (&str, f32), stroke: (&str, f32), weight: f64| {
            self.is(fill.0, fill.1) || (self.is(stroke.0, stroke.1) && self.heavy(weight, scale))
        };
        if paints((&s.fill, s.fill_tint), (&s.stroke, s.stroke_tint), s.stroke_weight) {
            parts.insert(Part::Text);
        }
        let named = parts.contains(&Part::Text);
        if s.ruby.is_some()
            && let Some(ruby) = &s.ruby_spec
        {
            // Ruby without a colour of its own takes the text's, in its own tint where it has one.
            let of = |own: &str, tint: Option<f32>, text: (&str, f32)| {
                if own.is_empty() { (text.0.to_owned(), tint.unwrap_or(text.1)) } else { (own.to_owned(), tint.unwrap_or(1.0)) }
            };
            let fill = of(&ruby.fill, ruby.fill_tint, (&s.fill, s.fill_tint));
            let stroke = of(&ruby.stroke, ruby.stroke_tint, (&s.stroke, s.stroke_tint));
            let own = !ruby.fill.is_empty() || !ruby.stroke.is_empty();
            if (own || !named) && paints((&fill.0, fill.1), (&stroke.0, stroke.1), ruby.stroke_weight.unwrap_or(s.stroke_weight)) {
                parts.insert(Part::Ruby);
            }
        }
        if let Some(mark) = s.kenten_mark.as_ref().and_then(|mark| styles.get(mark.style as usize))
            && (!named || (&mark.fill, &mark.stroke) != (&s.fill, &s.stroke))
            && paints((&mark.fill, mark.fill_tint), (&mark.stroke, mark.stroke_tint), mark.stroke_weight)
        {
            parts.insert(Part::Kenten);
        }
        parts
    }

    /// The underline and strikethrough of `s` that are in it.
    fn bars(&self, s: &RunStyle, scale: f64) -> Bars {
        let mut bars = Bars::default();
        for (on, rule) in [(s.underline, &s.underline_rule), (s.strikethrough, &s.strike_rule)] {
            if on && self.is(&rule.color, rule.tint) && self.heavy(rule.weight, scale) {
                let as_text = rule.color == s.fill && rule.tint == s.fill_tint;
                bars.own |= !as_text;
                bars.as_text |= as_text;
            }
        }
        bars
    }
}
