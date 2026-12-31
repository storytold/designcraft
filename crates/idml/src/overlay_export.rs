//! Export over the package a document was opened from: unchanged parts are copied as they are, and
//! a story whose text changed is patched ([`crate::overlay::patch_story`]). The result is read back
//! and has to give the document that was asked for; anything else is refused with its cause, so no
//! change is lost.
//!
//! The steps: [`classify`] what changed, have each patcher write new parts for its kind of change,
//! [`parts::merge`] them into the original and [`read_back`] the result. A new kind of change gets a
//! field in [`Changes`], is recognised in [`classify`] and has its patcher's parts added to those
//! merged in [`export_over_original`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use designcraft_doc::{AssetData, CharRun, Document, LinkedSource, Story, StoryId};

use crate::Imported;

mod images;
mod parts;
mod text;

pub use images::embed_links;
use text::TextChange;

const MAX_NAMED: usize = 3;

/// A package written over the original.
#[derive(Debug)]
pub struct Overlaid {
    pub bytes: Vec<u8>,
    /// Stories whose part was patched; 0: `bytes` are the original package.
    pub patched_stories: usize,
}

/// Why the original package can't carry the document as it is now.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct NotKept(pub String);

/// `doc` as `original`, the package it was imported from, with the text edits made since patched
/// in. `opened` is the document as it opened, `story_ids` maps each story's `Self` to its id, and
/// `import` reads a package with the same ids and stories as opening did. Its assets and spreads
/// may differ from `opened`'s (a linked file isn't read again): where a patched package reads as
/// `original` does, `opened` says what they are.
pub fn export_over_original(
    doc: &Document,
    opened: &Document,
    original: &[u8],
    story_ids: &BTreeMap<String, StoryId>,
    import: &dyn Fn(&[u8]) -> Result<Imported, String>,
) -> Result<Overlaid, NotKept> {
    // A creation date the package doesn't state is the time of each read: no part of the document.
    let dated = crate::import::states_creation_date(original);
    let comparable = |d: &Document| {
        let mut d = comparable(d);
        if !dated {
            d.created = 0;
        }
        d
    };
    let (want, had) = (comparable(doc), comparable(opened));
    if want == had {
        return Ok(Overlaid { bytes: original.to_vec(), patched_stories: 0 });
    }
    let changed = differences(&want, &had);
    let refuse = |why: &str| NotKept(format!("changed since the document was opened: {changed}; {why}"));
    let changes = classify(&want, &had, story_ids).map_err(|why| refuse(&why))?;
    let again = comparable(&import(original).map_err(|e| NotKept(format!("the original package can't be read again: {e}")))?.document);
    let as_opened = |mut read: Document| {
        if read.assets == again.assets {
            read.assets = had.assets.clone();
        }
        if read.spreads == again.spreads {
            read.spreads = had.spreads.clone();
        }
        if read.parents == again.parents {
            read.parents = had.parents.clone();
        }
        read
    };
    let mut why = String::new();
    // Which of these stories come out as wanted when these parts are patched in.
    let right = |text: &parts::Parts, ids: &[StoryId]| {
        let Some(read) = parts::merge(original, text).ok().and_then(|bytes| import(&bytes).ok()) else { return Vec::new() };
        let got = comparable(&read.document);
        ids.iter().copied().filter(|id| got.stories.get(id) == want.stories.get(id)).collect()
    };
    let attempts = match text::attempts(original, &changes.text, &right) {
        Ok(attempts) => attempts,
        Err(Failed::Package(e)) => return Err(e),
        Err(Failed::ThisWay(e) | Failed::ForGood(e)) => return Err(refuse(&e)),
    };
    for attempt in attempts {
        let result = attempt.and_then(|text| {
            let patched_stories = text.len();
            let bytes = parts::merge(original, &text).map_err(Failed::Package)?;
            read_back(import, &bytes, &want, &|d| as_opened(comparable(d)))?;
            Ok((bytes, patched_stories))
        });
        match result {
            Ok((bytes, patched_stories)) => return Ok(Overlaid { bytes, patched_stories }),
            Err(Failed::ThisWay(e)) => why = e,
            Err(Failed::ForGood(e)) => return Err(refuse(&e)),
            Err(Failed::Package(e)) => return Err(e),
        }
    }
    Err(refuse(&why))
}

/// What changed, sorted by the patcher that writes it.
struct Changes<'a> {
    text: Vec<TextChange<'a>>,
}

/// Sorts the differences between `want` and `had`, the original, or says which of them no patcher
/// can write.
fn classify<'a>(want: &'a Document, had: &'a Document, story_ids: &'a BTreeMap<String, StoryId>) -> Result<Changes<'a>, String> {
    if !want.stories.keys().eq(had.stories.keys()) {
        return Err("stories were added or removed".into());
    }
    let mut text = Vec::new();
    for ((id, new), old) in want.stories.iter().zip(had.stories.values()) {
        if new == old {
            continue;
        }
        let mut selfs = story_ids.iter().filter(|(_, story)| *story == id);
        let (Some((name, _)), None) = (selfs.next(), selfs.next()) else {
            return Err("a changed story has no part of its own in the original package".into());
        };
        if new.text == old.text {
            return Err(format!("story {name} changed in more than its text"));
        }
        text.push(TextChange { name, id: *id, old: &old.text, new: &new.text });
    }
    if text.is_empty() {
        return Err("only story text can be patched into it".into());
    }
    Ok(Changes { text })
}

/// Why one way of patching the package didn't give it.
enum Failed {
    /// Another way may still work.
    ThisWay(String),
    /// No way can work.
    ForGood(String),
    /// The package itself can't be copied.
    Package(NotKept),
}

/// Checks that `bytes` read again give `want`, a document already made `comparable`, as the read
/// document is by `comparable`.
fn read_back(
    import: &dyn Fn(&[u8]) -> Result<Imported, String>,
    bytes: &[u8],
    want: &Document,
    comparable: &dyn Fn(&Document) -> Document,
) -> Result<(), Failed> {
    let read = import(bytes).map_err(|e| Failed::ForGood(format!("the patched package can't be read: {e}")))?;
    let got = comparable(&read.document);
    if got == *want {
        return Ok(());
    }
    Err(Failed::ThisWay(format!("with the text patched in, these would still differ: {}", differences(want, &got))))
}

/// `doc` without what is not its content: the title (the file's name), counters, caches (what is
/// known about a linked file, and its screen preview, none of which IDML carries) and the way
/// equal formatting happens to be split into runs.
fn comparable(doc: &Document) -> Document {
    let mut d = doc.clone();
    d.title = String::new();
    d.next_id = 0;
    d.font_scope = 0;
    // User dictionaries and ignored words belong to the session, not the package.
    d.dictionaries = Default::default();
    // So is how it is preflighted, which a save writes into the document; `laid_parents` counts
    // parent overrides laid. IDML carries neither.
    d.preflight_state = Default::default();
    d.laid_parents = 0;
    d.alpha_outlines = Vec::new();
    for asset in d.assets.values_mut() {
        let linked = asset.data.linked_source().and_then(same_bytes);
        if linked.is_some() || asset.proxy.is_some() || asset.link_fingerprint.is_some() || asset.link_relative.is_some() || asset.link_hash.is_some()
        {
            let asset = Arc::make_mut(asset);
            (asset.proxy, asset.link_fingerprint, asset.link_relative, asset.link_hash) = (None, None, None, None);
            if let Some(linked) = linked {
                asset.data = AssetData::embedded(linked);
            }
        }
    }
    for story in d.stories.values_mut() {
        let story = Arc::make_mut(story);
        story.rev = 0;
        story.chars = merged_runs(&story.chars);
    }
    d
}

/// What tells a linked file's bytes apart. Two reads of one file give data that never compares
/// equal, so their size and hash (or the file's time) stand for it; without either, nothing does.
fn same_bytes(linked: &LinkedSource) -> Option<Vec<u8>> {
    let version = linked.hash.clone().or_else(|| linked.fingerprint.map(|f| format!("{f:?}")))?;
    Some(format!("linked file, {} bytes, {version}", linked.len).into_bytes())
}

fn merged_runs(runs: &[CharRun]) -> Vec<CharRun> {
    let mut out: Vec<CharRun> = Vec::with_capacity(runs.len());
    for run in runs {
        match out.last_mut() {
            Some(last) if last.format == run.format => last.len = last.len.saturating_add(run.len),
            _ => out.push(run.clone()),
        }
    }
    out
}

/// What differs between two documents, in words. A new field of [`Document`] has to be named here.
fn differences(a: &Document, b: &Document) -> String {
    let Document {
        title,
        file_info,
        settings,
        spreads,
        parents,
        layers,
        stories,
        styles,
        swatches,
        color_groups,
        xml,
        articles,
        stroke_styles,
        presets,
        inks,
        color_profiles,
        endnote_options,
        endnote_story,
        conditions,
        sections,
        assets,
        alpha_outlines: _,
        hyperlinks,
        data_merge,
        bookmarks,
        user_words,
        removed_words,
        dictionaries: _,
        hyphenation_exceptions,
        tocs,
        toc_styles,
        text_variables,
        footnote_options,
        xref_formats,
        index,
        created,
        modified,
        next_id: _,
        id_floor: _,
        cell_style_direct,
        font_scope: _,
        preflight_state: _,
        laid_parents: _,
    } = a;
    let mut out: Vec<String> = [
        (*title != b.title, "title"),
        (*file_info != b.file_info, "file info"),
        (*settings != b.settings, "document setup"),
        (*spreads != b.spreads, "pages or page items"),
        (*parents != b.parents, "parent pages"),
        (*layers != b.layers, "layers"),
        (*styles != b.styles, "styles"),
        (*swatches != b.swatches || *color_groups != b.color_groups, "swatches"),
        (*xml != b.xml, "XML tags"),
        (*articles != b.articles, "articles"),
        (*stroke_styles != b.stroke_styles, "stroke styles"),
        (*presets != b.presets, "document presets"),
        (*color_profiles != b.color_profiles, "colour profiles"),
        (*cell_style_direct != b.cell_style_direct, "cell style settings"),
        (*inks != b.inks, "ink settings"),
        (*endnote_options != b.endnote_options || *endnote_story != b.endnote_story, "endnote settings"),
        (*conditions != b.conditions, "conditions"),
        (*sections != b.sections, "sections"),
        (*assets != b.assets, "placed graphics"),
        (*hyperlinks != b.hyperlinks, "hyperlinks"),
        (*data_merge != b.data_merge, "data merge"),
        (*bookmarks != b.bookmarks, "bookmarks"),
        (*user_words != b.user_words || *removed_words != b.removed_words, "user dictionary words"),
        (*hyphenation_exceptions != b.hyphenation_exceptions, "hyphenation exceptions"),
        (*tocs != b.tocs, "table of contents"),
        (*toc_styles != b.toc_styles, "table of contents styles"),
        (*text_variables != b.text_variables, "text variables"),
        (*footnote_options != b.footnote_options, "footnote options"),
        (*xref_formats != b.xref_formats, "cross-reference formats"),
        (*index != b.index, "index settings"),
        (*created != b.created || *modified != b.modified, "document dates"),
    ]
    .into_iter()
    .filter(|(differs, _)| *differs)
    .map(|(_, what)| what.to_string())
    .collect();
    let ids: BTreeSet<&StoryId> = stories.keys().chain(b.stories.keys()).collect();
    let changed: Vec<String> =
        ids.into_iter().filter_map(|id| story_difference(stories.get(id).map(|s| &**s), b.stories.get(id).map(|s| &**s))).collect();
    out.extend(changed.iter().take(MAX_NAMED).cloned());
    if changed.len() > MAX_NAMED {
        out.push(format!("{} more stories", changed.len() - MAX_NAMED));
    }
    if out.is_empty() {
        return "something that has no name here".into();
    }
    out.join(", ")
}

fn story_difference(a: Option<&Story>, b: Option<&Story>) -> Option<String> {
    let (Some(a), Some(b)) = (a, b) else { return (a.is_some() || b.is_some()).then(|| "an added or removed story".to_string()) };
    if a == b {
        return None;
    }
    let what = if a.text != b.text {
        "text"
    } else if a.chars != b.chars {
        "character formatting"
    } else if a.paras != b.paras {
        "paragraph formatting"
    } else {
        "story contents or settings"
    };
    Some(format!("{what} of a story"))
}

#[cfg(test)]
mod tests;
