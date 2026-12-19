//! The languages of the document's text, for the tagged PDF's `/Lang` entries.
//!
//! They are read off the composed glyphs, the same ones the marked content is drawn from: a
//! glyph's language is the one it was shaped in, which includes what nested, GREP and line styles
//! set. The characters' own formats alone would miss those.

use std::collections::BTreeMap;

use designcraft_compose::{ComposedStory, PlacedGlyph};
use designcraft_doc::{Document, language_tag};

/// The BCP 47 language each paragraph of one story is in (the one most of its characters are
/// in). `None`: a language without a tag, such as [No Language], or no text composed.
#[derive(Default)]
pub(crate) struct StoryLanguages {
    paras: Vec<Option<&'static str>>,
}

impl StoryLanguages {
    /// From the glyphs of `text`'s composition.
    pub(crate) fn new(text: &str, composed: &ComposedStory) -> Self {
        let mut paras = Vec::new();
        let mut counts = BTreeMap::new();
        let mut current = None;
        for line in composed.frames.iter().flat_map(|frame| &frame.lines) {
            if current != Some(line.para) {
                finish(&mut paras, current, &mut counts);
                current = Some(line.para);
            }
            for g in &line.glyphs {
                if let Some(tag) = g.lang {
                    *counts.entry(tag).or_insert(0) += weight(text, g);
                }
            }
        }
        finish(&mut paras, current, &mut counts);
        Self { paras }
    }

    pub(crate) fn para(&self, index: usize) -> Option<&'static str> {
        self.paras.get(index).copied().flatten()
    }
}

/// Stores the language of the paragraph `counts` were taken from.
fn finish(paras: &mut Vec<Option<&'static str>>, para: Option<usize>, counts: &mut BTreeMap<&'static str, usize>) {
    if let Some(para) = para {
        if paras.len() <= para {
            paras.resize(para + 1, None);
        }
        if let Some(tag) = most(counts) {
            paras[para] = Some(tag);
        }
    }
    counts.clear();
}

/// The language with the most characters. One with none (a list label's, say) is no language of
/// the text: it must not stand in for the fallback.
fn most(counts: &BTreeMap<&'static str, usize>) -> Option<&'static str> {
    counts.iter().filter(|(_, n)| **n > 0).max_by_key(|(_, n)| **n).map(|(tag, _)| *tag)
}

/// How many characters of `text` the glyph stands for. A list label stands for none: its glyphs
/// carry the paragraph style's language, not the item's.
pub(crate) fn weight(text: &str, g: &PlacedGlyph) -> usize {
    if g.list_label { 0 } else { text.get(g.byte..g.byte + g.len).map_or(0, |t| t.chars().count()) }
}

/// The languages of the text of every story tagged so far, as drawn.
#[derive(Default)]
pub(crate) struct Languages {
    pub(crate) stories: std::collections::HashMap<designcraft_doc::StoryId, std::sync::Arc<StoryLanguages>>,
    counts: BTreeMap<&'static str, usize>,
}

impl Languages {
    /// `n` characters in language `tag` were drawn as tagged text.
    pub(crate) fn add(&mut self, tag: &'static str, n: usize) {
        *self.counts.entry(tag).or_insert(0) += n;
    }

    /// The language most of the tagged text is in, else the default paragraph style's.
    pub(crate) fn document(&self, doc: &Document) -> Option<&'static str> {
        most(&self.counts).or_else(|| language_tag(&doc.styles.resolve_para(&Default::default()).1.language))
    }
}
