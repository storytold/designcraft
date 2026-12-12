//! Export IDML over the package a document was opened from ([`designcraft_idml::overlay_export`]),
//! or with DesignCraft's own writer when the package can't carry the document as it is now.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use designcraft_doc::{Asset, AssetId, Document, StoryId};
use designcraft_idml::ExportOptions;

use super::{ReadLinks, glyph_char, idml_bytes};
use crate::Result;

/// The largest package that is kept with a document.
const MAX_KEPT_BYTES: usize = 256 << 20;

/// The IDML package a document was opened from, as it was opened, with the document it gave and
/// what reading it again needs. Linked files are not read again: they may have changed or gone
/// since, which is no change of the document.
pub struct OpenedPackage {
    bytes: Vec<u8>,
    from_indd: bool,
    converter_warnings: Vec<String>,
    /// Each story's IDML `Self` → its id in the imported document.
    stories: BTreeMap<String, StoryId>,
    /// The document as it opened. It shares its parts with the document being edited.
    opened: Document,
    /// The linked files opening read.
    read_links: ReadLinks,
    /// What opening showed for linked files it couldn't read (graphic `Self` → image).
    previews: HashMap<String, Arc<Vec<u8>>>,
}

impl std::fmt::Debug for OpenedPackage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenedPackage").field("bytes", &self.bytes.len()).finish_non_exhaustive()
    }
}

impl OpenedPackage {
    /// `bytes` are the IDML package (the converted one for an InDesign file). `None` when they are
    /// too large to keep.
    pub(super) fn keep(
        bytes: Vec<u8>,
        from_indd: bool,
        converter_warnings: Vec<String>,
        story_ids: &HashMap<String, StoryId>,
        opened: &Document,
        read_links: ReadLinks,
        previews: HashMap<String, Arc<Vec<u8>>>,
    ) -> Option<Arc<Self>> {
        (bytes.len() <= MAX_KEPT_BYTES).then(|| {
            let stories = story_ids.iter().map(|(name, id)| (name.clone(), *id)).collect();
            let opened = opened.clone();
            Arc::new(OpenedPackage { bytes, from_indd, converter_warnings, stories, opened, read_links, previews })
        })
    }
}

/// How an export over the original package went.
#[derive(Debug)]
pub struct OverlayReport {
    /// The original package carries the export; false: DesignCraft's writer made a new one.
    pub kept: bool,
    /// Stories whose part of the original was patched.
    pub patched_stories: usize,
    pub warnings: Vec<String>,
}

/// `doc` as an IDML package made from `source`, the package it was opened from: parts nothing
/// changed in are copied as they are and text edits are patched in. When anything else changed,
/// the whole document is written by DesignCraft's IDML writer, and a warning names the cause.
pub fn export_idml_overlay(doc: &Document, source: &OpenedPackage) -> Result<(Vec<u8>, OverlayReport)> {
    let import = |bytes: &[u8]| {
        let read = |link: &str| source.read_links.get(link).map(|(_, stand_in)| stand_in.clone());
        // Opening names each file it read by its path before telling graphics apart, so two
        // spellings of one file are one graphic and one name in two folders is two.
        let name_file = |link: &str, asset: &mut Asset| {
            if let Some((path, _)) = source.read_links.get(link) {
                asset.set_link(Some(path.clone()), None);
            }
        };
        let mut imported =
            designcraft_idml::import_idml_linked(bytes, &read, &source.previews, &glyph_char, &name_file).map_err(|e| e.to_string())?;
        merge_as_opened(&mut imported.document, &source.opened);
        Ok(imported)
    };
    match designcraft_idml::overlay_export::export_over_original(doc, &source.opened, &source.bytes, &source.stories, &import) {
        Ok(out) => Ok((out.bytes, OverlayReport { kept: true, patched_stories: out.patched_stories, warnings: notices(source) })),
        Err(cause) => rewrite(doc, source, &ExportOptions::default(), &cause.to_string()),
    }
}

/// A stand-in isn't the file's bytes, so reading again can keep apart what opening made one
/// graphic of: a copy embedded in the package and a link to a file that stayed embedded. Points every use of the
/// extra one (on pages, anchored, in table cells and notes) at the one `opened` has: the one holding
/// the same file, else, for a link with a path, the first under that link.
fn merge_as_opened(read: &mut Document, opened: &Document) {
    let same = |a: &Asset, b: &Asset| (&a.link, a.page, a.pdf_crop, a.pdf_recorded_box) == (&b.link, b.page, b.pdf_crop, b.pdf_recorded_box);
    let (kept, new): (Vec<_>, Vec<_>) = read.assets.iter().partition(|(id, _)| opened.assets.contains_key(id));
    if new.is_empty() {
        return;
    }
    // An embedded copy holds the file's bytes and a linked one their stand-in.
    let bytes = |a: &Asset| a.data.embedded_bytes().cloned().unwrap_or_default();
    let stand_in = |a: &Asset| designcraft_idml::link_stand_in(&bytes(a));
    let kept: Vec<_> = kept.into_iter().map(|(id, a)| (*id, a, stand_in(a))).collect();
    let extra: HashMap<AssetId, AssetId> = new
        .into_iter()
        .filter_map(|(id, a)| {
            let (data, stood) = (bytes(a), stand_in(a));
            let mut alike = kept.iter().filter(|(_, b, _)| same(a, b));
            let copy = alike.clone().find(|(_, b, b_stood)| *data == *b_stood || stood == *bytes(b));
            let (k, ..) = copy.or_else(|| alike.next().filter(|_| a.link.is_some()))?;
            Some((*id, *k))
        })
        .collect();
    read.remap_assets(&extra);
    for id in extra.keys() {
        read.assets.remove(id);
    }
}

/// `doc` written by DesignCraft's IDML writer although it keeps its original package, because of
/// `cause`.
pub(super) fn rewrite(doc: &Document, source: &OpenedPackage, opts: &ExportOptions, cause: &str) -> Result<(Vec<u8>, OverlayReport)> {
    let (bytes, written) = idml_bytes(doc, opts)?;
    let mut warnings = notices(source);
    warnings.push(format!(
        "the original IDML package is not preserved ({cause}). DesignCraft wrote a new package: whatever the original holds that DesignCraft doesn't import is not in it"
    ));
    warnings.extend(written);
    Ok((bytes, OverlayReport { kept: false, patched_stories: 0, warnings }))
}

/// What every export of a document opened this way has to say.
fn notices(source: &OpenedPackage) -> Vec<String> {
    if !source.from_indd {
        return Vec::new();
    }
    let mut notice =
        "this document was converted from an InDesign file: the IDML comes from that conversion, and the InDesign file is not changed".to_string();
    let converted = source.converter_warnings.len();
    if converted > 0 {
        notice.push_str(&format!(" ({converted} conversion warning(s) from opening it still apply)"));
    }
    vec![notice]
}
