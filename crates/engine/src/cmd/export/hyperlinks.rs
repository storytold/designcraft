//! What the HTML and EPUB exports say about hyperlinks they can't write.

use std::collections::BTreeMap;

use designcraft_epub::{UnlinkedHyperlink, UnlinkedReason};

use crate::cmd::buttons::COLLAPSE_WARNINGS_AT;

/// Names one collapsed warning lists.
const NAMES_LISTED: usize = 3;
/// Characters of a hyperlink's name a warning shows: a name is often its address.
const MAX_NAME_CHARS: usize = 80;

fn quoted(link: &UnlinkedHyperlink) -> String {
    let mut name: String = link.name.chars().filter(|c| !c.is_control()).take(MAX_NAME_CHARS + 1).collect();
    if let Some((cut, _)) = name.char_indices().nth(MAX_NAME_CHARS) {
        name.truncate(cut);
        name.push('…');
    }
    format!("\"{name}\"")
}

/// The warnings of an export of `doc` to `format` for the hyperlinks on its text that are written
/// as plain text: one each, or one per reason, with their count, when there are many.
pub(super) fn export_warnings(doc: &designcraft_doc::Document, format: &str) -> Vec<String> {
    let links = designcraft_epub::unlinked_hyperlinks(doc);
    if links.len() < COLLAPSE_WARNINGS_AT {
        return links.iter().map(|l| format!("Hyperlink {} is not exported to {format}: {}", quoted(l), l.reason)).collect();
    }
    let mut by_reason: BTreeMap<UnlinkedReason, Vec<&UnlinkedHyperlink>> = BTreeMap::new();
    for l in &links {
        by_reason.entry(l.reason).or_default().push(l);
    }
    by_reason
        .iter()
        .map(|(reason, links)| {
            let mut names = links.iter().take(NAMES_LISTED).map(|l| quoted(l)).collect::<Vec<_>>().join(", ");
            if let Some(more) = links.len().checked_sub(NAMES_LISTED).filter(|n| *n > 0) {
                names.push_str(&format!(" and {more} more"));
            }
            format!("{} hyperlink(s) not exported to {format} ({names}): {reason}", links.len())
        })
        .collect()
}
