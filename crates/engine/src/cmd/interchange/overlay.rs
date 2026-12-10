//! Export IDML over the package a document was opened from ([`designcraft_idml::overlay_export`]),
//! or with DesignCraft's own writer when the package can't carry the document as it is now.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use designcraft_doc::{Document, StoryId};
use designcraft_idml::{ExportOptions, Imported};

use super::{idml_bytes, import_report_with_previews};
use crate::Result;

/// The largest package that is kept with a document.
const MAX_KEPT_BYTES: usize = 256 << 20;

/// The IDML package a document was opened from, as it was opened, with what reading it again the
/// way opening did needs.
pub struct OpenedPackage {
    bytes: Vec<u8>,
    from_indd: bool,
    converter_warnings: Vec<String>,
    /// Each story's IDML `Self` → its id in the imported document.
    stories: BTreeMap<String, StoryId>,
    /// The file it was read from, beside which its linked images were looked for.
    file: Option<String>,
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
        package: Option<&Path>,
        previews: HashMap<String, Arc<Vec<u8>>>,
    ) -> Option<Arc<Self>> {
        (bytes.len() <= MAX_KEPT_BYTES).then(|| {
            let stories = story_ids.iter().map(|(name, id)| (name.clone(), *id)).collect();
            let file = package.and_then(Path::to_str).map(str::to_string);
            Arc::new(OpenedPackage { bytes, from_indd, converter_warnings, stories, file, previews })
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
    let file = source.file.as_deref().map(Path::new);
    let import = |bytes: &[u8]| {
        import_report_with_previews(bytes, file, &source.previews)
            .map(|(document, warnings, story_ids)| Imported { document, warnings, story_ids, style_warnings: Default::default() })
            .map_err(|e| e.to_string())
    };
    match designcraft_idml::overlay_export::export_over_original(doc, &source.bytes, &source.stories, &import) {
        Ok(out) => Ok((out.bytes, OverlayReport { kept: true, patched_stories: out.patched_stories, warnings: notices(source) })),
        Err(cause) => rewrite(doc, source, &ExportOptions::default(), &cause.to_string()),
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
