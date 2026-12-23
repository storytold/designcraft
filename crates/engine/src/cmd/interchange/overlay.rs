//! Export IDML over the package a document was opened from ([`designcraft_idml::overlay_export`]),
//! or with DesignCraft's own writer when the package can't carry the document as it is now.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use designcraft_doc::{Asset, AssetId, Document, StoryId};
use designcraft_idml::ExportOptions;

use super::{ReadLinks, glyph_char_in, idml_bytes};
use crate::Result;

/// The largest package that is kept with a document.
const MAX_KEPT_BYTES: usize = 256 << 20;

#[cfg(test)]
thread_local! {
    /// A smaller limit for the current test thread, so tests needn't build a 256 MiB package.
    static TEST_MAX_KEPT_BYTES: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(super) fn set_max_kept_bytes_for_test(limit: Option<usize>) {
    TEST_MAX_KEPT_BYTES.with(|l| l.set(limit));
}

fn max_kept_bytes() -> usize {
    #[cfg(test)]
    if let Some(limit) = TEST_MAX_KEPT_BYTES.with(std::cell::Cell::get) {
        return limit;
    }
    MAX_KEPT_BYTES
}

/// The most original-package bytes a session keeps across all its open documents.
const SESSION_BUDGET_BYTES: usize = 512 << 20;

/// What a session may spend on the original packages of its open documents. A package takes its
/// share when it is kept and gives it back when the last handle to it drops (the document closes,
/// or is replaced), so the count can neither be released twice nor leak.
#[derive(Debug)]
pub struct PackageBudget {
    limit: usize,
    held: AtomicUsize,
}

impl PackageBudget {
    pub(crate) fn new(limit: usize) -> Arc<Self> {
        Arc::new(PackageBudget { limit, held: AtomicUsize::new(0) })
    }

    /// The session's budget.
    pub(crate) fn session() -> Arc<Self> {
        Self::new(SESSION_BUDGET_BYTES)
    }

    /// Bytes of kept packages right now.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.held.load(Ordering::Acquire)
    }

    fn reserve(self: &Arc<Self>, bytes: usize) -> Option<Reservation> {
        let mut held = self.held.load(Ordering::Acquire);
        loop {
            let total = held.checked_add(bytes).filter(|total| *total <= self.limit)?;
            match self.held.compare_exchange_weak(held, total, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => break,
                Err(now) => held = now,
            }
        }
        Some(Reservation { budget: Arc::clone(self), bytes })
    }
}

/// A share of a [`PackageBudget`], given back on drop.
#[derive(Debug)]
struct Reservation {
    budget: Arc<PackageBudget>,
    bytes: usize,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.budget.held.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

/// Why a document's original package was not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotKept {
    /// The package alone is over the per-package limit.
    TooLarge,
    /// Keeping it would take the session over its budget for original packages.
    BudgetFull,
}

impl NotKept {
    fn reason(self) -> &'static str {
        match self {
            NotKept::TooLarge => "it is too large",
            NotKept::BudgetFull => "too many large documents are open",
        }
    }

    /// Said when the document opens.
    pub(super) fn open_warning(self) -> String {
        format!("the original package was not kept with the document because {}; exporting IDML will rebuild it rather than patch it", self.reason())
    }
}

/// A document whose original package was not kept: why, and what its export still has to say
/// about how it opened. Only a count is held, never the package or the converter's messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unkept {
    why: NotKept,
    /// For a document converted from an InDesign file, how many warnings the converter gave.
    converter_warnings: Option<usize>,
}

impl Unkept {
    /// Said when the document opens.
    pub(super) fn open_warning(self) -> String {
        self.why.open_warning()
    }
}

/// The IDML package a document was opened from, as it was opened, with the document it gave and
/// what reading it again needs. Comparison uses stand-ins for linked files: they may have changed or gone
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
    /// The share of the session's budget the package holds.
    _reservation: Reservation,
}

impl std::fmt::Debug for OpenedPackage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenedPackage").field("bytes", &self.bytes.len()).finish_non_exhaustive()
    }
}

impl OpenedPackage {
    /// `bytes` are the IDML package (the converted one for an InDesign file, whose conversion
    /// warnings are `indd_warnings`). Not kept when they are too large, or when `budget` can't take them on top of the packages already kept.
    pub(super) fn keep(
        budget: &Arc<PackageBudget>,
        bytes: Vec<u8>,
        indd_warnings: Option<Vec<String>>,
        story_ids: &HashMap<String, StoryId>,
        opened: &Document,
        read_links: ReadLinks,
        previews: HashMap<String, Arc<Vec<u8>>>,
    ) -> std::result::Result<Arc<Self>, Unkept> {
        let unkept = |why| Unkept { why, converter_warnings: indd_warnings.as_ref().map(Vec::len) };
        if bytes.len() > max_kept_bytes() {
            return Err(unkept(NotKept::TooLarge));
        }
        let reservation = budget.reserve(bytes.len()).ok_or_else(|| unkept(NotKept::BudgetFull))?;
        let stories = story_ids.iter().map(|(name, id)| (name.clone(), *id)).collect();
        let opened = opened.clone();
        let (from_indd, converter_warnings) = (indd_warnings.is_some(), indd_warnings.unwrap_or_default());
        Ok(Arc::new(OpenedPackage { bytes, from_indd, converter_warnings, stories, opened, read_links, previews, _reservation: reservation }))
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
/// changed in are copied as they are and text edits and readable linked images are patched in. When anything else changed,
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
        // Glyph bullets are read in the document's fonts, as opening it read them.
        let glyph = |family: &str, style: &str, gid: u32| glyph_char_in(source.opened.font_scope, family, style, gid);
        let mut imported = designcraft_idml::import_idml_linked(bytes, &read, &source.previews, &glyph, &name_file).map_err(|e| e.to_string())?;
        super::drop_default_densities(&mut imported.document);
        merge_as_opened(&mut imported.document, &source.opened);
        Ok(imported)
    };
    match designcraft_idml::overlay_export::export_over_original(doc, &source.opened, &source.bytes, &source.stories, &import) {
        Ok(out) => {
            let mut warnings = notices(source);
            match embed_read_links(doc, source, out.bytes, &mut warnings) {
                Ok(bytes) => Ok((bytes, OverlayReport { kept: true, patched_stories: out.patched_stories, warnings })),
                Err(cause) => rewrite(doc, source, &ExportOptions::default(), cause),
            }
        }
        Err(cause) => rewrite(doc, source, &ExportOptions::default(), &cause.to_string()),
    }
}

/// What the full writer doesn't say: a placed linked file it has nothing to write for is left as
/// a link, whether it went since opening or couldn't be read then (the asset holds no bytes).
/// When embedding, a preview stands in and the writer says so itself.
fn left_as_links(doc: &Document, embed: bool) -> Vec<String> {
    let placed: HashSet<_> = doc.placed_items().into_iter().filter_map(|i| i.graphic().map(|g| g.asset)).collect();
    let mut named = HashSet::new();
    doc.assets
        .values()
        .filter(|a| placed.contains(&a.id) && a.link.is_some())
        .filter(|a| match a.storage {
            designcraft_doc::Storage::Linked if embed => a.output_bytes().is_err(),
            designcraft_doc::Storage::Linked => a.data.load_for_output().is_err(),
            designcraft_doc::Storage::Embedded => a.data.embedded_bytes().is_some_and(|b| b.is_empty()),
        })
        .filter(|a| named.insert(a.name.as_str()))
        .map(|a| unavailable(a))
        .collect()
}

fn unavailable(asset: &Asset) -> String {
    format!("the linked file `{}` is unavailable and was left as a link", asset.name)
}

/// Read the same resolved assets the writer would use. A preview is not the linked file:
/// if the original disappeared, keep the link so it can still be repaired.
fn embed_read_links(
    doc: &Document,
    source: &OpenedPackage,
    bytes: Vec<u8>,
    warnings: &mut Vec<String>,
) -> std::result::Result<Vec<u8>, &'static str> {
    if source.read_links.is_empty() {
        return Ok(bytes);
    }
    let linked: HashMap<_, _> =
        doc.assets.values().filter(|a| a.storage == designcraft_doc::Storage::Linked).filter_map(|a| Some((a.link.as_deref()?, a))).collect();
    let mut files = HashMap::new();
    let mut remaining = 64usize << 20;
    for (uri, (path, _)) in &source.read_links {
        let asset = linked.get(path.as_str()).ok_or("a linked image needs the full writer to be embedded")?;
        let Ok((data, changed)) = asset.data.load_for_output() else {
            warnings.push(unavailable(asset));
            continue;
        };
        if changed {
            warnings.push(format!("the linked file `{}` has changed; the file on disk is used", asset.name));
        }
        remaining = remaining.checked_sub(data.len()).ok_or("embedding large linked images requires a new package")?;
        files.insert(uri.as_str(), data);
    }
    if files.is_empty() {
        return Ok(bytes);
    }
    designcraft_idml::overlay_export::embed_links(&bytes, &files).map_err(|_| "embedding linked images requires a new package")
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
    warnings.push(rebuilt_warning(cause));
    warnings.extend(written);
    warnings.extend(left_as_links(doc, opts.embed_images));
    Ok((bytes, OverlayReport { kept: false, patched_stories: 0, warnings }))
}

/// `doc` written by DesignCraft's IDML writer because its original package was not kept.
pub(super) fn rewrite_not_kept(doc: &Document, unkept: Unkept, opts: &ExportOptions) -> Result<(Vec<u8>, OverlayReport)> {
    let (bytes, written) = idml_bytes(doc, opts)?;
    let mut warnings = conversion_notice(unkept.converter_warnings);
    warnings.push(rebuilt_warning(&format!("it was not kept because {}, so the export is rebuilt rather than patched", unkept.why.reason())));
    warnings.extend(written);
    warnings.extend(left_as_links(doc, opts.embed_images));
    Ok((bytes, OverlayReport { kept: false, patched_stories: 0, warnings }))
}

fn rebuilt_warning(cause: &str) -> String {
    format!(
        "the original IDML package is not preserved ({cause}). DesignCraft wrote a new package: whatever the original holds that DesignCraft doesn't import is not in it"
    )
}

/// What every export of a document opened this way has to say.
fn notices(source: &OpenedPackage) -> Vec<String> {
    conversion_notice(source.from_indd.then_some(source.converter_warnings.len()))
}

/// The notice for a document converted from an InDesign file (`converted` warnings), if it was.
fn conversion_notice(converted: Option<usize>) -> Vec<String> {
    let Some(converted) = converted else {
        return Vec::new();
    };
    let mut notice =
        "this document was converted from an InDesign file: the IDML comes from that conversion, and the InDesign file is not changed".to_string();
    if converted > 0 {
        notice.push_str(&format!(" ({converted} conversion warning(s) from opening it still apply)"));
    }
    vec![notice]
}
