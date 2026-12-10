//! The languages of the document's text, for the tagged PDF's `/Lang` entries.

use std::collections::BTreeMap;
use std::ops::Range;

use designcraft_doc::{Document, Story, language_tag};

/// The BCP 47 language of every run of one story, and of each of its paragraphs (the one most
/// of its characters are in). `None`: a language without a tag, such as [No Language].
#[derive(Default)]
pub(crate) struct StoryLanguages {
    /// Contiguous byte ranges in text order.
    runs: Vec<(Range<usize>, Option<&'static str>)>,
    paras: Vec<Option<&'static str>>,
}

impl StoryLanguages {
    pub(crate) fn new(doc: &Document, story: &Story) -> Self {
        let mut runs = Vec::new();
        let mut paras = Vec::new();
        let mut formats = story.runs().peekable();
        for (para, format) in story.para_ranges().into_iter().zip(&story.paras) {
            let base = doc.styles.resolve_para(format).1;
            let mut counts = BTreeMap::new();
            while let Some((run, chars)) = formats.peek() {
                let (start, end) = (run.start.max(para.start), run.end.min(para.end));
                if start < end {
                    let tag = language_tag(&doc.styles.resolve_char(&base, chars).language);
                    if let Some(tag) = tag {
                        *counts.entry(tag).or_insert(0) += story.text.get(start..end).map_or(0, |t| t.chars().count());
                    }
                    runs.push((start..end, tag));
                }
                // A run that goes on belongs to the next paragraph too.
                if run.end > para.end {
                    break;
                }
                formats.next();
            }
            paras.push(most(&counts));
        }
        Self { runs, paras }
    }

    /// The language of the character at byte `at`.
    pub(crate) fn at(&self, at: usize) -> Option<&'static str> {
        let i = self.runs.partition_point(|(r, _)| r.end <= at);
        self.runs.get(i).filter(|(r, _)| r.start <= at).and_then(|(_, tag)| *tag)
    }

    pub(crate) fn para(&self, index: usize) -> Option<&'static str> {
        self.paras.get(index).copied().flatten()
    }
}

fn most(counts: &BTreeMap<&'static str, usize>) -> Option<&'static str> {
    counts.iter().max_by_key(|(_, n)| **n).map(|(tag, _)| *tag)
}

/// The language most of the text in frames is in, else the default paragraph style's.
pub(crate) fn document_language(doc: &Document) -> Option<&'static str> {
    let mut counts = BTreeMap::new();
    for story in doc.stories.values().filter(|st| !st.frames.is_empty()) {
        let languages = StoryLanguages::new(doc, story);
        for (range, tag) in &languages.runs {
            if let Some(tag) = tag {
                *counts.entry(*tag).or_insert(0) += story.text.get(range.clone()).map_or(0, |t| t.chars().count());
            }
        }
    }
    most(&counts).or_else(|| language_tag(&doc.styles.resolve_para(&Default::default()).1.language))
}
