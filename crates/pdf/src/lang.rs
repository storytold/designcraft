//! The languages of the document's text, for the tagged PDF's `/Lang` entries.
//!
//! They are read off the composed glyphs, the same ones the marked content is drawn from: a
//! glyph's language is the one it was shaped in, which includes what nested, GREP and line styles
//! set. The characters' own formats alone would miss those.

use std::collections::HashMap;

use designcraft_compose::{ComposedStory, PlacedGlyph};
use designcraft_doc::{Document, StoryId, language_tag};

/// Positive weights in drawing order. On a tie the first language drawn wins, both
/// for the document and for a paragraph. A zero-weight label cannot win a tie.
#[derive(Default)]
struct Counts(Vec<(&'static str, usize)>);

impl Counts {
    fn add(&mut self, tag: &'static str, n: usize) {
        if n == 0 {
            return;
        }
        if let Some((_, count)) = self.0.iter_mut().find(|(lang, _)| *lang == tag) {
            *count += n;
        } else {
            self.0.push((tag, n));
        }
    }

    fn most(&self) -> Option<&'static str> {
        self.0.iter().rev().max_by_key(|(_, n)| *n).map(|(tag, _)| *tag)
    }
}

/// Spans are written before the paragraph vote is final. Omit their language only
/// where we can tell in advance what they will inherit. A paragraph split across
/// frames may be exported only in part, so its runs state their languages explicitly.
#[derive(Default)]
struct StoryLanguages {
    paras: HashMap<usize, Option<&'static str>>,
}

impl StoryLanguages {
    fn new(doc: &Document, text: &str, composed: &ComposedStory) -> Self {
        let mut paras = HashMap::new();
        for frame in &composed.frames {
            for lines in frame.lines.chunk_by(|a, b| a.para == b.para) {
                let mut counts = Counts::default();
                let mut certain = true;
                for g in lines.iter().flat_map(|l| &l.glyphs).filter(|g| g.visible && !g.list_label) {
                    let Some(tag) = g.lang else { continue };
                    let style = &composed.styles[g.style as usize];
                    // Complex paints and nonpositive scales need the actual drawing result.
                    if g.sx <= 0.0
                        || g.sy <= 0.0
                        || !matches!(doc.swatch(&style.fill).map(|s| &s.value), Some(designcraft_color::swatch::SwatchValue::Color { .. }))
                    {
                        certain = false;
                        break;
                    }
                    counts.add(tag, weight(text, g));
                }
                paras.entry(lines[0].para).and_modify(|lang| *lang = None).or_insert(if certain { counts.most() } else { None });
            }
        }
        Self { paras }
    }

    fn para(&self, index: usize) -> Option<&'static str> {
        self.paras.get(&index).copied().flatten()
    }
}

/// How many characters of `text` the glyph stands for. A list label stands for none: its glyphs
/// carry the paragraph style's language, not the item's.
pub(crate) fn weight(text: &str, g: &PlacedGlyph) -> usize {
    if g.list_label { 0 } else { text.get(g.byte..g.byte + g.len).map_or(0, |t| t.chars().count()) }
}

/// The languages of the text of every story tagged so far, as drawn.
#[derive(Default)]
pub(crate) struct Languages {
    stories: HashMap<StoryId, StoryLanguages>,
    paragraphs: HashMap<(StoryId, usize), Counts>,
    counts: Counts,
}

impl Languages {
    /// The language a Span can safely inherit before all the frames have been drawn.
    pub(crate) fn span_inheritance(&mut self, doc: &Document, sid: StoryId, cs: &ComposedStory, pi: usize) -> Option<&'static str> {
        self.stories.entry(sid).or_insert_with(|| doc.story(sid).map(|st| StoryLanguages::new(doc, &st.text, cs)).unwrap_or_default()).para(pi)
    }

    /// `n` characters in language `tag` were drawn as tagged text.
    pub(crate) fn add(&mut self, sid: StoryId, pi: usize, tag: &'static str, n: usize) {
        self.counts.add(tag, n);
        self.paragraphs.entry((sid, pi)).or_default().add(tag, n);
    }

    pub(crate) fn paragraph(&self, sid: StoryId, pi: usize) -> Option<&'static str> {
        self.paragraphs.get(&(sid, pi))?.most()
    }

    /// The language most of the tagged text is in, else the default paragraph style's.
    pub(crate) fn document(&self, doc: &Document) -> Option<&'static str> {
        self.counts.most().or_else(|| language_tag(&doc.styles.resolve_para(&Default::default()).1.language))
    }
}
