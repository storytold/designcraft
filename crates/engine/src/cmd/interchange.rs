//! Interchange formats: IDML (InDesign Markup Language) import and export, and INDD/INDT
//! import (converted to IDML in memory by indd-utils).
//!
//! A package's linked files are read from where the link points on this computer, then from the
//! link's trailing names beside the package (where a package moved from its author's computer
//! keeps them). Links to other computers and devices are not followed
//! ([`crate::io::document_path`]). Only regular files that hold an image or a graphic format are
//! read, and only up to [`designcraft_doc::asset_data::MAX_LINKED_BYTES`].

use designcraft_doc::Document;
use serde_json::{Value, json};

use super::file::{base64_decode, base64_encode};
use super::{CommandSpec, always, bad, cmd, has_doc, str_param};
use crate::{DocState, EngineError, Result, Session};

mod overlay;

pub use overlay::{OpenedPackage, OverlayReport, PackageBudget, Unkept, export_idml_overlay};

/// Each linked file an open read, by the link that named it → the file it was and its stand-in
/// ([`designcraft_idml::link_stand_in`]).
type ReadLinks = std::collections::HashMap<String, (String, Vec<u8>)>;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "file.exportIdml", "Export IDML…", [], None,
            "{path?, embedImages?: true, rewrite?: false} — writes an IDML package to `path`, or returns {base64} without a path. A document opened from IDML or InDesign is exported over that package while only story text changed and readable linked images can be embedded in place (`original`: {kept, patchedStories}); otherwise, or with `rewrite` or `embedImages: false`, DesignCraft writes a new one and `warnings` says why the original isn't preserved. `warnings` names each image written as a link because the embedded-image limit was reached, and each Bounding Box crop of a PDF that can't be read, written with only its size, and says when hyphenation exceptions are not written and when next or previous page number markers are written as the current page number. An own-file path refuses with onDiskChanged if the disk contents changed, or diskVersionUnavailable when verification is unavailable; use a different path to keep the edits",
            has_doc, export_idml),
        cmd!(noundo "file.openIdml", "Open IDML", [], None,
        "{path | base64, name?, askProfiles?, profiles? (as file.open)} — opens an IDML package, or an InDesign document or template (.indd, .indt: converted to IDML first; its conversion warnings join `warnings`), as a new document (linked images are read next to the file or from its Links/ folder; the fonts in a `Document Fonts` folder beside it load first) → {index, documentFonts, warnings: conversion warnings, package parts missing, font files skipped, GREP styles whose pattern can't compile; colorProfiles, profileQuestions? (as file.open)}",
        always, |s, p| {
            // Refused before anything opens.
            super::edit::profile_choices(p, "file.openIdml", true)?;
            let r = open_idml(s, p)?;
            super::file::open_profiles(s, p, "file.openIdml", r)
        }),
    ]
}

fn export_idml(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.doc()?;
    // A data-merge preview's fill is session state: the unfilled template is exported (as
    // `file.serialize` and the saves write it).
    let doc = st.preview_stash.as_deref().unwrap_or(st.doc.as_ref());
    let opts = designcraft_idml::ExportOptions {
        embed_images: p.get("embedImages").and_then(Value::as_bool).unwrap_or(true),
        ink_densities: idml_ink_densities(doc),
    };
    let rewrite = p.get("rewrite").and_then(Value::as_bool).unwrap_or(false);
    let (bytes, warnings, original) = match (st.source.as_deref(), st.source_not_kept) {
        (Some(source), _) => {
            let (bytes, report) = match (rewrite, opts.embed_images) {
                (false, true) => export_idml_overlay(doc, source)?,
                (true, _) => overlay::rewrite(doc, source, &opts, "a new package was asked for")?,
                (false, false) => overlay::rewrite(doc, source, &opts, "images were to be written as links")?,
            };
            (bytes, report.warnings, Some(json!({"kept": report.kept, "patchedStories": report.patched_stories})))
        }
        (None, Some(unkept)) => {
            let (bytes, report) = overlay::rewrite_not_kept(doc, unkept, &opts)?;
            (bytes, report.warnings, Some(json!({"kept": false, "patchedStories": 0})))
        }
        (None, None) => {
            let (bytes, warnings) = idml_bytes(doc, &opts)?;
            (bytes, warnings, None)
        }
    };
    let mut out = match str_param(p, "path") {
        Some(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let (disk_version, own) = s.write_document_disk_version(path, &bytes)?;
                if own {
                    // The export changes our disk baseline, not the document's saved/dirty state.
                    s.doc_mut()?.disk_version = Some(disk_version);
                }
            }
            json!({"path": path, "bytes": bytes.len()})
        }
        None => json!({"base64": base64_encode(&bytes), "bytes": bytes.len()}),
    };
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    if let Some(original) = original {
        out["original"] = original;
    }
    Ok(out)
}

/// Whether a placement holds an Object Layer Options choice an export can still apply: a graphic
/// whose asset is a PDF. A choice left on an item that is no longer a placed PDF (its link was
/// replaced with another format) is not one, so the package report does not name it.
pub(crate) fn has_applicable_pdf_layer_overrides(doc: &Document) -> bool {
    doc.placed_items().into_iter().any(|it| {
        it.has_pdf_layer_override()
            && it.graphic().and_then(|g| doc.assets.get(&g.asset)).is_some_and(|a| a.data.load().is_ok_and(|b| designcraft_render::is_pdf(&b)))
    })
}

/// What to say when an IDML package is written from the document model although the document was
/// opened from one, so what import didn't read is lost. `wrote` starts the sentence.
pub(crate) fn rewritten_package_warning(st: &crate::DocState, wrote: &str) -> Option<String> {
    (st.source.is_some() || st.source_not_kept.is_some()).then(|| {
        format!("{wrote} a new IDML package. Parts of the original IDML package that DesignCraft cannot import may have been omitted. Use Export IDML to preserve them when possible.")
    })
}

/// Each ink's resolved neutral density by name, as the Ink Manager shows it: the IDML export
/// writes these (the IDML crate can't compute spot defaults from the output colour setup).
pub(crate) fn idml_ink_densities(doc: &Document) -> std::collections::BTreeMap<String, f32> {
    designcraft_pdf::inks::ink_list(doc).into_iter().filter_map(|i| i.neutral_density.map(|d| (i.name, d))).collect()
}

/// Drops imported densities equal to the ink's default as the Ink Manager computes it (through the
/// working CMYK space), which the IDML reader can only approximate for spots not defined in CMYK.
fn drop_default_densities(d: &mut Document) {
    for ink in designcraft_pdf::inks::ink_list(d) {
        let typed = d.inks.settings(&ink.name).and_then(|s| s.neutral_density);
        if let (Some(t), Some(def)) = (typed, ink.default_neutral_density)
            && (t - def).abs() <= 0.0005
        {
            d.inks.set(&ink.name, |s| s.neutral_density = None);
        }
    }
}

/// `doc` as an IDML package, with its placed PDFs' layer choices (as Export IDML and an IDML save
/// write it).
///
/// Each placement gets its own embedded variant so two frames sharing a PDF can
/// choose different layers. The live document and original linked bytes stay untouched.
///
/// Parent-page and anchored placements count too, so a page that inherits the placement does not
/// quietly fall back to the file's defaults. Read and write walks also reach table-cell and
/// note text. Endnote variants are prepared too, but IDML endnote structures/artwork are not
/// serialized yet (see `docs/pdf-layer-visibility.md`).
/// `doc` as an IDML package, with its placed PDFs' layer choices (as Export IDML and an IDML save
/// write it). The warnings also say when buttons and form fields are left out, for a save as much
/// as an export.
pub(crate) fn idml_bytes(doc: &Document, opts: &designcraft_idml::ExportOptions) -> Result<(Vec<u8>, Vec<String>)> {
    // Every IDML write gives inks the densities the Ink Manager shows.
    let with_densities;
    let opts = if opts.ink_densities.is_empty() {
        with_densities = designcraft_idml::ExportOptions { ink_densities: idml_ink_densities(doc), ..opts.clone() };
        &with_densities
    } else {
        opts
    };
    let (doc, unread) = with_recorded_boxes(doc);
    let doc = doc.as_ref();
    let layer_doc = with_pdf_layer_variants(doc, opts.embed_images)?;
    let (bytes, mut warnings) = designcraft_idml::export_idml_report(layer_doc.as_ref().unwrap_or(doc), opts);
    warnings.extend(unread);
    if doc.placed_items().into_iter().any(|it| it.button.is_some() || it.form_field.is_some()) {
        warnings.push("buttons and form fields are not written to IDML".into());
    }
    Ok((bytes, warnings))
}

/// `d` with each Bounding Box crop without a recorded box given the box it is drawn with, in the
/// PDF page's user space ([`designcraft_doc::Asset::pdf_recorded_box`]). Placing a file records
/// it, so these are crops placed before it did. IDML export writes that box as the graphic's
/// `GraphicBounds`, as InDesign does, so the package read back crops to it instead of measuring
/// again or taking bounds that only give a size. Also → a warning for each placed crop whose box
/// can't be found because its PDF can't be read: it is written with only its size.
pub(crate) fn with_recorded_boxes(d: &Document) -> (std::borrow::Cow<'_, Document>, Vec<String>) {
    use designcraft_doc::PdfCrop;
    let placed: std::collections::HashSet<_> = d.placed_items().into_iter().filter_map(|i| i.graphic().map(|g| g.asset)).collect();
    let mut unread = Vec::new();
    let boxes: Vec<_> = d
        .assets
        .values()
        .filter(|a| {
            a.pdf_recorded_box.is_none() && matches!(a.pdf_crop, PdfCrop::ContentVisible | PdfCrop::ContentAll) && a.mime == "application/pdf"
        })
        .filter_map(|a| {
            let found = designcraft_render::shown_box(a)
                .zip(a.data.load().ok())
                .and_then(|(shown, bytes)| designcraft_render::pdf_user_box(&bytes, a.page as usize, shown));
            if found.is_none() && placed.contains(&a.id) {
                unread.push(format!(
                    "image {} is written with only the size of its Bounding Box crop: its PDF can't be read to find where the crop sits on the page, so the package may crop it elsewhere when opened (relink it and export again)",
                    a.name
                ));
            }
            Some((a.id, found?))
        })
        .collect();
    if boxes.is_empty() {
        return (std::borrow::Cow::Borrowed(d), unread);
    }
    let mut out = d.clone();
    for (id, b) in boxes {
        if let Some(a) = out.assets.get_mut(&id) {
            std::sync::Arc::make_mut(a).pdf_recorded_box = Some(b);
        }
    }
    (std::borrow::Cow::Owned(out), unread)
}

fn with_pdf_layer_variants(doc: &Document, embed: bool) -> Result<Option<Document>> {
    let choices: Vec<_> = doc
        .placed_items()
        .into_iter()
        .filter(|it| it.has_pdf_layer_override())
        .filter_map(|it| {
            let asset =
                it.graphic().and_then(|g| doc.assets.get(&g.asset)).filter(|a| a.data.load().is_ok_and(|b| designcraft_render::is_pdf(&b)))?;
            Some((it.id, asset, it.pdf_hidden_layers.clone(), it.pdf_layer_override))
        })
        .collect();
    if choices.is_empty() {
        return Ok(None);
    }
    if !embed {
        return Err(EngineError::Other("PDF layer choices require embedded images in IDML export".into()));
    }
    let mut out = doc.clone();
    let mut variants = std::collections::HashMap::new();
    // Ids should be unique (#1522); placements that still share one reuse a variant only when source and choice agree.
    let mut expected = std::collections::HashMap::new();
    for (id, asset, hidden, overridden) in choices {
        let signature = (asset.id, hidden.clone(), overridden);
        if let Some(previous) = expected.get(&id) {
            if previous != &signature {
                return Err(EngineError::Other(format!("PDF layer choices: placements sharing id {id} have different sources or layer choices")));
            }
            continue;
        }
        expected.insert(id, signature);
        let source = asset.data.load().map_err(|e| EngineError::Other(format!("{}: {e}", asset.name)))?;
        let bytes = designcraft_render::pdf_hide_layers(&source, &hidden)
            .ok_or_else(|| EngineError::Other(format!("{}: PDF layer choices could not be applied", asset.name)))?;
        let mut variant = (**asset).clone();
        variant.id = designcraft_doc::AssetId(out.alloc());
        variant.data = designcraft_doc::AssetData::embedded(bytes);
        variant.set_link(None, None);
        let aid = variant.id;
        out.assets.insert(aid, std::sync::Arc::new(variant));
        variants.insert(id, aid);
    }
    // Anchored objects live in stories, and parent pages outside the document-spread walk, so
    // the choice is cleared where the placement actually is.
    // Count distinct ids, allowing identical duplicated anchors, but check every hit against
    // the original source and choice before rewriting (including placements using defaults).
    let mut reached = std::collections::HashSet::new();
    let mut conflicting_id = None;
    out.update_placed_items(
        |it| variants.contains_key(&it.id),
        |it| {
            reached.insert(it.id);
            if let Some((asset, hidden, overridden)) = expected.get(&it.id)
                && (it.graphic().map(|g| g.asset) != Some(*asset) || &it.pdf_hidden_layers != hidden || it.pdf_layer_override != *overridden)
            {
                conflicting_id = Some(it.id);
                return;
            }
            if let designcraft_doc::Content::Graphic(g) = &mut it.content
                && let Some(aid) = variants.get(&it.id)
            {
                g.asset = *aid;
            }
            it.pdf_layer_override = false;
            it.pdf_hidden_layers.clear();
        },
    );
    if let Some(id) = conflicting_id {
        return Err(EngineError::Other(format!("PDF layer choices: placements sharing id {id} have different sources or layer choices")));
    }
    if reached.len() != variants.len() {
        return Err(EngineError::Other(format!(
            "PDF layer choices could not be applied to every placement (reached {} of {})",
            reached.len(),
            variants.len()
        )));
    }
    Ok(Some(out))
}

/// [`designcraft_idml::import_idml`] with the linked images read through [`crate::io`] from
/// beside `package` (the package's file, if it has one), so the automation read root applies to
/// the paths the package names, and its PDF crops resolved. The graphics read stay embedded: the
/// document is a throwaway one (a book's chapter, a page to place), so its files are not
/// hashed, proxied or kept in the linked-byte store ([`import_idml_linking`] links them).
/// `font_scope` holds the package's Document Fonts ([`super::file::document_fonts`]), 0 for none.
pub(crate) fn import_idml_confined(bytes: &[u8], package: Option<&std::path::Path>, font_scope: u32) -> designcraft_idml::Result<Document> {
    import_idml_confined_report(bytes, package, font_scope).map(|(d, _)| d)
}

/// The warnings an IDML import gave about single stories, for a caller that takes only some of them.
pub(crate) type StoryWarnings = std::collections::HashMap<designcraft_doc::StoryId, Vec<String>>;

/// [`import_idml_confined`] with the warnings about single stories
/// ([`designcraft_idml::Imported::story_warnings`]).
pub(crate) fn import_idml_confined_report(
    bytes: &[u8],
    package: Option<&std::path::Path>,
    font_scope: u32,
) -> designcraft_idml::Result<(Document, StoryWarnings)> {
    let read = |link: &str| -> Option<Vec<u8>> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            read_packaged_link(link, package, designcraft_doc::asset_data::MAX_LINKED_BYTES).map(|(_, data, _)| data)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (link, package);
            None
        }
    };
    let glyph = |family: &str, style: &str, gid: u32| glyph_char_in(font_scope, family, style, gid);
    let imported = designcraft_idml::import_idml_report_with_fonts(bytes, &read, &std::collections::HashMap::new(), &glyph)?;
    let mut d = imported.document;
    resolve_pdf_crops(&mut d, &std::collections::HashMap::new());
    drop_default_densities(&mut d);
    Ok((d, imported.story_warnings))
}

/// [`import_idml_confined_report`] with each graphic read from a file linked to it
/// ([`designcraft_doc::Storage::Linked`]), as opening the package links them.
pub(crate) fn import_idml_linking(bytes: &[u8], package: Option<&std::path::Path>) -> designcraft_idml::Result<(Document, StoryWarnings)> {
    import_within(bytes, package, &std::collections::HashMap::new(), designcraft_doc::asset_data::MAX_LINKED_BYTES, false, 0, None)
        .map(|imported| (imported.document, imported.story_warnings))
}

/// The character that draws glyph `gid` of an available font `family` `style`, for a bullet IDML
/// stores as a glyph (#2620). None when that font isn't available: glyph ids belong to one font
/// file, so neither another style nor a substitute font may stand in. With no style named the
/// bullet is drawn in the paragraph's style, so every style of the family must agree.
pub(crate) fn glyph_char(family: &str, style: &str, gid: u32) -> Option<char> {
    glyph_char_in(0, family, style, gid)
}

/// [`glyph_char`] in the fonts of `scope` too: a package's Document Fonts, loaded before it is
/// imported, so a bullet font it ships finds its glyph.
fn glyph_char_in(scope: u32, family: &str, style: &str, gid: u32) -> Option<char> {
    let fonts = designcraft_fonts::FontDb::global().scoped(scope);
    let in_style = |style: &str| fonts.exact_face(family, style).and_then(|face| face.char_for_glyph(gid));
    if !style.is_empty() {
        return in_style(style);
    }
    let mut found = None;
    for style in fonts.styles(family) {
        let c = in_style(&style)?;
        if found.is_some_and(|f| f != c) {
            return None;
        }
        found = Some(c);
    }
    found
}

/// Import IDML bytes; `package` is the package's file (its folder is where links are looked for).
pub fn import(bytes: &[u8], package: Option<&std::path::Path>) -> Result<Document> {
    import_report(bytes, package).map(|(document, _)| document)
}

/// [`import`], with the problems that did not stop it (parts missing from the package, …).
pub fn import_report(bytes: &[u8], package: Option<&std::path::Path>) -> Result<(Document, Vec<String>)> {
    import_report_with_previews(bytes, package, &std::collections::HashMap::new(), &mut Default::default())
        .map(|(document, warnings, _)| (document, warnings))
}

/// [`import_report`], showing `previews` (graphic `Self` → image) for linked files that can't be
/// read. `read_links` gets those that were ([`ReadLinks`]).
fn import_report_with_previews(
    bytes: &[u8],
    package: Option<&std::path::Path>,
    previews: &std::collections::HashMap<String, std::sync::Arc<Vec<u8>>>,
    read_links: &mut ReadLinks,
) -> Result<(Document, Vec<String>, std::collections::HashMap<String, designcraft_doc::StoryId>)> {
    import_within(bytes, package, previews, designcraft_doc::asset_data::MAX_LINKED_BYTES, false, 0, Some(read_links))
        .map(|imported| (imported.document, imported.warnings, imported.story_ids))
        .map_err(|e| EngineError::Other(e.to_string()))
}

#[cfg(not(target_arch = "wasm32"))]
struct ResolvedFile {
    fingerprint: Option<designcraft_doc::Fingerprint>,
    /// Populated once the first placement of this resolved file is linked, so other pages,
    /// PDF crops, or link spellings of the same file reuse its [`designcraft_doc::SourceKey`],
    /// content hash, and resident store entry instead of reading and hashing the file again.
    linked: Option<(designcraft_doc::AssetData, String)>,
}

/// What [`import_within`] made of a package.
struct Within {
    document: Document,
    warnings: Vec<String>,
    story_ids: std::collections::HashMap<String, designcraft_doc::StoryId>,
    story_warnings: StoryWarnings,
    /// The proxies left for the links worker of the document's state ([`super::native_links::prepare`]).
    pending: Vec<super::native_links::Pending>,
}

/// Import IDML `bytes`, linking each graphic to the file it was read from. With `defer_proxies`
/// a linked graphic's proxy is left for the links worker (`pending`), so a package with many
/// large images opens without decoding each of them first; else it is made here. A graphic whose
/// package preview shows only part of the image keeps its proxy made here even with
/// `defer_proxies`, since the preview stands in only when no proxy can be made. Glyph bullets
/// are looked up in the fonts of `font_scope` too (0: the shared fonts only).
fn import_within(
    bytes: &[u8],
    package: Option<&std::path::Path>,
    previews: &std::collections::HashMap<String, std::sync::Arc<Vec<u8>>>,
    cap: u64,
    defer_proxies: bool,
    font_scope: u32,
    read_links: Option<&mut ReadLinks>,
) -> designcraft_idml::Result<Within> {
    crate::asset_io::install();
    let linked_files = std::cell::RefCell::new(ReadLinks::new());
    let pending = std::cell::RefCell::new(Vec::<super::native_links::Pending>::new());
    #[cfg(target_arch = "wasm32")]
    let _ = defer_proxies;
    #[cfg(not(target_arch = "wasm32"))]
    let resolved_links = std::cell::RefCell::new(std::collections::HashMap::<String, (String, bool)>::new());
    #[cfg(not(target_arch = "wasm32"))]
    let resolved_files = std::cell::RefCell::new(std::collections::HashMap::<String, ResolvedFile>::new());
    #[cfg(not(target_arch = "wasm32"))]
    let crop_sizes =
        std::cell::RefCell::new(std::collections::HashMap::<(designcraft_doc::SourceKey, u32, designcraft_doc::PdfCrop), (f64, f64)>::new());
    #[cfg(target_arch = "wasm32")]
    let _ = cap;
    let read = |link: &str| -> Option<Vec<u8>> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let cached = resolved_links.borrow().get(link).cloned();
            if let Some((path, _)) = cached
                && let Some((data, _)) = resolved_files.borrow().get(&path).and_then(|file| file.linked.as_ref())
                && let Some(bytes) = data.resident()
            {
                resolved_links.borrow_mut().insert(link.to_string(), (path, true));
                // `import_idml_linked`'s `read_link` callback returns an owned `Vec<u8>`, so
                // reusing resident bytes for another placement of the same file makes a
                // short-lived copy (up to `cap`) until `link_asset` drops the embedded buffer.
                return Some((*bytes).clone());
            }
            let (path, data, fingerprint) = read_packaged_link(link, package, cap)?;
            resolved_links.borrow_mut().insert(link.to_string(), (path.clone(), false));
            resolved_files
                .borrow_mut()
                .entry(path)
                .and_modify(|file| file.fingerprint = fingerprint)
                .or_insert(ResolvedFile { fingerprint, linked: None });
            Some(data)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (link, &package);
            None
        }
    };
    let link_asset = |link: &str, asset: &mut designcraft_doc::Asset| {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some((path, from_resident)) = resolved_links.borrow().get(link).cloned() else { return };
            let (fingerprint, existing) = {
                let files = resolved_files.borrow();
                let Some(file) = files.get(&path) else { return };
                (file.fingerprint, file.linked.as_ref().map(|(data, hash)| (data.key(), hash.clone())))
            };
            // Taken before linking moves the bytes out; only an open keeps them.
            if read_links.is_some()
                && let Some(bytes) = asset.data.embedded_bytes()
            {
                linked_files.borrow_mut().entry(link.to_string()).or_insert_with(|| (path.clone(), designcraft_idml::link_stand_in(bytes)));
            }
            // Relocated packages must also use the new path for preflight and link updates.
            asset.set_link(Some(path.clone()), fingerprint);
            // Resolve fixed PDF page boxes while the bytes are still in memory, before linking
            // moves them to external storage.
            let crop_size = (!asset.content_box_pending())
                .then(|| asset.data.embedded_bytes().cloned().and_then(|b| super::file::crop_pdf_from(asset, &b)))
                .flatten();
            let deferred = defer_proxies.then_some(&pending);
            if let Some((data, hash)) = link_read_file_with(asset, package, existing, from_resident, deferred) {
                if let Some(size) = crop_size {
                    crop_sizes.borrow_mut().insert((data.key(), asset.page, asset.pdf_crop), size);
                }
                if let Some(file) = resolved_files.borrow_mut().get_mut(&path)
                    && file.linked.as_ref().map(|(d, _)| d.key()) != Some(data.key())
                {
                    file.linked = Some((data, hash));
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (link, asset);
    };
    let designcraft_idml::Imported { mut document, warnings, story_ids, story_warnings, .. } = designcraft_idml::import_idml_linked(
        bytes,
        &read,
        previews,
        &|family, style, gid| glyph_char_in(font_scope, family, style, gid),
        &link_asset,
    )?;
    if let Some(read_links) = read_links {
        *read_links = linked_files.into_inner();
    }
    #[cfg(not(target_arch = "wasm32"))]
    for asset in document.assets.values_mut() {
        if asset.storage != designcraft_doc::Storage::Linked
            && let Some(link) = asset.link.as_deref()
            && let Some((path, _)) = resolved_links.borrow().get(link).cloned()
        {
            // Embedded graphics sharing a relocated link URI also keep the relocated path.
            let keep_original =
                !std::path::Path::new(link).is_relative() && crate::io::document_path(link, package).is_ok_and(|p| crate::io::is_file(&p));
            if !keep_original {
                let asset = std::sync::Arc::make_mut(asset);
                asset.set_link(Some(path), None);
                asset.proxy = None;
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    resolve_pdf_crops(&mut document, &crop_sizes.borrow());
    drop_default_densities(&mut document);
    #[cfg(target_arch = "wasm32")]
    resolve_pdf_crops(&mut document, &std::collections::HashMap::new());
    #[cfg(not(target_arch = "wasm32"))]
    resolve_packaged_links(&mut document, package);
    Ok(Within { document, warnings, story_ids, story_warnings, pending: pending.into_inner() })
}

/// `asset`, whose embedded bytes were just read from the file its link names, as a linked asset
/// ([`super::links::link_to_file`]), drawn while the file can't be read with a proxy: the
/// document's preview of it when that shows the whole image ([`preview_proxy`],
/// [`shows_whole`]), else one made from the file, else the preview.
#[cfg(all(test, not(target_arch = "wasm32")))]
fn link_read_file(asset: &mut designcraft_doc::Asset, package: Option<&std::path::Path>) {
    let _ = link_read_file_with(asset, package, None, false, None);
}

#[cfg(not(target_arch = "wasm32"))]
fn link_read_file_with(
    asset: &mut designcraft_doc::Asset,
    package: Option<&std::path::Path>,
    existing: Option<(designcraft_doc::SourceKey, String)>,
    from_resident: bool,
    deferred: Option<&std::cell::RefCell<Vec<super::native_links::Pending>>>,
) -> Option<(designcraft_doc::AssetData, String)> {
    let bytes = asset.data.embedded_bytes().cloned()?;
    let path = asset.link.clone()?;
    let preview = asset.proxy.take().and_then(|p| preview_proxy(&p));
    let (whole, fallback) = match preview {
        Some(p) if shows_whole(asset, &bytes, &p) => (Some(p), None),
        p => (None, p),
    };
    let (key, hash) = match existing {
        Some((key, known)) if from_resident => (key, known),
        Some((key, known)) => {
            let current = crate::asset_io::content_hash(&bytes);
            if known == current { (key, known) } else { (designcraft_doc::SourceKey::fresh(), current) }
        }
        None => (designcraft_doc::SourceKey::fresh(), crate::asset_io::content_hash(&bytes)),
    };
    // The fingerprint kept by the read (none for a file just written: its hash tells its bytes).
    let file = super::links::FileLink::of(std::path::Path::new(&path), asset.link_fingerprint);
    match deferred {
        // A partial preview stands in only when no proxy can be made, which is known only once
        // one is tried: that graphic's proxy is made now.
        Some(pending) if fallback.is_none() => {
            if let Some(work) = super::links::link_to_file_deferred(asset, bytes, file, key, hash.clone(), package, whole) {
                let mut pending = pending.borrow_mut();
                // Placements of one file's page share its key and page, and so the proxy made for it.
                if !pending.iter().any(|p| p.same_as(&work)) {
                    pending.push(work);
                }
            }
        }
        _ => {
            super::links::link_to_file_under(asset, bytes, file, key, hash.clone(), package, whole);
            if asset.storage == designcraft_doc::Storage::Linked && asset.proxy.is_none() {
                asset.proxy = fallback;
            }
        }
    }
    (asset.storage == designcraft_doc::Storage::Linked).then(|| (asset.data.clone(), hash))
}

/// A document's stored preview of a linked graphic as a proxy: checked to decode, and made again
/// within the proxy limits ([`designcraft_render::proxy`]) when it is bigger or in another
/// format (a larger one wouldn't be kept by the saved document). `None` when it doesn't decode.
#[cfg(not(target_arch = "wasm32"))]
fn preview_proxy(preview: &designcraft_doc::Proxy) -> Option<designcraft_doc::Proxy> {
    use designcraft_render::proxy::{MAX_BYTES, MAX_SIDE_PX, make_proxy};
    let bytes = preview.data.embedded_bytes()?;
    let mime = designcraft_render::image_mime(bytes);
    let fits = bytes.len() <= MAX_BYTES
        && matches!(mime, "image/jpeg" | "image/png")
        && designcraft_render::image_size(bytes).is_some_and(|(w, h)| w.max(h) <= MAX_SIDE_PX);
    if fits && let Some(pm) = designcraft_render::decode_pixmap(bytes) {
        let pixels = (u32::from(pm.width()), u32::from(pm.height()));
        return Some(designcraft_doc::Proxy { mime: mime.into(), pixels, data: preview.data.clone() });
    }
    let p = make_proxy(bytes, 0)?;
    Some(designcraft_doc::Proxy { mime: p.mime.into(), pixels: p.pixels, data: designcraft_doc::AssetData::embedded(p.data) })
}

/// Whether `preview` shows the whole of `asset`'s image (`bytes`, its file's), as a proxy must:
/// a raster whose preview has the image's proportions. A PDF's preview shows its crop, which may
/// not be the page the proxy stands for, and other files' proportions aren't known here.
#[cfg(not(target_arch = "wasm32"))]
fn shows_whole(asset: &designcraft_doc::Asset, bytes: &[u8], preview: &designcraft_doc::Proxy) -> bool {
    if designcraft_render::is_pdf(bytes) || asset.mime == "application/pdf" {
        return false;
    }
    let Some((w, h)) = designcraft_render::image_size(bytes) else { return false };
    let (pw, ph) = preview.pixels;
    if w == 0 || h == 0 || pw == 0 || ph == 0 {
        return false;
    }
    // Proportions equal but for the preview's rounding to whole pixels.
    let (ratio, preview_ratio) = (f64::from(w) / f64::from(h), f64::from(pw) / f64::from(ph));
    (preview_ratio / ratio - 1.0).abs() <= 1.0 / f64::from(pw) + 1.0 / f64::from(ph) + 0.01
}

/// Placed PDFs read from IDML name their crop (`PDFCrop`): find where each box sits on its page,
/// which the IDML reader can't (it doesn't parse PDFs). The box spans the graphic's
/// `GraphicBounds`; a graphic without bounds takes the box's size. Bounding Box crops interpret
/// the page's drawing to find the box, so they wait for drawing or export ([`designcraft_render::shown_box`],
/// [`with_pdf_boxes`]) unless a graphic needs the box's size now.
fn resolve_pdf_crops(
    d: &mut Document,
    known_sizes: &std::collections::HashMap<(designcraft_doc::SourceKey, u32, designcraft_doc::PdfCrop), (f64, f64)>,
) {
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;

    use designcraft_doc::{AssetId, Content, Item, PdfCrop};
    let mut no_bounds: HashSet<AssetId> = HashSet::new();
    for sp in d.spreads.iter().chain(&d.parents) {
        for it in &sp.items {
            it.walk(&mut |i| {
                if let Content::Graphic(g) = &i.content
                    && !(g.size.0 > 0.0 && g.size.1 > 0.0)
                {
                    no_bounds.insert(g.asset);
                }
            });
        }
    }
    let mut sizes: HashMap<AssetId, (f64, f64)> = HashMap::new();
    for a in d.assets.values_mut() {
        if a.pdf_crop == PdfCrop::Crop || (a.content_box_pending() && !no_bounds.contains(&a.id)) {
            continue;
        }
        if a.pdf_box.is_some() {
            if no_bounds.contains(&a.id)
                && let Some(&size) = known_sizes.get(&(a.data.key(), a.page, a.pdf_crop))
            {
                sizes.insert(a.id, size);
            }
            continue;
        }
        let a = Arc::make_mut(a);
        if let Some(size) = super::file::crop_pdf(a) {
            sizes.insert(a.id, size);
        }
    }
    let no_size = |i: &Item| matches!(&i.content, Content::Graphic(g) if !(g.size.0 > 0.0 && g.size.1 > 0.0) && sizes.contains_key(&g.asset));
    fn fix(it: &mut Arc<Item>, sizes: &HashMap<AssetId, (f64, f64)>, no_size: &dyn Fn(&Item) -> bool) {
        let mut any = false;
        it.walk(&mut |i| any |= no_size(i));
        if !any {
            return;
        }
        let it = Arc::make_mut(it);
        if let Content::Graphic(g) = &mut it.content
            && let Some(size) = sizes.get(&g.asset)
            && !(g.size.0 > 0.0 && g.size.1 > 0.0)
        {
            g.size = *size;
        }
        for k in it.children_mut().into_iter().flatten() {
            fix(k, sizes, no_size);
        }
    }
    if sizes.is_empty() {
        return;
    }
    for sp in d.spreads.iter_mut().chain(d.parents.iter_mut()) {
        for it in &mut Arc::make_mut(sp).items {
            fix(it, &sizes, &no_size);
        }
    }
}

/// `d` with the boxes of its Bounding Box crops measured ([`resolve_pdf_crops`] leaves them for
/// later), for writers that don't render: PDF export places the page by the box.
pub(crate) fn with_pdf_boxes(d: &Document) -> std::borrow::Cow<'_, Document> {
    if !d.assets.values().any(|a| a.content_box_pending()) {
        return std::borrow::Cow::Borrowed(d);
    }
    let mut out = d.clone();
    for a in out.assets.values_mut() {
        if a.content_box_pending() {
            // No usable box: the whole page.
            std::sync::Arc::make_mut(a).pdf_box = designcraft_render::shown_box(a);
        }
    }
    std::borrow::Cow::Owned(out)
}

#[cfg(not(target_arch = "wasm32"))]
const MAX_LINK_PATH_BYTES: usize = 128 * 1024;

/// How many trailing folders of a link are tried beside the opened package.
#[cfg(not(target_arch = "wasm32"))]
const MAX_LINK_SUFFIX_PARTS: usize = 8;

/// The files to try for `link` in the package at `package`: the link itself, then its trailing
/// names beside the package (without a package file, only an absolute link). Each is a path
/// [`crate::io::document_path`] allows.
#[cfg(not(target_arch = "wasm32"))]
fn packaged_link_candidates(link: &str, package: Option<&std::path::Path>) -> Vec<std::path::PathBuf> {
    // Enough for a maximum-length Windows path even with four-byte UTF-8 characters.
    // Bound splitting/allocation for link strings supplied by imported documents.
    if link.len() > MAX_LINK_PATH_BYTES {
        return Vec::new();
    }
    let mut candidates: Vec<std::path::PathBuf> = crate::io::document_path(link, package).into_iter().collect();
    let Some(package) = package else { return candidates };
    // Names relative to the package, resolved beside it.
    let mut beside = |names: &[&str]| {
        if let Ok(path) = crate::io::document_path(&names.join("/"), Some(package))
            && !candidates.contains(&path)
        {
            candidates.push(path);
        }
    };
    // IDML may retain Windows paths even when the package is opened on another platform.
    let parts: Vec<&str> = link.split(['/', '\\']).filter(|part| !part.is_empty()).collect();
    let safe_part = |part: &&str| *part != "." && *part != ".." && !part.contains(':');
    // Packagers can keep subfolders under Links (for example, Links/illustrations/logo.ai).
    // Preserve that suffix instead of flattening every resource to its basename.
    if let Some(index) = parts.iter().rposition(|part| part.eq_ignore_ascii_case("Links")) {
        let suffix = parts.get(index + 1..).unwrap_or_default();
        if !suffix.is_empty() && suffix.iter().all(safe_part) {
            beside(&[&["Links"][..], suffix].concat());
        }
    }
    // A package moved off its author's machine keeps its own subfolders (`/images/logo.png`
    // beside the .idml as `images/logo.png`): try the link's trailing folders, longest first.
    let first = parts.len().saturating_sub(MAX_LINK_SUFFIX_PARTS);
    for start in first..parts.len().saturating_sub(1) {
        if let Some(suffix) = parts.get(start..).filter(|s| s.iter().all(safe_part)) {
            beside(suffix);
        }
    }
    if let Some(name) = parts.last().filter(|part| safe_part(part)) {
        beside(&[name]);
        beside(&["Links", name]);
    }
    candidates
}

/// Bytes an image or a graphic can be placed from (raster formats, PDF, SVG, PSD, EPS).
#[cfg(not(target_arch = "wasm32"))]
fn is_graphic(bytes: &[u8]) -> bool {
    designcraft_images::mime(bytes) != "application/octet-stream" || designcraft_images::is_eps(bytes)
}

/// Embedded images do not call the IDML resource loader. Rebind their missing links
/// beside the opened document too, without replacing their embedded image bytes.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn resolve_packaged_links(document: &mut Document, package: Option<&std::path::Path>) {
    let Some(package) = package else { return };
    for asset in document.assets.values_mut() {
        // Linked storage finds its files itself (`native_links::resolve`).
        if asset.storage == designcraft_doc::Storage::Linked {
            continue;
        }
        let Some(link) = asset.link.as_deref() else { continue };
        if link.len() > MAX_LINK_PATH_BYTES {
            continue;
        }
        if let Ok(path) = crate::io::document_path(link, Some(package))
            && crate::io::is_file(&path)
        {
            // A link relative to the document (what File › Package writes, `Links/logo.png`) is
            // held as the file it names, as every other link is, so preflight and updates find it.
            if std::path::Path::new(link).is_relative() {
                // The same file under its full name: what is kept of it stays.
                let loaded = asset.link_fingerprint;
                std::sync::Arc::make_mut(asset).set_link(Some(path.to_string_lossy().into_owned()), loaded);
            }
            continue;
        }
        let Some(path) = packaged_link_candidates(link, Some(package)).into_iter().find(|p| crate::io::is_file(p)) else { continue };
        // Another file than the link named, found again by name: the bytes weren't read from it.
        // A graphic that follows its file (auto-embedded) keeps the size it recorded with an
        // unverified time, so its status and Update check the found file's bytes against its hash.
        let kept = asset
            .link_fingerprint
            .filter(|_| asset.auto_embedded)
            .map(|f| designcraft_doc::Fingerprint { size: f.size, mtime: super::links::UNVERIFIED_MTIME });
        std::sync::Arc::make_mut(asset).set_link(Some(path.to_string_lossy().into_owned()), kept);
    }
}

/// The first candidate for `link` ([`packaged_link_candidates`]) that is a regular file no larger
/// than `cap` ([`designcraft_doc::asset_data::MAX_LINKED_BYTES`]) holding an image or a graphic,
/// with its path and the size and time to keep with its bytes ([`super::links::loaded_fingerprint`]).
#[cfg(not(target_arch = "wasm32"))]
fn read_packaged_link(link: &str, package: Option<&std::path::Path>, cap: u64) -> Option<(String, Vec<u8>, Option<designcraft_doc::Fingerprint>)> {
    for path in packaged_link_candidates(link, package) {
        if !crate::io::is_file(&path) {
            continue;
        }
        // The version about to be read: one that replaces it during the read (a syncing or
        // network file) has other metadata, and the next Links check compares the bytes.
        let Ok(metadata) = crate::io::metadata(&path) else { continue };
        if metadata.len() > cap {
            continue;
        }
        let before = super::datamerge::fingerprint_from(&metadata);
        // At most one byte over the limit, in case the file grew since.
        let Ok(bytes) = crate::io::read_capped(&path, cap) else { continue };
        if bytes.len() as u64 > cap || !is_graphic(&bytes) {
            continue;
        }
        let loaded = super::links::loaded_fingerprint(Some(before), &bytes);
        return Some((path.to_string_lossy().into_owned(), bytes, loaded));
    }
    None
}

pub(crate) fn open_idml(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(b) = str_param(p, "base64") {
        let name = str_param(p, "name").unwrap_or_default();
        return import_interchange(s, base64_decode(b), None, name.to_string(), without_document_extension(name).to_string());
    }
    let Some(path) = str_param(p, "path") else { return Err(bad("file.openIdml", "missing `path` or `base64`")) };
    #[cfg(not(target_arch = "wasm32"))]
    let stamp = crate::disk_version::FileStamp::of(path);
    #[cfg(not(target_arch = "wasm32"))]
    let b = crate::io::read_file(path).map_err(EngineError::Other)?;
    #[cfg(target_arch = "wasm32")]
    let b: Vec<u8> = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    let disk_version = crate::disk_version::DiskVersion::read(path, &b)?;
    let result = open_idml_file(s, b, path)?;
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Keep the source version even when the save preference leaves the import pathless:
        // an explicit Save As/Copy to that source must not overwrite another writer.
        let st = s.doc_mut()?;
        st.disk_version = Some(disk_version);
        st.saved_stamp = stamp;
    }
    Ok(result)
}

/// Open the IDML or InDesign file at `path`, whose content is `bytes`: titled by its file name,
/// with the fonts in the `Document Fonts` folder beside it.
pub(crate) fn open_idml_file(s: &mut Session, bytes: Vec<u8>, path: &str) -> Result<Value> {
    let pp = std::path::Path::new(path);
    let file = pp.file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().to_string());
    let title = pp.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    import_interchange(s, bytes, Some(pp), file, title)
}

/// Import IDML or InDesign `bytes` named `file` as a new document titled `title`. `package` is
/// the file they were read from, which links resolve against and whose folder's fonts load.
fn import_interchange(s: &mut Session, bytes: Vec<u8>, package: Option<&std::path::Path>, file: String, title: String) -> Result<Value> {
    let mut warnings = Vec::new();
    // InDesign's previews of linked graphics show while their files are missing (graphic `Self` →
    // preview), as InDesign shows them. One preview can stand for any number of graphics: they
    // share its buffer.
    let mut previews = std::collections::HashMap::new();
    let from_indd = is_indd(&file, &bytes);
    let bytes = if from_indd {
        // What the converter can't read still comes over as IDML (#21).
        let conversion = craft_indd::convert(&bytes, &file).map_err(|e| {
            EngineError::Other(format!(
                "can't convert the InDesign file: {e}. In InDesign, choose File ▸ Export… ▸ InDesign Markup (IDML) and open the .idml in DesignCraft."
            ))
        })?;
        warnings.extend(conversion.warnings.iter().map(|w| w.message().to_string()));
        for p in conversion.previews {
            let data = std::sync::Arc::new(p.data);
            for g in p.graphics {
                previews.insert(g, std::sync::Arc::clone(&data));
            }
        }
        conversion.idml
    } else {
        bytes
    };
    open_converted(s, bytes, from_indd, warnings, previews, package, title)
}

/// Opens the IDML `bytes` as a new document: those the converter wrote when `from_indd` (then
/// `warnings` are its warnings, which are all that has spoken so far), or the file itself.
fn open_converted(
    s: &mut Session,
    bytes: Vec<u8>,
    from_indd: bool,
    warnings: Vec<String>,
    previews: std::collections::HashMap<String, std::sync::Arc<Vec<u8>>>,
    package: Option<&std::path::Path>,
    title: String,
) -> Result<Value> {
    let (st, mut result) = idml_state(s, bytes, from_indd.then_some(warnings), previews, package, title, false)?;
    result["index"] = json!(s.add_document(st));
    Ok(result)
}

/// Revert reads the current package with the same story ids, links and fonts as Open.
pub(super) fn idml_state(
    s: &mut Session,
    bytes: Vec<u8>,
    converter_warnings: Option<Vec<String>>,
    previews: std::collections::HashMap<String, std::sync::Arc<Vec<u8>>>,
    package: Option<&std::path::Path>,
    title: String,
    reverting: bool,
) -> Result<(DocState, Value)> {
    let from_indd = converter_warnings.is_some();
    let mut warnings = converter_warnings.clone().unwrap_or_default();
    let mut read_links = std::collections::HashMap::new();
    // The package's fonts first: a bullet stored as a glyph of a font it ships is read from it.
    let (fonts, faces, font_warnings) = match package.and_then(std::path::Path::to_str) {
        Some(path) => super::file::document_fonts(path),
        None => (None, 0, Vec::new()),
    };
    let font_scope = fonts.as_ref().map_or(0, |scope| scope.0);
    let Within { document: mut d, warnings: import_warnings, story_ids, pending, .. } =
        import_within(&bytes, package, &previews, designcraft_doc::asset_data::MAX_LINKED_BYTES, true, font_scope, Some(&mut read_links))
            .map_err(|e| EngineError::Other(e.to_string()))?;
    d.font_scope = font_scope;
    warnings.extend(import_warnings);
    if !title.is_empty() {
        d.title = title;
    }
    warnings.extend(font_warnings);
    warnings.extend(super::style::grep_style_warnings(&d));
    // Only after a successful import can we release the old package's share for its replacement.
    if reverting {
        s.doc_mut()?.source = None;
    }
    let (source, source_not_kept) = match OpenedPackage::keep(&s.package_budget, bytes, converter_warnings, &story_ids, &d, read_links, previews) {
        Ok(package) => (Some(package), None),
        Err(unkept) => {
            warnings.push(unkept.open_warning());
            (None, Some(unkept))
        }
    };
    let warning_items: Vec<Value> = warnings.iter().map(|w| warning_item(&d, &story_ids, w).map_or(Value::Null, |i| json!(i.0))).collect();
    // Saving IDML (Preferences › File Handling): an opened .idml file is the document's file, and
    // Save writes IDML back to it. Anything else starts unsaved, so neither a converted .indd nor a
    // file that isn't named .idml is ever overwritten (nor is any .idml with the native format).
    let path = match s.prefs.save_format {
        crate::SaveFormat::Idml if !from_indd => {
            package.and_then(std::path::Path::to_str).filter(|path| crate::SaveFormat::of_path(path) == crate::SaveFormat::Idml).map(str::to_string)
        }
        _ => None,
    };
    let mut st = DocState::new(d, path);
    st.fonts = fonts;
    st.source = source;
    st.source_not_kept = source_not_kept;
    super::native_links::prepare(&mut st, pending);
    Ok((st, json!({"documentFonts": faces, "warnings": warnings, "warningItems": warning_items})))
}

/// The frame an import warning is about, so it can be shown: the first frame of the story a
/// "story …: …" warning names, by the converter's INDD id (`story 30892`, which it writes to the
/// IDML as `u78ac`) or by its IDML `Self` (`story u78ac`).
fn warning_item(
    d: &Document,
    story_ids: &std::collections::HashMap<String, designcraft_doc::StoryId>,
    warning: &str,
) -> Option<designcraft_doc::ItemId> {
    let name = warning.strip_prefix("story ")?.split([':', ' ']).next()?;
    let self_id = name.parse::<u32>().map_or_else(|_| name.to_string(), |uid| format!("u{uid:x}"));
    d.stories.get(story_ids.get(&self_id)?)?.frames.first().copied()
}

/// An InDesign document or template (.indd, .indt): known by its signature, or by its name when
/// the bytes are neither a recognized DesignCraft document nor IDML. The converter explains
/// unrecognized data with an InDesign extension.
pub(crate) fn is_indd(name: &str, bytes: &[u8]) -> bool {
    craft_file_formats::detect(name, bytes) == Some(craft_file_formats::Format::Indd) && !super::file::is_document(bytes)
}

/// `name` without a trailing .idml, .indd or .indt (any case).
fn without_document_extension(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, ext))
            if matches!(craft_file_formats::from_extension(ext), Some(craft_file_formats::Format::Idml | craft_file_formats::Format::Indd)) =>
        {
            stem
        }
        _ => name,
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// During a data-merge preview, Export IDML (which the web build's Save uses with IDML chosen)
    /// writes the unfilled template, as Save does: the preview's fill is session state.
    #[test]
    fn idml_export_during_a_data_merge_preview_writes_the_template() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": ""})).unwrap();
        let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        s.execute("data.source.select", &json!({"bytes": crate::cmd::base64_encode(b"x\nfilled-record\n"), "name": "d.csv"})).unwrap();
        s.execute("data.placeholder.add", &json!({"field": "x", "story": sid.0, "at": 0})).unwrap();
        s.execute("data.preview", &json!({"record": 1})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "filled-record");
        let b64 = s.execute("file.exportIdml", &json!({})).unwrap()["base64"].as_str().unwrap().to_string();
        let back = designcraft_idml::import_idml(&crate::cmd::base64_decode(&b64)).unwrap();
        assert!(back.stories.values().all(|st| !st.text.contains("filled-record")), "the preview's fill isn't exported");
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "filled-record", "the preview stays on screen");
    }

    /// Opened packages share one session budget: one that doesn't fit isn't kept (the document
    /// opens, and its export is rebuilt and says so), and closing a document gives its share back.
    #[test]
    fn original_packages_share_a_session_budget_that_closing_releases() {
        let mut sample = Session::new();
        sample.execute("file.newSample", &json!({})).unwrap();
        let package = designcraft_idml::export_idml(&sample.doc().unwrap().doc);
        let size = package.len();
        let open = |s: &mut Session| s.execute("file.openIdml", &json!({"base64": base64_encode(&package), "name": "a.idml"})).unwrap();
        let kept = |s: &Session, i: usize| s.docs[i].source.is_some();

        let mut s = Session::new();
        s.package_budget = PackageBudget::new(size + size / 2);
        let opened: Vec<Value> = (0..3).map(|_| open(&mut s)).collect();
        assert!(kept(&s, 0) && !kept(&s, 1) && !kept(&s, 2), "only the first fits");
        assert_eq!(s.package_budget.held(), size);
        assert!(opened[0]["warnings"].as_array().unwrap().is_empty(), "{:?}", opened[0]["warnings"]);
        assert!(opened[1]["warnings"].to_string().contains("too many large documents are open"), "{:?}", opened[1]["warnings"]);

        // A state copied for a guarded command shares the package: no second share is taken or given.
        let copy = s.docs[0].clone_without_history();
        assert_eq!(s.package_budget.held(), size);
        drop(copy);
        assert_eq!(s.package_budget.held(), size);

        // The document whose package wasn't kept still exports a valid package, and says why.
        s.active = Some(1);
        let out = s.execute("file.exportIdml", &json!({})).unwrap();
        let warnings = out["warnings"].to_string();
        assert!(
            warnings.contains("not kept because too many large documents are open") && warnings.contains("rebuilt rather than patched"),
            "{warnings}"
        );
        assert_eq!(out["original"]["kept"], json!(false));
        designcraft_idml::import_idml(&crate::cmd::base64_decode(out["base64"].as_str().unwrap())).unwrap();
        // The one that was kept exports over its package, with no such warning.
        s.active = Some(0);
        let out = s.execute("file.exportIdml", &json!({})).unwrap();
        assert_eq!(out["original"]["kept"], json!(true));
        assert!(out.get("warnings").is_none(), "{out}");

        // Closing the first gives its share back, and a document opened next is kept.
        s.close_document(0);
        assert_eq!(s.package_budget.held(), 0);
        open(&mut s);
        let last = s.docs.len() - 1;
        assert!(kept(&s, last));
        assert_eq!(s.package_budget.held(), size);

        // Closing everything, and closing what is already gone, leaves nothing held.
        while !s.docs.is_empty() {
            s.close_document(0);
        }
        s.close_document(0);
        assert_eq!(s.package_budget.held(), 0, "released once, never below zero");
    }

    /// A converted InDesign file whose package isn't kept (over the per-package limit, or the
    /// session budget is full) still says on export that it came through conversion, and how many
    /// converter warnings still apply, in the words a kept package uses.
    #[test]
    fn export_of_an_unkept_converted_package_keeps_the_conversion_notice() {
        let mut sample = Session::new();
        sample.execute("file.newSample", &json!({})).unwrap();
        let doc = sample.doc().unwrap().doc.as_ref().clone();
        let package = designcraft_idml::export_idml(&doc);
        let opts = designcraft_idml::ExportOptions::default();
        let keep = |budget: &Arc<PackageBudget>, bytes: Vec<u8>, converter: Option<Vec<String>>| {
            OpenedPackage::keep(budget, bytes, converter, &Default::default(), &doc, Default::default(), Default::default())
        };
        let notices_of = |converter: Option<Vec<String>>| {
            let kept = keep(&PackageBudget::new(package.len()), package.clone(), converter).expect("fits");
            overlay::rewrite(&doc, &kept, &opts, "x").unwrap().1.warnings
        };
        let conversion_lines =
            |warnings: &[String]| warnings.iter().filter(|w| w.contains("converted from an InDesign file")).cloned().collect::<Vec<_>>();
        let two = || Some(vec!["a".to_string(), "b".to_string()]);
        for converter in [two(), Some(Vec::new()), None] {
            let want = conversion_lines(&notices_of(converter.clone()));
            assert_eq!(want.len(), usize::from(converter.is_some()));
            let tiny = PackageBudget::new(package.len() - 1);
            let Err(budget_full) = keep(&tiny, package.clone(), converter.clone()) else { panic!("budget is full") };
            overlay::set_max_kept_bytes_for_test(Some(1024));
            let too_large = keep(&PackageBudget::session(), vec![0; 1025], converter.clone());
            overlay::set_max_kept_bytes_for_test(None);
            let Err(too_large) = too_large else { panic!("too large") };
            for why in [budget_full, too_large] {
                let (_, report) = overlay::rewrite_not_kept(&doc, why, &opts).unwrap();
                assert_eq!(conversion_lines(&report.warnings), want, "{:?}", report.warnings);
                assert!(report.warnings.iter().any(|w| w.contains("not kept because")), "{:?}", report.warnings);
            }
            assert_eq!(tiny.held(), 0);
        }
        assert!(conversion_lines(&notices_of(two())).iter().all(|w| w.contains("(2 conversion warning(s) from opening it still apply)")));
    }

    /// A document whose package wasn't kept is always rebuilt: a placed linked file that is gone
    /// is named then too.
    #[test]
    fn export_of_an_unkept_package_names_a_linked_file_that_is_gone() {
        let dir = std::env::temp_dir().join(format!("dc-idml-unkept-gone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let image = dir.join("logo.png");
        let png = designcraft_render::Rendered { width: 2, height: 2, pixels: vec![200; 16] }.to_png();
        std::fs::write(&image, png).unwrap();
        let mut s = Session::new();
        s.execute("file.newSample", &json!({})).unwrap();
        s.execute("file.place", &json!({"path": image, "x": 0, "y": 0, "width": 72})).unwrap();
        let file = dir.join("in.idml");
        s.execute("file.exportIdml", &json!({"path": file, "embedImages": false})).unwrap();
        overlay::set_max_kept_bytes_for_test(Some(1));
        let mut s = Session::new();
        let opened = s.execute("file.open", &json!({"path": file}));
        overlay::set_max_kept_bytes_for_test(None);
        opened.unwrap();
        std::fs::remove_file(&image).unwrap();
        let result = s.execute("file.exportIdml", &json!({})).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let warnings = result["warnings"].to_string();
        assert!(warnings.contains("not kept because"), "{warnings}");
        assert_eq!(warnings.matches("the linked file `logo.png` is unavailable and was left as a link").count(), 1, "{warnings}");
    }

    /// What opening does after conversion, with a stand-in for the converter: the package is kept
    /// or not, and what is kept or said at export is the same for a kept and an unkept package.
    #[test]
    fn opening_converted_bytes_keeps_the_conversion_notice_whether_or_not_the_package_is() {
        let mut sample = Session::new();
        sample.execute("file.newSample", &json!({})).unwrap();
        let package = designcraft_idml::export_idml(&sample.doc().unwrap().doc);
        let size = package.len();
        let two = || vec!["first".to_string(), "second".to_string()];
        let notice = |tail: &str| {
            format!(
                "this document was converted from an InDesign file: the IDML comes from that conversion, and the InDesign file is not changed{tail}"
            )
        };
        let rebuilt = |why: &str| {
            format!(
                "the original IDML package is not preserved (it was not kept because {why}, so the export is rebuilt rather than patched). DesignCraft wrote a new package: whatever the original holds that DesignCraft doesn't import is not in it"
            )
        };
        let kept_rebuilt = "the original IDML package is not preserved (a new package was asked for). DesignCraft wrote a new package: whatever the original holds that DesignCraft doesn't import is not in it";
        // (bytes, budget, from_indd, converter warnings, kept, export warnings)
        let cases: Vec<(&str, Vec<u8>, usize, bool, Vec<String>, bool, Vec<String>)> = vec![
            ("kept", package.clone(), size, true, two(), true, vec![notice(" (2 conversion warning(s) from opening it still apply)")]),
            (
                "budget full",
                package.clone(),
                size - 1,
                true,
                two(),
                false,
                vec![notice(" (2 conversion warning(s) from opening it still apply)"), rebuilt("too many large documents are open")],
            ),
            (
                "too large",
                package.clone(),
                size * 4,
                true,
                two(),
                false,
                vec![notice(" (2 conversion warning(s) from opening it still apply)"), rebuilt("it is too large")],
            ),
            ("no warnings, kept", package.clone(), size, true, vec![], true, vec![notice("")]),
            (
                "no warnings, budget full",
                package.clone(),
                size - 1,
                true,
                vec![],
                false,
                vec![notice(""), rebuilt("too many large documents are open")],
            ),
            ("plain idml, kept", package.clone(), size, false, vec![], true, vec![]),
            ("plain idml, budget full", package.clone(), size - 1, false, vec![], false, vec![rebuilt("too many large documents are open")]),
        ];
        for (name, bytes, budget, from_indd, converter, kept, want) in cases {
            let mut s = Session::new();
            s.package_budget = PackageBudget::new(budget);
            // The limit is the package's own size less one for the case that is over it.
            overlay::set_max_kept_bytes_for_test((name == "too large").then_some(size - 1));
            let opened = open_converted(&mut s, bytes, from_indd, converter, Default::default(), None, String::new());
            overlay::set_max_kept_bytes_for_test(None);
            let opened = opened.unwrap();
            let st = &s.docs[opened["index"].as_u64().unwrap() as usize];
            assert_eq!((st.source.is_some(), st.source_not_kept.is_none()), (kept, kept), "{name}");
            // A document opened this way exports over a package only when that package was kept.
            let out = s.execute("file.exportIdml", &json!({"rewrite": true})).unwrap();
            let strings = |v: &Value| {
                v.get("warnings").map_or(vec![], |w| w.as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect::<Vec<_>>())
            };
            let warnings = strings(&out);
            let mut want = want;
            if kept {
                want.push(kept_rebuilt.to_string());
            }
            // Unkept documents say why before the writer's own warnings, which this sample has none of.
            assert_eq!(warnings, want, "{name}");
            let again = s.execute("file.exportIdml", &json!({"rewrite": true})).unwrap();
            assert_eq!(strings(&again), warnings, "{name}: a second export says the same");
            if kept {
                let plain = s.execute("file.exportIdml", &json!({})).unwrap();
                assert_eq!(plain["original"]["kept"], json!(true), "{name}");
                let said = strings(&plain);
                assert_eq!(said, want[..want.len() - 1], "{name}");
            }
            drop(s);
        }
    }

    fn linked_idml(link: &str, embed_images: bool) -> Result<(Vec<u8>, Vec<u8>)> {
        let png = designcraft_render::Rendered { width: 2, height: 2, pixels: vec![255; 16] }.to_png();
        let mut session = Session::new();
        session.execute("file.new", &json!({}))?;
        session.execute("file.place", &json!({"base64": base64_encode(&png), "name": "logo.png"}))?;
        session.edit(|doc, _| {
            let asset = doc.assets.values_mut().next().ok_or_else(|| bad("fixture", "missing graphic"))?;
            Arc::make_mut(asset).link = Some(link.into());
            Ok(Value::Null)
        })?;
        let bytes = designcraft_idml::export_idml_with(&session.doc()?.doc, &designcraft_idml::ExportOptions { embed_images, ..Default::default() });
        Ok((bytes, png))
    }

    /// A bullet InDesign stores as a glyph of a font (`GlyphWithFont`) opens as the character
    /// that draws that glyph in the font, which a Webdings arrow needs (#2620).
    #[test]
    fn a_glyph_bullet_opens_as_the_character_of_that_glyph() {
        let gid = designcraft_fonts::FontDb::global().face("Source Serif 4", "Regular").glyph_for('§');
        assert_ne!(gid, 0);
        let (d, warnings) = import_report(&with_glyph_bullet("Source Serif 4", gid).unwrap(), None).unwrap();
        let (p, _) = d.styles.resolve_para_style("Arrow");
        assert_eq!((p.bullet_char.as_str(), p.bullet_font.as_str()), ("§", "Source Serif 4"));
        assert!(!warnings.iter().any(|w| w.contains("bullet glyph")), "{warnings:?}");
    }

    /// A glyph bullet in a font the package ships in its Document Fonts folder, and that isn't
    /// installed, opens as the font's character: the folder's fonts are loaded before the import.
    #[test]
    fn a_glyph_bullet_finds_its_font_in_the_packages_document_fonts() {
        let family = "DC Packaged Arrows";
        let gid = designcraft_fonts::FontDb::global().face("Source Sans 3", "Regular").glyph_for('X');
        assert_ne!(gid, 0);
        let font = designcraft_fonts::testing::font_mapping(family, &[('➔', 'X')]).unwrap();
        let dir = std::env::temp_dir().join(format!("dc-idml-packaged-bullet-font-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(designcraft_fonts::DOCUMENT_FONTS_FOLDER)).unwrap();
        std::fs::write(dir.join(designcraft_fonts::DOCUMENT_FONTS_FOLDER).join("arrows.ttf"), font).unwrap();
        let package = dir.join("x.idml");
        std::fs::write(&package, with_glyph_bullet(family, gid).unwrap()).unwrap();

        let mut s = Session::new();
        s.execute("file.openIdml", &json!({"path": package.to_string_lossy()})).unwrap();
        let (p, _) = s.doc().unwrap().doc.styles.resolve_para_style("Arrow");
        assert_eq!((p.bullet_char.as_str(), p.bullet_font.as_str()), ("➔", family));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Editing text in such a package still patches the original: the export reads the bullet in
    /// the document's fonts, as opening it did.
    #[test]
    fn a_packaged_font_bullet_does_not_stop_the_original_package_being_patched() {
        let family = "DC Packaged Patch Arrows";
        let gid = designcraft_fonts::FontDb::global().face("Source Sans 3", "Regular").glyph_for('X');
        let font = designcraft_fonts::testing::font_mapping(family, &[('➔', 'X')]).unwrap();
        let dir = std::env::temp_dir().join(format!("dc-idml-packaged-bullet-patch-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(designcraft_fonts::DOCUMENT_FONTS_FOLDER)).unwrap();
        std::fs::write(dir.join(designcraft_fonts::DOCUMENT_FONTS_FOLDER).join("arrows.ttf"), font).unwrap();
        let package = dir.join("x.idml");
        std::fs::write(&package, with_glyph_bullet(family, gid).unwrap()).unwrap();

        let mut s = Session::new();
        s.execute("file.openIdml", &json!({"path": package.to_string_lossy()})).unwrap();
        let story = s.doc().unwrap().doc.stories.keys().next().unwrap().0;
        s.execute("story.replaceRange", &json!({"story": story, "start": 0, "end": 0, "text": "New "})).unwrap();
        let out = s.execute("file.exportIdml", &json!({})).unwrap();
        assert_eq!(out["original"]["kept"], true, "{}", out["warnings"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A new document's IDML with a paragraph style "Arrow" whose bullet is glyph `gid` of
    /// `family` (Regular), as InDesign stores a bullet from a symbol font.
    fn with_glyph_bullet(family: &str, gid: u32) -> std::result::Result<Vec<u8>, Box<dyn std::error::Error>> {
        use std::io::{Read, Write};
        let mut session = Session::new();
        session.execute("file.new", &json!({}))?;
        session.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text"}))?;
        let story = session.doc()?.doc.stories.keys().next().map(|id| id.0).ok_or("no story")?;
        session.execute("story.replaceRange", &json!({"story": story, "start": 0, "end": 0, "text": "item"}))?;
        let idml = designcraft_idml::export_idml(&session.doc()?.doc);
        let style = format!(
            r#"<ParagraphStyle Self="ParagraphStyle/Arrow" Name="Arrow" BulletsAndNumberingListType="BulletList"><Properties><BulletChar BulletCharacterType="GlyphWithFont" BulletCharacterValue="{gid}"/><BulletsFont type="string">{family}</BulletsFont><BulletsFontStyle type="string">Regular</BulletsFontStyle></Properties></ParagraphStyle></RootParagraphStyleGroup>"#
        );
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(idml))?;
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for i in 0..zip.len() {
            let mut f = zip.by_index(i)?;
            let mut part = String::new();
            f.read_to_string(&mut part)?;
            let name = f.name()?.to_string();
            if name == "Resources/Styles.xml" {
                assert!(part.contains("</RootParagraphStyleGroup>"));
                part = part.replace("</RootParagraphStyleGroup>", &style);
            }
            // A package's first entry is its type, stored as it is.
            let method = if name == "mimetype" { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
            out.start_file(name, zip::write::SimpleFileOptions::default().compression_method(method))?;
            out.write_all(part.as_bytes())?;
        }
        Ok(out.finish()?.into_inner())
    }

    #[test]
    fn story_warnings_point_at_the_story_frame() {
        let mut session = Session::new();
        session.execute("file.new", &json!({})).unwrap();
        session.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text"})).unwrap();
        let idml = designcraft_idml::export_idml_with(
            &session.doc().unwrap().doc,
            &designcraft_idml::ExportOptions { embed_images: true, ..Default::default() },
        );
        let (d, _, story_ids) = import_report_with_previews(&idml, None, &std::collections::HashMap::new(), &mut Default::default()).unwrap();
        let (self_id, sid) = story_ids.iter().find(|(_, sid)| d.stories.get(sid).is_some_and(|s| !s.frames.is_empty())).unwrap();
        let frame = d.stories[sid].frames[0];
        assert_eq!(warning_item(&d, &story_ids, &format!("story {self_id}: something")), Some(frame));
        // The INDD converter names stories by their number, which it writes as `u` + hex.
        if let Some(uid) = self_id.strip_prefix('u').and_then(|h| u32::from_str_radix(h, 16).ok()) {
            assert_eq!(warning_item(&d, &story_ids, &format!("story {uid}: text orientation of its frames is not known")), Some(frame));
        }
        assert_eq!(warning_item(&d, &story_ids, "story 999999999: unknown"), None);
        assert_eq!(warning_item(&d, &story_ids, "a table of 2 rows was read as 1"), None);
    }

    #[test]
    fn opens_nested_packaged_links_from_a_different_computer() {
        let dir = std::env::temp_dir().join(format!("dc-idml-nested-links-{}", std::process::id()));
        let path = dir.join("Links").join("illustrations").join("logo.png");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let (idml, png) = linked_idml("C:\\original-computer\\project\\Links\\illustrations\\logo.png", false).unwrap();
        std::fs::write(&path, &png).unwrap();
        // Not written just now: its size and time can vouch for the imported bytes.
        let earlier = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(earlier).unwrap();
        std::fs::write(dir.join("logo.png"), b"a different file with the same basename").unwrap();

        let doc = import(&idml, Some(&dir.join("x.idml"))).unwrap();
        let asset = doc.assets.values().next().unwrap();
        assert_eq!(*asset.data.resident().unwrap(), png, "the packaged graphic must render even when its author-machine path no longer exists");
        let resolved = std::path::absolute(&path).unwrap();
        assert_eq!(asset.link.as_deref(), resolved.to_str(), "remember the resolved link so update and preflight use the packaged file");
        let expected = super::super::datamerge::fingerprint_from(&std::fs::metadata(&path).unwrap());
        assert_eq!(asset.link_fingerprint, Some(expected), "remember the same version of the file whose bytes were imported");
        assert_eq!(super::super::links::status_cached(asset, None, &mut Default::default()), "ok");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn opens_links_from_a_subfolder_beside_the_package() {
        let dir = std::env::temp_dir().join(format!("dc-idml-subfolder-links-{}", std::process::id()));
        let path = dir.join("images").join("logo.png");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // The author's absolute `/images/…` does not exist here; `images/` beside the .idml does.
        let (idml, png) = linked_idml("/images/logo.png", false).unwrap();
        std::fs::write(&path, &png).unwrap();

        let doc = import(&idml, Some(&dir.join("x.idml"))).unwrap();
        let asset = doc.assets.values().next().unwrap();
        assert_eq!(*asset.data.resident().unwrap(), png);
        assert_eq!(asset.link.as_deref(), std::path::absolute(&path).unwrap().to_str());
        assert_eq!(super::super::links::status_cached(asset, None, &mut Default::default()), "ok");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn remembers_flat_packaged_link_location() {
        let dir = std::env::temp_dir().join(format!("dc-idml-flat-links-{}", std::process::id()));
        let path = dir.join("Links").join("logo.png");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let (idml, png) = linked_idml("/original-computer/project/logo.png", false).unwrap();
        std::fs::write(&path, &png).unwrap();

        let doc = import(&idml, Some(&dir.join("x.idml"))).unwrap();
        let asset = doc.assets.values().next().unwrap();
        assert_eq!(*asset.data.resident().unwrap(), png);
        assert_eq!(asset.link.as_deref(), std::path::absolute(&path).unwrap().to_str());
        assert_eq!(super::super::links::status_cached(asset, None, &mut Default::default()), "ok");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_link_that_resolves_imports_as_a_linked_asset() {
        let dir = std::env::temp_dir().join(format!("dc-idml-linked-import-{}", std::process::id()));
        let path = dir.join("Links").join("logo.png");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let (idml, png) = linked_idml("/original-computer/project/logo.png", false).unwrap();
        std::fs::write(&path, &png).unwrap();

        let doc = import(&idml, Some(&dir.join("x.idml"))).unwrap();
        let asset = doc.assets.values().next().unwrap();
        assert_eq!(asset.storage, designcraft_doc::Storage::Linked);
        assert!(asset.data.embedded_bytes().is_none(), "no embedded original");
        assert!(asset.data.is_linked() && asset.data.resident().is_some(), "the bytes read are resident for the first draw");
        assert_eq!(asset.link_hash.as_deref(), Some(crate::asset_io::content_hash(&png).as_str()));
        assert_eq!(asset.link_relative.as_deref(), Some("Links/logo.png"));
        assert!(asset.proxy.is_some(), "a proxy made from the file");
        assert_eq!(asset.data.load().ok().map(|b| (*b).clone()), Some(png));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Opening a package leaves its linked graphics' proxies to the links worker, so a book with
    /// hundreds of large images opens without decoding each of them first. The proxy still comes.
    #[test]
    fn opening_a_package_makes_its_proxies_in_the_background() {
        let dir = std::env::temp_dir().join(format!("dc-idml-deferred-proxy-{}", std::process::id()));
        let path = dir.join("Links").join("logo.png");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let (idml, png) = linked_idml("/original-computer/project/logo.png", false).unwrap();
        std::fs::write(&path, &png).unwrap();
        let package = dir.join("x.idml");
        std::fs::write(&package, &idml).unwrap();

        let mut s = Session::new();
        s.execute("file.openIdml", &json!({"path": package.to_string_lossy()})).unwrap();
        let has_proxy = |s: &Session| {
            let asset = s.doc().unwrap().doc.assets.values().next().cloned().unwrap();
            assert_eq!(asset.storage, designcraft_doc::Storage::Linked);
            asset.proxy.is_some()
        };
        assert!(!has_proxy(&s), "the open didn't make the proxy");
        crate::cmd::native_links::wait(&mut s);
        assert!(has_proxy(&s), "the worker's proxy is added");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A document's stored preview stands in for a linked file only when it decodes and shows
    /// the whole image, within the proxy limits (made again when bigger); otherwise the proxy is
    /// made from the file.
    #[test]
    fn a_stored_preview_is_the_proxy_only_when_it_decodes_and_shows_the_whole_image() {
        use designcraft_render::proxy::{MAX_BYTES, MAX_SIDE_PX};
        let dir = std::env::temp_dir().join(format!("dc-idml-previews-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("photo.png");
        let png = |width: u32, height: u32| designcraft_render::Rendered { width, height, pixels: vec![255; (width * height * 4) as usize] }.to_png();
        let original = png(400, 200);
        std::fs::write(&path, &original).unwrap();
        let linked_with = |preview: Vec<u8>| {
            let mut a = designcraft_doc::Asset {
                name: "photo.png".into(),
                mime: "image/png".into(),
                link: Some(path.to_str().unwrap().into()),
                data: designcraft_doc::AssetData::embedded(original.clone()),
                pixels: Some((400, 200)),
                proxy: Some(designcraft_doc::Proxy { mime: "image/png".into(), pixels: (1, 1), data: designcraft_doc::AssetData::embedded(preview) }),
                ..Default::default()
            };
            link_read_file(&mut a, None);
            assert_eq!(a.storage, designcraft_doc::Storage::Linked);
            let proxy = a.proxy.expect("a proxy");
            let bytes = proxy.data.embedded_bytes().expect("embedded").clone();
            let pm = designcraft_render::decode_pixmap(&bytes).expect("the proxy decodes");
            assert_eq!((u32::from(pm.width()), u32::from(pm.height())), proxy.pixels);
            assert!(bytes.len() <= MAX_BYTES && proxy.pixels.0.max(proxy.pixels.1) <= MAX_SIDE_PX);
            (proxy.pixels, bytes)
        };
        let small = png(100, 50);
        assert_eq!(linked_with(small.clone()), ((100, 50), Arc::new(small)), "kept as it is");
        assert_eq!(linked_with(png(2048, 1024)).0, (1024, 512), "made again within the limits");
        assert_eq!(linked_with(png(100, 100)).0, (400, 200), "a crop of the image: made from the file");
        assert_eq!(linked_with(b"not an image".to_vec()).0, (400, 200), "undecodable: made from the file");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// With the proxies left for the links worker, a graphic's own preview decides what is left:
    /// none when a preview shows the whole image, and none when it shows only part of it (its
    /// proxy is made then, since the preview stands in only when no proxy can be made). Placements
    /// of one page of a file share one piece of work; another page of it is its own.
    #[test]
    fn deferred_proxies_follow_the_preview_and_share_a_page() {
        let dir = std::env::temp_dir().join(format!("dc-idml-deferred-previews-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("photo.png");
        let png = |width: u32, height: u32| designcraft_render::Rendered { width, height, pixels: vec![255; (width * height * 4) as usize] }.to_png();
        let original = png(400, 200);
        std::fs::write(&path, &original).unwrap();
        let graphic = |preview: Option<Vec<u8>>, page: u32| designcraft_doc::Asset {
            name: "photo.png".into(),
            mime: "image/png".into(),
            link: Some(path.to_str().unwrap().into()),
            data: designcraft_doc::AssetData::embedded(original.clone()),
            pixels: Some((400, 200)),
            page,
            proxy: preview.map(|p| designcraft_doc::Proxy {
                mime: "image/png".into(),
                pixels: (1, 1),
                data: designcraft_doc::AssetData::embedded(p),
            }),
            ..Default::default()
        };
        let link = |mut a: designcraft_doc::Asset, existing, pending: &std::cell::RefCell<Vec<super::super::native_links::Pending>>| {
            let known = link_read_file_with(&mut a, None, existing, true, Some(pending));
            (a, known.unwrap())
        };

        let pending = std::cell::RefCell::new(Vec::new());
        let (whole, _) = link(graphic(Some(png(100, 50)), 0), None, &pending);
        assert!(pending.borrow().is_empty(), "a preview of the whole image stands in: nothing is left");
        assert_eq!(whole.proxy.map(|p| p.pixels), Some((100, 50)));

        let (partial, _) = link(graphic(Some(png(100, 100)), 0), None, &pending);
        assert!(pending.borrow().is_empty(), "a partial preview leaves nothing to the worker");
        assert_eq!(partial.proxy.map(|p| p.pixels), Some((400, 200)), "its proxy is made from the file during the import");

        let (first, (data, hash)) = link(graphic(None, 0), None, &pending);
        assert!(first.proxy.is_none());
        assert_eq!(pending.borrow().len(), 1, "no preview: the proxy is left for the worker");
        let shared = Some((data.key(), hash));
        let (_, _) = link(graphic(None, 0), shared.clone(), &pending);
        assert_eq!(pending.borrow().len(), 1, "two placements of one page share one piece of work");
        let (_, _) = link(graphic(None, 1), shared, &pending);
        assert_eq!(pending.borrow().len(), 2, "another page of the file has its own");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_link_that_does_not_resolve_keeps_its_path_for_relink() {
        let (idml, _) = linked_idml("/original-computer/project/logo.png", false).unwrap();
        let doc = import(&idml, None).unwrap();
        let asset = doc.assets.values().next().unwrap();
        assert_eq!(asset.storage, designcraft_doc::Storage::Embedded);
        assert_eq!(asset.link.as_deref(), Some("/original-computer/project/logo.png"));
        assert!(asset.data.embedded_bytes().is_some_and(|b| b.is_empty()) && asset.link_hash.is_none());
    }

    #[test]
    fn a_graphic_embedded_in_the_idml_stays_embedded_beside_its_file() {
        let dir = std::env::temp_dir().join(format!("dc-idml-embedded-stays-{}", std::process::id()));
        let path = dir.join("logo.png");
        std::fs::create_dir_all(&dir).unwrap();
        let (idml, png) = linked_idml(path.to_str().unwrap(), true).unwrap();
        std::fs::write(&path, &png).unwrap();
        let doc = import(&idml, Some(&dir.join("x.idml"))).unwrap();
        let asset = doc.assets.values().next().unwrap();
        assert_eq!(asset.storage, designcraft_doc::Storage::Embedded);
        assert_eq!(asset.data.embedded_bytes().map(|b| (**b).clone()), Some(png));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn embedded_link_resolution_preserves_originals_and_image_bytes() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("dc-embedded-links-{}-{nonce}", std::process::id()));
        let original = dir.join("original").join("logo.png");
        let package = dir.join("package");
        let copy = package.join("Links").join("logo.png");
        std::fs::create_dir_all(original.parent().unwrap()).unwrap();
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        let (idml, png) = linked_idml(original.to_str().unwrap(), true).unwrap();
        std::fs::write(&original, b"modified original").unwrap();
        std::fs::write(&copy, &png).unwrap();
        let doc = import(&idml, Some(&package.join("x.idml"))).unwrap();
        let asset = doc.assets.values().next().unwrap();
        assert_eq!(std::path::Path::new(asset.link.as_deref().unwrap()), original.as_path(), "an existing original stays authoritative");
        assert_eq!(**asset.data.embedded_bytes().unwrap(), png);
        assert_eq!(super::super::links::status_cached(asset, None, &mut Default::default()), "modified");

        std::fs::remove_file(&original).unwrap();
        std::fs::write(&copy, b"modified packaged copy").unwrap();
        let doc = import(&idml, Some(&package.join("x.idml"))).unwrap();
        let asset = doc.assets.values().next().unwrap();
        assert_eq!(asset.link.as_deref(), copy.to_str());
        assert_eq!(**asset.data.embedded_bytes().unwrap(), png, "rebinding must not replace embedded pixels");
        assert_eq!(super::super::links::status_cached(asset, None, &mut Default::default()), "modified");

        std::fs::remove_file(&copy).unwrap();
        let packaged = package.join("x.idml");
        for folder in [Some(packaged.as_path()), None] {
            let doc = import(&idml, folder).unwrap();
            let asset = doc.assets.values().next().unwrap();
            assert_eq!(std::path::Path::new(asset.link.as_deref().unwrap()), original.as_path(), "keep a missing link when there is no candidate");
            assert_eq!(**asset.data.embedded_bytes().unwrap(), png);
            assert_eq!(super::super::links::status_cached(asset, None, &mut Default::default()), "missing");
        }
        let oversized = "a/".repeat(MAX_LINK_PATH_BYTES);
        assert!(packaged_link_candidates(&oversized, Some(&packaged)).is_empty());
        let mut doc = import(&idml, None).unwrap();
        Arc::make_mut(doc.assets.values_mut().next().unwrap()).link = Some(oversized.clone());
        resolve_packaged_links(&mut doc, Some(&packaged));
        let asset = doc.assets.values().next().unwrap();
        assert_eq!(asset.link.as_deref(), Some(oversized.as_str()));
        assert_eq!(**asset.data.embedded_bytes().unwrap(), png);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_local_graphic_files_are_read_from_links() {
        let base = std::env::temp_dir().join(format!("dc-idml-link-reach-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (dir, outside) = (base.join("package"), base.join("outside"));
        std::fs::create_dir_all(dir.join("Links")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let package = dir.join("x.idml");
        let png = designcraft_render::Rendered { width: 2, height: 2, pixels: vec![255; 16] }.to_png();
        std::fs::write(dir.join("Links").join("notes.png"), b"not an image").unwrap();
        std::fs::write(outside.join("notes.txt"), b"not an image").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/dev/zero", dir.join("Links").join("zero.png")).unwrap();
            std::os::unix::fs::symlink("/dev/zero", outside.join("zero.png")).unwrap();
        }
        let (text, zero) = (outside.join("notes.txt"), outside.join("zero.png"));
        let links = [
            r"\\192.0.2.1\share\x.png",
            "file://192.0.2.1/s/x.png",
            text.to_str().unwrap(),
            zero.to_str().unwrap(),
            "/dev/zero",
            "Links/zero.png",
            "Links/notes.png",
        ];
        for link in links {
            let (idml, _) = linked_idml(link, false).unwrap();
            let (doc, seen) = crate::io::touched(|| import(&idml, Some(&package)).unwrap());
            // Beside the package, and the link itself where it is on this computer (on Windows,
            // `/dev/zero` is `\dev\zero` on the package's drive).
            let itself = crate::io::document_path(link, Some(&package)).ok();
            assert!(seen.iter().all(|p| p.starts_with(&dir) || itself.as_ref() == Some(p)), "{link}: {seen:?}");
            let asset = doc.assets.values().next().unwrap();
            assert!(asset.data.is_empty(), "{link}");
            assert_eq!(super::super::links::status_cached(asset, None, &mut Default::default()), "missing", "{link}");
        }
        // An image elsewhere on this computer is read, and so is one beside the package.
        let away = outside.join("logo.png");
        std::fs::write(&away, &png).unwrap();
        let (idml, _) = linked_idml(away.to_str().unwrap(), false).unwrap();
        let doc = import(&idml, Some(&package)).unwrap();
        let asset = doc.assets.values().next().unwrap();
        assert_eq!((&*asset.data.resident().unwrap(), asset.link.as_deref()), (&png, away.to_str()));
        assert_eq!(super::super::links::status_cached(asset, None, &mut Default::default()), "ok");
        std::fs::write(dir.join("Links").join("logo.png"), &png).unwrap();
        let (idml, _) = linked_idml("Links/logo.png", false).unwrap();
        let doc = import(&idml, Some(&package)).unwrap();
        assert_eq!(*doc.assets.values().next().unwrap().data.resident().unwrap(), png);
        std::fs::remove_dir_all(base).unwrap();
    }

    /// INDD routing without an InDesign file: bytes with the INDD signature (or an .indd/.indt
    /// name) go to the converter, and what it can't read is an open error that adds no document.
    #[test]
    fn indd_files_go_through_the_converter_and_its_errors_are_open_errors() {
        let mut signed = craft_indd::SIGNATURE.to_vec();
        signed.resize(4096, 0);
        let cases = [(signed, "Brochure"), (vec![0; 4096], "Brochure.indd"), (b"not an InDesign file".to_vec(), "Template.INDT")];
        let mut s = Session::new();
        for (bytes, name) in &cases {
            let e = s.execute("file.openBytes", &json!({"name": name, "base64": base64_encode(bytes)})).unwrap_err().to_string();
            assert!(e.contains("can't convert the InDesign file"), "{name}: {e}");
        }
        let dir = std::env::temp_dir().join(format!("dc-indd-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Brochure.indd");
        std::fs::write(&path, vec![0u8; 64]).unwrap();
        let e = s.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap_err().to_string();
        assert!(e.contains("can't convert the InDesign file"), "{e}");
        assert!(s.documents().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
        // Anything else keeps its own route.
        assert!(!is_indd("Brochure.idml", b"PK"));
        assert_eq!(without_document_extension("Brochure.INDD"), "Brochure");
        assert_eq!(without_document_extension("notes.txt"), "notes.txt");
    }

    /// The converter needs a real InDesign file, so this starts after it: the document is opened as
    /// a conversion is, and its source holds InDesign's signature.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_converted_document_never_replaces_its_indesign_source() {
        let mut signed = craft_indd::SIGNATURE.to_vec();
        signed.resize(4096, 0);
        let mut author = Session::new();
        author.execute("file.new", &json!({})).unwrap();
        author.execute("frame.create", &json!({"rect":[36,36,200,100],"content":"text","text":"Brochure","caret":false})).unwrap();
        let idml = designcraft_idml::export_idml_with(&author.doc().unwrap().doc, &Default::default());
        for kept in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let source = dir.path().join("Brochure.indd");
            std::fs::write(&source, &signed).unwrap();
            // Other names for the source, then the source itself.
            let hard = dir.path().join("hard.indd");
            std::fs::hard_link(&source, &hard).unwrap();
            let mut destinations = vec![hard];
            #[cfg(unix)]
            {
                let link = dir.path().join("link.indd");
                std::os::unix::fs::symlink(&source, &link).unwrap();
                destinations.push(link);
            }
            destinations.push(source.clone());
            let mut s = Session::new();
            overlay::set_max_kept_bytes_for_test((!kept).then_some(1));
            let opened = open_converted(&mut s, idml.clone(), true, vec![], Default::default(), Some(&source), "Brochure".into());
            overlay::set_max_kept_bytes_for_test(None);
            opened.unwrap();
            assert_eq!(s.doc().unwrap().source.is_some(), kept);
            // As both open paths do.
            let version = crate::disk_version::DiskVersion::read(source.to_str().unwrap(), &signed).unwrap();
            s.doc_mut().unwrap().disk_version = Some(version);

            let refused = |s: &mut Session| {
                for path in &destinations {
                    let e = s.execute("file.exportIdml", &json!({"path": path})).unwrap_err().to_string();
                    assert!(e.contains("InDesign document"), "kept={kept} {}: {e}", path.display());
                    assert_eq!(std::fs::read(&source).unwrap(), signed);
                }
            };
            refused(&mut s);
            // Save As replaces the version the document was opened from.
            s.execute("file.saveAs", &json!({"path": dir.path().join("Brochure.designcraft")})).unwrap();
            refused(&mut s);

            let out = s.execute("file.exportIdml", &json!({"path": dir.path().join("Brochure.idml")})).unwrap();
            assert!(out["warnings"].to_string().contains("the InDesign file is not changed"), "kept={kept}: {out}");
            assert_eq!(std::fs::read(&source).unwrap(), signed);
        }
    }

    #[test]
    fn packaged_links_respect_cap_link_immediately_and_skip_oversized_metadata() {
        let dir = std::env::temp_dir().join(format!("dc-idml-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("Links").join("logo.png");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let (idml, png) = linked_idml("/original-computer/project/logo.png", false).unwrap();
        std::fs::write(&path, &png).unwrap();
        let package = dir.join("x.idml");

        // Over the cap: read_packaged_link skips the file without reading its bytes.
        let skipped = import_within(&idml, Some(&package), &Default::default(), (png.len() - 1) as u64, false, 0, None).unwrap().document;
        let skipped_asset = skipped.assets.values().next().unwrap();
        assert_eq!(skipped_asset.storage, designcraft_doc::Storage::Embedded);
        assert!(skipped_asset.data.is_empty());

        // Within the cap: imported directly into Storage::Linked.
        let linked = import_within(&idml, Some(&package), &Default::default(), png.len() as u64, false, 0, None).unwrap().document;
        let asset = linked.assets.values().next().unwrap();
        assert_eq!(asset.storage, designcraft_doc::Storage::Linked);
        assert!(asset.data.embedded_bytes().is_none());
        assert_eq!(super::super::links::status_cached(asset, None, &mut Default::default()), "ok");

        // A throwaway confined import reads the file but keeps its bytes embedded.
        let confined = import_idml_confined(&idml, Some(&package), 0).unwrap();
        let confined_asset = confined.assets.values().next().unwrap();
        assert_eq!(confined_asset.storage, designcraft_doc::Storage::Embedded);
        assert_eq!(confined_asset.data.embedded_bytes().map(|b| b.as_slice()), Some(png.as_slice()));

        // Over a small injected cap: `read_packaged_link` refuses via metadata without reading.
        assert!(read_packaged_link("Links/logo.png", Some(&package), (png.len() - 1) as u64).is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let over = dir.join("Links").join("unreadable_over_cap.png");
            std::fs::write(&over, &png).unwrap();
            std::fs::set_permissions(&over, std::fs::Permissions::from_mode(0o000)).unwrap();
            if std::fs::read(&over).is_err() {
                assert!(read_packaged_link("Links/unreadable_over_cap.png", Some(&package), (png.len() - 1) as u64).is_none());
            }
            std::fs::set_permissions(&over, std::fs::Permissions::from_mode(0o644)).unwrap();
        }

        std::fs::remove_dir_all(dir).unwrap();
    }

    fn rewrite_spreads_xml(idml: &[u8], mut transform: impl FnMut(&str) -> String) -> std::result::Result<Vec<u8>, Box<dyn std::error::Error>> {
        use std::io::{Read, Write};
        use zip::write::SimpleFileOptions;

        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(idml))?;
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let name = entry.name()?.to_string();
            let method = entry.compression();
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf)?;
            if name.starts_with("Spreads/") && name.ends_with(".xml") {
                let text = String::from_utf8(buf)?;
                buf = transform(&text).into_bytes();
            }
            out.start_file(name, SimpleFileOptions::default().compression_method(method))?;
            out.write_all(&buf)?;
        }
        Ok(out.finish()?.into_inner())
    }

    #[test]
    fn linked_pdf_crops_resolve_and_size_frames_without_bounds() {
        let dir = tempfile::TempDir::new().unwrap();
        let pdf_path = dir.path().join("Links").join("insert.pdf");
        std::fs::create_dir_all(pdf_path.parent().unwrap()).unwrap();
        let mut pdf_src = Session::new();
        pdf_src.execute("file.new", &json!({})).unwrap();
        pdf_src.execute("layout.documentSetup", &json!({"bleed": 9})).unwrap();
        let pdf = base64_decode(pdf_src.execute("file.exportPdf", &json!({"bleed": true})).unwrap()["base64"].as_str().unwrap());
        std::fs::write(&pdf_path, &pdf).unwrap();

        let mut doc_src = Session::new();
        doc_src.execute("file.new", &json!({})).unwrap();
        for x in [10, 100] {
            doc_src.execute("edit.deselectAll", &json!({})).unwrap();
            doc_src.execute("file.place", &json!({"path": pdf_path, "pdfCrop": "trim", "width": 630, "x": x, "y": 10})).unwrap();
        }
        let idml = designcraft_idml::export_idml_with(
            &doc_src.doc().unwrap().doc,
            &designcraft_idml::ExportOptions { embed_images: false, ..Default::default() },
        );
        // Drop the second placement's GraphicBounds so `resolve_pdf_crops` must also apply the
        // precomputed crop size to a boundsless frame after linking.
        let idml = rewrite_spreads_xml(&idml, |xml| {
            let Some((head, tail)) = xml.rsplit_once("<GraphicBounds ") else { return xml.to_string() };
            let Some((_, rest)) = tail.split_once("/>") else { return xml.to_string() };
            format!("{head}{rest}")
        })
        .unwrap();

        let imported = import(&idml, Some(&dir.path().join("x.idml"))).unwrap();
        assert_eq!(imported.assets.len(), 1);
        let asset = imported.assets.values().next().unwrap();
        assert_eq!(asset.storage, designcraft_doc::Storage::Linked);
        assert!(asset.data.embedded_bytes().is_none());
        assert_eq!(asset.pdf_crop, designcraft_doc::PdfCrop::Trim);
        let shown = asset.shown_box().expect("linked PDF trim crop must be resolved");
        let want = [9.0 / 630.0, 9.0 / 810.0, 621.0 / 630.0, 801.0 / 810.0];
        assert!(shown.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-4), "{shown:?}");
        let graphics: Vec<_> = imported.placed_items().into_iter().filter_map(|i| i.graphic().map(|g| g.size)).collect();
        assert_eq!(graphics.len(), 2);
        for (w, h) in graphics {
            assert!((w - 612.0).abs() < 1e-3 && (h - 792.0).abs() < 1e-3, "({w}, {h})");
        }
    }

    #[test]
    fn embedded_graphic_sharing_a_read_link_updates_its_path_and_stays_embedded() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("Links").join("illustrations").join("logo.png");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let linked_png = designcraft_render::Rendered { width: 2, height: 2, pixels: vec![200; 16] }.to_png();
        let embedded_png = designcraft_render::Rendered { width: 4, height: 4, pixels: vec![40; 64] }.to_png();
        std::fs::write(&path, &linked_png).unwrap();

        let author_uri = r"C:\original-computer\project\Links\illustrations\logo.png";
        let mut src = Session::new();
        src.execute("file.new", &json!({})).unwrap();
        src.execute("file.place", &json!({"base64": base64_encode(&embedded_png), "name": "logo.png", "x": 0, "y": 0})).unwrap();
        src.execute("edit.deselectAll", &json!({})).unwrap();
        src.execute("file.place", &json!({"base64": base64_encode(&linked_png), "name": "logo.png", "x": 50, "y": 0})).unwrap();
        src.edit(|doc, _| {
            for asset in doc.assets.values_mut() {
                Arc::make_mut(asset).link = Some(author_uri.into());
            }
            Ok(Value::Null)
        })
        .unwrap();
        let idml = designcraft_idml::export_idml_with(
            &src.doc().unwrap().doc,
            &designcraft_idml::ExportOptions { embed_images: true, ..Default::default() },
        );
        // Strip only the second <Contents> element so the embedded graphic appears first and still
        // shares its LinkResourceURI with the later linked placement.
        let idml = rewrite_spreads_xml(&idml, |xml| {
            let Some((head, tail)) = xml.rsplit_once("<Contents>") else { return xml.to_string() };
            let Some((_, rest)) = tail.split_once("</Contents>") else { return xml.to_string() };
            format!("{head}{rest}")
        })
        .unwrap();

        let doc = import(&idml, Some(&dir.path().join("x.idml"))).unwrap();
        assert_eq!(doc.assets.len(), 2);
        let resolved = std::path::absolute(&path).unwrap().to_string_lossy().into_owned();
        let embedded = doc.assets.values().find(|a| a.storage == designcraft_doc::Storage::Embedded).unwrap();
        let linked = doc.assets.values().find(|a| a.storage == designcraft_doc::Storage::Linked).unwrap();
        assert_eq!(embedded.link.as_deref(), Some(resolved.as_str()));
        assert!(embedded.proxy.is_none());
        assert_eq!(embedded.data.embedded_bytes().map(|b| (**b).as_slice()), Some(embedded_png.as_slice()));
        assert_eq!(linked.link.as_deref(), Some(resolved.as_str()));
        assert!(linked.data.embedded_bytes().is_none());
    }

    #[test]
    fn multi_page_and_aliased_links_to_one_file_share_source_key_and_deduplicate() {
        let dir = tempfile::TempDir::new().unwrap();
        let pdf_path = dir.path().join("Links").join("insert.pdf");
        std::fs::create_dir_all(pdf_path.parent().unwrap()).unwrap();
        let mut pdf_src = Session::new();
        pdf_src.execute("file.new", &json!({"pages": 2})).unwrap();
        pdf_src.execute("layout.documentSetup", &json!({"bleed": 9})).unwrap();
        let pdf = base64_decode(pdf_src.execute("file.exportPdf", &json!({"bleed": true})).unwrap()["base64"].as_str().unwrap());
        std::fs::write(&pdf_path, &pdf).unwrap();

        let mut src = Session::new();
        src.execute("file.new", &json!({})).unwrap();
        let mut ids = Vec::new();
        for x in [0, 50, 100, 150] {
            src.execute("edit.deselectAll", &json!({})).unwrap();
            let placed = src.execute("file.place", &json!({"path": pdf_path, "x": x, "y": 0})).unwrap();
            let item_id = designcraft_doc::ItemId(placed["id"].as_u64().unwrap());
            // Give each placement a distinct initial AssetId so the test configures all 4 links/pages/crops.
            src.edit(|doc, _| {
                let mut asset = (*doc.assets[&designcraft_doc::AssetId(placed["asset"].as_u64().unwrap())]).clone();
                asset.id = designcraft_doc::AssetId(doc.alloc());
                let new_aid = asset.id;
                doc.assets.insert(new_aid, Arc::new(asset));
                if let Some(designcraft_doc::Content::Graphic(g)) = doc.item_mut(item_id).map(|i| &mut i.content) {
                    g.asset = new_aid;
                }
                ids.push(new_aid);
                Ok(Value::Null)
            })
            .unwrap();
        }
        src.edit(|doc, _| {
            let specs = [
                (ids[0], "/author/Links/insert.pdf", 0, designcraft_doc::PdfCrop::Trim),
                (ids[1], "Links/insert.pdf", 0, designcraft_doc::PdfCrop::Trim),
                (ids[2], "Links/insert.pdf", 1, designcraft_doc::PdfCrop::Trim),
                (ids[3], "Links/insert.pdf", 0, designcraft_doc::PdfCrop::Media),
            ];
            for (aid, link, page, crop) in specs {
                let asset = Arc::make_mut(doc.assets.get_mut(&aid).unwrap());
                asset.link = Some(link.into());
                asset.page = page;
                asset.pdf_crop = crop;
            }
            Ok(Value::Null)
        })
        .unwrap();
        let idml = designcraft_idml::export_idml_with(
            &src.doc().unwrap().doc,
            &designcraft_idml::ExportOptions { embed_images: false, ..Default::default() },
        );
        let imported = import(&idml, Some(&dir.path().join("x.idml"))).unwrap();

        // Both URI spellings of page 1 Trim deduplicate once resolved to the same path; page 2 and
        // Media stay distinct assets, and all 3 share one SourceKey and content hash.
        assert_eq!(imported.placed_items().len(), 4);
        assert_eq!(imported.assets.len(), 3);
        assert!(imported.assets.values().all(|a| a.storage == designcraft_doc::Storage::Linked));
        let keys: Vec<_> = imported.assets.values().map(|a| a.data.key()).collect();
        assert!(keys.windows(2).all(|w| w[0] == w[1]), "{keys:?}");
    }

    #[test]
    fn link_read_file_with_mints_fresh_source_key_when_reread_bytes_changed() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("photo.png");
        let original = designcraft_render::Rendered { width: 2, height: 2, pixels: vec![10; 16] }.to_png();
        let modified = designcraft_render::Rendered { width: 2, height: 2, pixels: vec![200; 16] }.to_png();
        std::fs::write(&path, &original).unwrap();

        let make_asset = |bytes: &[u8]| designcraft_doc::Asset {
            name: "photo.png".into(),
            mime: "image/png".into(),
            link: Some(path.to_str().unwrap().into()),
            data: designcraft_doc::AssetData::embedded(bytes.to_vec()),
            ..Default::default()
        };

        let mut first = make_asset(&original);
        let (first_data, first_hash) = link_read_file_with(&mut first, None, None, false, None).unwrap();

        // Same bytes re-read from disk keep the existing SourceKey and hash.
        let mut same = make_asset(&original);
        let (same_data, same_hash) = link_read_file_with(&mut same, None, Some((first_data.key(), first_hash.clone())), false, None).unwrap();
        assert_eq!(same_data.key(), first_data.key());
        assert_eq!(same_hash, first_hash);

        // Modified bytes re-read from disk must mint a fresh SourceKey and updated hash.
        std::fs::write(&path, &modified).unwrap();
        let mut changed = make_asset(&modified);
        let (changed_data, changed_hash) =
            link_read_file_with(&mut changed, None, Some((first_data.key(), first_hash.clone())), false, None).unwrap();
        assert_ne!(changed_data.key(), first_data.key());
        assert_eq!(changed_hash, crate::asset_io::content_hash(&modified));
        assert_eq!(changed.link_hash.as_deref(), Some(changed_hash.as_str()));
    }
}

#[cfg(test)]
mod nested_layer_tests {
    use std::{io::Read, sync::Arc};

    use designcraft_doc::{AnchoredObject, ItemId, SpreadRef, Story, StoryId, Table};
    use designcraft_geom::Rect;

    use super::*;

    // One default placement and two nested placements share bytes. The latter use a legacy
    // nonempty hidden list and explicit all-on, so each needs a different embedded variant.
    /// Build a document with shared PDF assets in the requested text location.
    fn fixture(location: &str) -> (Session, ItemId, [ItemId; 2]) {
        let pdf = designcraft_render::pdf_hide_layers(&super::super::pdflayers::tests::two_layer_pdf(), &["Red".into()]).unwrap();
        let mut session = Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let placed = session.execute("file.place", &json!({"base64": base64_encode(&pdf), "name": "layers.pdf"})).unwrap();
        let control = ItemId(placed["id"].as_u64().unwrap());
        let ids = {
            let doc = Arc::make_mut(&mut session.doc_mut().unwrap().doc);
            let original = doc.item(control).unwrap().clone();
            let aid = original.graphic().unwrap().asset;
            Arc::make_mut(doc.assets.get_mut(&aid).unwrap()).link = Some("/synthetic/layers.pdf".into());
            let mut hidden = original.clone();
            hidden.id = ItemId(doc.alloc());
            hidden.pdf_hidden_layers = vec!["Blue".into()];
            let mut all_on = original;
            all_on.id = ItemId(doc.alloc());
            all_on.pdf_layer_override = true;
            let ids = [hidden.id, all_on.id];
            let mut nested = Story::new(StoryId(0));
            for item in [hidden, all_on] {
                nested.insert_object(nested.len(), AnchoredObject { item, position: Default::default(), caption_id: None });
            }
            let layer = doc.default_layer();
            let (_, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 200.0, 200.0), layer, "Body", Default::default()).unwrap();
            let story = doc.story_mut(sid).unwrap();
            match location {
                "cell" => {
                    let mut table = Table::new(1, 1, 1, 0, 0, 100.0);
                    table.cells[0].text = nested;
                    story.insert_table(0, table);
                }
                "footnote" => {
                    story.insert_note(0, "Note", Default::default()).unwrap();
                    Arc::make_mut(&mut story.notes[0]).text = nested;
                }
                _ => {
                    assert_eq!(location, "endnote");
                    story.insert_endnote(0, "Endnote", Default::default()).unwrap();
                    Arc::make_mut(&mut story.endnotes[0]).text = nested;
                }
            }
            ids
        };
        (session, control, ids)
    }

    fn states(blue: bool, red: bool) -> Vec<(String, bool)> {
        vec![("Blue".into(), blue), ("Red".into(), red)]
    }

    fn prepared(location: &str) {
        let (session, control, ids) = fixture(location);
        let source = &session.doc().unwrap().doc;
        let original_asset = source.item(control).unwrap().graphic().unwrap().asset;
        let copy = with_pdf_layer_variants(source, true).unwrap().unwrap();
        for (id, expected) in ids.into_iter().zip([states(false, true), states(true, true)]) {
            let item = copy.placed_items().into_iter().find(|i| i.id == id).unwrap();
            let asset = &copy.assets[&item.graphic().unwrap().asset];
            assert_eq!(designcraft_render::pdf_layers(&asset.data.load().unwrap()), expected, "{location}: placement {id}");
            assert_ne!(asset.id, original_asset);
            assert!(asset.link.is_none());
            assert!(!item.pdf_layer_override && item.pdf_hidden_layers.is_empty());
        }
        assert_eq!(copy.item(control).unwrap().graphic().unwrap().asset, original_asset);
        assert!(Arc::ptr_eq(&copy.assets[&original_asset], &source.assets[&original_asset]));
        assert_eq!(designcraft_render::pdf_layers(&source.assets[&original_asset].data.load().unwrap()), states(true, false));
        assert!(source.placed_items().into_iter().filter(|i| ids.contains(&i.id)).all(|i| i.has_pdf_layer_override()));
    }

    fn embedded(location: &str) {
        let (mut session, _, _) = fixture(location);
        let original = session.doc().unwrap().doc.clone();
        let result = session.execute("file.exportIdml", &json!({})).unwrap();
        let bytes = base64_decode(result["base64"].as_str().unwrap());
        let imported = designcraft_idml::import_idml(&bytes).unwrap();
        let mut roundtrip: Vec<_> = imported
            .assets
            .values()
            .filter(|a| designcraft_render::is_pdf(&a.data.load().unwrap()))
            .map(|a| designcraft_render::pdf_layers(&a.data.load().unwrap()))
            .collect();
        let mut expected = vec![states(true, false), states(false, true), states(true, true)];
        roundtrip.sort();
        expected.sort();
        assert_eq!(roundtrip, expected, "{location}: reopened IDML keeps each choice");
        let mut package = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut actual = Vec::new();
        for index in 0..package.len() {
            let mut entry = package.by_index(index).unwrap();
            if !entry.name().unwrap().ends_with(".xml") {
                continue;
            }
            let mut xml = String::new();
            entry.read_to_string(&mut xml).unwrap();
            for cdata in xml.split("<![CDATA[").skip(1) {
                let data = base64_decode(cdata.split("]]>").next().unwrap());
                if designcraft_render::is_pdf(&data) {
                    actual.push(designcraft_render::pdf_layers(&data));
                }
            }
        }
        actual.sort();
        assert_eq!(actual, expected, "{location}: each placement embeds its own visibility state");
        assert!(Arc::ptr_eq(&original, &session.doc().unwrap().doc), "export must not edit the live document");
    }

    fn external(location: &str) {
        let (mut session, _, ids) = fixture(location);
        // Each choice alone must reject the export, including a legacy nonempty hidden list.
        for active in ids {
            let original = session.doc().unwrap().doc.clone();
            let mut one = (*original).clone();
            one.update_placed_items(
                |i| ids.contains(&i.id) && i.id != active,
                |i| {
                    i.pdf_layer_override = false;
                    i.pdf_hidden_layers.clear();
                },
            );
            let mut single = Session::new();
            single.add_document(DocState::new(one, None));
            let before = single.doc().unwrap().doc.clone();
            let err = single.execute("file.exportIdml", &json!({"embedImages": false})).unwrap_err().to_string();
            assert!(err.contains("embedded images"), "{location}: {err}");
            assert!(Arc::ptr_eq(&before, &single.doc().unwrap().doc));
        }
        Arc::make_mut(&mut session.doc_mut().unwrap().doc).update_placed_items(
            |i| ids.contains(&i.id),
            |i| {
                i.pdf_layer_override = false;
                i.pdf_hidden_layers.clear();
            },
        );
        session.execute("file.exportIdml", &json!({"embedImages": false})).unwrap();
    }

    // Duplicating a text frame that holds an anchored placed PDF copies the placement under a
    // fresh id (#1522). Export must apply the choice to both.
    /// Verify an anchored PDF copy preserves its layer choice through IDML export.
    #[test]
    fn duplicated_frame_keeps_its_anchored_pdf_choice_in_idml() {
        let pdf = designcraft_render::pdf_hide_layers(&super::super::pdflayers::tests::two_layer_pdf(), &["Red".into()]).unwrap();
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let placed = s.execute("file.place", &json!({"base64": base64_encode(&pdf), "name": "layers.pdf"})).unwrap();
        let control = ItemId(placed["id"].as_u64().unwrap());
        let (frame, chosen) = {
            let doc = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let mut item = doc.item(control).unwrap().clone();
            item.id = ItemId(doc.alloc());
            item.pdf_hidden_layers = vec!["Blue".into()];
            let chosen = item.id;
            let layer = doc.default_layer();
            let (frame, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 200.0, 200.0), layer, "Body", Default::default()).unwrap();
            doc.story_mut(sid).unwrap().insert_object(0, AnchoredObject { item, position: Default::default(), caption_id: None });
            (frame, chosen)
        };
        s.execute("transform.move", &json!({"ids": [frame.0], "dx": 10, "dy": 10, "copy": true})).unwrap();
        let doc = s.doc().unwrap().doc.clone();
        let with_choice: Vec<_> = doc.placed_items().into_iter().filter(|i| i.has_pdf_layer_override()).map(|i| i.id).collect();
        assert_eq!(with_choice.len(), 2);
        assert!(with_choice.contains(&chosen) && with_choice[0] != with_choice[1], "{with_choice:?}");
        doc.check().unwrap();
        let result = s.execute("file.exportIdml", &json!({})).unwrap();
        let imported = designcraft_idml::import_idml(&base64_decode(result["base64"].as_str().unwrap())).unwrap();
        let mut layers: Vec<_> = imported
            .assets
            .values()
            .filter(|a| designcraft_render::is_pdf(&a.data.load().unwrap()))
            .map(|a| designcraft_render::pdf_layers(&a.data.load().unwrap()))
            .collect();
        layers.sort();
        assert_eq!(layers, vec![states(false, true), states(true, false)]);
    }

    // Duplication no longer shares anchored ids (#1522), so this fixture forces the shared id.
    // Conflicting choices must not silently select one variant; only the copy's choice changes.
    /// Verify incompatible PDF layer choices cannot share a placement identifier.
    #[test]
    fn shared_id_with_divergent_pdf_choices_is_rejected() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let pdf = designcraft_render::pdf_hide_layers(&super::super::pdflayers::tests::two_layer_pdf(), &["Red".into()]).unwrap();
        let placed = s.execute("file.place", &json!({"base64": base64_encode(&pdf), "name": "layers.pdf"})).unwrap();
        let control = ItemId(placed["id"].as_u64().unwrap());
        let (frame, anchored) = {
            let doc = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let mut item = doc.item(control).unwrap().clone();
            item.id = ItemId(doc.alloc());
            item.pdf_hidden_layers = vec!["Blue".into()];
            let anchored = item.id;
            let layer = doc.default_layer();
            let (frame, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 200.0, 200.0), layer, "Body", Default::default()).unwrap();
            doc.story_mut(sid).unwrap().insert_object(0, AnchoredObject { item, position: Default::default(), caption_id: None });
            (frame, anchored)
        };
        s.execute("transform.move", &json!({"ids": [frame.0], "dx": 10, "dy": 10, "copy": true})).unwrap();
        // Give ONLY the copy in the newest story the original's id and explicit all-on.
        {
            let doc = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let (_, st) = doc.stories.iter_mut().filter(|(_, st)| !st.objects.is_empty()).last().unwrap();
            let o = &mut Arc::make_mut(st).objects[0];
            let it = &mut Arc::make_mut(o).item;
            it.id = anchored;
            it.pdf_hidden_layers.clear();
            it.pdf_layer_override = true;
        }
        let before = s.doc().unwrap().doc.clone();
        let chosen: Vec<_> = before.placed_items().into_iter().filter(|i| i.has_pdf_layer_override()).collect();
        assert_eq!(chosen.len(), 2);
        assert_eq!(chosen[0].id, chosen[1].id);
        assert_eq!(chosen[0].graphic().unwrap().asset, chosen[1].graphic().unwrap().asset);
        assert_ne!(chosen[0].pdf_hidden_layers, chosen[1].pdf_hidden_layers);
        let err = s.execute("file.exportIdml", &json!({})).unwrap_err().to_string();
        assert!(err.contains("placements sharing id") && err.contains("different sources or layer choices"), "{err}");
        assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc));
    }

    // Cross-document paste used to keep the anchored placement's source id (#1522), colliding
    // with an unrelated placement in the destination. The fixture forces that collision.
    #[test]
    fn shared_id_with_different_pdf_assets_is_rejected() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let pdf = designcraft_render::pdf_hide_layers(&super::super::pdflayers::tests::two_layer_pdf(), &["Red".into()]).unwrap();
        let a = s.execute("file.place", &json!({"base64": base64_encode(&pdf), "name": "a.pdf"})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.layerOptions", &json!({"ids": [a], "hidden": ["Blue"]})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [72, 72, 400, 400], "content": "text", "text": "Hello"})).unwrap()["id"].as_u64().unwrap();
        let sid = s.doc().unwrap().doc.item(ItemId(f)).unwrap().text_frame().unwrap().story;
        s.execute("anchored.insert", &json!({"ids": [a], "story": sid.0, "pos": 0})).unwrap();
        s.execute("selection.set", &json!({"ids": [f]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        s.execute("file.new", &json!({})).unwrap();
        // A different, unrelated PDF placement in the destination (no choice).
        let b = s
            .execute("file.place", &json!({"base64": base64_encode(&super::super::pdflayers::tests::two_layer_pdf()), "name": "b.pdf"}))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        {
            let doc = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let (_, st) = doc.stories.iter_mut().find(|(_, st)| !st.objects.is_empty()).unwrap();
            let pasted = &mut Arc::make_mut(&mut Arc::make_mut(st).objects[0]).item;
            assert_ne!(pasted.id.0, b, "paste gives the anchored placement a fresh id");
            pasted.id = ItemId(b);
        }
        let before = s.doc().unwrap().doc.clone();
        let graphics: Vec<_> = before.placed_items().into_iter().filter(|i| i.graphic().is_some()).collect();
        assert_eq!(graphics.len(), 2);
        assert_eq!(graphics[0].id, graphics[1].id);
        assert_ne!(graphics[0].graphic().unwrap().asset, graphics[1].graphic().unwrap().asset);
        assert!(!graphics[0].has_pdf_layer_override(), "destination placement uses file defaults");
        assert!(graphics[1].has_pdf_layer_override());
        let err = s.execute("file.exportIdml", &json!({})).unwrap_err().to_string();
        assert!(err.contains("placements sharing id") && err.contains("different sources or layer choices"), "{err}");
        assert!(Arc::ptr_eq(&before, &s.doc().unwrap().doc));
    }

    #[test]
    fn nested_idml_cell_variants_are_applied() {
        prepared("cell");
    }
    #[test]
    fn nested_idml_footnote_variants_are_applied() {
        prepared("footnote");
    }
    // Endnote structures/artwork are not serialized by IDML yet. Check preparation without
    // mistaking a correct export-only variant for endnote-artwork serialization support.
    #[test]
    fn nested_idml_endnote_variants_are_prepared() {
        prepared("endnote");
    }
    #[test]
    fn nested_idml_cell_embedded_choices() {
        embedded("cell");
    }
    #[test]
    fn nested_idml_footnote_embedded_choices() {
        embedded("footnote");
    }
    #[test]
    fn nested_idml_cell_external_choices_are_rejected() {
        external("cell");
    }
    #[test]
    fn nested_idml_footnote_external_choices_are_rejected() {
        external("footnote");
    }
    #[test]
    fn nested_idml_endnote_external_choices_are_rejected() {
        external("endnote");
    }
}
