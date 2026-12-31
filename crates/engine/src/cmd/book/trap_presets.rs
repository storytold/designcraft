//! Trap presets in a book: Synchronize copies the style source's into the other documents, and
//! `trap.bookConflicts` lists the presets whose settings differ between documents. A book assigns
//! none: each document's pages keep their own assignments.
//!
//! A preset this build can't read may come from a newer DesignCraft: Synchronize neither copies one
//! from the source nor replaces one in another document, and says which it left.

use std::collections::HashSet;

use designcraft_doc::Document;
use designcraft_doc::presets::{PresetEntry, name_key, same_name};
use serde_json::{Value, json};

use super::{chapters, load, no_book, refuse_unavailable, within_batch_limit};
use crate::presets::{PresetKind as _, decode};
use crate::trapping::{self, NO_TRAP, TrapSettings};
use crate::{Result, Session};

/// The trap presets of `doc` that lookups by name find: the first of each name, without a stored
/// [`NO_TRAP`], which never counts.
fn presets(doc: &Document) -> impl Iterator<Item = &PresetEntry> {
    let mut seen = HashSet::new();
    doc.presets.get(TrapSettings::ID).iter().filter(move |e| !same_name(&e.name, NO_TRAP) && seen.insert(name_key(&e.name)))
}

/// The trap presets of a style source, its own `[Default]` included, to [`put`] into the other
/// documents.
#[derive(Default)]
pub(super) struct Source {
    entries: Vec<PresetEntry>,
    /// A sentence for each preset left out because this build can't read it.
    pub(super) warnings: Vec<String>,
}

pub(super) fn source(doc: &Document) -> Source {
    let (readable, unreadable): (Vec<_>, Vec<_>) = presets(doc).cloned().partition(|e| decode::<TrapSettings>(&e.settings).is_some());
    let warnings = unreadable
        .iter()
        .map(|e| format!("trap preset \"{}\" of the style source can't be read by this version, so it was not synchronized", e.name))
        .collect();
    Source { entries: readable, warnings }
}

impl Source {
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Puts the source's presets into `doc`, the book's document `chapter`: over the ones of the same
/// names, and new ones at the end. The document's other presets and its pages' assignments stay, and
/// so does a preset of the same name that this build can't read: a sentence for each.
pub(super) fn put(doc: &mut Document, chapter: &str, source: &Source) -> Vec<String> {
    let mut kept = Vec::new();
    for e in &source.entries {
        match trapping::entry(doc, &e.name) {
            Some(own) if decode::<TrapSettings>(&own.settings).is_none() => {
                kept.push(format!("trap preset \"{}\" in {chapter} can't be read by this version, so it was left as it is", own.name));
            }
            _ => doc.presets.put(TrapSettings::ID, e.clone()),
        }
    }
    kept
}

/// A preset name and the settings each document holds under it.
struct Held {
    name: String,
    documents: Vec<String>,
    settings: std::result::Result<TrapSettings, Value>,
    differs: bool,
}

/// `trap.bookConflicts`: the documents are read from their files, one at a time.
pub(super) fn conflicts(s: &Session) -> Result<Value> {
    const ID: &str = "trap.bookConflicts";
    let b = s.book.as_ref().ok_or_else(no_book)?;
    within_batch_limit(b.documents.len(), ID)?;
    refuse_unavailable(s, ID, &(0..b.documents.len()).collect::<Vec<_>>(), "comparing trap presets")?;
    let mut held: Vec<Held> = Vec::new();
    for (stored, path) in b.documents.iter().zip(chapters(b)?) {
        let doc = load(&path)?;
        for e in presets(&doc) {
            // Entries this build can't read are compared as they are stored.
            let settings = decode::<TrapSettings>(&e.settings).ok_or_else(|| e.settings.clone());
            match held.iter_mut().find(|h| same_name(&h.name, &e.name)) {
                Some(h) => {
                    h.differs |= h.settings != settings;
                    h.documents.push(stored.clone());
                }
                None => held.push(Held { name: e.name.clone(), documents: vec![stored.clone()], settings, differs: false }),
            }
        }
    }
    Ok(held.into_iter().filter(|h| h.differs).map(|h| json!({"name": h.name, "documents": h.documents})).collect())
}
